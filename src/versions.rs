//! Dateisuche über alle Snapshots: fasst die Treffer von `restic find` je Datei zusammen, damit das Fenster alle
//! Versionen einer Datei nebeneinander zeigen kann. Reine Funktionen.
use crate::restic::{FindGroup, Snapshot};
use std::collections::{HashMap, HashSet};

/// Eine Version einer Datei: ihr Stand in einem Snapshot.
#[derive(Debug, Clone, PartialEq)]
pub struct FileVersion {
    pub snapshot: String,
    /// Zeitpunkt des Snapshots (wie von restic geliefert)
    pub saved: String,
    pub size: u64,
    /// Änderungsdatum der Datei (wie von restic geliefert, leer = unbekannt)
    pub mtime: String,
}

/// Alle Versionen einer Datei bzw. eines Ordners, neueste zuerst.
#[derive(Debug, Clone, PartialEq)]
pub struct FileHistory {
    pub path: String,
    pub host: String,
    pub dir: bool,
    pub versions: Vec<FileVersion>,
}

fn timestamp(iso: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(iso).map_or(i64::MIN, |t| t.timestamp_millis())
}

/// Treffer je Datei zusammenfassen. Derselbe Pfad auf zwei Rechnern sind zwei Dateien. Unveränderte Dateien
/// (gleiche Größe und gleiches Änderungsdatum) erscheinen einmal, mit dem neuesten Snapshot. Bei Ordnern bleibt jeder
/// Stand stehen: Ihr Änderungsdatum sagt nichts über den Inhalt der Unterordner. Höchstens `limit` Dateien, zuletzt
/// gesicherte zuerst; der zweite Wert sagt, ob gekürzt wurde.
pub fn group_versions(groups: Vec<FindGroup>, snapshots: &[Snapshot], limit: usize) -> (Vec<FileHistory>, bool) {
    let known: HashMap<&str, &Snapshot> = snapshots.iter().map(|s| (s.id.as_str(), s)).collect();
    let mut files: HashMap<(String, String), FileHistory> = HashMap::new();
    // restic kann einen Snapshot in mehreren Gruppen melden; ein Treffer zählt trotzdem nur einmal
    let mut seen: HashSet<(String, String)> = HashSet::new();
    for g in groups {
        let (saved, host) = known.get(g.snapshot.as_str()).map(|s| (s.time.clone(), s.hostname.clone())).unwrap_or_default();
        for n in g.matches {
            if !seen.insert((g.snapshot.clone(), n.path.clone())) {
                continue;
            }
            let f = files.entry((host.clone(), n.path.clone())).or_insert_with(|| FileHistory { path: n.path.clone(), host: host.clone(), dir: false, versions: vec![] });
            f.dir |= n.kind == "dir";
            f.versions.push(FileVersion { snapshot: g.snapshot.clone(), saved: saved.clone(), size: n.size, mtime: n.mtime });
        }
    }
    let mut out: Vec<FileHistory> = files.into_values().collect();
    for f in &mut out {
        f.versions.sort_by_key(|v| std::cmp::Reverse(timestamp(&v.saved)));
        if !f.dir {
            f.versions.dedup_by(|older, newer| older.size == newer.size && older.mtime == newer.mtime && !newer.mtime.is_empty());
        }
    }
    out.sort_by(|a, b| timestamp(&b.versions[0].saved).cmp(&timestamp(&a.versions[0].saved)).then_with(|| a.path.cmp(&b.path)).then_with(|| a.host.cmp(&b.host)));
    let cut = out.len() > limit;
    out.truncate(limit);
    (out, cut)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::restic::Node;

    fn snap(id: &str, time: &str, host: &str) -> Snapshot {
        Snapshot { id: id.into(), short_id: id.into(), time: time.into(), hostname: host.into(), paths: vec![] }
    }

    fn hit(path: &str, kind: &str, size: u64, mtime: &str) -> Node {
        Node { name: String::new(), path: path.into(), kind: kind.into(), size, mtime: mtime.into() }
    }

    #[test]
    fn unchanged_files_appear_once_with_newest_snapshot() {
        let snaps = [snap("a", "2026-12-01T08:00:00+01:00", "pc"), snap("b", "2026-12-02T08:00:00+01:00", "pc"), snap("c", "2026-12-03T08:00:00+01:00", "pc")];
        let g = |id: &str, m: Vec<Node>| FindGroup { snapshot: id.into(), matches: m };
        let (f, cut) = group_versions(
            vec![g("a", vec![hit("/x", "file", 1, "m1"), hit("/d", "dir", 0, "m")]), g("c", vec![hit("/x", "file", 2, "m2"), hit("/d", "dir", 0, "m")]), g("b", vec![hit("/x", "file", 1, "m1")])],
            &snaps,
            10,
        );
        assert!(!cut);
        assert_eq!(f.len(), 2);
        let x = f.iter().find(|f| f.path == "/x").unwrap();
        assert_eq!(x.versions.iter().map(|v| v.snapshot.as_str()).collect::<Vec<_>>(), ["c", "b"]);
        // Ordner: jeder Stand bleibt wählbar
        assert_eq!(f.iter().find(|f| f.dir).unwrap().versions.len(), 2);
    }

    #[test]
    fn hosts_are_separate_and_list_is_limited() {
        let snaps = [snap("a", "2026-12-01T08:00:00+01:00", "pc"), snap("b", "2026-12-02T08:00:00+01:00", "laptop")];
        let groups = || vec![FindGroup { snapshot: "a".into(), matches: vec![hit("/x", "file", 1, "m")] }, FindGroup { snapshot: "b".into(), matches: vec![hit("/x", "file", 1, "m")] }];
        let (f, _) = group_versions(groups(), &snaps, 10);
        assert_eq!(f.iter().map(|f| f.host.as_str()).collect::<Vec<_>>(), ["laptop", "pc"]);
        let (f, cut) = group_versions(groups(), &snaps, 1);
        assert!(cut && f.len() == 1);
        // Unbekannter Snapshot (gerade erst entstanden): kein Absturz
        assert_eq!(group_versions(groups(), &[], 10).0.len(), 1);
    }
}
