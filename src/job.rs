use crate::config::{Config, RunResult};
use crate::restic::{BackupEvent, BackupOptions, BackupOutcome, RepoState, Restic, local_hostname};
use crate::secrets::{self, Secret};
use crate::smb;
use anyhow::{Context, Result, bail};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

/// Gesetzt, wenn die App die Freigabe selbst eingebunden hat (nur dann wird sie auch wieder getrennt).
static MOUNTED_BY_APP: AtomicBool = AtomicBool::new(false);

/// Es läuft schon ein Backup (GUI oder Zeitplan); ein zweites würde das Repository sperren.
#[derive(Debug)]
pub struct AlreadyRunning;

impl std::fmt::Display for AlreadyRunning {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Es läuft bereits ein Backup.")
    }
}

impl std::error::Error for AlreadyRunning {}

/// Das Fenster liest (Snapshots, Dateien), während ein Backup läuft: Nur ein Thread bindet die Freigabe zur selben
/// Zeit ein, sonst mounten zwei nebeneinander.
static MOUNT_LOCK: Mutex<()> = Mutex::new(());

/// Eingetippte, noch nicht gespeicherte Passwörter; `None` = das gespeicherte aus dem Schlüsselbund.
#[derive(Clone, Default)]
pub struct Passwords {
    pub smb: Option<String>,
    pub repo: Option<String>,
}

impl Passwords {
    /// Leere Eingabefelder heißen „unverändert“.
    pub fn typed(smb: &str, repo: &str) -> Self {
        let some = |s: &str| (!s.is_empty()).then(|| s.to_string());
        Self { smb: some(smb), repo: some(repo) }
    }

    fn smb(&self) -> Result<String> {
        match &self.smb {
            Some(p) => Ok(p.clone()),
            None => secrets::get(Secret::Smb)?.context("Das Passwort für das NAS fehlt noch (Einstellungen → NAS-Verbindung)"),
        }
    }

    fn repo(&self) -> Result<String> {
        match &self.repo {
            Some(p) => Ok(p.clone()),
            None => secrets::get(Secret::Repo)?.context("Das Repository-Passwort fehlt noch (Einstellungen → Repository)"),
        }
    }
}

/// Bindet die Freigabe ein; `true`, wenn sie dafür neu verbunden wurde.
fn mount(cfg: &Config, smb_pw: &str) -> Result<bool> {
    let _one = MOUNT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let fresh = smb::mount(cfg, smb_pw)?;
    if fresh {
        MOUNTED_BY_APP.store(true, Ordering::Relaxed);
    }
    Ok(fresh)
}

/// Mountet die Freigabe und liefert einen Restic-Wrapper für das Repo.
pub fn open(cfg: &Config) -> Result<Restic> {
    let pw = Passwords::default();
    let (smb_pw, repo_pw) = (pw.smb()?, pw.repo()?);
    mount(cfg, &smb_pw)?;
    Ok(Restic { bin: cfg.restic_bin.clone(), repo: smb::repo_path(cfg)?, password: repo_pw })
}

/// Verbindet probeweise mit dem NAS, auch mit eingetippten Passwörtern. Liefert, ob das SMB-Passwort dabei wirklich
/// geprüft wurde: War die Freigabe schon verbunden und lässt sich nicht trennen, sagt der Erfolg nichts über ein
/// neues Passwort.
pub fn check_nas(cfg: &Config, pw: &Passwords) -> Result<bool> {
    if cfg.host.trim().is_empty() || cfg.share.trim().is_empty() {
        bail!("NAS-Adresse und Freigabe eintragen");
    }
    let smb_pw = pw.smb()?;
    // Vor dem Einbinden: Ein Tippfehler in der Adresse soll keine Passwort-Abfrage für /etc/fstab auslösen
    if !smb::host_reachable(&cfg.host) {
        bail!("Das NAS „{}“ antwortet nicht. Adresse prüfen: Ist es eingeschaltet und im selben Netz (SMB, Port 445)?", cfg.host.trim());
    }
    if pw.smb.is_some() && MOUNTED_BY_APP.load(Ordering::Relaxed) && smb::unmount(cfg).is_ok() {
        MOUNTED_BY_APP.store(false, Ordering::Relaxed);
    }
    Ok(mount(cfg, &smb_pw)? || pw.smb.is_none())
}

