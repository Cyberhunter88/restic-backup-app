use crate::restore::{RestoreOptions, parse_restore_progress, restore_args};
use anyhow::{Context, Result, bail};
use serde::Deserialize;
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

pub struct Restic {
    pub bin: String,
    pub repo: String,
    pub password: String,
}

#[derive(Deserialize, Debug, Clone)]
pub struct Snapshot {
    pub id: String,
    #[serde(default)]
    pub short_id: String,
    pub time: String,
    #[serde(default)]
    pub hostname: String,
    #[serde(default)]
    pub paths: Vec<String>,
}

#[derive(Deserialize, Debug, Clone)]
pub struct Node {
    pub name: String,
    pub path: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub size: u64,
    /// Änderungsdatum (ISO), leer = unbekannt
    #[serde(default)]
    pub mtime: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum RepoState {
    Ok,
    NotFound,
    WrongPassword,
    Error(String),
}

/// Ergebnis eines Backups; `warnings` = einige Dateien waren nicht lesbar (restic-Exit-Code 3).
#[derive(Debug, Clone, Copy, Default)]
pub struct BackupOutcome {
    pub warnings: bool,
}

/// Exit-Code von restic (ab 0.17): Das Repository ist von einem anderen Lauf gesperrt.
pub const EXIT_LOCKED: i32 = 11;

/// Ein restic-Aufruf ist mit diesem Exit-Code gescheitert. Die Anzeige ist nur die Meldung; den Code braucht
/// `is_locked`, um eine Sperre ohne Textvergleich zu erkennen.
#[derive(Debug)]
pub struct ResticFailed {
    pub code: Option<i32>,
    pub message: String,
}

impl std::fmt::Display for ResticFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ResticFailed {}

fn failed(status: std::process::ExitStatus, message: String) -> anyhow::Error {
    ResticFailed { code: status.code(), message }.into()
}

/// Scheiterte restic, weil das Repository gesperrt ist? Exit-Code 11 (ab restic 0.17); ältere Versionen erkennt
/// nur der Text. Bewusst nur die Meldungen zur Repo-Sperre und nicht jedes „locked“: Unter Windows enthalten auch
/// Dateifehler das Wort („another process has locked a portion of the file“).
pub fn is_locked(e: &anyhow::Error) -> bool {
    if e.chain().any(|c| c.downcast_ref::<ResticFailed>().is_some_and(|f| f.code == Some(EXIT_LOCKED))) {
        return true;
    }
    let text = format!("{e:#}");
    ["unable to create lock", "repository is already locked"].iter().any(|m| text.contains(m))
}

/// Rechnername, so wie restic ihn als Standard-Host verwendet.
pub fn local_hostname() -> String {
    // Wie restic (`os.Hostname`): der Kernel-Name. Das Programm `hostname` fehlt auf manchen Distributionen (z. B. Arch)
    #[cfg(target_os = "linux")]
    if let Ok(h) = std::fs::read_to_string("/proc/sys/kernel/hostname") {
        let h = h.trim();
        if !h.is_empty() {
            return h.to_string();
        }
    }
    let mut c = Command::new("hostname");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    c.output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|h| !h.is_empty())
        .unwrap_or_default()
}

