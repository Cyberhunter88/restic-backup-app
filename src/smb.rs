use crate::config::Config;
use anyhow::Result;
#[cfg(unix)]
use std::path::PathBuf;

/// Pfad des restic-Repos auf der Freigabe (nach erfolgreichem Mount).
pub fn repo_path(cfg: &Config) -> Result<String> {
    let sub = cfg.subpath.trim_matches(['/', '\\']);
    #[cfg(unix)]
    {
        let mut p: PathBuf = linux::mount_point()?;
        if !sub.is_empty() {
            p.push(sub);
        }
        Ok(p.to_string_lossy().into_owned())
    }
    #[cfg(windows)]
    {
        let base = format!(r"\\{}\{}", windows::host(cfg), cfg.share);
        Ok(if sub.is_empty() { base } else { format!(r"{}\{}", base, sub.replace('/', r"\")) })
    }
}

/// Antwortet das NAS auf dem SMB-Port (445)? Kurzer Test, bevor ein Zeitplan-Lauf Zeit verbraucht.
pub fn host_reachable(host: &str) -> bool {
    use std::net::ToSocketAddrs;
    let Ok(addrs) = (host.trim(), 445).to_socket_addrs() else { return false };
    addrs.into_iter().any(|a| std::net::TcpStream::connect_timeout(&a, std::time::Duration::from_secs(3)).is_ok())
}

/// Freier Platz (Bytes) auf dem Datenträger des Repo-Pfads (Linux: `df`, Windows: `GetDiskFreeSpaceExW`,
/// das auch UNC-Pfade versteht).
pub fn free_space(path: &str) -> Option<u64> {
    #[cfg(unix)]
    {
        let out = std::process::Command::new("df").args(["-Pk", path]).output().ok()?;
        parse_df(&String::from_utf8_lossy(&out.stdout))
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetDiskFreeSpaceExW(dir: *const u16, free_for_caller: *mut u64, total: *mut u64, total_free: *mut u64) -> i32;
        }
        // Ein UNC-Pfad muss mit einem Backslash enden
        let mut dir = path.to_string();
        if !dir.ends_with('\\') {
            dir.push('\\');
        }
        let wide: Vec<u16> = std::ffi::OsStr::new(&dir).encode_wide().chain(std::iter::once(0)).collect();
        let mut free = 0u64;
        // SAFETY: `wide` ist nullterminiert und lebt über den Aufruf hinaus; `free` ist ein gültiges Ziel,
        // die beiden anderen Ausgaben sind laut API optional (null).
        let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) };
        (ok != 0).then_some(free)
    }
}

/// Liest „verfügbar“ (1K-Blöcke) aus der `df -Pk`-Ausgabe.
#[cfg_attr(windows, allow(dead_code))]
pub fn parse_df(output: &str) -> Option<u64> {
    let line = output.lines().nth(1)?;
    line.split_whitespace().nth(3)?.parse::<u64>().ok().map(|k| k * 1024)
}

/// Maskiert ein Feld für fstab und `/proc/mounts` (Leerzeichen, Tab, Zeilenumbruch und Backslash als Oktalcode).
#[cfg(unix)]
fn mount_escape(s: &str) -> String {
    s.replace('\\', "\\134").replace(' ', "\\040").replace('\t', "\\011").replace('\n', "\\012")
}

/// Neuer Inhalt für `/etc/fstab`: Zeilen für denselben Mountpunkt entfallen, `line` kommt ans Ende.
/// `None`, wenn die Zeile schon genau so eingetragen ist und kein anderer Eintrag denselben Mountpunkt nutzt.
#[cfg(unix)]
fn fstab_with_entry(current: &str, mount_point: &str, line: &str) -> Option<String> {
    let fields = |l: &str| l.split_whitespace().map(str::to_owned).collect::<Vec<_>>();
    let ours = |l: &str| !l.trim_start().starts_with('#') && l.split_whitespace().nth(1) == Some(mount_point);
    let want = fields(line);
    if current.lines().filter(|l| ours(l)).map(fields).eq([want]) {
        return None;
    }
    let mut out: String = current.lines().filter(|l| !ours(l)).map(|l| format!("{l}\n")).collect();
    out.push_str(line);
    out.push('\n');
    Some(out)
}

/// Quelle (`//host/freigabe`) des Eintrags für `mount_point` in `/proc/mounts` oder fstab; beide maskieren gleich.
/// Bei mehreren zählt der letzte, er liegt obenauf.
#[cfg(unix)]
fn source_of(table: &str, mount_point: &str) -> Option<String> {
    table.lines().filter(|l| !l.trim_start().starts_with('#')).filter_map(|l| {
        let mut f = l.split_whitespace();
        let source = f.next()?;
        (f.next() == Some(mount_point)).then(|| source.to_string())
    }).next_back()
}

/// Bezeichnen beide Quellen (maskiert) dieselbe Freigabe? SMB unterscheidet keine Groß-/Kleinschreibung, und
/// `\\host\freigabe` ist dasselbe wie `//host/freigabe`.
#[cfg(unix)]
fn same_share(a: &str, b: &str) -> bool {
    let norm = |s: &str| s.replace("\\134", "/").trim_end_matches('/').to_lowercase();
    norm(a) == norm(b)
}

/// Darf die App nach dem Benutzer-Passwort fragen (pkexec-Dialog)? Nur das Fenster setzt das, Headless-Läufe nicht.
static INTERACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Das Fenster läuft: Die einmalige Einrichtung des Einbindens darf einen Dialog zeigen.
pub fn allow_prompts() {
    INTERACTIVE.store(true, std::sync::atomic::Ordering::Relaxed);
}

#[cfg(unix)]
pub use linux::{fstab_line, mount, scheduled_mount_ready, setup_fstab, unmount};
#[cfg(windows)]
pub use windows::{mount, unmount};

#[cfg(unix)]
mod linux {
    use super::*;
    use anyhow::{Context, bail};
    use std::io::Write;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    use std::process::Command;

    pub fn mount_point() -> Result<PathBuf> {
        let p = crate::config::data_dir()?.join("mnt");
        std::fs::create_dir_all(&p)?;
        Ok(p)
    }

    /// Welche Freigabe ist gerade eingebunden (maskiert wie in `/proc/mounts`)?
    fn mounted_source(mp: &std::path::Path) -> Option<String> {
        source_of(&std::fs::read_to_string("/proc/mounts").ok()?, &mount_escape(&mp.to_string_lossy()))
    }

    /// Hängt die Freigabe aus. Ohne Root-Rechte erlaubt `umount` das nur, wenn der fstab-Eintrag (`user`) zur
    /// eingebundenen Freigabe passt; nach geänderten Einstellungen steht dort womöglich schon die neue.
    fn umount(mp: &std::path::Path, source: &str, lazy: bool) -> Result<std::process::Output> {
        let fstab = std::fs::read_to_string(FSTAB).unwrap_or_default();
        let ours = source_of(&fstab, &mount_escape(&mp.to_string_lossy())).is_some_and(|s| same_share(&s, source));
        let mut c = Command::new(if ours { "umount" } else { "pkexec" });
        if !ours {
            c.arg("umount");
        }
        if lazy {
            c.arg("-l");
        }
        c.arg(mp).output().context("umount konnte nicht gestartet werden")
    }

    fn cred_path() -> Result<PathBuf> {
        Ok(crate::config::data_dir()?.join("smb.cred"))
    }

    /// Schreibt die Credentials-Datei (0600) neu.
    pub fn write_credentials(cfg: &Config, password: &str) -> Result<()> {
        let cred = cred_path()?;
        std::fs::create_dir_all(cred.parent().unwrap())?;
        let _ = std::fs::remove_file(&cred);
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&cred)?;
        writeln!(f, "username={}\npassword={}", cfg.smb_user, password)?;
        Ok(())
    }

    /// fstab-Zeile für Mounts ohne Root-Rückfrage (`user,noauto`).
    pub fn fstab_line(cfg: &Config) -> Result<String> {
        let mp = mount_point()?;
        let md = std::fs::metadata(&mp)?;
        Ok(format!(
            "{} {} cifs user,noauto,credentials={},uid={},gid={},iocharset=utf8 0 0",
            mount_escape(&format!("//{}/{}", cfg.host, cfg.share)),
            mount_escape(&mp.to_string_lossy()),
            mount_escape(&cred_path()?.to_string_lossy()),
            md.uid(),
            md.gid()
        ))
    }

    /// Steht genau die Zeile für die aktuellen Einstellungen in `/etc/fstab` (und keine andere für den Mountpunkt)?
    fn fstab_current(cfg: &Config) -> bool {
        let (Ok(mp), Ok(line), Ok(cur)) = (mount_point(), fstab_line(cfg), std::fs::read_to_string(FSTAB)) else { return false };
        fstab_with_entry(&cur, &mount_escape(&mp.to_string_lossy()), &line).is_none()
    }

    /// Können geplante Läufe die Freigabe ohne Rückfrage einbinden (passender fstab-Eintrag vorhanden)?
    pub fn scheduled_mount_ready(cfg: &Config) -> bool {
        fstab_current(cfg)
    }

    const FSTAB: &str = "/etc/fstab";

    /// Die Rückfrage nach dem Passwort wurde abgelehnt oder geschlossen (pkexec-Code 126/127).
    #[derive(Debug)]
    struct PromptDismissed;

    impl std::fmt::Display for PromptDismissed {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "Die Einrichtung wurde abgebrochen (Passwort-Abfrage geschlossen oder abgelehnt).")
        }
    }

    impl std::error::Error for PromptDismissed {}

    /// Einmalige Einrichtung: trägt die Freigabe mit `user,noauto` in `/etc/fstab` ein (eine Rückfrage per pkexec).
    /// Danach bindet die App ohne Root-Rechte und ohne Dialog ein, auch im Zeitplan. Ändern sich NAS, Freigabe
    /// oder Benutzer, ersetzt ein erneuter Aufruf die Zeile. Die alte Datei bleibt als
    /// `/etc/fstab.restic-backup-app.bak` erhalten.
    pub fn setup_fstab(cfg: &Config) -> Result<()> {
        if cfg.host.trim().is_empty() || cfg.share.trim().is_empty() {
            bail!("NAS-Adresse und Freigabe fehlen noch (Einstellungen).");
        }
        let mp = mount_point()?;
        let line = fstab_line(cfg)?;
        if std::fs::symlink_metadata(FSTAB).context("/etc/fstab ist nicht lesbar")?.file_type().is_symlink() {
            bail!("/etc/fstab ist eine Verknüpfung und wird nicht automatisch geändert");
        }
        let current = std::fs::read_to_string(FSTAB).context("/etc/fstab ist nicht lesbar")?;
        let Some(new) = fstab_with_entry(&current, &mount_escape(&mp.to_string_lossy()), &line) else { return Ok(()) };
        // Root übernimmt den neuen Inhalt nur, wenn die Datei seit dem Lesen unverändert ist
        let dir = crate::config::data_dir()?;
        let (new_file, old_file) = (dir.join("fstab.neu"), dir.join("fstab.alt"));
        std::fs::write(&new_file, new)?;
        std::fs::write(&old_file, current)?;
        let script = "set -e; cmp -s \"$2\" /etc/fstab; install -m 644 -o root -g root \"$1\" /etc/fstab.restic-backup-app.neu; \
                      cp -p /etc/fstab /etc/fstab.restic-backup-app.bak; mv /etc/fstab.restic-backup-app.neu /etc/fstab; systemctl daemon-reload || true";
        let out = Command::new("pkexec").args(["sh", "-c", script, "sh"]).arg(&new_file).arg(&old_file).output();
        let _ = std::fs::remove_file(&new_file);
        let _ = std::fs::remove_file(&old_file);
        let out = out.context("pkexec konnte nicht gestartet werden")?;
        if matches!(out.status.code(), Some(126 | 127)) {
            return Err(PromptDismissed.into());
        }
        if !out.status.success() || !fstab_current(cfg) {
            bail!("/etc/fstab ließ sich nicht ändern: {}", String::from_utf8_lossy(&out.stderr).trim());
        }
        Ok(())
    }

    /// Antwortet die eingebundene Freigabe noch? Ist der Server weg (Standby, anderes Netz), bleibt der Eintrag in
    /// `/proc/mounts` stehen und jeder Zugriff hängt lange; deshalb läuft der Test mit Zeitlimit in einem eigenen Thread.
    fn mount_alive(mp: &std::path::Path) -> bool {
        let (tx, rx) = std::sync::mpsc::channel();
        let p = mp.to_path_buf();
        std::thread::spawn(move || {
            let ok = std::fs::read_dir(&p).is_ok_and(|mut d| d.next().is_none_or(|e| e.is_ok()));
            let _ = tx.send(ok);
        });
        rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap_or(false)
    }

    /// Bindet die Freigabe per `mount.cifs` (über pkexec für Root-Rechte) ein.
    /// Liefert `true`, wenn die App die Freigabe neu eingebunden hat.
    pub fn mount(cfg: &Config, password: &str) -> Result<bool> {
        let mp = mount_point()?;
        if let Some(source) = mounted_source(&mp) {
            let wanted = same_share(&source, &mount_escape(&format!("//{}/{}", cfg.host, cfg.share)));
            let alive = mount_alive(&mp);
            if alive && wanted {
                // Rest einer älteren App-Version, die die Datei nach dem Einbinden liegen ließ
                let _ = std::fs::remove_file(cred_path()?);
                return Ok(false);
            }
            // Andere Freigabe (NAS oder Freigabe in den Einstellungen geändert): trennen, sonst ginge das Backup weiter
            // ans alte Ziel. Toter Mount: „lazy“ aushängen (ein normales umount hinge ebenfalls). Danach neu einbinden
            let out = umount(&mp, &source, !alive)?;
            if !out.status.success() {
                if alive {
                    bail!("Es ist noch eine andere Freigabe eingebunden ({source}), und sie ließ sich nicht trennen: {}", String::from_utf8_lossy(&out.stderr).trim());
                }
                bail!("Die Freigabe ist eingebunden, antwortet aber nicht, und ließ sich nicht trennen: {}", String::from_utf8_lossy(&out.stderr).trim());
            }
        }
        // Aus dem Fenster heraus einmalig einrichten: eine Rückfrage, danach nie wieder. Lehnt der Benutzer ab, käme
        // sonst gleich der nächste Dialog; scheitert es aus anderem Grund, bleibt der bisherige Weg über pkexec.
        if INTERACTIVE.load(std::sync::atomic::Ordering::Relaxed) && !fstab_current(cfg) && let Err(e) = setup_fstab(cfg) && e.downcast_ref::<PromptDismissed>().is_some() {
            return Err(e);
        }
        // fstab-Eintrag mit `user`: Mount ohne Root und ohne Dialog (auch für Zeitplan)
        if fstab_current(cfg) {
            write_credentials(cfg, password)?;
            let out = Command::new("mount").arg(&mp).output();
            // Nur `mount.cifs` braucht die Datei; das Passwort soll nicht im Klartext liegen bleiben
            let _ = std::fs::remove_file(cred_path()?);
            let out = out.context("mount konnte nicht gestartet werden")?;
            if !out.status.success() {
                bail!("SMB-Mount fehlgeschlagen: {}", String::from_utf8_lossy(&out.stderr).trim());
            }
            return Ok(true);
        }
        let uid = std::fs::metadata(&mp)?.uid();
        let gid = std::fs::metadata(&mp)?.gid();
        // Credentials-Datei (0600), damit das Passwort nicht in der Prozessliste auftaucht
        write_credentials(cfg, password)?;
        let cred = cred_path()?;
        let out = Command::new("pkexec")
            .arg("mount")
            .args(["-t", "cifs", &format!("//{}/{}", cfg.host, cfg.share)])
            .arg(&mp)
            .args(["-o", &format!("credentials={},uid={uid},gid={gid},iocharset=utf8", cred.display())])
            .output()
            .context("pkexec/mount konnte nicht gestartet werden");
        let _ = std::fs::remove_file(&cred);
        let out = out?;
        if !out.status.success() {
            bail!("SMB-Mount fehlgeschlagen: {}", String::from_utf8_lossy(&out.stderr).trim());
        }
        Ok(true)
    }

    pub fn unmount(_cfg: &Config) -> Result<()> {
        let mp = mount_point()?;
        let Some(source) = mounted_source(&mp) else { return Ok(()) };
        let out = umount(&mp, &source, false)?;
        if !out.status.success() {
            bail!("umount fehlgeschlagen: {}", String::from_utf8_lossy(&out.stderr).trim());
        }
        Ok(())
    }
}

