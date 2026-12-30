//! GUI-Zustand (`App`), Hintergrund-Aufgaben und ihre Meldungen (`Msg`), Seitenleiste. Die Oberfläche der
//! einzelnen Tabs liegt je in einem eigenen Untermodul (`app/<name>_tab.rs`, jeweils ein `impl App`-Block).
mod about_tab;
mod backup_tab;
mod schedule_tab;
mod settings_tab;
mod setup;
mod snapshots_tab;

use crate::config::{Config, ThemeChoice};
use crate::restic::{BackupEvent, DiffEntry, Node, Snapshot};
use crate::secrets::{self, Secret};
use crate::ui::{self, Tone, pal};
use crate::versions::FileHistory;
#[cfg(unix)]
use crate::smb;
use crate::{job, schedule, update};
use eframe::egui::{self, Frame, Margin, RichText};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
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
    /// Ergebnis einer lesenden Aufgabe mit ihrer Nummer; eine überholte Antwort wird verworfen
    Read(u64, ReadMsg),
    Info(Result<String, String>),
    Restored(Result<String, String>),
    RepoInfo(Result<String, String>),
    Overview(u64, Result<job::RepoOverview, String>),
    /// Einrichtung: NAS geprüft (`true`: auch das eingetippte Passwort) bzw. Repository geprüft
    SetupNas(Result<bool, String>),
    SetupRepo(Result<job::RepoCheck, String>),
    /// Ergebnis der Update-Suche: `(Version falls neuer, manuell angestoßen)`
    Update(Result<Option<String>, String>, bool),
    /// Zustand des Zeitplans im System (Task bzw. Timer)
    SchedStatus(schedule::Status),
    /// Ergebnis von „Zeitplan prüfen“
    SchedCheck(String),
    /// Ein- bzw. Ausschalten des Zeitplans ist fertig (Statustext)
    SchedDone(String),
    /// Fortschritt der Wiederherstellung (0.0 bis 1.0)
    RestoreProgress(f32),
    /// Gespeichertes Repo-Passwort zum Anzeigen (`None`: keins gespeichert)
    RepoSecret(Result<Option<String>, String>),
}

/// Ergebnisse der lesenden Aufgaben im Tab „Wiederherstellen“ (`App::spawn_read`).
enum ReadMsg {
    Snaps(Result<Vec<Snapshot>, String>),
    /// Inhalt eines Ordners: `(Snapshot-ID, Ordner)` und seine Einträge
    Nodes((String, String), Result<Vec<Node>, String>),
    /// Treffer der Dateisuche im gewählten Snapshot
    Found(Result<Vec<Node>, String>),
    /// Dateisuche über alle Snapshots; der Wahrheitswert sagt, ob die Liste gekürzt ist
    Versions(Result<(Vec<FileHistory>, bool), String>),
    Diff(Result<Vec<DiffEntry>, String>),
    /// `restic mount` läuft (Linux); danach den Ordner dieses Snapshots öffnen (kurze ID)
    #[cfg(target_os = "linux")]
    Browse(Result<crate::restic::BrowseMount, String>, String),
}