/// Beendet restic nach einem Abbruch. Unter Unix zuerst mit SIGINT: So räumt restic auf und entfernt seine
/// Repository-Sperre (bei hartem Kill bliebe sie liegen und würde später `forget --prune` blockieren).
/// Reagiert restic nicht innerhalb von 15 s, wird es hart beendet.
fn stop_child(child: &Mutex<std::process::Child>, done: &AtomicBool) {
    #[cfg(unix)]
    {
        let pid = child.lock().unwrap().id().to_string();
        if Command::new("kill").args(["-INT", &pid]).status().is_ok_and(|s| s.success()) {
            for _ in 0..75 {
                if done.load(Ordering::Relaxed) {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
        }
    }
    #[cfg(not(unix))]
    let _ = done;
    let _ = child.lock().unwrap().kill();
}

#[derive(Debug, Clone)]
pub enum BackupEvent {
    /// `total_*` und `seconds_remaining` sind 0, wenn restic nicht vorab zählt (`--no-scan`)
    Progress { percent: f64, files_done: u64, total_files: u64, bytes_done: u64, total_bytes: u64, seconds_elapsed: u64, seconds_remaining: u64 },
    Summary { snapshot_id: String, files_new: u64, data_added: u64 },
    /// Eine Datei konnte nicht gelesen werden (z. B. von einem anderen Programm gesperrt); das Backup läuft weiter
    FileError(String),
}

/// Fehlermeldungen aus der stderr-Ausgabe von `restic backup --json` (`{"message_type":"error","error":{"message":…}}`).
pub fn parse_backup_errors(stderr: &str) -> Vec<String> {
    #[derive(Deserialize)]
    struct E {
        message_type: String,
        #[serde(default)]
        error: Inner,
    }
    #[derive(Deserialize, Default)]
    struct Inner {
        #[serde(default)]
        message: String,
    }
    stderr
        .lines()
        .filter_map(|l| serde_json::from_str::<E>(l).ok())
        .filter(|e| e.message_type == "error" && !e.error.message.is_empty())
        .map(|e| e.error.message)
        .collect()
}

#[derive(Deserialize)]
struct RawEvent {
    message_type: String,
    #[serde(default)]
    percent_done: f64,
    #[serde(default)]
    files_done: u64,
    #[serde(default)]
    total_files: u64,
    #[serde(default)]
    bytes_done: u64,
    #[serde(default)]
    total_bytes: u64,
    #[serde(default)]
    seconds_elapsed: u64,
    #[serde(default)]
    seconds_remaining: u64,
    #[serde(default)]
    snapshot_id: String,
    #[serde(default)]
    files_new: u64,
    #[serde(default)]
    data_added: u64,
}

pub fn parse_backup_line(line: &str) -> Option<BackupEvent> {
    let r: RawEvent = serde_json::from_str(line).ok()?;
    match r.message_type.as_str() {
        "status" => Some(BackupEvent::Progress {
            percent: r.percent_done,
            files_done: r.files_done,
            total_files: r.total_files,
            bytes_done: r.bytes_done,
            total_bytes: r.total_bytes,
            seconds_elapsed: r.seconds_elapsed,
            seconds_remaining: r.seconds_remaining,
        }),
        "summary" => Some(BackupEvent::Summary {
            snapshot_id: r.snapshot_id,
            files_new: r.files_new,
            data_added: r.data_added,
        }),
        _ => None,
    }
}

/// Größe des Repos (`restic stats --mode raw-data`).
#[derive(Debug, Clone, PartialEq)]
pub struct RepoStats {
    pub size: u64,
    /// Anzahl der Snapshots; fehlt bei älteren restic-Versionen
    pub snapshots: Option<usize>,
}

pub fn parse_stats(output: &str) -> Option<RepoStats> {
    #[derive(Deserialize)]
    struct Raw {
        total_size: u64,
        snapshots_count: Option<usize>,
    }
    let r: Raw = serde_json::from_str(output.trim()).ok()?;
    Some(RepoStats { size: r.total_size, snapshots: r.snapshots_count })
}

/// Eine Änderung zwischen zwei Snapshots (`modifier`: `+` neu, `-` entfernt, `M` geändert, sonst z. B. `U`/`T`).
#[derive(Debug, Clone, PartialEq)]
pub struct DiffEntry {
    pub modifier: String,
    pub path: String,
}

pub fn parse_diff(output: &str) -> Vec<DiffEntry> {
    #[derive(Deserialize)]
    struct Raw {
        message_type: String,
        #[serde(default)]
        path: String,
        #[serde(default)]
        modifier: String,
    }
    output
        .lines()
        .filter_map(|l| serde_json::from_str::<Raw>(l).ok())
        .filter(|r| r.message_type == "change")
        .map(|r| DiffEntry { modifier: r.modifier, path: r.path })
        .collect()
}

pub fn parse_ls(output: &str) -> Vec<Node> {
    output
        .lines()
        .filter_map(|l| serde_json::from_str::<Node>(l).ok())
        .collect()
}

/// Suchmuster für `restic find`: ohne Platzhalter wird der Begriff in `*` gefasst (Teilstring im Namen).
pub fn find_pattern(term: &str) -> String {
    let t = term.trim();
    if t.contains('*') || t.contains('?') { t.to_string() } else { format!("*{t}*") }
}

/// Enthält der Suchbegriff genug, um danach zu suchen? Ein bloßes `*` träfe jede Datei in jedem Snapshot.
pub fn find_term_ok(term: &str) -> bool {
    term.trim().chars().filter(|c| !matches!(c, '*' | '?')).count() >= 2
}

/// Treffer der Dateisuche in einem Snapshot.
#[derive(Debug, Clone)]
pub struct FindGroup {
    pub snapshot: String,
    pub matches: Vec<Node>,
}

/// Ausgabe von `restic find --json`: Treffer je Snapshot als `Node`s (Name = letzter Pfadteil).
pub fn parse_find_groups(output: &str) -> Vec<FindGroup> {
    #[derive(Deserialize)]
    struct Group {
        #[serde(default)]
        snapshot: String,
        #[serde(default)]
        matches: Vec<Hit>,
    }
    #[derive(Deserialize)]
    struct Hit {
        path: String,
        #[serde(rename = "type", default)]
        kind: String,
        #[serde(default)]
        size: u64,
        #[serde(default)]
        mtime: String,
    }
    let groups: Vec<Group> = serde_json::from_str(output).unwrap_or_default();
    groups
        .into_iter()
        .map(|g| FindGroup {
            snapshot: g.snapshot,
            matches: g.matches.into_iter().map(|h| Node { name: h.path.rsplit('/').next().unwrap_or(&h.path).to_string(), path: h.path, kind: h.kind, size: h.size, mtime: h.mtime }).collect(),
        })
        .collect()
}

/// Treffer aller Gruppen hintereinander, höchstens `limit`.
pub fn parse_find(output: &str, limit: usize) -> Vec<Node> {
    parse_find_groups(output).into_iter().flat_map(|g| g.matches).take(limit).collect()
}

/// Optionen, die bestimmen, was ins Backup kommt.
#[derive(Default, Clone)]
pub struct BackupOptions<'a> {
    pub sources: &'a [String],
    pub excludes: &'a [String],
    pub exclude_caches: bool,
    /// Nicht in andere Dateisysteme wechseln (`--one-file-system`): gemountete Laufwerke und Netzfreigaben
    /// unterhalb eines Quellordners werden nicht mitgesichert
    pub one_file_system: bool,
    pub exclude_if_present: &'a [String],
    pub exclude_larger_than: &'a str,
    /// Keine Vorabzählung der Dateien (`--no-scan`)
    pub no_scan: bool,
    pub host: &'a str,
    /// Ziel-Packgröße in MiB (0 = restic-Standard); größere Packs bedeuten weniger SMB-Roundtrips
    pub pack_size_mib: u32,
    /// Parallele Schreibvorgänge im Repo (0 = restic-Standard 2); auf SMB mit Latenz deutlich schneller
    pub connections: u32,
    /// Parallele Dateilesevorgänge (0 = restic-Standard 2); beschleunigt das Einlesen vieler kleiner Dateien
    pub read_concurrency: u32,
}

/// Was die installierte restic-Version an Beschleunigung kann (siehe `tuning_for`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Tuning {
    pub pack_size_mib: u32,
    pub connections: u32,
    pub read_concurrency: u32,
    /// `--no-scan` wird unterstützt
    pub no_scan: bool,
    /// `--retry-lock` wird unterstützt
    pub retry_lock: bool,
}

/// Version aus der Ausgabe von `restic version` („restic 0.18.1 compiled with …“).
pub fn parse_version(out: &str) -> Option<(u32, u32)> {
    let v = out.split_whitespace().nth(1)?;
    let mut it = v.split('.');
    Some((it.next()?.parse().ok()?, it.next()?.parse().ok()?))
}

/// Einstellungen zur Beschleunigung, die es erst in neueren restic-Versionen gibt (`--pack-size` ab 0.14,
/// `--read-concurrency` und `--no-scan` ab 0.15, `--retry-lock` ab 0.16, `-o local.connections` ab 0.17); ältere Versionen (z. B. 0.14
/// aus Debian 12) würden sonst mit „unknown flag/option“ scheitern. Unbekannte Version: nichts davon.
pub fn tuning_for(version: Option<(u32, u32)>) -> Tuning {
    let v = version.unwrap_or((0, 0));
    Tuning {
        pack_size_mib: if v >= (0, 14) { 64 } else { 0 },
        connections: if v >= (0, 17) { 8 } else { 0 },
        read_concurrency: if v >= (0, 15) { 4 } else { 0 },
        no_scan: v >= (0, 15),
        retry_lock: v >= (0, 16),
    }
}

/// So lange wartet restic, wenn ein anderer Rechner das Repository gerade sperrt (z. B. sein Backup oder Prune).
const RETRY_LOCK: &str = "5m";

/// Für Aufrufe, die nur lesen (`cat config`, `snapshots`, `ls`, `find`, `diff`, `stats`): ohne Sperrdatei. Das spart über SMB je
/// Aufruf das Anlegen, Erneuern und Löschen der Sperre, und die Aufrufe gelingen auch, während ein anderer Rechner
/// das Repository exklusiv sperrt (z. B. beim `prune`). Schreibende Aufrufe und `check` behalten die Sperre.
const NO_LOCK: &str = "--no-lock";

/// Ergänzt `--retry-lock` direkt nach dem Unterbefehl, sofern die restic-Version es kennt.
pub fn with_retry_lock(mut args: Vec<String>, version: Option<(u32, u32)>) -> Vec<String> {
    if tuning_for(version).retry_lock {
        args.splice(1..1, ["--retry-lock".to_string(), RETRY_LOCK.to_string()]);
    }
    args
}

