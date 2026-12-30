//! Wiederherstellung: Optionen und Argumente für `restic restore`, Fortschritt aus der JSON-Ausgabe und die
//! Aufteilung einer Wiederherstellung an den Originalort in einzelne restic-Aufrufe. Reine Funktionen, den
//! Prozess selbst startet `Restic::restore`.
use anyhow::{Result, bail};
use serde::Deserialize;

/// Was mit Dateien geschieht, die am Ziel schon existieren (`restic restore --overwrite`, ab 0.17).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Overwrite {
    /// Immer überschreiben (restic-Standard)
    #[default]
    Always,
    /// Nur ersetzen, wenn sich die Datei unterscheidet
    IfChanged,
    /// Vorhandene Dateien nie anfassen
    Never,
}

impl Overwrite {
    pub const ALL: [Overwrite; 3] = [Overwrite::Always, Overwrite::IfChanged, Overwrite::Never];

    /// Beschriftung für die Auswahl „Vorhandene Dateien …“
    pub fn label(self) -> &'static str {
        match self {
            Overwrite::Always => "überschreiben",
            Overwrite::IfChanged => "nur geänderte ersetzen",
            Overwrite::Never => "nicht anfassen",
        }
    }

    fn flag(self) -> &'static str {
        match self {
            Overwrite::Always => "always",
            Overwrite::IfChanged => "if-changed",
            Overwrite::Never => "never",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct RestoreOptions<'a> {
    /// Snapshot-ID, bei Bedarf mit Unterordner (`<id>:/C`)
    pub snapshot: &'a str,
    pub target: &'a str,
    /// Nur diesen Pfad wiederherstellen, wörtlich und nicht als Muster (bei `<id>:<Unterordner>` relativ zum Unterordner)
    pub include: Option<&'a str>,
    pub overwrite: Overwrite,
    /// Wiederhergestellte Dateien anschließend prüfen (`--verify`)
    pub verify: bool,
    /// Ziel ist der Originalort: nur mit restic ab 0.17 (Unterordner-Syntax und `--overwrite`)
    pub in_place: bool,
}

/// Macht aus einem Pfad ein Muster, das genau ihn trifft: restic liest `--include` als Muster, und „Rechnung [2024].pdf“
/// träfe sonst nichts (restic meldet dabei trotzdem Erfolg), „a*b“ auch andere Dateien. Zeichenklassen (`[[]`) statt
/// Backslash, weil der unter Windows Pfadtrenner ist; ein Backslash im Namen kommt nur unter Linux vor.
pub fn include_pattern(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for c in path.chars() {
        match c {
            '[' | '*' | '?' => out.extend(['[', c, ']']),
            '\\' => out.push_str("\\\\"),
            c => out.push(c),
        }
    }
    out
}

/// `--json` (Fortschritt) und `--overwrite` gibt es ab restic 0.17; ältere Versionen überschreiben immer.
pub fn restore_args(o: &RestoreOptions, version: Option<(u32, u32)>) -> Vec<String> {
    let mut a = vec!["restore".to_string(), o.snapshot.into(), "--target".into(), o.target.into()];
    if version.is_some_and(|v| v >= (0, 17)) {
        a.push("--json".into());
        if o.overwrite != Overwrite::Always {
            a.extend(["--overwrite".into(), o.overwrite.flag().into()]);
        }
    }
    if o.verify {
        a.push("--verify".into());
    }
    if let Some(i) = o.include {
        a.extend(["--include".into(), include_pattern(i)]);
    }
    a
}

/// Fortschritt (0.0 bis 1.0) aus einer Zeile von `restic restore --json`.
pub fn parse_restore_progress(line: &str) -> Option<f64> {
    #[derive(Deserialize)]
    struct Raw {
        message_type: String,
        #[serde(default)]
        percent_done: f64,
    }
    let r: Raw = serde_json::from_str(line).ok()?;
    (r.message_type == "status").then_some(r.percent_done)
}

/// Zufällige Auswahl von höchstens `k` Dateien aus einem Strom unbekannter Länge (Reservoir-Stichprobe): Jede
/// passende Datei hat dieselbe Chance, und es liegen nie mehr als `k` Einträge im Speicher. Für die
/// Probe-Wiederherstellung, damit auch Snapshots mit Millionen Dateien nicht ganz eingelesen werden.
pub struct Sampler {
    k: usize,
    max_size: u64,
    seen: u64,
    state: u64,
    pub picked: Vec<crate::restic::Node>,
}

impl Sampler {
    pub fn new(k: usize, max_size: u64, seed: u64) -> Self {
        Self { k, max_size, seen: 0, state: seed | 1, picked: Vec::with_capacity(k) }
    }

    /// Zufallszahl (xorshift64); für eine Stichprobe reicht das, ein eigenes Paket wäre zu viel.
    fn next(&mut self) -> u64 {
        self.state ^= self.state << 13;
        self.state ^= self.state >> 7;
        self.state ^= self.state << 17;
        self.state
    }