/// Laufende lesende Aufgabe. Sie sperrt nichts: Ein Backup kann nebenher laufen, und eine neue Aufgabe löst sie ab.
struct ReadTask {
    id: u64,
    label: &'static str,
    cancel: Arc<AtomicBool>,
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
        (Tab::Snapshots, "Wiederherstellen"),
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

/// Zugang zu den Dateien: über den Zeitpunkt oder über den Dateinamen.
#[derive(PartialEq, Clone, Copy)]
enum SnapMode {
    ByTime,
    Search,
}

/// Zustand des Tabs „Wiederherstellen“.
struct SnapshotView {
    mode: SnapMode,
    /// Ergebnis der letzten Aufgabe (Wiederherstellung, Prüfung); bleibt beim Tabwechsel stehen, solange sie läuft
    status: String,
    /// Fehler oder Hinweis der letzten lesenden Aufgabe
    read_msg: String,
    /// Suchbegriff und Treffer der Suche über alle Snapshots (`None` = noch nicht gesucht)
    search_term: String,
    hits: Option<Vec<FileHistory>>,
    /// Aufgeklappte Treffer (Position in `hits`)
    open_hits: HashSet<usize>,
    snapshots: Vec<Snapshot>,
    /// Alle Quellordner der Snapshots für den Filter (einmal je Laden bestimmt statt bei jedem Frame)
    folders: Vec<String>,
    loaded: bool,
    /// Das Laden schlug fehl oder wurde abgebrochen: nicht von selbst wiederholen
    load_failed: bool,
    /// Rechner bzw. Ordner unterscheiden sich zwischen den Snapshots (nur dann lohnt die Spalte)
    many_hosts: bool,
    many_paths: bool,
    pane: SnapPane,
    compare_with: Option<String>,
    diff: Option<Vec<DiffEntry>>,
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
            mode: SnapMode::ByTime,
            status: String::new(),
            read_msg: String::new(),
            search_term: String::new(),
            hits: None,
            open_hits: HashSet::new(),
            snapshots: vec![],
            folders: vec![],
            loaded: false,
            load_failed: false,
            many_hosts: false,
            many_paths: false,
            pane: SnapPane::Files,
            compare_with: None,
            diff: None,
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
    /// Geführte Einrichtung (`None` = nicht offen)
    setup: Option<setup::Setup>,
    /// Aufgeklappter Eintrag im Verlauf
    open_run: Option<usize>,
    /// Eingaben im Tab „Einstellungen“
    form: SettingsForm,
    /// Snapshot-Liste, Dateibaum, Suche, Vergleich und Wiederherstellung (Tab „Wiederherstellen“)
    snap: SnapshotView,
    /// Diagnose und Eingaben im Tab „Zeitplan“
    sched: ScheduleDiag,
    autostart: bool,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    /// Eine Aufgabe läuft, die keine zweite neben sich verträgt (Backup, Wiederherstellung, Prüfung, Einrichten)
    busy: bool,
    /// Was diese Aufgabe tut (für die Seitenleiste)
    task: &'static str,
    /// Lesende Aufgabe im Tab „Wiederherstellen“
    reading: Option<ReadTask>,
    /// Laufende Abfrage der Repository-Größe
    overview_task: Option<(u64, Arc<AtomicBool>)>,
    /// Nummer der letzten lesenden Aufgabe
    read_id: u64,
    /// Lesende Threads, die noch laufen (auch abgelöste): Beim Beenden erst danach die Freigabe trennen
    readers: Arc<AtomicUsize>,
    /// Die laufende Aufgabe ist ein Backup (nur dann gehört der Fortschritt auf den Backup-Tab)
    backup_running: bool,
    /// Fenster hatte zuletzt den Fokus (Linux: beim Wechsel das Systemdesign neu abfragen; sonst entscheidet es, ob
    /// das Ende einer Wiederherstellung eine Desktop-Meldung braucht)
    focused: bool,
    /// Letzte Fenstergröße (Punkte) für den nächsten Start
    window: Option<[f32; 2]>,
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
    /// Nach dem Ein- oder Ausschalten des Zeitplans die Diagnose neu laden (braucht den egui-Kontext)
    pending_sched_status: bool,
    /// Nach der Einrichtung das erste Backup starten (sobald der Zeitplan steht)
    pending_backup: bool,
    /// Die Einrichtung hat „neues Repository anlegen“ eingeschaltet: nach dem ersten Backup wieder ausschalten
    init_once: bool,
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
            setup: None,
            open_run: None,
            form: SettingsForm::default(),
            snap: SnapshotView::default(),
            sched: ScheduleDiag::default(),
            autostart: crate::autostart::is_enabled(),
            tx,
            rx,
            busy: false,
            task: "",
            reading: None,
            overview_task: None,
            read_id: 0,
            readers: Arc::default(),
            backup_running: false,
            focused: false,
            window: None,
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
            pending_backup: false,
            init_once: false,
            status: String::new(),
            cancel: Arc::new(AtomicBool::new(false)),
            overdue_checked: std::time::Instant::now(),
        };
        app.reload_schedule_files();
        // Veralteten Zeitplan (nach Programm-Aktualisierung) still erneuern. Nicht mit den Standardwerten, die bei
        // einer unlesbaren Konfiguration gelten: Sie würden den eingerichteten Zeitplan ersetzen
        if app.cfg_error.is_none() {
            let (times, days, opts) = (app.cfg.schedule_times.clone(), app.cfg.schedule_days, app.sched_opts());
            let (tx, ctx) = (app.tx.clone(), ctx.clone());
            std::thread::spawn(move || {
                let _ = schedule::refresh_if_outdated(&times, &days, opts);
                // Auch der Backup-Tab warnt, wenn der Zeitplan im System nicht so läuft, wie er soll
                let _ = tx.send(Msg::SchedStatus(schedule::status()));
                ctx.request_repaint();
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
                TrayCmd::Backup if !self.busy && self.external_run.is_none() && self.saved.is_ready() => self.start_backup(ctx),
                TrayCmd::Backup => {}
                TrayCmd::Pause => self.set_pause(Some(ui::tomorrow_morning(chrono::Local::now().naive_local()))),
                TrayCmd::Resume => self.set_pause(None),
                TrayCmd::Quit => self.quit(ctx),
            }
        }
        if !self.quitting && ctx.input(|i| i.viewport().close_requested()) {
            self.store_window_size();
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

    fn store_window_size(&self) {
        if let Some([w, h]) = self.window {
            crate::config::write_window_size(w, h);
        }
    }

    fn sched_opts(&self) -> schedule::Options {
        schedule::Options { only_on_ac: self.saved.only_on_ac, wake_to_run: self.saved.wake_to_run }
    }

    /// Ist der Zeitplan eingeschaltet? Solange der Zustand im System noch nicht bekannt ist, zählt die eigene Notiz.
    fn schedule_on(&self) -> bool {
        self.sched.status.as_ref().map_or(self.sched.activated, |s| s.installed)
    }

    /// Warum geplante Backups trotz eingeschaltetem Zeitplan nicht laufen werden.
    fn schedule_problem(&self) -> Option<&'static str> {
        if !self.sched.activated && !self.schedule_on() {
            return None;
        }
        schedule_problem(self.sched.status.as_ref(), self.sched.mount_ready)
    }

    /// Dateien des Zeitplans (Protokoll, letzter Erfolg, Fehlerzähler) für die Diagnose neu lesen.
    fn reload_schedule_files(&mut self) {
        self.sched.log = crate::config::read_schedule_log(8);
        self.sched.last_success = crate::config::read_last_success();
        self.sched.activated = schedule::activated_at().is_some();
        self.sched.failures = crate::config::read_schedule_failures();
        #[cfg(unix)]
        {
            self.sched.mount_ready = smb::scheduled_mount_ready(&self.saved);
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
        let (tx, ctx, cfg) = (self.tx.clone(), ctx.clone(), self.saved.clone());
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
            crate::scheduled::warn_if_overdue(chrono::Local::now().naive_local(), &self.saved);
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
    fn spawn(&mut self, ctx: &egui::Context, label: &'static str, f: impl FnOnce(Sender<Msg>) + Send + 'static) {
        self.busy = true;
        self.task = label;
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

    /// Startet eine lesende Aufgabe, ohne die Oberfläche zu sperren; sie läuft auch neben einem Backup. Die neueste
    /// gewinnt: Eine noch laufende wird abgebrochen und ihre Antwort verworfen.
    fn spawn_read(&mut self, ctx: &egui::Context, label: &'static str, f: impl FnOnce(&AtomicBool) -> ReadMsg + Send + 'static) {
        self.cancel_read();
        self.snap.read_msg.clear();
        self.read_id += 1;
        let (id, cancel) = (self.read_id, Arc::new(AtomicBool::new(false)));
        self.reading = Some(ReadTask { id, label, cancel: cancel.clone() });
        self.run_reader(ctx, move || Msg::Read(id, f(&cancel)));
    }

    /// Thread einer lesenden Aufgabe; zählt in `readers` mit, bis er fertig ist.
    fn run_reader(&self, ctx: &egui::Context, f: impl FnOnce() -> Msg + Send + 'static) {
        let (tx, ctx, readers) = (self.tx.clone(), ctx.clone(), self.readers.clone());
        readers.fetch_add(1, Ordering::Relaxed);
        std::thread::spawn(move || {
            let _ = tx.send(f());
            readers.fetch_sub(1, Ordering::Relaxed);
            ctx.request_repaint();
        });
    }

    fn cancel_read(&mut self) {
        if let Some(t) = self.reading.take() {
            t.cancel.store(true, Ordering::Relaxed);
        }
    }

    fn cancel_overview(&mut self) {
        if let Some((_, cancel)) = self.overview_task.take() {
            cancel.store(true, Ordering::Relaxed);
            self.overview_msg.clear();
        }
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
            self.snapshots_changed();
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
                    self.snapshots_changed();
                    if r.is_ok() && std::mem::take(&mut self.init_once) {
                        // Das Repository gibt es jetzt. Wäre der Ordner später einmal weg, soll ein Backup das melden,
                        // statt still von vorn zu beginnen
                        self.set_option(|c| c.allow_init = false);
                    }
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
                Msg::Read(id, m) => {
                    if self.reading.as_ref().is_some_and(|t| t.id == id) {
                        self.reading = None;
                        self.apply_read(m);
                    } else {
                        // Überholt. Eine Ordneransicht auszuhängen kann dauern, daher nicht im Zeichen-Thread
                        #[cfg(target_os = "linux")]
                        if let ReadMsg::Browse(Ok(m), _) = m {
                            std::thread::spawn(move || drop(m));
                        }
                    }
                }
                Msg::RepoInfo(r) => {
                    self.busy = false;
                    self.form.repo_msg = r.unwrap_or_else(|e| format!("FEHLER: {e}"));
                }
                Msg::RepoSecret(r) => match r {
                    Ok(Some(pw)) => self.form.shown_repo_pw = Some(pw),
                    Ok(None) => self.form.repo_msg = "Warnung: Es ist noch kein Repository-Passwort gespeichert.".into(),
                    Err(e) => self.form.repo_msg = format!("FEHLER: Schlüsselbund nicht lesbar: {e}"),
                },
                Msg::Overview(id, r) => {
                    if self.overview_task.as_ref().is_some_and(|(i, _)| *i == id) {
                        self.overview_task = None;
                        match r {
                            Ok(o) => {
                                self.overview = Some(o);
                                self.overview_msg.clear();
                            }
                            Err(e) => self.overview_msg = format!("FEHLER: {e}"),
                        }
                    }
                }
                Msg::SetupNas(r) => {
                    self.busy = false;
                    self.setup_nas_done(r);
                }
                Msg::SetupRepo(r) => {
                    self.busy = false;
                    self.setup_repo_done(r);
                }
                Msg::Info(r) => {
                    self.busy = false;
                    self.last_check = crate::config::read_last_check();
                    self.snap.status = match r {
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
                    // Eine große Wiederherstellung dauert: Wer inzwischen woanders arbeitet, soll das Ende mitbekommen
                    if !self.focused && !(r.is_err() && self.cancel.load(Ordering::Relaxed)) {
                        crate::notify::restore_finished(r.as_ref().err().map(String::as_str));
                    }
                    match r {
                        // Leeres Ziel: am Originalort wiederhergestellt (kein einzelner Ordner zum Öffnen)
                        Ok(target) if target.is_empty() => self.snap.status = "Wiederherstellung am Originalort abgeschlossen.".into(),
                        Ok(target) => {
                            self.snap.status = format!("Wiederherstellung nach {target} abgeschlossen.");
                            self.snap.restored_to = Some(target);
                        }
                        Err(e) => self.snap.status = self.error_text(e),
                    }
                }
            }
        }
    }

    /// Die Snapshot-Liste ist veraltet (nach einem Backup) und wird beim nächsten Zeichnen des Tabs neu geladen.
    fn snapshots_changed(&mut self) {
        self.snap.loaded = false;
        self.snap.load_failed = false;
    }

    fn apply_read(&mut self, m: ReadMsg) {
        let fail = |e: String| format!("FEHLER: {e}");
        match m {
            ReadMsg::Snaps(Ok(mut s)) => {
                s.reverse();
                let folders: std::collections::BTreeSet<&String> = s.iter().flat_map(|s| &s.paths).collect();
                self.snap.folders = folders.into_iter().cloned().collect();
                self.snap.many_hosts = s.windows(2).any(|w| w[0].hostname != w[1].hostname);
                self.snap.many_paths = s.windows(2).any(|w| w[0].paths != w[1].paths);
                if self.snap.folder.as_ref().is_some_and(|f| !self.snap.folders.contains(f)) {
                    self.snap.folder = None;
                }
                // Der gewählte Snapshot kann beim Aufräumen entfernt worden sein
                if self.snap.selected.as_ref().is_some_and(|id| !s.iter().any(|s| s.id == *id)) {
                    self.snap.selected = None;
                    self.snap.confirm_restore = None;
                }
                self.snap.snapshots = s;
                self.snap.loaded = true;
            }
            ReadMsg::Snaps(Err(e)) => {
                self.snap.load_failed = true;
                self.snap.read_msg = fail(e);
            }
            ReadMsg::Nodes(key, Ok(n)) => {
                self.snap.nodes = Arc::new(n);
                self.snap.node_cache.insert(key, self.snap.nodes.clone());
            }
            ReadMsg::Found(Ok(n)) => {
                if n.len() >= FIND_LIMIT {
                    self.snap.read_msg = format!("Warnung: Mehr als {FIND_LIMIT} Treffer, bitte den Suchbegriff genauer fassen.");
                }
                self.snap.found = Some(n);
            }
            ReadMsg::Versions(Ok((hits, cut))) => {
                if cut {
                    self.snap.read_msg = format!("Warnung: Mehr als {FIND_LIMIT} Dateien gefunden, bitte den Suchbegriff genauer fassen.");
                }
                self.snap.open_hits.clear();
                // Bei einem einzigen Treffer gleich die Versionen zeigen
                if hits.len() == 1 {
                    self.snap.open_hits.insert(0);
                }
                self.snap.hits = Some(hits);
            }
            ReadMsg::Diff(Ok(d)) => self.snap.diff = Some(d),
            ReadMsg::Nodes(_, Err(e)) | ReadMsg::Found(Err(e)) | ReadMsg::Versions(Err(e)) | ReadMsg::Diff(Err(e)) => self.snap.read_msg = fail(e),
            #[cfg(target_os = "linux")]
            ReadMsg::Browse(r, short_id) => match r {
                Ok(m) => {
                    update::open_url(&m.path.join("ids").join(short_id).to_string_lossy());
                    self.browse = Some(m);
                }
                Err(e) => self.snap.read_msg = fail(e),
            },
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

    /// Schreibt `new` als gespeicherten Stand; danach ist die Datei wieder gültig.
    fn store(&mut self, new: Config) -> anyhow::Result<()> {
        new.validate()?;
        new.save()?;
        // Anderes Repository: Snapshots und Größe des bisherigen nicht weiter anzeigen
        if repo_changed(&self.saved, &new) {
            self.cancel_read();
            self.cancel_overview();
            self.snap = SnapshotView { restore_target: std::mem::take(&mut self.snap.restore_target), ..Default::default() };
            self.overview = None;
            self.overview_msg.clear();
            // Die Ordneransicht hielte die alte Freigabe belegt; Aushängen kann dauern, daher nicht im Zeichen-Thread
            #[cfg(target_os = "linux")]
            if let Some(m) = self.browse.take() {
                std::thread::spawn(move || drop(m));
            }
        }
        self.saved = new;
        self.cfg_error = None;
        self.reload_schedule_files();
        Ok(())
    }

    /// Speichert die Einstellungen samt eingetippter Passwörter. Offene Änderungen am Zeitplan bleiben offen, sie haben
    /// im Tab „Zeitplan“ ihr eigenes „Übernehmen“.
    fn save_settings(&mut self) -> anyhow::Result<()> {
        for s in [&mut self.cfg.host, &mut self.cfg.share, &mut self.cfg.smb_user] {
            *s = s.trim().to_string();
        }
        // War die Datei unlesbar, gibt es keinen gespeicherten Zeitplan, der zu schützen wäre
        let new = if self.cfg_error.is_some() { self.cfg.clone() } else { self.cfg.with_schedule_of(&self.saved) };
        self.store(new)?;
        if !self.form.smb_pw.is_empty() {
            secrets::set(Secret::Smb, &self.form.smb_pw)?;
            self.form.smb_pw.clear();
        }
        if !self.form.repo_pw.is_empty() {
            secrets::set(Secret::Repo, &self.form.repo_pw)?;
            self.form.repo_pw.clear();
        }
        // Vielleicht scheiterte das Laden nur am Passwort
        self.snap.load_failed = false;
        Ok(())
    }

    /// Speichert nur den Zeitplan; offene Änderungen in den Einstellungen bleiben offen.
    fn save_schedule(&mut self) -> anyhow::Result<()> {
        if self.cfg_error.is_some() {
            anyhow::bail!("Die Einstellungsdatei ist nicht lesbar. Zuerst unter „Einstellungen“ speichern.");
        }
        self.store(self.saved.with_schedule_of(&self.cfg))
    }

    /// Gibt es Eingaben in den Einstellungen, die noch nicht gespeichert sind?
    fn unsaved_settings(&self) -> bool {
        !self.cfg.same_settings(&self.saved) || !self.form.smb_pw.is_empty() || !self.form.repo_pw.is_empty()
    }

    fn unsaved_schedule(&self) -> bool {
        !self.cfg.same_schedule(&self.saved)
    }

    /// Speichert den Zeitplan und richtet ihn im System ein. Das Einrichten selbst (PowerShell bzw. systemctl) läuft im
    /// Hintergrund, damit das Fenster nicht einfriert; `Msg::SchedDone` bringt den Statustext und lädt die Diagnose neu.
    fn install_schedule(&mut self, ctx: &egui::Context) -> anyhow::Result<()> {
        self.save_schedule()?;
        let (cfg, opts, summary) = (self.saved.clone(), self.sched_opts(), schedule_summary(&self.saved));
        self.status = "Richte Zeitplan ein …".into();
        self.spawn(ctx, "Richtet Zeitplan ein …", move |tx| {
            let msg = match schedule::install(&cfg.schedule_times, &cfg.schedule_days, opts) {
                Ok(()) => format!("Zeitplan aktiv: {summary}."),
                Err(e) => format!("FEHLER: {e:#}"),
            };
            // Geplante Läufe können keinen Passwort-Dialog bestätigen: das Einbinden gleich mit einrichten
            #[cfg(unix)]
            let msg = match smb::setup_fstab(&cfg) {
                Err(e) if !msg.starts_with("FEHLER") => format!("Warnung: Zeitplan aktiv, aber die Freigabe lässt sich noch nicht ohne Rückfrage einbinden ({e:#})."),
                _ => msg,
            };
            let _ = tx.send(Msg::SchedDone(msg));
        });
        Ok(())
    }

    fn remove_schedule(&mut self, ctx: &egui::Context) {
        self.status = "Schalte Zeitplan aus …".into();
        self.spawn(ctx, "Schaltet Zeitplan aus …", move |tx| {
            let msg = match schedule::remove() {
                Ok(()) => "Zeitplan ausgeschaltet. Backups laufen nur noch von Hand.".to_string(),
                Err(e) => format!("FEHLER: {e:#}"),
            };
            let _ = tx.send(Msg::SchedDone(msg));
        });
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
        // Das Ergebnis einer Wiederherstellung soll noch dastehen, wenn man erst danach zurückkommt
        if self.tab == Tab::Snapshots && !self.busy {
            self.snap.status.clear();
            self.snap.restored_to = None;
        }
        self.tab = tab;
        self.status.clear();
        self.form.repo_msg.clear();
        self.form.shown_repo_pw = None;
        if tab == Tab::Snapshots {
            // Lädt beim Zeichnen des Tabs; ein früherer Fehlschlag darf es noch einmal versuchen
            self.snap.load_failed = false;
        }
        if tab == Tab::Schedule {
            self.sched.check.clear();
            self.load_schedule_status(ctx);
        }
    }

    fn load_snapshots(&mut self, ctx: &egui::Context) {
        let cfg = self.saved.clone();
        self.snap.load_failed = false;
        self.spawn_read(ctx, "Lade Sicherungsstände …", move |cancel| ReadMsg::Snaps(job::open(&cfg).and_then(|r| r.snapshots_cancellable(cancel)).map_err(|e| format!("{e:#}"))));
    }

    fn load_overview(&mut self, ctx: &egui::Context) {
        self.cancel_overview();
        self.overview_msg = "Lade Repository-Daten …".into();
        self.read_id += 1;
        // Eigene Aufgabe: `stats` liest über SMB den ganzen Index und soll das Blättern in Dateien nicht aufhalten
        let (id, cfg, cancel) = (self.read_id, self.saved.clone(), Arc::new(AtomicBool::new(false)));
        self.overview_task = Some((id, cancel.clone()));
        self.run_reader(ctx, move || Msg::Overview(id, job::repo_overview(&cfg, &cancel).map_err(|e| format!("{e:#}"))));
    }

    fn start_backup(&mut self, ctx: &egui::Context) {
        self.progress = 0.0;
        self.progress_scanned = false;
        self.progress_text.clear();
        self.log.clear();
        // Es gilt der gespeicherte Stand, wie im Zeitplan: halbfertige Eingaben sollen kein Backup beeinflussen
        if let Err(e) = self.saved.validate() {
            self.log.push(format!("FEHLER: {e:#}"));
            return;
        }
        let cfg = self.saved.clone();
        self.cancel.store(false, Ordering::Relaxed);
        let cancel = self.cancel.clone();
        self.spawn(ctx, "Backup läuft …", move |tx| {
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

    /// Strg+S speichert den offenen Tab, F5 lädt ihn neu.
    fn shortcuts(&mut self, ctx: &egui::Context) {
        let save = ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::S));
        let reload = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::F5));
        match self.tab {
            Tab::Settings if save && !self.busy && (self.unsaved_settings() || self.cfg_error.is_some()) => self.save_clicked(),
            Tab::Schedule if save && !self.busy && self.unsaved_schedule() => self.apply_schedule(ctx),
            Tab::Schedule if reload => self.load_schedule_status(ctx),
            Tab::Snapshots if reload && self.saved.is_ready() => self.load_snapshots(ctx),
            Tab::Backup if reload && self.saved.is_ready() && self.setup.is_none() => self.load_overview(ctx),
            _ => {}
        }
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
                let marked = (t == Tab::Settings && self.unsaved_settings()) || (t == Tab::Schedule && self.unsaved_schedule());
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
                        let text = match self.task_progress {
                            _ if !self.busy => "Backup läuft …".to_string(),
                            Some(done) => format!("{} {:.0} %", self.task, done * 100.0),
                            None => self.task.to_string(),
                        };
                        ui.label(RichText::new(text).color(p.accent).size(13.0));
                    });
                }
            });
        });
    }
}