/// Ergebnis von `check_repo`.
#[derive(Debug, Clone, PartialEq)]
pub struct RepoCheck {
    /// Anzahl der Snapshots; `None`, wenn am Pfad kein Repository liegt
    pub snapshots: Option<usize>,
    /// Das eingetippte SMB-Passwort wurde wirklich benutzt (siehe `check_nas`)
    pub smb_tested: bool,
}

/// Prüft NAS, Ordner und Repo-Passwort. Ein fehlendes Repository ist kein Fehler (vielleicht soll es erst entstehen).
pub fn check_repo(cfg: &Config, pw: &Passwords) -> Result<RepoCheck> {
    let repo_pw = pw.repo()?;
    let smb_tested = check_nas(cfg, pw)?;
    let r = Restic { bin: cfg.restic_bin.clone(), repo: smb::repo_path(cfg)?, password: repo_pw };
    let snapshots = repo_snapshots(&r)?;
    Ok(RepoCheck { snapshots, smb_tested })
}

/// Anzahl der Snapshots, `None` ohne Repository; falsches Passwort und Zugriffsfehler sind Fehler.
fn repo_snapshots(r: &Restic) -> Result<Option<usize>> {
    match r.probe() {
        RepoState::Ok => Ok(Some(r.snapshots()?.len())),
        RepoState::NotFound => Ok(None),
        RepoState::WrongPassword => bail!("Repository gefunden, aber das Repository-Passwort ist falsch"),
        RepoState::Error(e) => bail!("Kein Zugriff auf das Repository: {e}"),
    }
}

/// Wie `open`, versucht es aber mehrfach (für Zeitplan-Läufe kurz nach dem Anmelden, wenn das
/// Netzwerk oder das NAS noch nicht erreichbar ist).
pub fn open_with_retry(cfg: &Config, attempts: u32, wait: std::time::Duration, cancel: &AtomicBool, mut log: impl FnMut(String)) -> Result<Restic> {
    let mut last = None;
    for i in 1..=attempts {
        match open(cfg) {
            Ok(r) => return Ok(r),
            Err(e) => {
                if i < attempts {
                    log(format!("Warnung: NAS nicht erreichbar (Versuch {i}/{attempts}): {e:#} – neuer Versuch in {} s", wait.as_secs()));
                    let until = std::time::Instant::now() + wait;
                    while std::time::Instant::now() < until {
                        if cancel.load(Ordering::Relaxed) {
                            bail!("Backup abgebrochen");
                        }
                        std::thread::sleep(std::time::Duration::from_millis(200));
                    }
                }
                last = Some(e);
            }
        }
    }
    Err(last.context("Keine Verbindungsversuche")?)
}

/// Trennt die Freigabe, falls die App sie eingebunden hat.
pub fn unmount_if_ours(cfg: &Config) -> Result<()> {
    if MOUNTED_BY_APP.swap(false, Ordering::Relaxed) {
        smb::unmount(cfg)?;
    }
    Ok(())
}

/// Beschreibung des Repo-Zustands für die Anzeige.
pub fn describe_repo(cfg: &Config, pw: &Passwords) -> Result<String> {
    Ok(describe_check(&check_repo(cfg, pw)?, cfg.allow_init))
}

fn describe_check(c: &RepoCheck, allow_init: bool) -> String {
    let mut s = match c.snapshots {
        Some(1) => "Verbindung in Ordnung, Repository mit 1 Sicherungsstand gefunden.".to_string(),
        Some(n) => format!("Verbindung in Ordnung, Repository mit {n} Sicherungsständen gefunden."),
        None if allow_init => "Verbindung in Ordnung. Hier liegt noch kein Repository, das erste Backup legt es an.".into(),
        None => "Warnung: Verbindung in Ordnung, aber hier liegt kein Repository. Unterordner prüfen oder „Neues Repository anlegen“ einschalten.".into(),
    };
    if !c.smb_tested {
        s = format!("Warnung: {} Das neue NAS-Passwort wurde nicht geprüft, weil die Freigabe schon verbunden war.", s.trim_start_matches("Warnung: "));
    }
    s
}