    /// Nur normale Dateien mit Inhalt bis `max_size`. Pfade mit Platzhalter-Zeichen fallen weg: restic liest
    /// `--include` als Muster, `[`, `*`, `?` und `\` würden dann etwas anderes treffen.
    fn eligible(&self, n: &crate::restic::Node) -> bool {
        n.kind == "file" && n.size > 0 && n.size <= self.max_size && !n.path.contains(['*', '?', '[', '\\'])
    }

    pub fn offer(&mut self, n: crate::restic::Node) {
        if !self.eligible(&n) {
            return;
        }
        self.seen += 1;
        if self.picked.len() < self.k {
            self.picked.push(n);
        } else {
            let j = self.next() % self.seen;
            if (j as usize) < self.k {
                self.picked[j as usize] = n;
            }
        }
    }
}

/// Argumente der Probe-Wiederherstellung: die Stichprobe in einen Prüfordner, mit `--verify` (restic liest die
/// geschriebenen Dateien zurück und vergleicht sie mit dem Snapshot).
pub fn sample_restore_args(snapshot: &str, target: &str, paths: &[String]) -> Vec<String> {
    let mut a = vec!["restore".to_string(), snapshot.into(), "--target".into(), target.into(), "--verify".into()];
    for p in paths {
        a.extend(["--include".into(), p.clone()]);
    }
    a
}

/// Wo eine wiederhergestellte Datei im Zielordner liegt: restic legt den Snapshot-Pfad darunter an
/// (`/home/x/a.txt` → `<ziel>/home/x/a.txt`, unter Windows `/C/Users/a.txt` → `<ziel>\C\Users\a.txt`).
pub fn restored_path(target: &std::path::Path, snapshot_path: &str) -> std::path::PathBuf {
    snapshot_path.split('/').filter(|p| !p.is_empty()).fold(target.to_path_buf(), |acc, part| acc.join(part))
}

/// Ein einzelner restic-Aufruf einer Wiederherstellung.
#[derive(Debug, Clone, PartialEq)]
pub struct RestoreJob {
    pub snapshot: String,
    pub target: String,
    pub include: Option<String>,
}

