//! GUI-Zustand (`App`), Hintergrund-Aufgaben und ihre Meldungen (`Msg`), Seitenleiste. Die Oberfläche der
//! einzelnen Tabs liegt je in einem eigenen Untermodul (`app/<name>_tab.rs`, jeweils ein `impl App`-Block).
mod about_tab;
mod backup_tab;
mod schedule_tab;
mod settings_tab;
mod snapshots_tab;

use crate::config::{Config, ThemeChoice};
use crate::restic::{BackupEvent, DiffEntry, Node, Snapshot};
use crate::secrets::{self, Secret};
use crate::ui::{self, Tone, pal};
#[cfg(unix)]
use crate::smb;
use crate::{job, schedule, update};
use eframe::egui::{self, Frame, Margin, RichText};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::Arc;

/// Höchstzahl angezeigter Treffer der Dateisuche
const FIND_LIMIT: usize = 500;

enum Msg {
    Log(String),
    Event(BackupEvent),
    BackupDone(Result<bool, String>),
    /// Es läuft schon ein Backup (kein Fehlschlag, wird nicht als solcher verbucht)
    BackupBusy(String),
    Snaps(Result<Vec<Snapshot>, String>),
    /// Inhalt eines Ordners: `(Snapshot-ID, Ordner)` und seine Einträge
    Nodes((String, String), Result<Vec<Node>, String>),
    /// Treffer der Dateisuche im Snapshot
    Found(Result<Vec<Node>, String>),
    Info(Result<String, String>),
    Restored(Result<String, String>),
    RepoInfo(Result<String, String>),
    Overview(Result<job::RepoOverview, String>),
    Diff(Result<Vec<DiffEntry>, String>),
    /// Ergebnis der Update-Suche: `(Version falls neuer, manuell angestoßen)`
    Update(Result<Option<String>, String>, bool),
    /// Zustand des Zeitplans im System (Task bzw. Timer)
    SchedStatus(schedule::Status),
    /// Ergebnis von „Zeitplan prüfen“
    SchedCheck(String),
    /// „Zeitplan aktivieren“ bzw. „entfernen“ ist fertig (Statustext)
    SchedDone(String),
    /// Fortschritt der Wiederherstellung (0.0 bis 1.0)
    RestoreProgress(f32),
    /// Gespeichertes Repo-Passwort zum Anzeigen (`None`: keins gespeichert)
    RepoSecret(Result<Option<String>, String>),
    /// `restic mount` läuft (Linux); danach den Ordner dieses Snapshots öffnen (kurze ID)
    #[cfg(target_os = "linux")]
    Browse(Result<crate::restic::BrowseMount, String>, String),
}

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    Backup,
    Snapshots,
    Settings,
    Schedule,
    About,
}