/// Kurztext zum Zeitplan, z. B. „täglich 02:00“ oder „2× an 5 Tagen“.
fn schedule_summary(cfg: &Config) -> String {
    let n = cfg.schedule_times.len();
    let days = cfg.schedule_days.iter().filter(|d| **d).count();
    match (n, days) {
        (0, _) | (_, 0) => "aus".into(),
        (1, 7) => format!("täglich {}", cfg.schedule_times[0]),
        (n, 7) => format!("{n}× täglich"),
        (n, d) => format!("{n}× an {d} Tagen"),
    }
}

/// Warum ein eingeschalteter Zeitplan nicht sichern wird. `status`: Zustand im System, sobald er bekannt ist.
fn schedule_problem(status: Option<&schedule::Status>, mount_ready: bool) -> Option<&'static str> {
    match status {
        Some(s) if !s.installed => Some("Der Zeitplan fehlt im System, geplante Backups laufen nicht. Schalte ihn aus und wieder ein."),
        Some(s) if !s.active => Some("Der Zeitplan ist im System deaktiviert, geplante Backups laufen nicht."),
        Some(s) if !s.exe_exists => Some("Der Zeitplan startet eine Programmdatei, die es nicht mehr gibt. Geplante Backups laufen nicht."),
        _ if !mount_ready => Some("Geplante Backups können die Freigabe nicht ohne Passwort-Abfrage einbinden und werden scheitern."),
        _ => None,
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
        // Laufende Aufgaben abbrechen und kurz auf ihr Ende warten, bevor die Freigabe getrennt wird
        self.store_window_size();
        self.cancel_read();
        self.cancel_overview();
        if self.busy {
            self.cancel.store(true, Ordering::Relaxed);
        }
        for _ in 0..25 {
            self.poll();
            if !self.busy && self.readers.load(Ordering::Relaxed) == 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        if !self.busy {
            let _ = job::unmount_if_ours(&self.saved);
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
        let focused = ctx.input(|i| i.viewport().focused == Some(true));
        // Hat sich das Systemdesign geändert, während ein anderes Fenster vorn war? (Windows meldet das selbst)
        #[cfg(target_os = "linux")]
        if focused && !self.focused {
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                ui::detect_system_theme(&ctx);
                ctx.request_repaint();
            });
        }
        self.focused = focused;
        // Größe merken, aber nicht die eines maximierten oder minimierten Fensters
        // (`viewport_rect` statt `inner_rect`: Wayland verrät die Fensterposition nicht, dort fehlt `inner_rect`)
        let size = ctx.input(|i| Some(i.viewport_rect().size()).filter(|s| s.x > 0.0 && s.y > 0.0 && i.viewport().maximized != Some(true) && i.viewport().minimized != Some(true)));
        if let Some(s) = size {
            let zoom = ctx.zoom_factor();
            self.window = Some([s.x * zoom, s.y * zoom]);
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
        if self.pending_backup && !self.busy {
            self.pending_backup = false;
            self.start_backup(ctx);
        }
        if self.pending_overview && !self.busy {
            self.pending_overview = false;
            self.load_overview(ctx);
        }
        self.check_overdue();
        self.handle_tray(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.shortcuts(ui.ctx());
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

    #[test]
    fn schedule_problems_are_named() {
        let ok = schedule::Status { installed: true, active: true, exe_exists: true, ..Default::default() };
        assert_eq!(schedule_problem(Some(&ok), true), None);
        assert_eq!(schedule_problem(None, true), None);
        assert!(schedule_problem(Some(&ok), false).unwrap().contains("einbinden"));
        assert!(schedule_problem(Some(&schedule::Status { active: false, ..ok.clone() }), true).unwrap().contains("deaktiviert"));
        assert!(schedule_problem(Some(&schedule::Status { exe_exists: false, ..ok }), true).unwrap().contains("Programmdatei"));
        assert!(schedule_problem(Some(&schedule::Status::default()), true).unwrap().contains("fehlt"));
    }
}