/// Entfernt Repository-Sperren. Mit `remove_all` auch aktive (Läufe anderer Rechner sind dadurch nicht geschützt).
pub fn unlock_repo(cfg: &Config, remove_all: bool) -> Result<String> {
    // Ein Backup auf diesem Rechner darf seine Sperre nicht verlieren
    let _lock = crate::config::RunLock::acquire()?.ok_or(AlreadyRunning)?;
    open(cfg)?.unlock(remove_all)?;
    Ok(if remove_all { "Alle Sperren entfernt." } else { "Veraltete Sperren entfernt." }.into())
}

/// Kennzahlen des Repos für die Übersicht.
#[derive(Debug, Clone)]
pub struct RepoOverview {
    pub size: u64,
    pub snapshots: usize,
    pub free: Option<u64>,
}

pub fn repo_overview(cfg: &Config, cancel: &AtomicBool) -> Result<RepoOverview> {
    let r = open(cfg)?;
    let stats = r.stats(cancel)?;
    // Neuere restic-Versionen zählen die Snapshots gleich mit; das spart einen weiteren Aufruf über SMB
    let snapshots = match stats.snapshots {
        Some(n) => n,
        None => r.snapshots()?.len(),
    };
    Ok(RepoOverview { size: stats.size, snapshots, free: smb::free_space(&r.repo) })
}

/// Warntext, wenn auf dem NAS weniger als `min_gb` GB frei sind (0 = aus, unbekannter Platz = keine Warnung).
pub fn low_space_warning(free: Option<u64>, min_gb: u32) -> Option<String> {
    let free = free?;
    (min_gb > 0 && free < u64::from(min_gb) * 1024 * 1024 * 1024).then(|| format!("Warnung: Auf dem NAS sind nur noch {} frei (Warnschwelle: {min_gb} GB).", crate::ui::human_bytes(free)))
}

/// Protokollzeile zu einem geschriebenen Snapshot. Der Verlauf (`history.tsv`) übernimmt sie als Zusammenfassung.
pub fn summary_line(snapshot_id: &str, files_new: u64, data_added: u64) -> String {
    format!("Snapshot {}: {files_new} neue Dateien, {} hinzugefügt", snapshot_id.chars().take(8).collect::<String>(), crate::ui::human_bytes(data_added))
}

/// Ausgang und Abschlusszeile eines Backup-Laufs, gleich für Fenster und Zeitplan. `result`: `Ok(mit Warnungen)`
/// oder der Fehlertext; `cancelled`: Der Nutzer hat abgebrochen (das ist kein Fehlschlag).
pub fn run_outcome(result: Result<bool, &str>, cancelled: bool) -> (RunResult, String) {
    match result {
        Ok(false) => (RunResult::Ok, "Backup abgeschlossen.".into()),
        Ok(true) => (RunResult::Ok, "Backup mit Warnungen abgeschlossen.".into()),
        Err(_) if cancelled => (RunResult::Cancelled, "Backup abgebrochen.".into()),
        Err(e) => (RunResult::Failed, format!("FEHLER: {e}")),
    }
}

/// Rechnername der Snapshots: der eingestellte, sonst der des Rechners.
pub fn backup_host(cfg: &Config) -> String {
    if cfg.backup_host.trim().is_empty() { local_hostname() } else { cfg.backup_host.trim().to_string() }
}

/// Probe-Wiederherstellung: so viele zufällige Dateien, jede höchstens so groß (zusammen höchstens 80 MiB über SMB).
const SAMPLE_FILES: usize = 10;
const SAMPLE_MAX_SIZE: u64 = 8 * 1024 * 1024;

/// Startwert für die Zufallsauswahl: Uhrzeit und Prozess-ID reichen, kryptografisch muss es nicht sein.
fn sample_seed() -> u64 {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0);
    t ^ (u64::from(std::process::id()) << 32)
}

/// Probe-Wiederherstellung: stellt zufällige Dateien des neuesten Snapshots dieses Rechners (sonst des neuesten
/// überhaupt) in einen Prüfordner im Datenverzeichnis wieder her, lässt restic den Inhalt prüfen (`--verify`),
/// vergleicht die Größen und löscht den Ordner wieder. Anders als `check` zeigt das, dass sich Dateien wirklich
/// zurückholen lassen. Liefert die Erfolgsmeldung.
pub fn sample_restore(r: &Restic, host: &str, cancel: &AtomicBool) -> Result<String> {
    sample_restore_into(r, host, &crate::config::data_dir()?.join("restore-test"), cancel)
}