impl Tab {
    const ALL: [(Tab, &'static str); 5] = [
        (Tab::Backup, "Backup"),
        (Tab::Snapshots, "Snapshots"),
        (Tab::Settings, "Einstellungen"),
        (Tab::Schedule, "Zeitplan"),
        (Tab::About, "Info"),
    ];
}

/// Eingaben im Tab „Einstellungen“, die nicht zur gespeicherten Konfiguration gehören.
#[derive(Default)]
struct SettingsForm {
    smb_pw: String,
    repo_pw: String,
    new_exclude: String,
    new_marker: String,
    repo_msg: String,
    /// Angezeigtes Repo-Passwort (nur auf Wunsch, verschwindet beim Wechsel des Tabs)
    shown_repo_pw: Option<String>,
}

/// Ansicht unter der Snapshot-Liste.
#[derive(PartialEq, Clone, Copy)]
enum SnapPane {
    Files,
    Compare,
}

/// Zustand des Tabs „Snapshots“.
struct SnapshotView {
    snapshots: Vec<Snapshot>,
    /// Alle Quellordner der Snapshots für den Filter (einmal je Laden bestimmt statt bei jedem Frame)
    folders: Vec<String>,
    loaded: bool,
    pane: SnapPane,
    compare_with: Option<String>,
    diff: Option<Vec<DiffEntry>>,
    diff_msg: String,
    filter: String,
    folder: Option<String>,
    range: ui::SnapRange,
    selected: Option<String>,
    dir: String,
    nodes: Arc<Vec<Node>>,
    /// Schon geladene Ordner (Snapshots ändern sich nicht; jeder restic-Aufruf kostet über SMB spürbar Zeit)
    node_cache: snapshots_tab::NodeCache,
    find_term: String,
    /// Treffer der Dateisuche (`None` = normale Ordneransicht)
    found: Option<Vec<Node>>,
    restore_target: String,
    /// „Alle Sperren entfernen“ wartet auf die Bestätigung
    confirm_unlock: bool,
    restored_to: Option<String>,
    /// Wiederherstellen an den Originalort statt in den Zielordner
    restore_in_place: bool,
    restore_overwrite: crate::restore::Overwrite,
    restore_verify: bool,
    /// Wiederherstellung am Originalort, die noch bestätigt werden muss: `(Snapshot-ID, Pfad oder ganzer Snapshot)`
    confirm_restore: Option<(String, Option<String>)>,
}

impl Default for SnapshotView {
    fn default() -> Self {
        Self {
            snapshots: vec![],
            folders: vec![],
            loaded: false,
            pane: SnapPane::Files,
            compare_with: None,
            diff: None,
            diff_msg: String::new(),
            filter: String::new(),
            folder: None,
            range: ui::SnapRange::All,
            selected: None,
            dir: "/".into(),
            nodes: Arc::default(),
            node_cache: Default::default(),
            find_term: String::new(),
            found: None,
            restore_target: String::new(),
            confirm_unlock: false,
            restored_to: None,
            restore_in_place: false,
            restore_overwrite: crate::restore::Overwrite::Always,
            restore_verify: false,
            confirm_restore: None,
        }
    }
}

/// Diagnose im Tab „Zeitplan“ (einmal geladen statt bei jedem Frame abgefragt) und die Eingabe einer neuen Uhrzeit.
struct ScheduleDiag {
    status: Option<schedule::Status>,
    /// Zeitplan ist eingerichtet
    activated: bool,
    check: String,
    log: Vec<(String, String)>,
    last_success: Option<chrono::NaiveDateTime>,
    failures: Option<(u32, chrono::NaiveDateTime)>,
    /// Können geplante Läufe die Freigabe ohne Rückfrage einbinden (Linux: fstab-Eintrag)?
    mount_ready: bool,
    new_time: String,
}

impl Default for ScheduleDiag {
    fn default() -> Self {
        Self { status: None, activated: false, check: String::new(), log: vec![], last_success: None, failures: None, mount_ready: true, new_time: "12:00".into() }
    }
}

pub struct App {
    cfg: Config,
    /// Zuletzt gespeicherter Stand; weicht `cfg` ab, gibt es ungespeicherte Änderungen
    saved: Config,
    /// Die Konfigurationsdatei ist nicht lesbar (Grund); `cfg` enthält dann nur Standardwerte
    cfg_error: Option<String>,
    tab: Tab,
    /// Eingaben im Tab „Einstellungen“
    form: SettingsForm,
    /// Snapshot-Liste, Dateibaum, Suche, Vergleich und Wiederherstellung (Tab „Snapshots“)
    snap: SnapshotView,
    /// Diagnose und Eingaben im Tab „Zeitplan“
    sched: ScheduleDiag,
    autostart: bool,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    busy: bool,
    /// Die laufende Aufgabe ist ein Backup (nur dann gehört der Fortschritt auf den Backup-Tab)
    backup_running: bool,
    /// Fenster hatte zuletzt den Fokus (beim Wechsel das Systemdesign neu abfragen)
    #[cfg(target_os = "linux")]
    focused: bool,
    /// Ein Backup läuft in einem anderen Prozess (Zeitplan); die App zeigt es an und kann es abbrechen
    external_run: Option<crate::config::RunStatus>,
    external_checked: std::time::Instant,
    /// „Abbrechen“ wurde für den fremden Lauf schon gedrückt
    external_cancel: bool,
    progress: f32,
    /// Text statt Balken, wenn die Gesamtmenge unbekannt ist (`--no-scan`)
    progress_text: String,
    /// restic hat vorab gezählt: Prozentbalken statt nur Text
    progress_scanned: bool,
    log: Vec<String>,
    /// Protokoll des letzten Laufs (einmal geladen statt bei jedem Frame von der Platte)
    last_run: Option<String>,
    history: Vec<crate::config::HistoryEntry>,
    overview: Option<job::RepoOverview>,
    overview_msg: String,
    last_check: Option<crate::config::LastCheck>,
    /// Zeitplan pausiert bis (einmal geladen statt bei jedem Frame von der Platte)
    pause_until: Option<chrono::NaiveDateTime>,
    /// Neuere Version auf GitHub (Tag ohne `v`)
    new_version: Option<String>,
    update_msg: String,
    /// Nach einem Backup die Repository-Daten neu laden (braucht den egui-Kontext)
    pending_overview: bool,
    tray: Option<crate::tray::Tray>,
    quitting: bool,
    /// Laufendes `restic mount` für „Im Dateimanager öffnen“ (Linux)
    #[cfg(target_os = "linux")]
    browse: Option<crate::restic::BrowseMount>,
    /// Die laufende Aufgabe lässt sich abbrechen (Wiederherstellung, Prüfung, Suche)
    cancellable: bool,
    /// Fortschritt der laufenden Aufgabe, falls bekannt
    task_progress: Option<f32>,
    /// Nach „Zeitplan aktivieren/entfernen“ die Diagnose neu laden (braucht den egui-Kontext)
    pending_sched_status: bool,
    status: String,
    cancel: Arc<AtomicBool>,
    /// Wann zuletzt auf „Backup überfällig“ geprüft wurde
    overdue_checked: std::time::Instant,
}

impl App {
    pub fn new(ctx: &egui::Context) -> Self {
        let (tx, rx) = channel();
        let (cfg, cfg_error) = match Config::load() {
            Ok(c) => (c, None),
            Err(e) => (Config::default(), Some(crate::config::load_error_text(&e))),
        };
        let mut app = Self {
            saved: cfg.clone(),
            cfg,
            cfg_error,
            tab: Tab::Backup,
            form: SettingsForm::default(),
            snap: SnapshotView::default(),
            sched: ScheduleDiag::default(),
            autostart: crate::autostart::is_enabled(),
            tx,
            rx,
            busy: false,
            backup_running: false,
            #[cfg(target_os = "linux")]
            focused: false,
            external_run: None,
            external_checked: std::time::Instant::now(),
            external_cancel: false,
            progress: 0.0,
            progress_text: String::new(),
            progress_scanned: false,
            log: vec![],
            last_run: crate::config::read_last_run(),
            history: crate::config::read_history(8),
            overview: None,
            overview_msg: String::new(),
            last_check: crate::config::read_last_check(),
            pause_until: crate::config::read_pause(),
            new_version: None,
            update_msg: String::new(),
            pending_overview: false,
            tray: crate::tray::start(ctx.clone()),
            quitting: false,
            #[cfg(target_os = "linux")]
            browse: None,
            cancellable: false,
            task_progress: None,
            pending_sched_status: false,
            status: String::new(),
            cancel: Arc::new(AtomicBool::new(false)),
            overdue_checked: std::time::Instant::now(),
        };
        app.reload_schedule_files();
        // Veralteten Zeitplan (nach Programm-Aktualisierung) still erneuern. Nicht mit den Standardwerten, die bei
        // einer unlesbaren Konfiguration gelten: Sie würden den eingerichteten Zeitplan ersetzen
        if app.cfg_error.is_none() {
            let (times, days, opts) = (app.cfg.schedule_times.clone(), app.cfg.schedule_days, app.sched_opts());
            std::thread::spawn(move || {
                let _ = schedule::refresh_if_outdated(&times, &days, opts);
            });
        }
        // Höchstens einmal täglich nach einer neuen Version suchen
        let due = crate::config::read_update_check().is_none_or(|t| chrono::Local::now().naive_local().signed_duration_since(t).num_hours() >= 24);
        if app.cfg.check_updates && due {
            app.check_update(ctx, false);
        }
        app
    }