#[cfg(windows)]
mod windows {
    use super::*;
    use anyhow::bail;
    use std::io::Write;
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::sync::Mutex;

    /// Servername, unter dem die Freigabe in diesem Lauf erreichbar ist (die eingestellte Adresse
    /// oder ein Alias, siehe `mount`).
    static EFFECTIVE_HOST: Mutex<Option<String>> = Mutex::new(None);

    pub fn host(cfg: &Config) -> String {
        EFFECTIVE_HOST.lock().ok().and_then(|h| h.clone()).unwrap_or_else(|| cfg.host.clone())
    }

    fn set_host(h: &str) {
        if let Ok(mut g) = EFFECTIVE_HOST.lock() {
            *g = Some(h.to_string());
        }
    }

    fn net(args: &[&str]) -> Result<std::process::Output> {
        Ok(Command::new("net").args(args).creation_flags(0x0800_0000).output()?)
    }

    fn text(o: &std::process::Output) -> String {
        format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
    }

    /// Fehler 1219 = bereits mit anderen Anmeldedaten verbunden.
    fn already_connected(o: &std::process::Output) -> bool {
        text(o).contains("1219")
    }

    /// Ergebnis eines Verbindungsversuchs zu einem Servernamen.
    enum Conn {
        /// Ohne Zutun zugreifbar (z. B. vom Nutzer verbunden)
        Existing,
        /// Von der App neu aufgebaut
        New,
        /// Windows hat für diesen Server schon eine Anmeldung mit anderem Benutzer (Fehler 1219)
        Conflict,
    }