/// Unter Windows unterscheidet das Dateisystem nicht zwischen Groß- und Kleinschreibung, restic beim Ausschließen
/// aber schon: `AppData` träfe `appdata` sonst nicht. Daher dort `--iexclude`.
pub const EXCLUDE_FLAG: &str = if cfg!(windows) { "--iexclude" } else { "--exclude" };

pub fn backup_args(o: &BackupOptions) -> Vec<String> {
    let mut a = vec!["backup".to_string(), "--json".into()];
    if o.read_concurrency > 0 {
        a.extend(["--read-concurrency".into(), o.read_concurrency.to_string()]);
    }
    if !o.host.is_empty() {
        a.extend(["--host".into(), o.host.into()]);
    }
    for e in o.excludes {
        a.extend([EXCLUDE_FLAG.into(), e.clone()]);
    }
    if o.exclude_caches {
        a.push("--exclude-caches".into());
    }
    if o.one_file_system {
        a.push("--one-file-system".into());
    }
    for f in o.exclude_if_present.iter().filter(|f| !f.trim().is_empty()) {
        a.extend(["--exclude-if-present".into(), f.trim().into()]);
    }
    if !o.exclude_larger_than.trim().is_empty() {
        a.extend(["--exclude-larger-than".into(), o.exclude_larger_than.trim().into()]);
    }
    if o.no_scan {
        a.push("--no-scan".into());
    }
    if o.pack_size_mib > 0 {
        a.extend(["--pack-size".into(), o.pack_size_mib.to_string()]);
    }
    if o.connections > 0 {
        a.extend(["-o".into(), format!("local.connections={}", o.connections)]);
    }
    a.extend(o.sources.iter().cloned());
    a
}

/// Aufbewahrungsregeln: so viele Snapshots je Zeitraum bleiben erhalten (0 = Regel aus).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Retention {
    pub daily: u32,
    pub weekly: u32,
    pub monthly: u32,
    pub yearly: u32,
}

impl Retention {
    /// Keine Regel gesetzt: `forget` würde dann nichts behalten.
    pub fn is_empty(&self) -> bool {
        self.daily + self.weekly + self.monthly + self.yearly == 0
    }
}

/// `host`: nur Snapshots dieses Rechners aufräumen (wichtig bei geteilten Repos).
/// `prune`: zusätzlich ungenutzte Daten entfernen (langsam über SMB, daher nur gelegentlich).
pub fn forget_args(keep: Retention, host: &str, prune: bool) -> Vec<String> {
    let mut a = vec!["forget".to_string()];
    if prune {
        a.extend(["--prune".into(), "--max-unused".into(), "10%".into()]);
    }
    if !host.is_empty() {
        a.extend(["--host".into(), host.into()]);
    }
    for (flag, n) in [("--keep-daily", keep.daily), ("--keep-weekly", keep.weekly), ("--keep-monthly", keep.monthly), ("--keep-yearly", keep.yearly)] {
        if n > 0 {
            a.push(flag.into());
            a.push(n.to_string());
        }
    }
    a
}

/// Laufendes `restic mount` (nur Linux, FUSE): Die Snapshots erscheinen als Ordner und lassen sich im Dateimanager
/// durchsuchen. Beim Fallenlassen wird restic beendet und der Ordner ausgehängt.
#[cfg(target_os = "linux")]
pub struct BrowseMount {
    child: std::process::Child,
    pub path: std::path::PathBuf,
}

/// Hängt einen FUSE-Ordner aus (auch einen toten nach einem Absturz); Fehler sind egal, wenn nichts eingehängt ist.
#[cfg(target_os = "linux")]
fn fuse_unmount(mp: &std::path::Path) {
    for prog in ["fusermount3", "fusermount"] {
        if Command::new(prog).arg("-u").arg("-z").arg(mp).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok() {
            return;
        }
    }
}