fn sample_restore_into(r: &Restic, host: &str, target: &std::path::Path, cancel: &AtomicBool) -> Result<String> {
    let snaps = r.snapshots()?;
    let snap = snaps.iter().rev().find(|s| s.hostname == host).or(snaps.last()).context("Das Repository enthält noch keinen Sicherungsstand")?;
    let mut sampler = crate::restore::Sampler::new(SAMPLE_FILES, SAMPLE_MAX_SIZE, sample_seed());
    r.sample_files(&snap.id, &mut sampler, cancel)?;
    let picked = sampler.picked;
    if picked.is_empty() {
        bail!("Im Sicherungsstand {} gibt es keine passenden Dateien für die Probe", &snap.id[..8.min(snap.id.len())]);
    }
    // Rest eines abgebrochenen Laufs entfernen; der Ordner liegt im Datenverzeichnis und wird nie gesichert
    let _ = std::fs::remove_dir_all(target);
    std::fs::create_dir_all(target)?;
    let paths: Vec<String> = picked.iter().map(|n| n.path.clone()).collect();
    let result = (|| {
        r.restore_sample(&snap.id, &target.to_string_lossy(), &paths, cancel)?;
        for n in &picked {
            let p = crate::restore::restored_path(target, &n.path);
            let len = std::fs::metadata(&p).with_context(|| format!("{} wurde nicht wiederhergestellt", n.path))?.len();
            if len != n.size {
                bail!("{}: {len} statt {} Bytes wiederhergestellt", n.path, n.size);
            }
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(target);
    result?;
    let bytes: u64 = picked.iter().map(|n| n.size).sum();
    Ok(format!(
        "Probe-Wiederherstellung bestanden: {} Dateien ({}) aus dem Sicherungsstand {} vom {} zurückgeholt und geprüft.",
        picked.len(),
        crate::ui::human_bytes(bytes),
        &snap.id[..8.min(snap.id.len())],
        crate::ui::short_time(&snap.time)
    ))
}

/// So viele nicht lesbare Dateien je Lauf werden einzeln ins Protokoll geschrieben.
const MAX_LOGGED_FILE_ERRORS: usize = 10;

/// Eigene Ausschlüsse plus das Datenverzeichnis der App. Dort liegen der Mountpunkt des NAS (`mnt`, enthält das
/// Repository selbst), der restic-Cache und die SMB-Zugangsdaten; liegt ein Quellordner darüber (z. B. das
/// Home-Verzeichnis), würde sonst das Repository in sich selbst gesichert.
fn excludes_with_data_dir(excludes: &[String]) -> Vec<String> {
    let mut v = excludes.to_vec();
    if let Ok(d) = crate::config::data_dir() {
        let d = d.to_string_lossy().into_owned();
        if !v.contains(&d) {
            v.push(d);
        }
    }
    v
}

/// Sichert die Quellordner: entweder alle in einem Snapshot oder (`separate_snapshots`) je Ordner einen.
/// Schlägt nur ein Teil der Ordner fehl, gilt der Lauf als Warnung; schlagen alle fehl, ist es ein Fehler.
fn backup_sources(r: &Restic, cfg: &Config, host: &str, cancel: &AtomicBool, mut log: impl FnMut(String), mut on_event: impl FnMut(BackupEvent)) -> Result<BackupOutcome> {
    let groups: Vec<&[String]> = if cfg.separate_snapshots { cfg.sources.chunks(1).collect() } else { vec![&cfg.sources[..]] };
    let mut outcome = BackupOutcome::default();
    let mut errors = vec![];
    // Der erste Fehler als solcher (nicht nur als Text), damit z. B. eine Repo-Sperre am Exit-Code erkennbar bleibt
    let mut first_error: Option<anyhow::Error> = None;
    let tuning = crate::restic::tuning_for(r.version());
    let excludes = excludes_with_data_dir(&cfg.excludes);
    for group in &groups {
        if cancel.load(Ordering::Relaxed) {
            bail!("Backup abgebrochen");
        }
        log(if cfg.separate_snapshots { format!("Sichere {} …", group[0]) } else { "Sichere Daten …".into() });
        let mut file_errors: Vec<String> = vec![];
        let res = r.backup(
            &BackupOptions {
                sources: group,
                excludes: &excludes,
                exclude_caches: cfg.exclude_caches,
                one_file_system: cfg.one_file_system,
                exclude_if_present: &cfg.exclude_if_present,
                exclude_larger_than: &cfg.exclude_larger_than,
                host,
                no_scan: cfg.no_scan && tuning.no_scan,
                pack_size_mib: tuning.pack_size_mib,
                connections: tuning.connections,
                read_concurrency: tuning.read_concurrency,
            },
            cancel,
            |e| match e {
                BackupEvent::FileError(m) => file_errors.push(m),
                e => on_event(e),
            },
        );
        // Welche Dateien nicht gesichert wurden, steht sonst nirgends (der Lauf zählt nur als „Warnung“)
        for m in file_errors.iter().take(MAX_LOGGED_FILE_ERRORS) {
            log(format!("Nicht lesbar: {}", m.chars().take(300).collect::<String>()));
        }
        if file_errors.len() > MAX_LOGGED_FILE_ERRORS {
            log(format!("… und {} weitere nicht lesbare Dateien", file_errors.len() - MAX_LOGGED_FILE_ERRORS));
        }
        if file_errors.iter().any(|m| m.contains("permission denied")) {
            log("Tipp: Fehlende Rechte lassen sich beheben (chmod/chown) oder der Pfad unter Einstellungen → Ausschlüsse eintragen, dann entfällt die Warnung.".into());
        }
        match res {
            Ok(o) => outcome.warnings |= o.warnings,
            Err(e) if cancel.load(Ordering::Relaxed) => return Err(e),
            Err(e) => {
                log(format!("Fehler bei {}: {e:#}", group.join(", ")));
                errors.push(format!("{}: {e:#}", group.join(", ")));
                first_error.get_or_insert(e.context(group.join(", ")));
            }
        }
    }
    if errors.len() == groups.len() {
        // Ein einzelner Fehler behält seinen Typ, bei mehreren zählt der gemeinsame Text
        match first_error {
            Some(e) if errors.len() == 1 => return Err(e),
            _ => bail!("{}", errors.join("\n")),
        }
    }
    if !errors.is_empty() {
        outcome.warnings = true;
        log(format!("Warnung: {} von {} Ordnern konnten nicht gesichert werden.", errors.len(), groups.len()));
    }
    Ok(outcome)
}

/// Mount → (init) → Backup → Aufräumen → Unmount.
pub fn run_backup(cfg: &Config, keep_mounted: bool, cancel: &AtomicBool, mut log: impl FnMut(String), on_event: impl FnMut(BackupEvent)) -> Result<BackupOutcome> {
    cfg.validate()?;
    if !cfg.is_ready() {
        bail!("Einstellungen unvollständig: NAS-Adresse, Freigabe und mindestens ein Ordner sind nötig");
    }
    let _lock = crate::config::RunLock::acquire()?.ok_or(AlreadyRunning)?;
    log("Verbinde mit NAS …".into());
    // Zeitplan-Lauf (headless): 2 Versuche à 30 s (die Erreichbarkeit wurde vorher geprüft), GUI-Lauf: sofort melden
    let r = if keep_mounted { open(cfg)? } else { open_with_retry(cfg, 2, std::time::Duration::from_secs(30), cancel, &mut log)? };
    let host = backup_host(cfg);
    let result = (|| {
        // Schneller Zugriffstest: restic würde bei verweigertem Zugriff (falsche Anmeldung) minutenlang
        // wiederholen; ein fehlender Ordner ist dagegen Sache von `probe` bzw. „Neues Repo anlegen“.
        if let Err(e) = std::fs::read_dir(&r.repo) && e.kind() != std::io::ErrorKind::NotFound {
            bail!("Kein Zugriff auf das Repository ({}): {e}", r.repo);
        }
        match r.probe() {
            RepoState::Ok => {}
            RepoState::NotFound if cfg.allow_init => {
                log("Initialisiere neues Repository …".into());
                r.init()?;
            }
            RepoState::NotFound => bail!("Im eingestellten Ordner existiert kein Repository. Unterordner prüfen oder „Neues Repository anlegen“ in den Einstellungen aktivieren."),
            RepoState::WrongPassword => bail!("Das Repository-Passwort ist falsch"),
            RepoState::Error(e) => bail!("Repository nicht erreichbar: {e}"),
        }
        let outcome = backup_sources(&r, cfg, &host, cancel, &mut log, on_event)?;
        let mut outcome = outcome;
        // Der Snapshot ist schon geschrieben: scheitert nur das Aufräumen (z. B. Repo von einem anderen Rechner
        // gesperrt), ist das eine Warnung. Als Fehler würde der Zeitplan das Backup wiederholen.
        log("Räume alte Sicherungsstände auf …".into());
        // Prune (Index und Trees über SMB lesen, Packs umschreiben) ist langsam: nur alle paar Tage
        if host.is_empty() {
            // Ohne Rechnernamen würde forget die Snapshots aller Rechner im Repo ausdünnen
            log("Warnung: Rechnername unbekannt – Aufräumen übersprungen".into());
            outcome.warnings = true;
            return Ok(outcome);
        }
        let prune = crate::config::prune_due(crate::config::read_last_prune().as_ref(), chrono::Local::now().naive_local());
        // Eine verwaiste Sperre (z. B. nach hartem Beenden eines früheren Laufs) würde das Aufräumen blockieren.
        // `unlock` ohne `--remove-all` entfernt nur veraltete Sperren; wir halten selbst die RunLock, es läuft also
        // kein anderer Lauf auf diesem Rechner.
        if let Err(e) = r.unlock(false) {
            log(format!("Hinweis: Veraltete Sperren konnten nicht entfernt werden: {e:#}"));
        }
        match r.forget(cfg.retention(), &host, prune, cancel) {
            Ok(()) => {
                if prune {
                    crate::config::write_last_prune();
                }
            }
            // Der Snapshot ist gesichert: Ein Abbruch beim Aufräumen beendet nur die restlichen Schritte
            Err(_) if cancel.load(Ordering::Relaxed) => {
                log("Warnung: Aufräumen abgebrochen – das Backup selbst ist gesichert.".into());
                outcome.warnings = true;
                return Ok(outcome);
            }
            Err(e) => {
                log(format!("Warnung: Aufräumen fehlgeschlagen: {e:#}"));
                outcome.warnings = true;
            }
        }
        // Nach dem Aufräumen messen: Ein volles NAS ließe das nächste Backup scheitern
        if let Some(w) = low_space_warning(smb::free_space(&r.repo), cfg.warn_free_gb) {
            log(w);
            outcome.warnings = true;
        }
        // Regelmäßige Teilprüfung nur im Zeitplan-Lauf; ein Fehler dort ist eine Warnung, kein Backup-Fehler
        if !keep_mounted && crate::config::check_due(crate::config::read_last_check().as_ref(), cfg.check_interval_days, chrono::Local::now().naive_local()) {
            log(format!("Prüfe Repository ({} % der Daten) …", cfg.check_subset_percent));
            match r.check_subset(cfg.check_subset_percent, cancel) {
                Ok(()) => {
                    crate::config::write_last_check(true);
                    log("Repository-Prüfung bestanden.".into());
                    // Mit der Prüfung zusammen: ein paar Dateien wirklich zurückholen (höchstens 80 MiB)
                    match sample_restore(&r, &host, cancel) {
                        Ok(m) => log(m),
                        Err(_) if cancel.load(Ordering::Relaxed) => {
                            log("Warnung: Probe-Wiederherstellung abgebrochen – das Backup selbst ist gesichert.".into());
                            outcome.warnings = true;
                        }
                        Err(e) => {
                            log(format!("Warnung: Probe-Wiederherstellung fehlgeschlagen: {e:#}"));
                            outcome.warnings = true;
                        }
                    }
                }
                // Abgebrochen ist nicht fehlgeschlagen: kein Eintrag in `last-check.txt`, die Prüfung bleibt fällig
                Err(_) if cancel.load(Ordering::Relaxed) => {
                    log("Warnung: Repository-Prüfung abgebrochen – das Backup selbst ist gesichert.".into());
                    outcome.warnings = true;
                }
                Err(e) => {
                    crate::config::write_last_check(false);
                    log(format!("Warnung: Repository-Prüfung fehlgeschlagen: {e:#}"));
                    outcome.warnings = true;
                }
            }
        }
        Ok(outcome)
    })();
    if !keep_mounted && let Err(e) = unmount_if_ours(cfg) {
        log(format!("Warnung: Unmount fehlgeschlagen: {e}"));
    }
    result.map_err(|e| {
        if crate::restic::is_locked(&e) {
            e.context("Das Repository ist gesperrt. Im Tab „Wiederherstellen“ lassen sich die Sperren unter „Wartung“ entfernen")
        } else {
            e
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn datenverzeichnis_wird_immer_ausgeschlossen() {
        let d = crate::config::data_dir().unwrap().to_string_lossy().into_owned();
        let v = excludes_with_data_dir(&["*.tmp".to_string()]);
        assert_eq!(v, vec!["*.tmp".to_string(), d.clone()]);
        // nicht doppelt
        assert_eq!(excludes_with_data_dir(&v).len(), 2);
    }

    #[test]
    fn outcome_and_final_line() {
        assert_eq!(run_outcome(Ok(false), false), (RunResult::Ok, "Backup abgeschlossen.".into()));
        assert_eq!(run_outcome(Ok(true), true).0, RunResult::Ok);
        assert_eq!(run_outcome(Err("x"), true), (RunResult::Cancelled, "Backup abgebrochen.".into()));
        assert_eq!(run_outcome(Err("kaputt"), false), (RunResult::Failed, "FEHLER: kaputt".into()));
        assert_eq!(summary_line("0123456789abcdef", 3, 2048), "Snapshot 01234567: 3 neue Dateien, 2,0 KB hinzugefügt");
    }

    #[test]
    fn repo_check_texts() {
        let c = |snapshots, smb_tested| RepoCheck { snapshots, smb_tested };
        let tone = |c: &RepoCheck, init| crate::ui::status_tone(&describe_check(c, init));
        assert_eq!(tone(&c(Some(3), true), false), crate::ui::Tone::Ok);
        assert_eq!(tone(&c(None, true), true), crate::ui::Tone::Ok);
        assert_eq!(tone(&c(None, true), false), crate::ui::Tone::Warn);
        assert_eq!(tone(&c(Some(3), false), false), crate::ui::Tone::Warn);
        assert_eq!(describe_check(&c(None, false), false).matches("Warnung").count(), 1);
    }

    #[test]
    fn typed_passwords_win_over_the_keyring() {
        let pw = Passwords::typed("smb", "repo");
        assert_eq!((pw.smb().unwrap(), pw.repo().unwrap()), ("smb".into(), "repo".into()));
        let empty = Passwords::typed("", "");
        assert!(empty.smb.is_none() && empty.repo.is_none());
    }

    #[test]
    fn repo_probe_distinguishes_missing_and_wrong_password() {
        if !restic_available() {
            return;
        }
        let d = tempfile::tempdir().unwrap();
        let (r, _) = setup(d.path(), &["admin"]);
        assert_eq!(repo_snapshots(&r).unwrap(), Some(0));
        let wrong = Restic { password: "falsch".into(), bin: r.bin.clone(), repo: r.repo.clone() };
        assert!(repo_snapshots(&wrong).unwrap_err().to_string().contains("Passwort ist falsch"));
        let missing = Restic { repo: d.path().join("nix").to_string_lossy().into(), bin: r.bin.clone(), password: r.password.clone() };
        assert_eq!(repo_snapshots(&missing).unwrap(), None);
    }

    #[test]
    fn low_space_threshold() {
        const GB: u64 = 1024 * 1024 * 1024;
        assert!(low_space_warning(Some(5 * GB), 20).unwrap().contains("5,0 GB"));
        assert_eq!(low_space_warning(Some(20 * GB), 20), None);
        assert_eq!(low_space_warning(Some(GB), 0), None);
        assert_eq!(low_space_warning(None, 20), None);
    }

    fn restic_available() -> bool {
        std::process::Command::new("restic").arg("version").output().is_ok()
    }

    fn setup(d: &std::path::Path, names: &[&str]) -> (Restic, Config) {
        let mut cfg = Config::default();
        for n in names {
            let p = d.join(n);
            std::fs::create_dir(&p).unwrap();
            std::fs::write(p.join("a.txt"), n).unwrap();
            cfg.sources.push(p.to_string_lossy().into());
        }
        let r = Restic { bin: "restic".into(), repo: d.join("repo").to_string_lossy().into(), password: "pw".into() };
        r.init().unwrap();
        (r, cfg)
    }

    #[test]
    fn separate_snapshots_one_per_folder() {
        if !restic_available() {
            return;
        }
        let d = tempfile::tempdir().unwrap();
        let (r, mut cfg) = setup(d.path(), &["admin", "xyz"]);
        cfg.separate_snapshots = true;
        backup_sources(&r, &cfg, "testhost", &AtomicBool::new(false), |_| {}, |_| {}).unwrap();
        let snaps = r.snapshots().unwrap();
        assert_eq!(snaps.len(), 2);
        assert!(snaps.iter().all(|s| s.paths.len() == 1));
        // Aufbewahrung gilt je Ordner: beide Snapshots bleiben erhalten
        r.forget(crate::restic::Retention { daily: 1, ..Default::default() }, "testhost", true, &AtomicBool::new(false)).unwrap();
        assert_eq!(r.snapshots().unwrap().len(), 2);
    }

    #[test]
    fn combined_snapshot_by_default() {
        if !restic_available() {
            return;
        }
        let d = tempfile::tempdir().unwrap();
        let (r, cfg) = setup(d.path(), &["admin", "xyz"]);
        backup_sources(&r, &cfg, "testhost", &AtomicBool::new(false), |_| {}, |_| {}).unwrap();
        let snaps = r.snapshots().unwrap();
        assert_eq!(snaps.len(), 1);
        assert_eq!(snaps[0].paths.len(), 2);
    }

    #[test]
    fn partial_failure_is_warning_total_failure_is_error() {
        if !restic_available() {
            return;
        }
        let d = tempfile::tempdir().unwrap();
        let (r, mut cfg) = setup(d.path(), &["admin"]);
        cfg.separate_snapshots = true;
        cfg.sources.push(d.path().join("gibt-es-nicht").to_string_lossy().into());
        let mut lines = vec![];
        let o = backup_sources(&r, &cfg, "testhost", &AtomicBool::new(false), |m| lines.push(m), |_| {}).unwrap();
        assert!(o.warnings);
        assert!(lines.iter().any(|l| l == "Warnung: 1 von 2 Ordnern konnten nicht gesichert werden."), "{lines:?}");
        assert_eq!(r.snapshots().unwrap().len(), 1);
        cfg.sources.remove(0);
        assert!(backup_sources(&r, &cfg, "testhost", &AtomicBool::new(false), |_| {}, |_| {}).is_err());
    }

    #[test]
    fn sample_restore_brings_files_back() {
        if !restic_available() {
            return;
        }
        let d = tempfile::tempdir().unwrap();
        let (r, cfg) = setup(d.path(), &["admin", "xyz"]);
        // Kein Snapshot: verständlicher Fehler
        let target = d.path().join("probe");
        assert!(sample_restore_into(&r, "testhost", &target, &AtomicBool::new(false)).is_err());
        // Ein Name mit Leerzeichen und eine leere Datei (wird nicht gezogen)
        std::fs::write(d.path().join("admin").join("mit leer.txt"), "x".repeat(5000)).unwrap();
        std::fs::write(d.path().join("admin").join("leer"), "").unwrap();
        backup_sources(&r, &cfg, "testhost", &AtomicBool::new(false), |_| {}, |_| {}).unwrap();
        let m = sample_restore_into(&r, "testhost", &target, &AtomicBool::new(false)).unwrap();
        assert!(m.starts_with("Probe-Wiederherstellung bestanden: 3 Dateien"), "{m}");
        // Der Prüfordner ist danach wieder weg
        assert!(!target.exists());
    }

    #[test]
    fn stats_diff_and_check_subset_work() {
        if !restic_available() {
            return;
        }
        let d = tempfile::tempdir().unwrap();
        let (r, mut cfg) = setup(d.path(), &["admin"]);
        cfg.separate_snapshots = true;
        backup_sources(&r, &cfg, "testhost", &AtomicBool::new(false), |_| {}, |_| {}).unwrap();
        std::fs::write(d.path().join("admin").join("neu.txt"), "neu").unwrap();
        backup_sources(&r, &cfg, "testhost", &AtomicBool::new(false), |_| {}, |_| {}).unwrap();
        let snaps = r.snapshots().unwrap();
        assert_eq!(snaps.len(), 2);
        let stats = r.stats(&AtomicBool::new(false)).unwrap();
        assert!(stats.size > 0);
        assert!(stats.snapshots.is_none_or(|n| n == 2));
        r.check_subset(50, &AtomicBool::new(false)).unwrap();
        let diff = r.diff(&snaps[0].id, &snaps[1].id, &AtomicBool::new(false)).unwrap();
        assert!(diff.iter().any(|e| e.modifier == "+" && e.path.ends_with("neu.txt")));
    }
}