    pub fn has_tray(&self) -> bool {
        self.tray.is_some()
    }

    /// Tray-Menü bedienen und das Schließen des Fensters (X) umleiten: Die App läuft im Hintergrund weiter, auch
    /// ohne Tray-Icon. Dann holt ein erneuter Programmstart das Fenster zurück (siehe `main`).
    fn handle_tray(&mut self, ctx: &egui::Context) {
        use crate::tray::TrayCmd;
        let cmds: Vec<TrayCmd> = self.tray.as_ref().map(|t| t.rx.try_iter().collect()).unwrap_or_default();
        for c in cmds {
            match c {
                TrayCmd::Open => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                TrayCmd::Backup if !self.busy && self.external_run.is_none() && self.cfg.is_ready() => self.start_backup(ctx),
                TrayCmd::Backup => {}
                TrayCmd::Pause => self.set_pause(Some(ui::tomorrow_morning(chrono::Local::now().naive_local()))),
                TrayCmd::Resume => self.set_pause(None),
                TrayCmd::Quit => self.quit(ctx),
            }
        }
        if !self.quitting && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(ui::hide_command());
        }
    }

    /// App wirklich beenden (nicht nur in den Tray schicken). Ein verstecktes Fenster (Wayland) verarbeitet
    /// den Close-Befehl teils nicht; dann beendet der Notausgang nach 10 s den Prozess.
    fn quit(&mut self, ctx: &egui::Context) {
        self.quitting = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        ctx.request_repaint();
        std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_secs(10));
            std::process::exit(0);
        });
    }

    fn sched_opts(&self) -> schedule::Options {
        schedule::Options { only_on_ac: self.cfg.only_on_ac, wake_to_run: self.cfg.wake_to_run }
    }

    /// Dateien des Zeitplans (Protokoll, letzter Erfolg, Fehlerzähler) für die Diagnose neu lesen.
    fn reload_schedule_files(&mut self) {
        self.sched.log = crate::config::read_schedule_log(8);
        self.sched.last_success = crate::config::read_last_success();
        self.sched.activated = schedule::activated_at().is_some();
        self.sched.failures = crate::config::read_schedule_failures();
        #[cfg(unix)]
        {
            self.sched.mount_ready = smb::scheduled_mount_ready(&self.cfg);
        }
    }

    /// Diagnose neu laden: Dateien sofort, den Zustand im System (Task bzw. Timer) im Hintergrund, ohne `busy` zu setzen.
    fn load_schedule_status(&mut self, ctx: &egui::Context) {
        self.reload_schedule_files();
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Msg::SchedStatus(schedule::status()));
            ctx.request_repaint();
        });
    }

    /// „Zeitplan prüfen“: Was täte ein Zeitplan-Lauf jetzt? Startet kein Backup.
    fn check_schedule(&mut self, ctx: &egui::Context) {
        self.sched.check = "Prüfe …".into();
        let (tx, ctx, cfg) = (self.tx.clone(), ctx.clone(), self.cfg.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Msg::SchedCheck(crate::scheduled::dry_run(&cfg)));
            ctx.request_repaint();
        });
    }

    /// Meldet „Backup überfällig“ auch dann, wenn der Zeitplan gar nicht startet (alle 10 Minuten geprüft, die
    /// Meldung selbst erscheint höchstens einmal täglich). Nur bei eingerichtetem Zeitplan und ohne Pause.
    fn check_overdue(&mut self) {
        if self.overdue_checked.elapsed() < std::time::Duration::from_secs(600) {
            return;
        }
        self.overdue_checked = std::time::Instant::now();
        if self.cfg_error.is_none() && !self.busy && self.external_run.is_none() && self.active_pause().is_none() && schedule::activated_at().is_some() {
            crate::scheduled::warn_if_overdue(chrono::Local::now().naive_local(), &self.cfg);
        }
    }

    /// Pause des Zeitplans setzen (`None` = fortsetzen) und anzeigen.
    fn set_pause(&mut self, until: Option<chrono::NaiveDateTime>) {
        crate::config::write_pause(until);
        self.pause_until = until;
    }

    /// Aktive Pause (abgelaufene wird ignoriert).
    fn active_pause(&self) -> Option<chrono::NaiveDateTime> {
        self.pause_until.filter(|u| crate::config::pause_active(Some(*u), chrono::Local::now().naive_local()))
    }

    /// Sucht im Hintergrund nach einer neuen Version (ohne `busy` zu setzen).
    fn check_update(&mut self, ctx: &egui::Context, manual: bool) {
        if manual {
            self.update_msg = "Suche …".into();
        }
        crate::config::write_update_check();
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let r = update::check_latest().map_err(|e| format!("{e:#}"));
            let _ = tx.send(Msg::Update(r, manual));
            ctx.request_repaint();
        });
    }

    /// Startet eine Hintergrund-Aufgabe und sperrt die Oberfläche (`busy`), bis ihre Meldung eintrifft.
    /// Ein alter Abbruch-Wunsch gilt nicht für die neue Aufgabe; ob sie abbrechbar ist, setzt der Aufrufer danach.
    fn spawn(&mut self, ctx: &egui::Context, f: impl FnOnce(Sender<Msg>) + Send + 'static) {
        self.busy = true;
        self.cancel.store(false, Ordering::Relaxed);
        self.cancellable = false;
        self.task_progress = None;
        // Jede Meldung weckt die Oberfläche sofort (auch versteckt im Tray), statt dass sie im Takt nachsehen muss.
        // Der Weiterleiter endet, sobald die Aufgabe ihren Sender (samt Klonen) fallen lässt.
        let (task_tx, task_rx) = channel::<Msg>();
        let (tx, wake) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            for m in task_rx {
                // Fortschritt gesammelt höchstens alle 250 ms zeichnen, alles andere sofort
                let progress = matches!(m, Msg::Event(BackupEvent::Progress { .. }) | Msg::RestoreProgress(_));
                if tx.send(m).is_err() {
                    break;
                }
                if progress { wake.request_repaint_after(std::time::Duration::from_millis(250)) } else { wake.request_repaint() }
            }
        });
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            f(task_tx);
            ctx.request_repaint();
        });
    }

    /// Sieht nach, ob ein Zeitplan-Lauf (anderer Prozess) gerade sichert. Endet er, werden Verlauf und Übersicht neu geladen.
    fn poll_external_run(&mut self) {
        // Während einer eigenen Aufgabe nicht nachsehen: Hält die App die Sperre selbst (Backup, „Sperren entfernen“),
        // sähe das wie ein fremder Lauf aus. Der letzte Stand bleibt stehen und wird danach aktualisiert.
        if self.busy || self.external_checked.elapsed() < std::time::Duration::from_secs(2) {
            return;
        }
        self.external_checked = std::time::Instant::now();
        let now = crate::config::read_external_run();
        if self.external_run.is_some() && now.is_none() {
            self.reload_schedule_files();
            self.last_run = crate::config::read_last_run();
            self.history = crate::config::read_history(8);
            self.last_check = crate::config::read_last_check();
            self.snap.loaded = false;
            if self.overview.is_some() {
                self.pending_overview = true;
            }
        }
        if now.is_none() {
            self.external_cancel = false;
        }
        self.external_run = now;
    }

    /// Statustext für eine gescheiterte Aufgabe; ein Abbruch durch den Nutzer ist kein Fehler.
    fn error_text(&self, e: String) -> String {
        if self.cancel.load(Ordering::Relaxed) { "Abgebrochen.".into() } else { format!("FEHLER: {e}") }
    }

    fn poll(&mut self) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Log(s) => self.log.push(s),
                Msg::Event(BackupEvent::Progress { percent, files_done, total_files, bytes_done, total_bytes, seconds_elapsed, seconds_remaining }) => {
                    self.progress = percent as f32;
                    self.progress_scanned = total_files > 0;
                    self.progress_text = ui::progress_line(files_done, total_files, bytes_done, total_bytes, seconds_elapsed, seconds_remaining);
                }
                Msg::Event(BackupEvent::FileError(_)) => {}
                Msg::Event(BackupEvent::Summary { snapshot_id, files_new, data_added }) => {
                    self.log.push(job::summary_line(&snapshot_id, files_new, data_added));
                    self.progress = 1.0;
                }
                Msg::BackupDone(r) => {
                    self.busy = false;
                    self.backup_running = false;
                    // Ein Abbruch ist kein Fehlschlag: keine Fehlermeldung, im Verlauf als „abgebrochen“
                    let (outcome, last_line) = job::run_outcome(r.as_ref().copied().map_err(String::as_str), self.cancel.load(Ordering::Relaxed));
                    if outcome != crate::config::RunResult::Cancelled {
                        crate::notify::backup_finished(matches!(r, Ok(true)), r.as_ref().err().map(String::as_str), self.cfg.notify_success);
                    }
                    self.log.push(last_line);
                    let _ = crate::config::write_last_run(outcome, &self.log);
                    self.reload_schedule_files();
                    self.last_run = crate::config::read_last_run();
                    self.history = crate::config::read_history(8);
                    self.last_check = crate::config::read_last_check();
                    self.snap.loaded = false;
                    if self.overview.is_some() {
                        self.pending_overview = true;
                    }
                }
                Msg::BackupBusy(m) => {
                    self.busy = false;
                    self.backup_running = false;
                    // Meist ein Zeitplan-Lauf, der gerade erst begonnen hat: gleich nachsehen und ihn anzeigen
                    self.external_run = crate::config::read_external_run();
                    self.external_checked = std::time::Instant::now();
                    if self.external_run.is_some() {
                        self.log.clear();
                    } else {
                        self.log.push(format!("FEHLER: {m}"));
                    }
                }
                Msg::Snaps(r) => {
                    self.busy = false;
                    match r {
                        Ok(mut s) => {
                            s.reverse();
                            let folders: std::collections::BTreeSet<&String> = s.iter().flat_map(|s| &s.paths).collect();
                            self.snap.folders = folders.into_iter().cloned().collect();
                            if self.snap.folder.as_ref().is_some_and(|f| !self.snap.folders.contains(f)) {
                                self.snap.folder = None;
                            }
                            self.snap.snapshots = s;
                            self.snap.loaded = true;
                        }
                        Err(e) => self.status = format!("FEHLER: {e}"),
                    }
                }
                Msg::Nodes(key, r) => {
                    self.busy = false;
                    match r {
                        Ok(n) => {
                            self.snap.nodes = Arc::new(n);
                            self.snap.node_cache.insert(key, self.snap.nodes.clone());
                        }
                        Err(e) => self.status = format!("FEHLER: {e}"),
                    }
                }
                Msg::Found(r) => {
                    self.busy = false;
                    match r {
                        Ok(n) => {
                            self.status = if n.len() >= FIND_LIMIT { format!("Mehr als {FIND_LIMIT} Treffer – Suchbegriff genauer fassen.") } else { String::new() };
                            self.snap.found = Some(n);
                        }
                        Err(e) => self.status = self.error_text(e),
                    }
                }
                Msg::RepoInfo(r) => {
                    self.busy = false;
                    self.form.repo_msg = r.unwrap_or_else(|e| format!("FEHLER: {e}"));
                }
                #[cfg(target_os = "linux")]
                Msg::Browse(r, short_id) => {
                    self.busy = false;
                    match r {
                        Ok(m) => {
                            self.status.clear();
                            update::open_url(&m.path.join("ids").join(short_id).to_string_lossy());
                            self.browse = Some(m);
                        }
                        Err(e) => self.status = self.error_text(e),
                    }
                }
                Msg::RepoSecret(r) => match r {
                    Ok(Some(pw)) => self.form.shown_repo_pw = Some(pw),
                    Ok(None) => self.form.repo_msg = "Warnung: Es ist noch kein Repo-Passwort gespeichert.".into(),
                    Err(e) => self.form.repo_msg = format!("FEHLER: Schlüsselbund nicht lesbar: {e}"),
                },
                Msg::Diff(r) => {
                    self.busy = false;
                    match r {
                        Ok(d) => {
                            self.snap.diff = Some(d);
                            self.snap.diff_msg.clear();
                        }
                        Err(e) => self.snap.diff_msg = format!("FEHLER: {e}"),
                    }
                }
                Msg::Overview(r) => {
                    self.busy = false;
                    match r {
                        Ok(o) => {
                            self.overview = Some(o);
                            self.overview_msg.clear();
                        }
                        Err(e) => self.overview_msg = format!("FEHLER: {e}"),
                    }
                }
                Msg::Info(r) => {
                    self.busy = false;
                    self.last_check = crate::config::read_last_check();
                    self.status = match r {
                        Ok(m) => m,
                        Err(e) => self.error_text(e),
                    };
                }
                Msg::Update(r, manual) => {
                    match r {
                        Ok(Some(v)) => {
                            self.update_msg = format!("Version {v} ist verfügbar.");
                            self.new_version = Some(v);
                        }
                        Ok(None) => {
                            self.new_version = None;
                            self.update_msg = "Du hast die neueste Version.".into();
                        }
                        Err(e) if manual => self.update_msg = format!("FEHLER: Update-Suche fehlgeschlagen: {e}"),
                        Err(_) => {}
                    }
                }
                Msg::SchedStatus(s) => self.sched.status = Some(s),
                Msg::SchedCheck(m) => self.sched.check = m,
                Msg::SchedDone(m) => {
                    self.busy = false;
                    self.status = m;
                    self.pending_sched_status = true;
                }
                Msg::RestoreProgress(p) => self.task_progress = Some(p),
                Msg::Restored(r) => {
                    self.busy = false;
                    match r {
                        // Leeres Ziel: am Originalort wiederhergestellt (kein einzelner Ordner zum Öffnen)
                        Ok(target) if target.is_empty() => self.status = "Wiederherstellung am Originalort abgeschlossen.".into(),
                        Ok(target) => {
                            self.status = format!("Wiederherstellung nach {target} abgeschlossen.");
                            self.snap.restored_to = Some(target);
                        }
                        Err(e) => self.status = self.error_text(e),
                    }
                }
            }
        }
    }

    /// Hinweis, wenn die Einstellungen beim Start nicht lesbar waren.
    fn config_error_card(&self, ui: &mut egui::Ui) {
        let Some(e) = &self.cfg_error else { return };
        ui::notice(ui, Tone::Err, |ui| {
            ui.label(RichText::new("Einstellungen nicht lesbar").strong());
            ui.label(RichText::new(e).color(pal(ui).err));
            ui.label("Es gelten Standardwerte, und geplante Backups laufen nicht. Entweder die Datei reparieren und die App neu starten oder die Einstellungen neu eintragen bzw. importieren und speichern.");
            if let Ok(p) = crate::config::config_path() {
                ui::hint(ui, &format!("Datei: {} – beim Speichern bleibt sie als Kopie mit der Endung „.defekt“ erhalten.", p.display()));
            }
        });
    }

    /// Schreibt die Einstellungen; danach ist die Datei wieder gültig.
    fn save_config(&mut self) -> anyhow::Result<()> {
        self.cfg.validate()?;
        self.cfg.save()?;
        // Anderes Repository: Snapshots und Größe des bisherigen nicht weiter anzeigen
        if repo_changed(&self.saved, &self.cfg) {
            self.snap = SnapshotView { restore_target: std::mem::take(&mut self.snap.restore_target), ..Default::default() };
            self.overview = None;
            self.overview_msg.clear();
            // Die Ordneransicht hielte die alte Freigabe belegt; Aushängen kann dauern, daher nicht im Zeichen-Thread
            #[cfg(target_os = "linux")]
            if let Some(m) = self.browse.take() {
                std::thread::spawn(move || drop(m));
            }
        }
        self.saved = self.cfg.clone();
        self.cfg_error = None;
        Ok(())
    }

    /// Gibt es Eingaben, die noch nicht gespeichert sind?
    fn unsaved(&self) -> bool {
        self.cfg != self.saved || !self.form.smb_pw.is_empty() || !self.form.repo_pw.is_empty()
    }

    /// Einzelne Option sofort speichern, ohne offene Änderungen der anderen Tabs mitzuspeichern. Eine unlesbare
    /// Einstellungsdatei bleibt unangetastet; die Option gilt dann erst mit „Speichern“.
    fn set_option(&mut self, change: impl Fn(&mut Config)) {
        if change_option(&mut self.cfg, &mut self.saved, self.cfg_error.is_none(), change) {
            self.status = self.saved.save().map_or_else(|e| format!("FEHLER: {e:#}"), |_| String::new());
        }
    }

    /// Liest das gespeicherte Repo-Passwort im Hintergrund (der Schlüsselbund kann beim ersten Zugriff nachfragen).
    fn show_repo_password(&self, ctx: &egui::Context) {
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let r = crate::secrets::get(crate::secrets::Secret::Repo).map_err(|e| format!("{e:#}"));
            let _ = tx.send(Msg::RepoSecret(r));
            ctx.request_repaint();
        });
    }

    fn goto(&mut self, ctx: &egui::Context, tab: Tab) {
        self.tab = tab;
        self.status.clear();
        self.form.repo_msg.clear();
        self.form.shown_repo_pw = None;
        if tab == Tab::Snapshots && !self.snap.loaded && !self.busy && self.cfg.is_ready() {
            self.load_snapshots(ctx);
        }
        if tab == Tab::Schedule {
            self.sched.check.clear();
            self.load_schedule_status(ctx);
        }
    }

    /// Kurztext zum Zeitplan, z. B. „3× täglich“ oder „2× an 5 Tagen“.
    fn schedule_summary(&self) -> String {
        let n = self.cfg.schedule_times.len();
        let days = self.cfg.schedule_days.iter().filter(|d| **d).count();
        match (n, days) {
            (0, _) | (_, 0) => "aus".into(),
            (1, 7) => format!("täglich {}", self.cfg.schedule_times[0]),
            (n, 7) => format!("{n}× täglich"),
            (n, d) => format!("{n}× an {d} Tagen"),
        }
    }

    fn load_snapshots(&mut self, ctx: &egui::Context) {
        let cfg = self.cfg.clone();
        self.spawn(ctx, move |tx| {
            let r = job::open(&cfg).and_then(|r| r.snapshots());
            let _ = tx.send(Msg::Snaps(r.map_err(|e| format!("{e:#}"))));
        });
    }

    fn load_overview(&mut self, ctx: &egui::Context) {
        let cfg = self.cfg.clone();
        self.overview_msg = "Lade Repository-Daten …".into();
        // Abbruch nur beim Beenden der App (`Drop`): `stats` liest über SMB den ganzen Index
        let cancel = self.cancel.clone();
        self.spawn(ctx, move |tx| {
            let _ = tx.send(Msg::Overview(job::repo_overview(&cfg, &cancel).map_err(|e| format!("{e:#}"))));
        });
    }

    fn start_backup(&mut self, ctx: &egui::Context) {
        self.progress = 0.0;
        self.progress_scanned = false;
        self.progress_text.clear();
        self.log.clear();
        if let Err(e) = self.cfg.validate() {
            self.log.push(format!("FEHLER: {e:#}"));
            return;
        }
        let cfg = self.cfg.clone();
        self.cancel.store(false, Ordering::Relaxed);
        let cancel = self.cancel.clone();
        self.spawn(ctx, move |tx| {
            let (t1, t2) = (tx.clone(), tx.clone());
            let r = job::run_backup(&cfg, true, &cancel, move |m| drop(t1.send(Msg::Log(m))), move |e| drop(t2.send(Msg::Event(e))));
            // „Läuft bereits“ ist kein Fehlschlag: sonst zählte er im Verlauf als Fehler
            if r.as_ref().is_err_and(|e| e.downcast_ref::<job::AlreadyRunning>().is_some()) {
                let _ = tx.send(Msg::BackupBusy(format!("{:#}", r.unwrap_err())));
                return;
            }
            let _ = tx.send(Msg::BackupDone(r.map(|o| o.warnings).map_err(|e| format!("{e:#}"))));
        });
        self.backup_running = true;
    }

    fn sidebar(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let p = pal(ui);
        egui::Panel::left("nav").exact_size(168.0).resizable(false).frame(Frame::new().fill(p.sidebar).inner_margin(Margin::symmetric(0, 14))).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.add_space(16.0);
                ui.label(RichText::new("restic Backup").strong().size(16.0));
            });
            ui.add_space(10.0);
            ui.spacing_mut().item_spacing.y = 1.0;
            for (t, name) in Tab::ALL {
                let sel = self.tab == t;
                // Ungespeicherte Änderungen auch dann zeigen, wenn ein anderer Tab offen ist
                let marked = t == Tab::Settings && self.unsaved();
                let r = nav_item(ui, name, sel, marked);
                let r = if marked { r.on_hover_text("Nicht gespeicherte Änderungen") } else { r };
                if r.clicked() && !sel {
                    self.goto(&ctx, t);
                }
            }
            ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                ui.horizontal(|ui| {
                    ui.add_space(16.0);
                    // Das X schickt die App nur in den Hintergrund; ohne Tray-Icon ist das der einzige Weg, sie zu beenden
                    if ui.add(egui::Link::new(RichText::new("Beenden").color(p.text))).on_hover_text("Programm ganz beenden. Das X des Fensters lässt es im Hintergrund weiterlaufen.").clicked() {
                        self.quit(&ctx);
                    }
                    ui.label(RichText::new(env!("CARGO_PKG_VERSION")).color(p.muted).size(12.5));
                });
                if self.busy || self.external_run.is_some() {
                    ui.horizontal(|ui| {
                        ui.add_space(16.0);
                        let backup = self.backup_running || self.external_run.is_some();
                        ui.label(RichText::new(if backup { "Backup läuft …" } else { "Arbeitet …" }).color(p.accent).size(13.0));
                    });
                }
            });
        });
    }
}