/// Aufrufe, die einen Pfad (`include`, sonst den ganzen Snapshot) an den Originalort zurückschreiben.
/// Linux: Ziel `/`. Windows: restic legt den Laufwerksbuchstaben als obersten Ordner ab (`/C/Users/…`), ein Restore
/// nach `C:\` ergäbe `C:\C\Users\…`. Deshalb je Laufwerk ein Aufruf mit Unterordner-Syntax: `<id>:/C` nach `C:\`.
pub fn in_place_jobs(id: &str, include: Option<&str>, snapshot_paths: &[String], windows: bool) -> Result<Vec<RestoreJob>> {
    if !windows {
        return Ok(vec![RestoreJob { snapshot: id.into(), target: "/".into(), include: include.map(String::from) }]);
    }
    let job = |drive: char, include: Option<String>| RestoreJob { snapshot: format!("{id}:/{drive}"), target: format!("{drive}:\\"), include };
    match include {
        Some(p) => {
            let rest = p.trim_start_matches('/');
            let (first, tail) = rest.split_once('/').unwrap_or((rest, ""));
            let mut cs = first.chars();
            match (cs.next(), cs.next()) {
                (Some(d), None) if d.is_ascii_alphabetic() => Ok(vec![job(d, (!tail.is_empty()).then(|| format!("/{tail}")))]),
                _ => bail!("Der Originalort von „{p}“ lässt sich nicht bestimmen (kein Laufwerksbuchstabe)"),
            }
        }
        None => {
            let mut drives: Vec<char> = vec![];
            for p in snapshot_paths {
                let mut cs = p.chars();
                match (cs.next(), cs.next()) {
                    (Some(d), Some(':')) if d.is_ascii_alphabetic() => {
                        if !drives.contains(&d) {
                            drives.push(d);
                        }
                    }
                    _ => bail!("Der Originalort von „{p}“ lässt sich nicht bestimmen (kein Laufwerksbuchstabe)"),
                }
            }
            if drives.is_empty() {
                bail!("Der Snapshot enthält keine Pfade");
            }
            Ok(drives.into_iter().map(|d| job(d, None)).collect())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restore_args_by_version() {
        let o = RestoreOptions { snapshot: "abc", target: "/ziel", include: Some("/a b"), overwrite: Overwrite::IfChanged, verify: true, in_place: false };
        assert_eq!(restore_args(&o, Some((0, 18))), ["restore", "abc", "--target", "/ziel", "--json", "--overwrite", "if-changed", "--verify", "--include", "/a b"]);
        // Ältere Versionen kennen weder `--json` (Fortschritt) noch `--overwrite`
        assert_eq!(restore_args(&o, Some((0, 16))), ["restore", "abc", "--target", "/ziel", "--verify", "--include", "/a b"]);
        assert_eq!(restore_args(&o, None), ["restore", "abc", "--target", "/ziel", "--verify", "--include", "/a b"]);
        // Standard „überschreiben“ braucht keinen Schalter
        let plain = RestoreOptions { snapshot: "abc", target: "/ziel", ..Default::default() };
        assert_eq!(restore_args(&plain, Some((0, 18))), ["restore", "abc", "--target", "/ziel", "--json"]);
    }

    fn node(path: &str, kind: &str, size: u64) -> crate::restic::Node {
        crate::restic::Node { name: path.rsplit('/').next().unwrap().into(), path: path.into(), kind: kind.into(), size, mtime: String::new() }
    }

    #[test]
    fn sampler_picks_only_suitable_files() {
        let mut s = Sampler::new(3, 100, 42);
        s.offer(node("/d", "dir", 0));
        s.offer(node("/leer", "file", 0));
        s.offer(node("/gross", "file", 101));
        s.offer(node("/a[1].txt", "file", 5));
        s.offer(node("/a", "file", 5));
        s.offer(node("/b", "file", 100));
        assert_eq!(s.picked.iter().map(|n| n.path.as_str()).collect::<Vec<_>>(), ["/a", "/b"]);
        for i in 0..1000 {
            s.offer(node(&format!("/f{i}"), "file", 1));
        }
        assert_eq!(s.picked.len(), 3);
        // Nicht einfach die ersten: Bei 1002 Kandidaten bleiben die ersten drei praktisch nie alle stehen
        assert!(s.picked.iter().any(|n| n.path.starts_with("/f")));
    }

    #[test]
    fn sampler_is_roughly_uniform() {
        // Jede von 10 Dateien sollte bei k = 1 etwa jedes zehnte Mal gezogen werden
        let mut hits = [0u32; 10];
        for seed in 1..=2000u64 {
            let mut s = Sampler::new(1, 10, seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
            for i in 0..10 {
                s.offer(node(&format!("/{i}"), "file", 1));
            }
            hits[s.picked[0].path[1..].parse::<usize>().unwrap()] += 1;
        }
        assert!(hits.iter().all(|h| (120..=280).contains(h)), "{hits:?}");
    }

    #[test]
    fn sample_restore_args_and_paths() {
        assert_eq!(
            sample_restore_args("abc", "/t", &["/a".into(), "/b c".into()]),
            ["restore", "abc", "--target", "/t", "--verify", "--include", "/a", "--include", "/b c"]
        );
        let t = std::path::Path::new("ziel");
        assert_eq!(restored_path(t, "/C/Users/a.txt"), t.join("C").join("Users").join("a.txt"));
    }

    #[test]
    fn restore_progress_parsed() {
        assert_eq!(parse_restore_progress("{\"message_type\":\"status\",\"percent_done\":0.25,\"files_restored\":3}\n"), Some(0.25));
        assert_eq!(parse_restore_progress("{\"message_type\":\"summary\",\"files_restored\":3}"), None);
        assert_eq!(parse_restore_progress("kein json"), None);
    }

    #[test]
    fn in_place_jobs_linux_and_windows() {
        let job = |s: &str, t: &str, i: Option<&str>| RestoreJob { snapshot: s.into(), target: t.into(), include: i.map(String::from) };
        // Linux: ein Aufruf nach `/`
        assert_eq!(in_place_jobs("abc", Some("/home/x/a.txt"), &[], false).unwrap(), vec![job("abc", "/", Some("/home/x/a.txt"))]);
        assert_eq!(in_place_jobs("abc", None, &["/home/x".into()], false).unwrap(), vec![job("abc", "/", None)]);
        // Windows: Laufwerk als Unterordner des Snapshots, der Rest relativ dazu
        assert_eq!(in_place_jobs("abc", Some("/C/Users/x/a.txt"), &[], true).unwrap(), vec![job("abc:/C", "C:\\", Some("/Users/x/a.txt"))]);
        assert_eq!(in_place_jobs("abc", Some("/D"), &[], true).unwrap(), vec![job("abc:/D", "D:\\", None)]);
        // Ganzer Snapshot: je Laufwerk ein Aufruf
        let paths = ["C:\\Users\\x".to_string(), "D:\\Daten".into(), "C:\\Projekte".into()];
        assert_eq!(in_place_jobs("abc", None, &paths, true).unwrap(), vec![job("abc:/C", "C:\\", None), job("abc:/D", "D:\\", None)]);
        // Ohne Laufwerksbuchstaben (z. B. Netzwerkpfad) lieber ablehnen als falsch schreiben
        assert!(in_place_jobs("abc", Some("/server/freigabe/a.txt"), &[], true).is_err());
        assert!(in_place_jobs("abc", None, &["\\\\server\\freigabe".to_string()], true).is_err());
        assert!(in_place_jobs("abc", None, &[], true).is_err());
    }
}