#[cfg(target_os = "linux")]
impl Drop for BrowseMount {
    fn drop(&mut self) {
        // SIGINT: restic hängt selbst aus; reagiert es nicht, hart beenden und von außen aushängen
        let _ = Command::new("kill").args(["-INT", &self.child.id().to_string()]).status();
        for _ in 0..25 {
            if self.child.try_wait().ok().flatten().is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
        fuse_unmount(&self.path);
    }
}

/// Ergebnis eines gestreamten restic-Aufrufs (`Restic::run_streaming`).
struct Streamed {
    status: std::process::ExitStatus,
    /// Leer, wenn abgebrochen wurde
    stderr: String,
    cancelled: bool,
}

/// `remove_all`: auch Sperren entfernen, die noch aktiv aussehen (nur, wenn sicher kein anderer Lauf aktiv ist).
pub fn unlock_args(remove_all: bool) -> Vec<String> {
    let mut a = vec!["unlock".to_string()];
    if remove_all {
        a.push("--remove-all".into());
    }
    a
}

impl Restic {
    fn cmd(&self, args: &[String]) -> Command {
        let mut c = Command::new(&self.bin);
        c.args(args)
            .env("RESTIC_REPOSITORY", &self.repo)
            .env("RESTIC_PASSWORD", &self.password)
            // Mit `--json` meldet restic den Fortschritt sonst etwa 10-mal pro Sekunde (gemessen mit 0.20); 4 reichen
            // für Balken und Statusdatei
            .env("RESTIC_PROGRESS_FPS", "4")
            .stdin(Stdio::null());
        // Fester Cache im Datenverzeichnis: GUI und Zeitplan (evtl. anderes Konto) nutzen denselben Cache,
        // sonst liest restic die Metadaten bei jedem Lauf neu über SMB
        if let Ok(d) = crate::config::data_dir() {
            c.env("RESTIC_CACHE_DIR", d.join("restic-cache"));
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        c
    }

    fn run(&self, args: &[String]) -> Result<String> {
        let out = self
            .cmd(args)
            .output()
            .with_context(|| format!("'{}' konnte nicht gestartet werden", self.bin))?;
        if !out.status.success() {
            return Err(failed(out.status, format!("restic {} fehlgeschlagen: {}", args.first().map(String::as_str).unwrap_or(""), String::from_utf8_lossy(&out.stderr).trim())));
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    fn s(args: &[&str]) -> Vec<String> {
        args.iter().map(|s| s.to_string()).collect()
    }

    /// Prüft den Zustand des Repos (Exit 10 = nicht vorhanden, 12 = falsches Passwort).
    pub fn probe(&self) -> RepoState {
        match self.cmd(&Self::s(&["cat", "config", NO_LOCK])).output() {
            Err(e) => RepoState::Error(format!("'{}' konnte nicht gestartet werden: {e}", self.bin)),
            Ok(o) if o.status.success() => RepoState::Ok,
            Ok(o) => match o.status.code() {
                Some(10) => RepoState::NotFound,
                Some(12) => RepoState::WrongPassword,
                _ => {
                    let err = String::from_utf8_lossy(&o.stderr).trim().to_string();
                    // Ältere restic-Versionen kennen die Exit-Codes nicht
                    if err.contains("wrong password") {
                        RepoState::WrongPassword
                    } else if err.contains("does not exist") || err.contains("Is there a repository at") {
                        RepoState::NotFound
                    } else {
                        RepoState::Error(err)
                    }
                }
            },
        }
    }

    /// Version des restic-Programms (Major, Minor); `None`, wenn sie sich nicht ermitteln lässt.
    /// Das Ergebnis wird je Programmpfad gemerkt (ein Aufruf je Prozess statt einem je Backup bzw. Wiederherstellung);
    /// ein Fehlschlag nicht, damit ein später installiertes restic erkannt wird.
    pub fn version(&self) -> Option<(u32, u32)> {
        static CACHE: Mutex<Option<(String, (u32, u32))>> = Mutex::new(None);
        if let Some((bin, v)) = CACHE.lock().unwrap_or_else(|e| e.into_inner()).as_ref() && *bin == self.bin {
            return Some(*v);
        }
        let v = parse_version(&self.run(&Self::s(&["version"])).ok()?)?;
        *CACHE.lock().unwrap_or_else(|e| e.into_inner()) = Some((self.bin.clone(), v));
        Some(v)
    }

    pub fn init(&self) -> Result<()> {
        self.run(&Self::s(&["init"])).map(|_| ())
    }

    pub fn snapshots(&self) -> Result<Vec<Snapshot>> {
        let out = self.run(&Self::s(&["snapshots", "--json", NO_LOCK]))?;
        Ok(serde_json::from_str(&out)?)
    }

    /// Wie `snapshots`, aber abbrechbar (für das Fenster).
    pub fn snapshots_cancellable(&self, cancel: &AtomicBool) -> Result<Vec<Snapshot>> {
        Ok(serde_json::from_str(&self.run_cancellable(&Self::s(&["snapshots", "--json", NO_LOCK]), cancel)?)?)
    }

    pub fn ls(&self, snapshot: &str, dir: &str, cancel: &AtomicBool) -> Result<Vec<Node>> {
        let out = self.run_cancellable(&["ls".into(), "--json".into(), NO_LOCK.into(), snapshot.into(), dir.into()], cancel)?;
        Ok(parse_ls(&out))
    }

    /// Sucht Dateien und Ordner nach Namen in einem Snapshot (`restic find`, ohne Beachtung der Groß-/Kleinschreibung).
    pub fn find(&self, snapshot: &str, term: &str, limit: usize, cancel: &AtomicBool) -> Result<Vec<Node>> {
        let out = self.run_cancellable(&["find".into(), "--json".into(), NO_LOCK.into(), "--ignore-case".into(), "--snapshot".into(), snapshot.into(), "--".into(), find_pattern(term)], cancel)?;
        Ok(parse_find(&out, limit))
    }

    /// Wie `find`, aber über alle Snapshots.
    pub fn find_all(&self, term: &str, cancel: &AtomicBool) -> Result<Vec<FindGroup>> {
        let out = self.run_cancellable(&["find".into(), "--json".into(), NO_LOCK.into(), "--ignore-case".into(), "--".into(), find_pattern(term)], cancel)?;
        Ok(parse_find_groups(&out))
    }

    /// Stellt wieder her; `on_progress` bekommt den Fortschritt (0.0 bis 1.0), sofern restic ihn meldet (ab 0.17).
    pub fn restore(&self, o: &RestoreOptions, cancel: &AtomicBool, mut on_progress: impl FnMut(f64)) -> Result<()> {
        let version = self.version();
        if o.in_place && version.is_none_or(|v| v < (0, 17)) {
            bail!("Wiederherstellen am Originalort braucht restic 0.17 oder neuer");
        }
        let s = self.run_streaming(&restore_args(o, version), cancel, |line| {
            if let Some(p) = parse_restore_progress(line) {
                on_progress(p);
            }
        })?;
        if s.cancelled {
            bail!("Wiederherstellung abgebrochen");
        }
        if !s.status.success() {
            // Mit `--json` kommen Fehler als JSON-Zeilen, sonst als Text
            let errors = parse_backup_errors(&s.stderr);
            bail!("restic restore fehlgeschlagen: {}", if errors.is_empty() { s.stderr.trim().to_string() } else { errors.join("; ") });
        }
        Ok(())
    }

    /// Zufällige Dateien eines Snapshots (`restic ls` über den ganzen Baum, gestreamt; siehe `Sampler`).
    pub fn sample_files(&self, snapshot: &str, sampler: &mut crate::restore::Sampler, cancel: &AtomicBool) -> Result<()> {
        let s = self.run_streaming(&["ls".into(), "--json".into(), NO_LOCK.into(), snapshot.into()], cancel, |line| {
            if let Ok(n) = serde_json::from_str::<Node>(line) {
                sampler.offer(n);
            }
        })?;
        if s.cancelled {
            bail!("Abgebrochen");
        }
        if !s.status.success() {
            return Err(failed(s.status, format!("restic ls fehlgeschlagen: {}", s.stderr.trim())));
        }
        Ok(())
    }

    /// Stellt einzelne Pfade eines Snapshots mit `--verify` in `target` wieder her (Probe-Wiederherstellung).
    pub fn restore_sample(&self, snapshot: &str, target: &str, paths: &[String], cancel: &AtomicBool) -> Result<()> {
        self.run_cancellable(&with_retry_lock(crate::restore::sample_restore_args(snapshot, target, paths), self.version()), cancel).map(|_| ())
    }

    /// Startet `restic mount` nach `mp` und wartet, bis die Ordner erscheinen (höchstens 60 s). Ohne Sperre
    /// (`--no-lock`), damit ein offenes Fenster kein Aufräumen eines Zeitplan-Laufs blockiert.
    #[cfg(target_os = "linux")]
    pub fn mount_browse(&self, mp: &std::path::Path) -> Result<BrowseMount> {
        fuse_unmount(mp);
        std::fs::create_dir_all(mp)?;
        let mut child = self
            .cmd(&["mount".into(), NO_LOCK.into(), mp.to_string_lossy().into_owned()])
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("'{}' konnte nicht gestartet werden", self.bin))?;
        // stderr laufend leeren (sonst blockiert restic bei voller Pipe); die ersten Zeilen erklären einen Fehlstart
        let stderr = child.stderr.take().unwrap();
        let err_text = std::sync::Arc::new(Mutex::new(String::new()));
        let sink = err_text.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                let mut s = sink.lock().unwrap_or_else(|e| e.into_inner());
                if s.len() < 4000 {
                    s.push_str(&line);
                    s.push('\n');
                }
            }
        });
        let mount = BrowseMount { child, path: mp.to_path_buf() };
        let mut mount = Some(mount);
        for _ in 0..300 {
            let m = mount.as_mut().unwrap();
            if let Some(status) = m.child.try_wait()? {
                drop(mount);
                std::thread::sleep(std::time::Duration::from_millis(200));
                let text = err_text.lock().unwrap_or_else(|e| e.into_inner()).trim().to_string();
                let hint = if text.contains("fuse") || text.contains("fusermount") { " – ist FUSE installiert (Paket fuse3)?" } else { "" };
                bail!("restic mount wurde beendet ({status}): {text}{hint}");
            }
            if mp.join("ids").is_dir() {
                return Ok(mount.take().unwrap());
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        bail!("restic mount hat die Snapshots nicht innerhalb von 60 s bereitgestellt");
    }

    /// Abbrechbar: Ein Prune liest und schreibt über SMB unter Umständen lange.
    pub fn forget(&self, keep: Retention, host: &str, prune: bool, cancel: &AtomicBool) -> Result<()> {
        if keep.is_empty() {
            bail!("Keine Aufbewahrungsregel gesetzt – forget würde nichts behalten");
        }
        self.run_cancellable(&with_retry_lock(forget_args(keep, host, prune), self.version()), cancel).map(|_| ())
    }

    /// Abbrechbar: `stats` liest den ganzen Index über SMB.
    pub fn stats(&self, cancel: &AtomicBool) -> Result<RepoStats> {
        let out = self.run_cancellable(&Self::s(&["stats", "--json", NO_LOCK, "--mode", "raw-data"]), cancel)?;
        parse_stats(&out).context("Unerwartete Ausgabe von restic stats")
    }

    pub fn diff(&self, a: &str, b: &str, cancel: &AtomicBool) -> Result<Vec<DiffEntry>> {
        Ok(parse_diff(&self.run_cancellable(&["diff".into(), "--json".into(), NO_LOCK.into(), a.into(), b.into()], cancel)?))
    }

    /// Prüft die Struktur und liest einen Teil der Daten (`--read-data-subset=N%`); abbrechbar.
    pub fn check_subset(&self, percent: u32, cancel: &AtomicBool) -> Result<()> {
        self.run_cancellable(&with_retry_lock(vec!["check".into(), "--with-cache".into(), format!("--read-data-subset={percent}%")], self.version()), cancel).map(|_| ())
    }

    /// Entfernt Repository-Sperren (`restic unlock`, mit `remove_all` auch aktive).
    pub fn unlock(&self, remove_all: bool) -> Result<()> {
        self.run(&unlock_args(remove_all)).map(|_| ())
    }

    pub fn check(&self, cancel: &AtomicBool) -> Result<()> {
        self.run_cancellable(&with_retry_lock(Self::s(&["check"]), self.version()), cancel).map(|_| ())
    }

    /// Startet restic, reicht jede Zeile der Standardausgabe (samt Zeilenende) an `on_line` und beendet den Prozess,
    /// sobald `cancel` gesetzt wird. Gemeinsame Grundlage für Backup, Wiederherstellung und abbrechbare Aufrufe.
    fn run_streaming(&self, args: &[String], cancel: &AtomicBool, mut on_line: impl FnMut(&str)) -> Result<Streamed> {
        let mut child = self
            .cmd(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("'{}' konnte nicht gestartet werden", self.bin))?;
        let stdout = child.stdout.take().unwrap();
        // stderr parallel einlesen, damit die Pipe nicht blockiert
        let stderr = child.stderr.take().unwrap();
        let err_thread = std::thread::spawn(move || {
            let mut s = String::new();
            let _ = std::io::Read::read_to_string(&mut BufReader::new(stderr), &mut s);
            s
        });
        let child = Mutex::new(child);
        let done = AtomicBool::new(false);
        let cancelled = AtomicBool::new(false);
        std::thread::scope(|sc| {
            // Wächter: beendet den restic-Prozess, sobald abgebrochen wird
            let watcher = sc.spawn(|| {
                while !done.load(Ordering::Relaxed) {
                    if cancel.load(Ordering::Relaxed) {
                        cancelled.store(true, Ordering::Relaxed);
                        stop_child(&child, &done);
                        break;
                    }
                    // Wird am Ende geweckt: Mit `sleep` dauerte jeder noch so kurze Aufruf bis zu 200 ms länger
                    std::thread::park_timeout(std::time::Duration::from_millis(200));
                }
            });
            // Bytes statt `lines()`: eine nicht-UTF-8-Zeile (z. B. exotischer Dateiname) würde sonst das Lesen
            // beenden, restic bliebe an der vollen Pipe hängen und `wait()` würde nie zurückkehren.
            let mut reader = BufReader::new(stdout);
            let mut buf = Vec::new();
            loop {
                buf.clear();
                match reader.read_until(b'\n', &mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
                on_line(&String::from_utf8_lossy(&buf));
            }
            done.store(true, Ordering::Relaxed);
            watcher.thread().unpark();
        });
        let status = child.lock().unwrap().wait()?;
        if cancelled.load(Ordering::Relaxed) {
            return Ok(Streamed { status, stderr: String::new(), cancelled: true });
        }
        Ok(Streamed { status, stderr: err_thread.join().unwrap_or_default(), cancelled: false })
    }

    /// Wie `run`, aber abbrechbar (für Aufrufe, die über SMB lange dauern können).
    fn run_cancellable(&self, args: &[String], cancel: &AtomicBool) -> Result<String> {
        let mut out = String::new();
        let s = self.run_streaming(args, cancel, |line| out.push_str(line))?;
        if s.cancelled {
            bail!("Abgebrochen");
        }
        if !s.status.success() {
            return Err(failed(s.status, format!("restic {} fehlgeschlagen: {}", args.first().map(String::as_str).unwrap_or(""), s.stderr.trim())));
        }
        Ok(out)
    }

    /// Führt ein Backup aus. Exit-Code 3 (einige Dateien nicht lesbar) gilt als Warnung, nicht als Fehler.
    pub fn backup(&self, opts: &BackupOptions, cancel: &AtomicBool, mut on_event: impl FnMut(BackupEvent)) -> Result<BackupOutcome> {
        let mut got_summary = false;
        let s = self.run_streaming(&with_retry_lock(backup_args(opts), self.version()), cancel, |line| {
            if let Some(ev) = parse_backup_line(line) {
                got_summary |= matches!(ev, BackupEvent::Summary { .. });
                on_event(ev);
            }
        })?;
        // Kam der Abbruch erst, als der Snapshot schon geschrieben war, ist das Backup gelungen
        if s.cancelled && !got_summary {
            bail!("Backup abgebrochen");
        }
        let (status, err) = (s.status, s.stderr);
        for m in parse_backup_errors(&err) {
            on_event(BackupEvent::FileError(m));
        }
        match status.code() {
            Some(0) => Ok(BackupOutcome::default()),
            Some(3) => Ok(BackupOutcome { warnings: true }),
            // Snapshot wurde geschrieben (Summary erhalten), aber restic meldet Lesefehler (z. B. "Zugriff verweigert"
            // unter Windows) → Warnung statt Fehler
            Some(_) if got_summary => Ok(BackupOutcome { warnings: true }),
            _ => Err(failed(status, format!("restic backup fehlgeschlagen: {}", err.trim()))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_status_and_summary() {
        let st = r#"{"message_type":"status","percent_done":0.5,"total_files":10,"files_done":5,"total_bytes":100,"bytes_done":50}"#;
        assert!(matches!(parse_backup_line(st), Some(BackupEvent::Progress { files_done: 5, .. })));
        let su = r#"{"message_type":"summary","snapshot_id":"abc","files_new":3,"data_added":42}"#;
        assert!(matches!(parse_backup_line(su), Some(BackupEvent::Summary { files_new: 3, .. })));
        assert!(parse_backup_line("kein json").is_none());
    }

    #[test]
    fn ls_skips_header() {
        let o = "{\"struct_type\":\"snapshot\",\"id\":\"x\"}\n{\"name\":\"a\",\"type\":\"file\",\"path\":\"/a\",\"size\":3}\n";
        let n = parse_ls(o);
        assert_eq!(n.len(), 1);
        assert_eq!(n[0].size, 3);
    }

    #[test]
    fn one_file_system_nur_auf_wunsch() {
        let src = vec!["/home/x".to_string()];
        let mut o = BackupOptions { sources: &src, ..Default::default() };
        assert!(!backup_args(&o).contains(&"--one-file-system".to_string()));
        o.one_file_system = true;
        let a = backup_args(&o);
        assert!(a.contains(&"--one-file-system".to_string()));
        assert_eq!(a.last().unwrap(), "/home/x");
    }

    #[test]
    fn backup_errors_parsed() {
        let e = r#"{"message_type":"error","error":{"message":"open C:\\a.lock: gesperrt"},"during":"archival","item":"x"}
kein json
{"message_type":"error","error":{}}
"#;
        assert_eq!(parse_backup_errors(e), vec![r"open C:\a.lock: gesperrt".to_string()]);
    }

    #[test]
    fn find_parsed() {
        let o = r#"[{"hits":2,"snapshot":"abc","matches":[{"path":"/C/Users/x/a.txt","type":"file","size":5},{"path":"/C/Users/x/docs","type":"dir"}]},{"hits":1,"snapshot":"abc","matches":[{"path":"/b.txt","type":"file","size":1}]}]"#;
        let n = parse_find(o, 10);
        assert_eq!(n.len(), 3);
        assert_eq!((n[0].name.as_str(), n[0].size), ("a.txt", 5));
        assert_eq!(n[1].kind, "dir");
        assert_eq!(parse_find(o, 2).len(), 2);
        assert!(parse_find("kein json", 5).is_empty());
        assert_eq!(find_pattern("  foto "), "*foto*");
        assert_eq!(find_pattern("*.pdf"), "*.pdf");
        assert_eq!(parse_find_groups(o)[1].snapshot, "abc");
        assert!(find_term_ok("*.pdf") && !find_term_ok(" * ") && !find_term_ok("?a*"));
    }

    #[test]
    fn diff_parsed() {
        let o = "{\"message_type\":\"change\",\"path\":\"/a\",\"modifier\":\"-\"}\n{\"message_type\":\"change\",\"path\":\"/b\",\"modifier\":\"+\"}\n{\"message_type\":\"statistics\"}\n";
        let d = parse_diff(o);
        assert_eq!(d.len(), 2);
        assert_eq!(d[1], DiffEntry { modifier: "+".into(), path: "/b".into() });
    }

    #[test]
    fn stats_parsed() {
        assert_eq!(parse_stats("{\"total_size\":2048,\"total_blob_count\":3}\n"), Some(RepoStats { size: 2048, snapshots: None }));
        assert_eq!(parse_stats("{\"total_size\":1,\"snapshots_count\":7}"), Some(RepoStats { size: 1, snapshots: Some(7) }));
        assert_eq!(parse_stats("kaputt"), None);
    }

    #[test]
    fn forget_skips_zero() {
        let keep = |daily, weekly, monthly, yearly| Retention { daily, weekly, monthly, yearly };
        assert_eq!(forget_args(keep(7, 0, 6, 0), "", false), ["forget", "--keep-daily", "7", "--keep-monthly", "6"]);
        assert_eq!(forget_args(keep(1, 0, 0, 0), "pc", true), ["forget", "--prune", "--max-unused", "10%", "--host", "pc", "--keep-daily", "1"]);
        assert_eq!(forget_args(keep(0, 0, 0, 3), "", false), ["forget", "--keep-yearly", "3"]);
        assert!(keep(0, 0, 0, 0).is_empty());
        assert!(!keep(0, 0, 0, 1).is_empty());
    }

    #[test]
    fn retry_lock_only_if_supported() {
        let args = || forget_args(Retention { daily: 1, ..Default::default() }, "", false);
        assert_eq!(with_retry_lock(args(), Some((0, 16))), ["forget", "--retry-lock", "5m", "--keep-daily", "1"]);
        assert_eq!(with_retry_lock(args(), Some((0, 15))), args());
        assert_eq!(with_retry_lock(args(), None), args());
    }

    #[test]
    fn locked_by_exit_code_or_text() {
        let e = anyhow::Error::from(ResticFailed { code: Some(EXIT_LOCKED), message: "restic forget fehlgeschlagen: x".into() }).context("Aufräumen");
        assert!(is_locked(&e));
        assert!(!is_locked(&ResticFailed { code: Some(1), message: "Fatal: kaputt".into() }.into()));
        // Ältere restic-Versionen: nur der Text
        assert!(is_locked(&anyhow::anyhow!("unable to create lock in backend: repository is already locked by PID 1")));
        assert!(is_locked(&anyhow::anyhow!("Fatal: repository is already locked exclusively by PID 7")));
        // Dateisperre unter Windows ist keine Repo-Sperre
        assert!(!is_locked(&ResticFailed { code: Some(1), message: "restic backup fehlgeschlagen: The process cannot access the file because another process has locked a portion of the file.".into() }.into()));
    }

    #[test]
    fn unlock_args_flag() {
        assert_eq!(unlock_args(false), ["unlock"]);
        assert_eq!(unlock_args(true), ["unlock", "--remove-all"]);
    }

    /// Lesende Aufrufe legen keine Sperrdatei an: Sie gelingen auch, wenn der Ordner `locks` schreibgeschützt ist.
    #[cfg(unix)]
    #[test]
    fn read_only_calls_need_no_lock() {
        use std::os::unix::fs::PermissionsExt;
        if Command::new("restic").arg("version").output().is_err() {
            return;
        }
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("daten");
        std::fs::create_dir(&src).unwrap();
        std::fs::write(src.join("a.txt"), "a").unwrap();
        let r = Restic { bin: "restic".into(), repo: d.path().join("repo").to_string_lossy().into(), password: "pw".into() };
        r.init().unwrap();
        let sources = [src.to_string_lossy().into_owned()];
        let no_cancel = AtomicBool::new(false);
        for _ in 0..2 {
            r.backup(&BackupOptions { sources: &sources, host: "testhost", ..Default::default() }, &no_cancel, |_| {}).unwrap();
        }
        let locks = d.path().join("repo").join("locks");
        std::fs::set_permissions(&locks, std::fs::Permissions::from_mode(0o555)).unwrap();
        let result = (|| -> Result<()> {
            let snaps = r.snapshots()?;
            assert_eq!(snaps.len(), 2);
            assert!(!r.ls(&snaps[0].id, "/", &no_cancel)?.is_empty());
            assert_eq!(r.find(&snaps[0].id, "a.txt", 10, &no_cancel)?.len(), 1);
            r.diff(&snaps[0].id, &snaps[1].id, &no_cancel)?;
            // Suche über alle Snapshots: je Snapshot eine Gruppe, mit Änderungsdatum
            let groups = r.find_all("a.txt", &no_cancel)?;
            assert_eq!(groups.len(), 2);
            assert!(groups.iter().all(|g| snaps.iter().any(|s| s.id == g.snapshot) && !g.matches[0].mtime.is_empty()));
            assert_eq!(r.snapshots_cancellable(&no_cancel)?.len(), snaps.len());
            r.stats(&no_cancel)?;
            // Auch der Zugriffstest vor jedem Backup: Er scheiterte sonst, während ein anderer Rechner aufräumt
            assert_eq!(r.probe(), RepoState::Ok);
            Ok(())
        })();
        std::fs::set_permissions(&locks, std::fs::Permissions::from_mode(0o755)).unwrap();
        result.unwrap();
    }

    /// Dateinamen mit Platzhalter-Zeichen: Der Pfad gilt wörtlich, restic läse ihn sonst als Muster.
    #[cfg(unix)]
    #[test]
    fn restores_names_with_glob_characters() {
        if Command::new("restic").arg("version").output().is_err() {
            return;
        }
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("daten [alt]");
        std::fs::create_dir(&src).unwrap();
        for n in ["Rechnung [2024].txt", "x*y.txt", "xzy.txt", "a?b.txt", "back\\slash.txt", "-rf.txt"] {
            std::fs::write(src.join(n), n).unwrap();
        }
        let r = Restic { bin: "restic".into(), repo: d.path().join("repo").to_string_lossy().into(), password: "pw".into() };
        r.init().unwrap();
        let sources = [src.to_string_lossy().into_owned()];
        let no_cancel = AtomicBool::new(false);
        r.backup(&BackupOptions { sources: &sources, host: "testhost", ..Default::default() }, &no_cancel, |_| {}).unwrap();
        for (i, n) in ["Rechnung [2024].txt", "x*y.txt", "a?b.txt", "back\\slash.txt"].into_iter().enumerate() {
            let target = d.path().join(format!("ziel{i}"));
            let path = src.join(n).to_string_lossy().into_owned();
            r.restore(&RestoreOptions { snapshot: "latest", target: &target.to_string_lossy(), include: Some(&path), ..Default::default() }, &no_cancel, |_| {}).unwrap();
            let got: Vec<_> = std::fs::read_dir(crate::restore::restored_path(&target, &src.to_string_lossy())).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
            assert_eq!(got, [n]);
        }
        // Ein Suchbegriff mit Bindestrich ist kein Schalter
        assert_eq!(r.find("latest", "-rf*", 10, &no_cancel).unwrap().len(), 1);
    }

    /// Abbruch, nachdem der Snapshot geschrieben ist: Das Backup zählt als gelungen, vorher als abgebrochen.
    #[cfg(unix)]
    #[test]
    fn cancel_after_summary_keeps_backup() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        for (summary, ok) in [(true, true), (false, false)] {
            let bin = d.path().join(format!("restic-{summary}"));
            let line = if summary { r#"echo '{"message_type":"summary","snapshot_id":"abc"}'"# } else { r#"echo '{"message_type":"status"}'"# };
            std::fs::write(&bin, format!("#!/bin/sh\ntrap 'exit 130' INT\n[ \"$1\" = version ] && {{ echo 'restic 0.20.0'; exit 0; }}\n{line}\ni=0; while [ $i -lt 30 ]; do sleep 0.1; i=$((i+1)); done\n")).unwrap();
            std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
            let r = Restic { bin: bin.to_string_lossy().into(), repo: "x".into(), password: "x".into() };
            let cancel = AtomicBool::new(false);
            let res = r.backup(&BackupOptions::default(), &cancel, |_| cancel.store(true, Ordering::Relaxed));
            assert_eq!(res.is_ok(), ok, "{res:?}");
        }
    }

    /// Braucht FUSE: `cargo test live_mount_browse -- --ignored`
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "braucht FUSE"]
    fn live_mount_browse() {
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("daten");
        std::fs::create_dir(&src).unwrap();
        std::fs::write(src.join("a.txt"), "hallo").unwrap();
        let r = Restic { bin: "restic".into(), repo: d.path().join("repo").to_string_lossy().into(), password: "pw".into() };
        r.init().unwrap();
        let sources = [src.to_string_lossy().into_owned()];
        r.backup(&BackupOptions { sources: &sources, host: "testhost", ..Default::default() }, &AtomicBool::new(false), |_| {}).unwrap();
        let snap = r.snapshots().unwrap().remove(0);
        let mp = d.path().join("browse");
        let m = r.mount_browse(&mp).unwrap();
        let file = m.path.join("ids").join(&snap.short_id).join(src.strip_prefix("/").unwrap()).join("a.txt");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "hallo");
        drop(m);
        assert!(!mp.join("ids").exists());
    }

    #[test]
    fn unlock_on_clean_repo() {
        if Command::new("restic").arg("version").output().is_err() {
            return;
        }
        let d = tempfile::tempdir().unwrap();
        let r = Restic { bin: "restic".into(), repo: d.path().join("repo").to_string_lossy().into(), password: "pw".into() };
        r.init().unwrap();
        r.unlock(false).unwrap();
        r.unlock(true).unwrap();
    }

    #[test]
    fn backup_args_include_excludes() {
        let src = vec!["/data".to_string()];
        let ex = vec!["*.tmp".to_string()];
        let nb = vec![".nobackup".to_string()];
        let a = backup_args(&BackupOptions {
            sources: &src,
            excludes: &ex,
            exclude_caches: true,
            one_file_system: false,
            exclude_if_present: &nb,
            exclude_larger_than: "500M",
            host: "pc",
            no_scan: true,
            pack_size_mib: 64,
            connections: 8,
            read_concurrency: 4,
        });
        // Ohne Angabe (ältere restic-Version) fehlt der Schalter ganz
        assert!(!backup_args(&BackupOptions { sources: &src, ..Default::default() }).contains(&"--read-concurrency".to_string()));
        assert_eq!(
            a,
            [
                "backup", "--json", "--read-concurrency", "4", "--host", "pc", EXCLUDE_FLAG, "*.tmp", "--exclude-caches", "--exclude-if-present", ".nobackup",
                "--exclude-larger-than", "500M", "--no-scan", "--pack-size", "64", "-o", "local.connections=8", "/data"
            ]
        );
    }

    #[test]
    fn version_and_tuning() {
        assert_eq!(parse_version("restic 0.19.1 compiled with go1.26.4 on windows/amd64
"), Some((0, 19)));
        assert_eq!(parse_version("kaputt"), None);
        let full = Tuning { pack_size_mib: 64, connections: 8, read_concurrency: 4, no_scan: true, retry_lock: true };
        assert_eq!(tuning_for(Some((0, 19))), full);
        assert_eq!(tuning_for(Some((0, 16))), Tuning { connections: 0, ..full });
        assert_eq!(tuning_for(Some((0, 15))), Tuning { connections: 0, retry_lock: false, ..full });
        // Debian 12 liefert 0.14: weder `--read-concurrency` noch `--no-scan`
        assert_eq!(tuning_for(Some((0, 14))), Tuning { pack_size_mib: 64, ..Default::default() });
        assert_eq!(tuning_for(Some((0, 13))), Tuning::default());
        assert_eq!(tuning_for(None), Tuning::default());
        assert_eq!(tuning_for(Some((1, 0))), full);
    }

    #[test]
    fn probe_states() {
        if Command::new("restic").arg("version").output().is_err() {
            return;
        }
        let d = tempfile::tempdir().unwrap();
        let mut r = Restic { bin: "restic".into(), repo: d.path().join("repo").to_string_lossy().into(), password: "pw".into() };
        assert_eq!(r.probe(), RepoState::NotFound);
        r.init().unwrap();
        assert_eq!(r.probe(), RepoState::Ok);
        r.password = "falsch".into();
        assert_eq!(r.probe(), RepoState::WrongPassword);
    }

    #[test]
    fn cancel_aborts_backup() {
        if Command::new("restic").arg("version").output().is_err() {
            return;
        }
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("src");
        std::fs::create_dir(&src).unwrap();
        std::fs::write(src.join("a.txt"), "x").unwrap();
        let r = Restic { bin: "restic".into(), repo: d.path().join("repo").to_string_lossy().into(), password: "pw".into() };
        r.init().unwrap();
        let err = r.backup(&BackupOptions { sources: &[src.to_string_lossy().into()], ..Default::default() }, &AtomicBool::new(true), |_| {});
        // Entweder rechtzeitig abgebrochen oder (bei sehr kleinem Backup) schon fertig – kein Hänger, kein Panic
        if let Err(e) = err {
            assert!(e.to_string().contains("abgebrochen"));
        }
    }

    #[test]
    fn excludes_are_applied() {
        if Command::new("restic").arg("version").output().is_err() {
            return;
        }
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("src");
        for dir in ["node_modules", "nb", "cache"] {
            std::fs::create_dir_all(src.join(dir)).unwrap();
        }
        std::fs::write(src.join("keep.txt"), "ok").unwrap();
        std::fs::write(src.join("skip.tmp"), "x").unwrap();
        std::fs::write(src.join("node_modules").join("x.js"), "x").unwrap();
        std::fs::write(src.join("nb").join(".nobackup"), "").unwrap();
        std::fs::write(src.join("nb").join("y.txt"), "x").unwrap();
        std::fs::write(src.join("cache").join("CACHEDIR.TAG"), "Signature: 8a477f597d28d172789f06886806bc55").unwrap();
        std::fs::write(src.join("cache").join("z.txt"), "x").unwrap();
        std::fs::write(src.join("big.bin"), vec![1u8; 2 * 1024 * 1024]).unwrap();
        let r = Restic { bin: "restic".into(), repo: d.path().join("repo").to_string_lossy().into(), password: "pw".into() };
        r.init().unwrap();
        let (srcs, ex, nb) = (vec![src.to_string_lossy().into_owned()], vec!["*.tmp".to_string(), "node_modules".to_string()], vec![".nobackup".to_string()]);
        r.backup(
            &BackupOptions { sources: &srcs, excludes: &ex, exclude_caches: true, one_file_system: false, exclude_if_present: &nb, exclude_larger_than: "1M", host: "testhost", no_scan: true, pack_size_mib: 64, connections: 8, read_concurrency: 4 },
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        let snaps = r.snapshots().unwrap();
        assert_eq!(snaps[0].hostname, "testhost");
        let files: Vec<String> = parse_ls(&r.run(&["ls".into(), "--json".into(), snaps[0].id.clone()]).unwrap())
            .into_iter()
            .filter(|n| n.kind == "file")
            .map(|n| n.name)
            .collect();
        assert!(files.contains(&"keep.txt".to_string()), "{files:?}");
        for gone in ["skip.tmp", "x.js", "y.txt", "z.txt", "big.bin"] {
            assert!(!files.contains(&gone.to_string()), "{gone} sollte ausgeschlossen sein: {files:?}");
        }
    }

    #[test]
    fn wrong_password_is_error() {
        if Command::new("restic").arg("version").output().is_err() {
            return;
        }
        let d = tempfile::tempdir().unwrap();
        let mut r = Restic { bin: "restic".into(), repo: d.path().join("repo").to_string_lossy().into(), password: "pw".into() };
        r.init().unwrap();
        r.password = "falsch".into();
        assert_eq!(r.probe(), RepoState::WrongPassword);
        assert!(r.snapshots().is_err());
    }

    #[test]
    fn full_cycle_local_repo() {
        if Command::new("restic").arg("version").output().is_err() {
            return;
        }
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("src");
        std::fs::create_dir(&src).unwrap();
        std::fs::write(src.join("a.txt"), "hallo").unwrap();
        let r = Restic { bin: "restic".into(), repo: d.path().join("repo").to_string_lossy().into(), password: "pw".into() };
        assert_eq!(r.probe(), RepoState::NotFound);
        r.init().unwrap();
        assert_eq!(r.probe(), RepoState::Ok);
        let mut got_summary = false;
        r.backup(&BackupOptions { sources: &[src.to_string_lossy().into()], ..Default::default() }, &AtomicBool::new(false), |e| got_summary |= matches!(e, BackupEvent::Summary { .. })).unwrap();
        assert!(got_summary);
        let snaps = r.snapshots().unwrap();
        assert_eq!(snaps.len(), 1);
        let out = d.path().join("out");
        r.restore(&RestoreOptions { snapshot: &snaps[0].id, target: &out.to_string_lossy(), verify: true, ..Default::default() }, &AtomicBool::new(false), |_| {}).unwrap();
        // restic stellt den vollen Originalpfad unter dem Ziel wieder her (Windows: Laufwerksbuchstabe als Ordner)
        let mut restored = out.clone();
        for c in src.components() {
            match c {
                std::path::Component::Prefix(p) => restored.push(p.as_os_str().to_string_lossy().replace(':', "")),
                std::path::Component::RootDir => {}
                other => restored.push(other),
            }
        }
        let restored = restored.join("a.txt");
        assert_eq!(std::fs::read_to_string(restored).unwrap(), "hallo");
        r.forget(Retention { daily: 1, ..Default::default() }, "", true, &AtomicBool::new(false)).unwrap();
        r.check(&AtomicBool::new(false)).unwrap();
    }
}