/// Ändert eine Option im Formular und, falls `persist`, auch im gespeicherten Stand. Liefert, ob zu speichern ist.
fn change_option(cfg: &mut Config, saved: &mut Config, persist: bool, change: impl Fn(&mut Config)) -> bool {
    change(cfg);
    if persist {
        change(saved);
    }
    persist
}

/// Zeigen die Einstellungen auf ein anderes Repository?
fn repo_changed(old: &Config, new: &Config) -> bool {
    (&old.host, &old.share, &old.subpath) != (&new.host, &new.share, &new.subpath)
}

/// Eintrag der Seitenleiste: aktiver Tab mit Streifen am linken Rand, `marked` mit Punkt hinter dem Namen.
fn nav_item(ui: &mut egui::Ui, name: &str, selected: bool, marked: bool) -> egui::Response {
    let p = pal(ui);
    let (rect, r) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 34.0), egui::Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, name));
    if selected || r.hovered() {
        ui.painter().rect_filled(rect, 0.0, if selected { p.bg } else { p.stripe });
    }
    if selected {
        ui.painter().rect_filled(rect.with_max_x(rect.left() + 3.0), 0.0, p.accent);
    }
    if r.has_focus() {
        ui.painter().rect_stroke(rect.shrink(1.0), 2.0, egui::Stroke::new(1.0, p.accent), egui::StrokeKind::Inside);
    }
    let text = ui.painter().text(rect.left_center() + egui::vec2(16.0, 0.0), egui::Align2::LEFT_CENTER, name, egui::FontId::proportional(14.5), p.text);
    if marked {
        ui.painter().circle_filled(text.right_center() + egui::vec2(10.0, 0.0), 3.0, p.warn);
    }
    r
}