    fn connect(host: &str, cfg: &Config, password: &str) -> Result<Conn> {
        let unc = format!(r"\\{host}\{}", cfg.share);
        // Echter Zugriffstest statt `net use`: ein „getrennter“ Eintrag mit falschen Anmeldedaten
        // meldete sonst Erfolg, und erst restic scheiterte mit „Benutzername oder Kennwort falsch“.
        if std::fs::read_dir(&unc).is_ok() {
            return Ok(Conn::Existing);
        }
        // Veralteten Eintrag für genau diese Freigabe entfernen (Fehler egal, falls keiner existiert)
        let _ = net(&["use", &unc, "/delete", "/y"]);
        let user = format!("/user:{}", cfg.smb_user);
        // Das Passwort geht über stdin, nicht als Argument
        let mut child = Command::new("net")
            .args(["use", &unc, "*", &user, "/persistent:no"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(0x0800_0000)
            .spawn()?;
        if let Some(mut si) = child.stdin.take() {
            let _ = writeln!(si, "{password}");
        }
        let out = child.wait_with_output()?;
        if out.status.success() {
            return Ok(Conn::New);
        }
        if already_connected(&out) {
            return Ok(Conn::Conflict);
        }
        // Rückfall direkt über die Windows-API: Das Passwort bleibt im Speicher und steht in keiner Prozessliste
        // (früher als Argument an `net use`)
        match add_connection(&unc, &cfg.smb_user, password) {
            Ok(()) => Ok(Conn::New),
            Err(ERROR_SESSION_CREDENTIAL_CONFLICT) => Ok(Conn::Conflict),
            Err(code) => bail!("SMB-Verbindung fehlgeschlagen: {} (net use: {})", std::io::Error::from_raw_os_error(code as i32), text(&out).trim()),
        }
    }

    /// Windows-Fehler: Für diesen Server besteht schon eine Anmeldung mit anderem Benutzer.
    const ERROR_SESSION_CREDENTIAL_CONFLICT: u32 = 1219;

    /// Verbindet `unc` mit Benutzer und Passwort (`WNetAddConnection2W`, nicht dauerhaft, ohne Laufwerksbuchstaben).
    /// `Err` ist der Windows-Fehlercode.
    fn add_connection(unc: &str, user: &str, password: &str) -> std::result::Result<(), u32> {
        #[repr(C)]
        struct NetResourceW {
            scope: u32,
            kind: u32,
            display_type: u32,
            usage: u32,
            local_name: *mut u16,
            remote_name: *mut u16,
            comment: *mut u16,
            provider: *mut u16,
        }
        #[link(name = "mpr")]
        unsafe extern "system" {
            fn WNetAddConnection2W(resource: *const NetResourceW, password: *const u16, user: *const u16, flags: u32) -> u32;
        }
        const RESOURCETYPE_DISK: u32 = 1;
        const CONNECT_TEMPORARY: u32 = 4;
        let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
        let (mut remote, pw, user) = (wide(unc), wide(password), wide(user));
        let res = NetResourceW {
            scope: 0,
            kind: RESOURCETYPE_DISK,
            display_type: 0,
            usage: 0,
            local_name: std::ptr::null_mut(),
            remote_name: remote.as_mut_ptr(),
            comment: std::ptr::null_mut(),
            provider: std::ptr::null_mut(),
        };
        // SAFETY: Alle Zeichenketten sind nullterminiert und leben über den Aufruf hinaus; nicht benutzte Felder
        // sind laut API optional (null).
        match unsafe { WNetAddConnection2W(&res, pw.as_ptr(), user.as_ptr(), CONNECT_TEMPORARY) } {
            0 => Ok(()),
            code => Err(code),
        }
    }


    /// Weitere Namen für denselben Server. Windows merkt sich Anmeldungen je Servername und nicht
    /// je Rechner: Unter einem anderen Namen (z. B. `nas.local` statt `192.168.178.5`) ist deshalb
    /// ein anderer Benutzer möglich, auch wenn schon Netzlaufwerke mit einem anderen Benutzer bestehen.
    fn aliases(host: &str) -> Vec<String> {
        use std::net::ToSocketAddrs;
        if host.parse::<std::net::IpAddr>().is_ok() {
            let mut c = Command::new("powershell");
            c.args(["-NoProfile", "-NonInteractive", "-Command", &format!("try {{ [System.Net.Dns]::GetHostEntry('{host}').HostName }} catch {{}}")]);
            let out = c.creation_flags(0x0800_0000).output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
            alias_names(host, &out)
        } else {
            let ips = (host, 445).to_socket_addrs().map(|a| a.filter(|s| s.is_ipv4()).map(|s| s.ip().to_string()).collect::<Vec<_>>()).unwrap_or_default();
            let mut v: Vec<String> = vec![];
            for ip in ips {
                if !v.contains(&ip) {
                    v.push(ip);
                }
            }
            v
        }
    }

    /// Aus dem per Reverse-DNS gefundenen Namen: voller und kurzer Name, ohne die Adresse selbst.
    pub(super) fn alias_names(host: &str, reverse: &str) -> Vec<String> {
        let reverse = reverse.trim().trim_end_matches('.');
        let mut v: Vec<String> = vec![];
        for n in [reverse, reverse.split('.').next().unwrap_or("")] {
            if !n.is_empty() && !n.eq_ignore_ascii_case(host) && !v.iter().any(|x| x.eq_ignore_ascii_case(n)) {
                v.push(n.to_string());
            }
        }
        v
    }

    /// Verbindet die Freigabe. Liefert `true`, wenn die App die Verbindung neu aufgebaut hat
    /// (nur dann wird sie später wieder getrennt). Besteht schon eine Anmeldung mit anderem Benutzer
    /// am selben Server (Fehler 1219), wird die Freigabe unter einem Alias-Namen des Servers verbunden.
    pub fn mount(cfg: &Config, password: &str) -> Result<bool> {
        match connect(&cfg.host, cfg, password)? {
            // Den Namen immer setzen: Ein Alias eines früheren NAS (Einstellungen geändert) gälte sonst weiter
            Conn::Existing => {
                set_host(&cfg.host);
                return Ok(false);
            }
            Conn::New => {
                set_host(&cfg.host);
                return Ok(true);
            }
            Conn::Conflict => {}
        }
        for alias in aliases(&cfg.host) {
            match connect(&alias, cfg, password) {
                Ok(Conn::Existing) => {
                    set_host(&alias);
                    return Ok(false);
                }
                Ok(Conn::New) => {
                    set_host(&alias);
                    return Ok(true);
                }
                Ok(Conn::Conflict) | Err(_) => {}
            }
        }
        bail!("Windows ist mit diesem NAS bereits unter einem anderen Benutzer verbunden (z. B. über ein Netzlaufwerk), und es wurde kein zweiter Servername gefunden. In den Einstellungen statt der IP-Adresse den Namen des NAS eintragen (oder umgekehrt), damit Windows eine eigene Anmeldung erlaubt.");
    }

    pub fn unmount(cfg: &Config) -> Result<()> {
        let unc = format!(r"\\{}\{}", host(cfg), cfg.share);
        net(&["use", &unc, "/delete", "/y"]).map(|_| ())
    }

    #[cfg(test)]
    mod tests {
        /// Prüft Anbindung und Aufruf der API: Eine nicht vorhandene Freigabe liefert einen Fehlercode, keinen Absturz.
        #[test]
        fn add_connection_reports_error() {
            assert!(super::add_connection(r"\\127.0.0.1\gibt-es-nicht-restic-test", "niemand", "falsch").is_err());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn df_parsed() {
        let o = "Filesystem 1024-blocks Used Available Capacity Mounted on\n//nas/share 1000 400 600 40% /mnt\n";
        assert_eq!(parse_df(o), Some(600 * 1024));
        assert_eq!(parse_df("leer"), None);
    }

    #[cfg(unix)]
    #[test]
    fn mount_escape_wie_fstab() {
        assert_eq!(mount_escape("/home/a b/c\\d"), "/home/a\\040b/c\\134d");
        assert_eq!(mount_escape("/ohne"), "/ohne");
    }

    #[cfg(unix)]
    #[test]
    fn eingebundene_freigabe_wird_erkannt() {
        let mp = "/home/a\\040b/mnt";
        let table = format!("# //alt/x {mp} cifs\n/dev/sda1 / btrfs rw 0 0\n//nas/Daten\\040neu {mp} cifs rw 0 0\n");
        let source = source_of(&table, mp).unwrap();
        assert!(same_share(&source, &mount_escape("//NAS/daten neu")));
        assert!(same_share("\\134\\134nas\\134daten", "//nas/daten/"));
        assert!(!same_share(&source, "//nas2/Daten\\040neu"));
        assert!(!same_share(&source, "//nas/Daten"));
        assert_eq!(source_of(&table, "/mnt"), None);
    }

    #[cfg(unix)]
    #[test]
    fn fstab_eintrag_wird_ergaenzt_oder_ersetzt() {
        let line = "//nas/share /home/a\\040b/mnt cifs user,noauto 0 0";
        let mp = "/home/a\\040b/mnt";
        let base = "# Kommentar /home/a\\040b/mnt\nUUID=1 / btrfs defaults 0 0\n";
        // Fehlt: ans Ende, der Rest bleibt unverändert
        assert_eq!(fstab_with_entry(base, mp, line).unwrap(), format!("{base}{line}\n"));
        // Ohne Zeilenende am Schluss entsteht keine zusammengeklebte Zeile
        assert_eq!(fstab_with_entry("UUID=1 / btrfs defaults 0 0", mp, line).unwrap(), format!("UUID=1 / btrfs defaults 0 0\n{line}\n"));
        // Schon eingetragen (Abstände egal): nichts zu tun
        assert_eq!(fstab_with_entry(&format!("{base}//nas/share\t/home/a\\040b/mnt  cifs user,noauto 0 0\n"), mp, line), None);
        // Andere Freigabe am selben Mountpunkt wird ersetzt, auch doppelte Einträge
        let old = format!("{base}//alt/x {mp} cifs user 0 0\n{line}\n");
        assert_eq!(fstab_with_entry(&old, mp, line).unwrap(), format!("{base}{line}\n"));
    }

    #[cfg(windows)]
    #[test]
    fn free_space_windows() {
        assert!(free_space(&std::env::temp_dir().to_string_lossy()).is_some_and(|f| f > 0));
        assert_eq!(free_space(r"C:\gibt-es-nicht-restic-backup-app-test"), None);
    }

    #[cfg(windows)]
    #[test]
    fn alias_names_from_reverse_dns() {
        use super::windows::alias_names;
        assert_eq!(alias_names("192.168.178.128", "Ugreen-NAS.local\r\n"), ["Ugreen-NAS.local", "Ugreen-NAS"]);
        assert_eq!(alias_names("nas", "nas"), Vec::<String>::new());
        assert_eq!(alias_names("10.0.0.1", ""), Vec::<String>::new());
    }
}