impl Drop for App {
    fn drop(&mut self) {
        // Ordneransicht zuerst schließen: Sie liest aus dem Repository auf der Freigabe
        #[cfg(target_os = "linux")]
        drop(self.browse.take());
        // Laufenden Job abbrechen und kurz auf sein Ende warten, bevor die Freigabe getrennt wird
        if self.busy {
            self.cancel.store(true, Ordering::Relaxed);
            for _ in 0..25 {
                self.poll();
                if !self.busy {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
        }
        if !self.busy {
            let _ = job::unmount_if_ours(&self.cfg);
        }
    }
}

impl eframe::App for App {
    // `logic` läuft auch bei verstecktem Fenster (Tray): Meldungen der Threads und Tray-Menü werden hier verarbeitet
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll();
        self.poll_external_run();
        ctx.set_theme(match self.cfg.theme {
            ThemeChoice::System => egui::ThemePreference::System,
            ThemeChoice::Hell => egui::ThemePreference::Light,
            ThemeChoice::Dunkel => egui::ThemePreference::Dark,
        });
        // Hat sich das Systemdesign geändert, während ein anderes Fenster vorn war? (Windows meldet das selbst)
        #[cfg(target_os = "linux")]
        {
            let focused = ctx.input(|i| i.viewport().focused == Some(true));
            if focused && !std::mem::replace(&mut self.focused, focused) {
                let ctx = ctx.clone();
                std::thread::spawn(move || {
                    ui::detect_system_theme(&ctx);
                    ctx.request_repaint();
                });
            }
            self.focused = focused;
        }
        // Meldungen der Aufgaben wecken die Oberfläche selbst (`spawn`); der Takt ist nur ein Rückfall
        if self.busy {
            ctx.request_repaint_after(std::time::Duration::from_secs(1));
        } else {
            // Einen Zeitplan-Lauf bemerken, auch wenn das Fenster still steht oder versteckt ist
            ctx.request_repaint_after(std::time::Duration::from_secs(if self.external_run.is_some() { 1 } else { 3 }));
        }
        if self.pending_sched_status {
            self.pending_sched_status = false;
            self.load_schedule_status(ctx);
        }
        if self.pending_overview && !self.busy {
            self.pending_overview = false;
            self.load_overview(ctx);
        }
        self.check_overdue();
        self.handle_tray(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.sidebar(ui);
        egui::CentralPanel::default().frame(Frame::new().fill(pal(ui).bg).inner_margin(Margin::symmetric(24, 18))).show(ui, |ui| match self.tab {
            Tab::Backup => self.backup_tab(ui),
            Tab::Snapshots => self.snapshots_tab(ui),
            Tab::Settings => self.settings_tab(ui),
            Tab::Schedule => self.schedule_tab(ui),
            Tab::About => self.about_tab(ui),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repo_change_is_detected() {
        let old = Config::default();
        let with = |change: fn(&mut Config)| {
            let mut c = old.clone();
            change(&mut c);
            c
        };
        assert!(!repo_changed(&old, &with(|c| c.keep_daily = 99)));
        assert!(repo_changed(&old, &with(|c| c.share = "neu".into())));
        assert!(repo_changed(&old, &with(|c| c.subpath = "neu".into())));
    }

    #[test]
    fn option_keeps_other_edits_unsaved() {
        let mut saved = Config::default();
        let mut cfg = saved.clone();
        cfg.host = "neu".into();
        assert!(change_option(&mut cfg, &mut saved, true, |c| c.notify_success = true));
        assert!(saved.notify_success && saved.host.is_empty());
        assert!(cfg.notify_success && cfg.host == "neu");
        // Unlesbare Datei: der gespeicherte Stand bleibt unberührt
        assert!(!change_option(&mut cfg, &mut saved, false, |c| c.theme = ThemeChoice::Hell));
        assert_eq!(saved.theme, ThemeChoice::System);
    }
}
