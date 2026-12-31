use super::*;
use std::collections::HashMap;

/// Höchstzahl gemerkter Ordner; danach beginnt der Speicher von vorn.
const NODE_CACHE_MAX: usize = 200;

/// Schon geladene Ordner je `(Snapshot-ID, Ordner)`.
#[derive(Default)]
pub(super) struct NodeCache(HashMap<(String, String), Arc<Vec<Node>>>);

impl NodeCache {
    pub(super) fn get(&self, key: &(String, String)) -> Option<Arc<Vec<Node>>> {
        self.0.get(key).cloned()
    }

    pub(super) fn insert(&mut self, key: (String, String), nodes: Arc<Vec<Node>>) {
        if self.0.len() >= NODE_CACHE_MAX {
            self.0.clear();
        }
        self.0.insert(key, nodes);
    }
}

/// Zeile der Snapshot-Liste: Überschrift eines Zeitraums oder ein Snapshot (Position in der Liste).
#[derive(Debug, PartialEq)]
enum ListRow {
    Heading(String),
    Snapshot(usize),
}

/// Sichtbare Snapshots (neueste zuerst) mit einer Überschrift je Zeitraum.
fn list_rows(visible: &[usize], group: impl Fn(usize) -> String) -> Vec<ListRow> {
    let mut rows = Vec::with_capacity(visible.len() + 8);
    let mut last = String::new();
    for &i in visible {
        let g = group(i);
        if g != last {
            rows.push(ListRow::Heading(g.clone()));
            last = g;
        }
        rows.push(ListRow::Snapshot(i));
    }
    rows
}

/// Zeilen der Suchtreffer: je Datei eine, darunter ihre Versionen, wenn sie aufgeklappt ist.
fn hit_rows(hits: &[FileHistory], open: &HashSet<usize>) -> Vec<(usize, Option<usize>)> {
    hits.iter().enumerate().flat_map(|(i, f)| std::iter::once((i, None)).chain((0..if open.contains(&i) { f.versions.len() } else { 0 }).map(move |v| (i, Some(v))))).collect()
}

/// Übergeordneter Ordner eines Snapshot-Pfads.
fn parent_dir(path: &str) -> String {
    match path.trim_end_matches('/').rsplit_once('/') {
        Some((p, _)) if !p.is_empty() => p.to_string(),
        _ => "/".into(),
    }
}

/// Größe einer Datei bzw. „Ordner“.
fn size_text(dir: bool, size: u64) -> String {
    if dir { "Ordner".into() } else { ui::human_bytes(size) }
}

const RESTORE_WAIT: &str = "Geht, sobald die laufende Aufgabe fertig ist.";

impl App {
    pub(super) fn snapshots_tab(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        ui.horizontal(|ui| {
            ui.heading("Wiederherstellen");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_enabled_ui(!self.busy && self.saved.is_ready(), |ui| {
                    ui.menu_button("Wartung", |ui| self.maintenance_menu(ui, &ctx));
                });
                if ui.add_enabled(self.saved.is_ready(), egui::Button::new("Neu laden")).on_hover_text("F5").clicked() {
                    self.load_snapshots(&ctx);
                }
            });
        });
        if !self.saved.is_ready() {
            ui.label("Hier stehen die gesicherten Stände, sobald ein Backup eingerichtet ist.");
            if ui.add(ui::primary("Zur Einrichtung")).clicked() {
                self.goto(&ctx, Tab::Backup);
            }
            return;
        }
        // Auch nach einem Backup, das bei offenem Tab zu Ende ging
        if !self.snap.loaded && !self.snap.load_failed && self.reading.is_none() {
            self.load_snapshots(&ctx);
        }
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.snap.mode, SnapMode::ByTime, "Nach Zeitpunkt");
            ui.selectable_value(&mut self.snap.mode, SnapMode::Search, "Datei suchen");
        });
        self.task_line(ui);
        if self.snap.confirm_unlock {
            ui::notice(ui, Tone::Warn, |ui| {
                ui.label("Wirklich alle Sperren entfernen? Das betrifft auch ein gerade laufendes Backup, z. B. von einem anderen Rechner. Nur nutzen, wenn sicher nichts läuft.");
                ui.horizontal(|ui| {
                    if ui.add_enabled(!self.busy, egui::Button::new("Alle entfernen")).clicked() {
                        self.snap.confirm_unlock = false;
                        self.unlock(&ctx, true);
                    }
                    if ui.button("Nicht entfernen").clicked() {
                        self.snap.confirm_unlock = false;
                    }
                });
            });
        }
        if self.snap.mode == SnapMode::Search {
            return self.search_view(ui, &ctx);
        }
        let Some(id) = self.snap.selected.clone() else {
            self.snapshot_list(ui, &ctx);
            if !self.snap.snapshots.is_empty() {
                ui::hint(ui, "Wähle einen Sicherungsstand, um seine Dateien anzusehen oder wiederherzustellen.");
            }
            return;
        };
        self.selected_bar(ui, &ctx, &id);
        ui::rule(ui);
        match self.snap.pane {
            SnapPane::Files => self.files_pane(ui, &ctx, &id),
            SnapPane::Compare => {
                self.pane_switch(ui);
                self.compare_pane(ui, &ctx, &id);
            }
        }
    }

    /// „Im Dateimanager öffnen“: Snapshots per `restic mount` als Ordner (Linux, FUSE). Der Ordner liegt im
    /// Datenverzeichnis, das nie gesichert wird; er bleibt eingehängt, bis „Ordneransicht schließen“ oder die App endet.
    #[cfg(target_os = "linux")]
    fn browse_buttons(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, id: &str) {
        let short_id = self.snap.snapshots.iter().find(|s| s.id == id).map(|s| s.short_id.clone()).filter(|s| !s.is_empty()).unwrap_or_else(|| id.chars().take(8).collect());
        if let Some(path) = self.browse.as_ref().map(|m| m.path.clone()) {
            if ui.button("Ordneransicht schließen").on_hover_text("Trennt die Ordneransicht wieder").clicked()
                && let Some(m) = self.browse.take()
            {
                // Aushängen kann ein paar Sekunden dauern: nicht im Zeichen-Thread
                std::thread::spawn(move || drop(m));
            }
            if ui.button("Im Dateimanager öffnen").clicked() {
                update::open_url(&path.join("ids").join(&short_id).to_string_lossy());
            }
        } else if ui.add_enabled(self.reading.is_none(), egui::Button::new("Im Dateimanager öffnen")).on_hover_text("Zeigt die Sicherungsstände als Ordner (restic mount, braucht FUSE)").clicked() {
            let cfg = self.saved.clone();
            self.spawn_read(ctx, "Öffne Ordneransicht …", move |_| {
                let r = crate::config::data_dir().and_then(|d| job::open(&cfg)?.mount_browse(&d.join("browse")));
                ReadMsg::Browse(r.map_err(|e| format!("{e:#}")), short_id)
            });
        }
    }

    /// Status der letzten bzw. laufenden Aufgabe mit Fortschritt und „Abbrechen“, darunter dasselbe fürs Lesen.
    fn task_line(&mut self, ui: &mut egui::Ui) {
        if !self.snap.status.is_empty() || (self.busy && self.cancellable) {
            ui.horizontal_wrapped(|ui| {
                ui::status(ui, &self.snap.status);
                // Wiederherstellung und Prüfung lassen sich abbrechen
                if self.busy && self.cancellable {
                    if let Some(p) = self.task_progress {
                        ui.add(ui::progress(p, 160.0));
                    }
                    if ui.add_enabled(!self.cancel.load(Ordering::Relaxed), egui::Button::new("Abbrechen")).clicked() {
                        self.cancel.store(true, Ordering::Relaxed);
                    }
                }
                if let Some(path) = &self.snap.restored_to && ui.link("Ordner öffnen").on_hover_text(path).clicked() {
                    update::open_url(path);
                }
            });
        }
        let Some(label) = self.reading.as_ref().map(|t| t.label) else {
            ui::status(ui, &self.snap.read_msg);
            return;
        };
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(RichText::new(label).color(pal(ui).muted));
            if ui.small_button("Abbrechen").clicked() {
                self.cancel_read();
                // Sonst finge das Laden der Liste gleich von vorn an
                self.snap.load_failed = !self.snap.loaded;
                self.snap.read_msg = "Abgebrochen.".into();
            }
        });
    }

    /// Suche nach einer Datei über alle Sicherungsstände: je Datei eine Zeile, aufgeklappt mit allen Versionen.
    fn search_view(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let mut restore = None;
        let mut show = None;
        let mut toggle = None;
        if self.snap.hits.as_ref().is_some_and(|h| !h.is_empty()) {
            let frame = Frame::new().fill(pal(ui).bg).inner_margin(Margin { left: 0, right: 0, top: 8, bottom: 0 });
            egui::Panel::bottom("search_restore_bar").frame(frame).show(ui, |ui| self.restore_bar(ui, ctx));
        }
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut self.snap.search_term).hint_text("Dateiname, z. B. rechnung oder *.pdf").desired_width(300.0));
            let ok = crate::restic::find_term_ok(&self.snap.search_term);
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if ui.add_enabled(ok, ui::primary("Suchen")).on_disabled_hover_text("Mindestens zwei Zeichen eingeben.").clicked() || (enter && ok) {
                self.start_search(ctx);
            }
        });
        let Some(hits) = &self.snap.hits else {
            ui::hint(ui, "Findet Dateien und Ordner in allen Sicherungsständen und zeigt jede gesicherte Version. Ein Teil des Namens genügt.");
            return;
        };
        if hits.is_empty() {
            ui::hint(ui, "Nichts gefunden. Gesucht wird im Datei- oder Ordnernamen, nicht im Inhalt.");
            return;
        }
        const ROW: f32 = 30.0;
        let rows = hit_rows(hits, &self.snap.open_hits);
        let busy = self.busy;
        ui.spacing_mut().item_spacing.y = 0.0;
        egui::ScrollArea::vertical().id_salt("hits").auto_shrink([false, false]).min_scrolled_height(0.0).show_rows(ui, ROW, rows.len(), |ui, range| {
            for (i, v) in rows[range].iter().copied() {
                let f = &hits[i];
                let restore_button = |ui: &mut egui::Ui| ui.add_enabled(!busy, egui::Button::new(RichText::new("Wiederherstellen").size(13.0)).min_size(egui::vec2(0.0, 22.0)).small()).on_disabled_hover_text(RESTORE_WAIT).clicked();
                match v {
                    None => {
                        let open = self.snap.open_hits.contains(&i);
                        let r = ui::row(ui, ROW, 0, open, true, &f.path, |ui| {
                            let p = pal(ui);
                            let host_w = if self.snap.many_hosts { 100.0 } else { 0.0 };
                            let gap = ui.spacing().item_spacing.x;
                            let name_w = (ui.available_width() - 200.0 - host_w - 3.0 * gap).max(80.0);
                            let name = format!("{} {}{}", if open { "▾" } else { "▸" }, f.path, if f.dir { "/" } else { "" });
                            ui::cell(ui, name_w, RichText::new(name).color(if f.dir { p.accent } else { p.text }));
                            if host_w > 0.0 {
                                ui::cell(ui, host_w, RichText::new(&f.host).color(p.muted).size(13.0));
                            }
                            let n = match (f.versions.len(), f.dir) {
                                (1, true) => "1 Stand".to_string(),
                                (n, true) => format!("{n} Stände"),
                                (1, false) => "1 Version".to_string(),
                                (n, false) => format!("{n} Versionen"),
                            };
                            ui::cell(ui, 200.0, RichText::new(format!("{n}, {}", ui::short_time(&f.versions[0].saved))).color(p.muted).size(13.0));
                        });
                        if r.clicked() {
                            toggle = Some(i);
                        }
                    }
                    Some(v) => {
                        let ver = &f.versions[v];
                        ui::row(ui, ROW, 1, false, false, &ver.saved, |ui| {
                            let p = pal(ui);
                            ui.add_space(18.0);
                            let w = (ui.available_width() - 80.0 - 215.0 - 2.0 * ui.spacing().item_spacing.x).max(80.0);
                            let changed = if ver.mtime.is_empty() { "Änderungsdatum unbekannt".to_string() } else { format!("Geändert {}", ui::short_time(&ver.mtime)) };
                            // Bei Ordnern sagt das Änderungsdatum wenig, dort zählt der Zeitpunkt der Sicherung
                            let saved = format!("gesichert {}", ui::short_time(&ver.saved));
                            let text = if f.dir {
                                format!("Gesichert {}", ui::short_time(&ver.saved))
                            } else if w < 360.0 {
                                changed
                            } else {
                                format!("{changed}, {saved}")
                            };
                            ui::cell(ui, w, RichText::new(text));
                            ui::cell(ui, 80.0, RichText::new(size_text(f.dir, ver.size)).color(p.muted).size(13.0));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if restore_button(ui) {
                                    restore = Some((ver.snapshot.clone(), f.path.clone()));
                                }
                                if ui.add(egui::Button::new(RichText::new("Anzeigen").size(13.0)).min_size(egui::vec2(0.0, 22.0)).small()).on_hover_text("Öffnet den Ordner in diesem Sicherungsstand").clicked() {
                                    show = Some((ver.snapshot.clone(), parent_dir(&f.path)));
                                }
                            });
                        });
                    }
                }
            }
        });
        if let Some(i) = toggle && !self.snap.open_hits.remove(&i) {
            self.snap.open_hits.insert(i);
        }
        if let Some((id, dir)) = show {
            self.snap.mode = SnapMode::ByTime;
            self.snap.pane = SnapPane::Files;
            self.select_snapshot(ctx, id, dir);
        }
        if let Some((id, path)) = restore {
            self.request_restore(ctx, id, Some(path));
        }
    }

    fn start_search(&mut self, ctx: &egui::Context) {
        let (cfg, term, known) = (self.saved.clone(), self.snap.search_term.clone(), self.snap.snapshots.clone());
        self.snap.hits = None;
        self.spawn_read(ctx, "Suche in allen Sicherungsständen …", move |cancel| {
            let r = job::open(&cfg).and_then(|r| {
                let groups = r.find_all(&term, cancel)?;
                // Die Liste im Fenster kann fehlen oder veraltet sein; ohne sie kennt die Suche keine Zeitpunkte
                let snaps = if groups.iter().all(|g| known.iter().any(|s| s.id == g.snapshot)) { known } else { r.snapshots_cancellable(cancel)? };
                Ok(crate::versions::group_versions(groups, &snaps, FIND_LIMIT))
            });
            ReadMsg::Versions(r.map_err(|e| format!("{e:#}")))
        });
    }

    fn select_snapshot(&mut self, ctx: &egui::Context, id: String, dir: String) {
        self.snap.selected = Some(id);
        self.snap.compare_with = None;
        self.snap.diff = None;
        self.snap.dir = dir;
        self.snap.found = None;
        self.snap.confirm_restore = None;
        self.load_dir(ctx);
    }

    /// Wiederherstellen anstoßen: am Originalort erst nach der Rückfrage in `restore_bar`, sonst fehlt höchstens das Ziel.
    fn request_restore(&mut self, ctx: &egui::Context, id: String, include: Option<String>) {
        if self.snap.restore_in_place {
            self.snap.confirm_restore = Some((id, include));
        } else if !self.snap.restore_target.trim().is_empty() || self.pick_target() {
            self.restore(ctx, id, include);
        }
    }

    fn maintenance_menu(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        if ui.button("Repository prüfen").on_hover_text("restic check").clicked() {
            let cfg = self.saved.clone();
            self.snap.status = "Prüfe Repository …".into();
            let cancel = self.cancel.clone();
            self.spawn(ctx, "Prüft Repository …", move |tx| {
                let r = job::open(&cfg).and_then(|r| r.check(&cancel));
                // Eine abgebrochene Prüfung ist kein Ergebnis
                if !cancel.load(Ordering::Relaxed) {
                    crate::config::write_last_check(r.is_ok());
                }
                let _ = tx.send(Msg::Info(r.map(|_| "Repository ist in Ordnung.".to_string()).map_err(|e| format!("{e:#}"))));
            });
            self.cancellable = true;
        }
        if ui.button("Probe-Wiederherstellung").on_hover_text("Stellt einige zufällige Dateien des neuesten Sicherungsstands in einen Prüfordner wieder her, prüft sie und löscht sie wieder").clicked() {
            let cfg = self.saved.clone();
            self.snap.status = "Probe-Wiederherstellung läuft …".into();
            let cancel = self.cancel.clone();
            self.spawn(ctx, "Probe-Wiederherstellung …", move |tx| {
                let r = job::open(&cfg).and_then(|r| job::sample_restore(&r, &job::backup_host(&cfg), &cancel));
                let _ = tx.send(Msg::Info(r.map_err(|e| format!("{e:#}"))));
            });
            self.cancellable = true;
        }
        if ui.button("Veraltete Sperren entfernen").on_hover_text("restic unlock").clicked() {
            self.unlock(ctx, false);
        }
        if ui.button("Alle Sperren entfernen …").on_hover_text("restic unlock --remove-all, mit Rückfrage").clicked() {
            self.snap.confirm_unlock = true;
        }
    }

    fn unlock(&mut self, ctx: &egui::Context, all: bool) {
        let cfg = self.saved.clone();
        self.snap.status = "Entferne Sperren …".into();
        self.spawn(ctx, "Entfernt Sperren …", move |tx| {
            let _ = tx.send(Msg::Info(job::unlock_repo(&cfg, all).map_err(|e| format!("{e:#}"))));
        });
    }

    /// Filter und Liste der Snapshots nach Zeiträumen; ein Klick auf eine Zeile wählt den Snapshot.
    fn snapshot_list(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let now = crate::clock::ZonedDateTime::now();
        ui.horizontal_wrapped(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.snap.filter).hint_text("Datum, Rechner, Pfad").desired_width(170.0));
            egui::ComboBox::from_id_salt("snap_folder").selected_text(self.snap.folder.clone().unwrap_or_else(|| "Alle Ordner".into())).width(150.0).truncate().show_ui(ui, |ui| {
                ui.selectable_value(&mut self.snap.folder, None, "Alle Ordner");
                for f in &self.snap.folders {
                    ui.selectable_value(&mut self.snap.folder, Some(f.clone()), f);
                }
            });
            let range_name = ui::SnapRange::ALL.iter().find(|(r, _)| *r == self.snap.range).map_or("", |(_, n)| n);
            egui::ComboBox::from_id_salt("snap_range").selected_text(range_name).width(130.0).show_ui(ui, |ui| {
                for (r, name) in ui::SnapRange::ALL {
                    ui.selectable_value(&mut self.snap.range, r, name);
                }
            });
        });
        // Einmal je Frame filtern
        let visible: Vec<usize> = (0..self.snap.snapshots.len()).filter(|&i| ui::snapshot_matches(&self.snap.snapshots[i], &self.snap.filter, self.snap.folder.as_deref(), self.snap.range, &now)).collect();
        let total = self.snap.snapshots.len();
        let mut to_select = None;
        if total == 0 {
            // Nur „keine“ behaupten, wenn die Liste wirklich geladen ist
            if self.snap.loaded {
                ui::hint(ui, "Noch keine Sicherungsstände. Nach dem ersten Backup erscheinen sie hier.");
            } else if self.snap.load_failed {
                ui::hint(ui, "Die Sicherungsstände konnten nicht geladen werden. „Neu laden“ versucht es noch einmal.");
            }
        } else if visible.is_empty() {
            ui::hint(ui, "Kein Sicherungsstand passt zum Filter.");
        } else {
            const ROW: f32 = 26.0;
            let muted = pal(ui).muted;
            // Rechner und Ordner nur zeigen, wenn sie sich unterscheiden; sonst stünde in jeder Zeile dasselbe
            let (hosts, paths) = (self.snap.many_hosts, self.snap.many_paths);
            let line = |ui: &mut egui::Ui, when: RichText, age: RichText, host: RichText, folders: RichText, id: RichText| {
                let gap = ui.spacing().item_spacing.x;
                ui::cell(ui, 150.0, when);
                ui::cell(ui, 95.0, age);
                if hosts {
                    ui::cell(ui, 110.0, host);
                }
                let rest = (ui.available_width() - 75.0 - gap).max(40.0);
                ui::cell(ui, rest, if paths { folders } else { RichText::new("") });
                ui::cell(ui, 75.0, id);
            };
            if !paths && let Some(s) = self.snap.snapshots.first() {
                ui.add(egui::Label::new(RichText::new(format!("Ordner in jedem Stand: {}", s.paths.join(", "))).color(muted).size(13.0)).truncate());
            }
            let head = |t: &str| RichText::new(t).color(muted).size(13.0);
            ui::row(ui, 20.0, 0, false, false, "Spalten", |ui| line(ui, head("Zeitpunkt"), head("Alter"), head("Rechner"), head("Ordner"), head("ID")));
            let rows = list_rows(&visible, |i| ui::snapshot_group(&self.snap.snapshots[i].time, &now));
            let height = (ui.available_height() - 60.0).max(ROW * 3.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            egui::ScrollArea::vertical().id_salt("snaps").max_height(height).auto_shrink([false, true]).show_rows(ui, ROW, rows.len(), |ui, range| {
                for (n, r) in rows[range.clone()].iter().enumerate() {
                    let i = match r {
                        ListRow::Heading(name) => {
                            ui::row(ui, ROW, 0, false, false, name, |ui| {
                                ui.label(RichText::new(name).strong().size(13.0).color(muted));
                            });
                            continue;
                        }
                        ListRow::Snapshot(i) => *i,
                    };
                    let s = &self.snap.snapshots[i];
                    let when = ui::day_time(&s.time);
                    let r = ui::row(ui, ROW, range.start + n, false, true, &when, |ui| {
                        line(ui, RichText::new(&when), RichText::new(ui::iso_age(&s.time, &now)).color(muted).size(13.0), RichText::new(&s.hostname), RichText::new(s.paths.join(", ")), RichText::new(&s.short_id).monospace().size(12.5).color(muted));
                    });
                    if r.clicked() {
                        to_select = Some(s.id.clone());
                    }
                }
            });
            ui.spacing_mut().item_spacing.y = 7.0;
            ui.add_space(5.0);
            if visible.len() != total {
                ui::hint(ui, &format!("{} von {total} Sicherungsständen", visible.len()));
            }
        }
        if let Some(id) = to_select {
            self.select_snapshot(ctx, id, "/".into());
        }
    }

    /// Gewählter Stand mit Rückweg zur Liste. Die Liste selbst weicht den Dateien: In kleinen Fenstern bliebe sonst für
    /// keins von beiden genug Platz. „Älter“ und „Neuer“ behalten den geöffneten Ordner bei.
    fn selected_bar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, id: &str) {
        let Some(pos) = self.snap.snapshots.iter().position(|s| s.id == id) else { return };
        let s = &self.snap.snapshots[pos];
        let (when, age) = (ui::day_time(&s.time), ui::iso_age(&s.time, &crate::clock::ZonedDateTime::now()));
        let about = format!("Rechner {}, ID {}\n{}", s.hostname, s.short_id, s.paths.join("\n"));
        // Neueste zuerst: Der ältere Stand steht dahinter. Nur Stände desselben Rechners mit denselben Ordnern
        let same = |o: &&Snapshot| o.hostname == s.hostname && o.paths == s.paths;
        let older = self.snap.snapshots[pos + 1..].iter().find(same).map(|s| s.id.clone());
        let newer = self.snap.snapshots[..pos].iter().rev().find(same).map(|s| s.id.clone());
        let mut to = None;
        let mut back = false;
        ui.horizontal(|ui| {
            back = ui.button("Alle Stände").on_hover_text("Zurück zur Liste").clicked();
            ui.label(RichText::new(when).strong().size(15.5)).on_hover_text(about);
            ui.label(RichText::new(age).color(pal(ui).muted));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add_enabled(newer.is_some(), egui::Button::new("Neuer")).on_hover_text("Nächster Stand, gleicher Ordner").clicked() {
                    to = newer;
                }
                if ui.add_enabled(older.is_some(), egui::Button::new("Älter")).on_hover_text("Voriger Stand, gleicher Ordner").clicked() {
                    to = older;
                }
            });
        });
        if back {
            self.cancel_read();
            self.snap.read_msg.clear();
            self.snap.selected = None;
            self.snap.confirm_restore = None;
        } else if let Some(id) = to {
            let dir = self.snap.dir.clone();
            self.select_snapshot(ctx, id, dir);
        }
    }

    fn pane_switch(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.snap.pane, SnapPane::Files, "Dateien");
            ui.selectable_value(&mut self.snap.pane, SnapPane::Compare, "Vergleichen");
        });
    }

    /// Ziel und Optionen der Wiederherstellung bzw. die Rückfrage vor dem Zurückschreiben an den Originalort.
    fn restore_bar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        if let Some((_, include)) = self.snap.confirm_restore.clone() {
            ui::notice(ui, Tone::Warn, |ui| {
                let what = include.unwrap_or_else(|| "Den ganzen Sicherungsstand".into());
                ui.label(format!("{what} wirklich an den Originalort zurückschreiben? Vorhandene Dateien: {}.", self.snap.restore_overwrite.label()));
                ui.horizontal(|ui| {
                    if ui.add_enabled(!self.busy, ui::primary("Ja, wiederherstellen")).clicked() && let Some((id, include)) = self.snap.confirm_restore.take() {
                        self.restore(ctx, id, include);
                    }
                    if ui.button("Nicht wiederherstellen").clicked() {
                        self.snap.confirm_restore = None;
                    }
                });
            });
            return;
        }
        ui.horizontal(|ui| {
            ui.label("Wiederherstellen");
            ui.radio_value(&mut self.snap.restore_in_place, false, "in Ordner");
            ui.radio_value(&mut self.snap.restore_in_place, true, "am Originalort").on_hover_text("Schreibt die Dateien dorthin zurück, wo sie gesichert wurden (braucht restic 0.17 oder neuer). Vor dem Start wird nachgefragt.");
            if !self.snap.restore_in_place {
                ui.add(egui::TextEdit::singleline(&mut self.snap.restore_target).desired_width((ui.available_width() - 100.0).max(60.0)).hint_text("Zielordner"));
                if ui.button("Wählen …").clicked() {
                    self.pick_target();
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Vorhandene Dateien").on_hover_text("Wirkt ab restic 0.17; ältere Versionen überschreiben immer.");
            egui::ComboBox::from_id_salt("restore_overwrite").selected_text(self.snap.restore_overwrite.label()).show_ui(ui, |ui| {
                for o in crate::restore::Overwrite::ALL {
                    ui.selectable_value(&mut self.snap.restore_overwrite, o, o.label());
                }
            });
            ui.checkbox(&mut self.snap.restore_verify, "Danach prüfen").on_hover_text("Liest die wiederhergestellten Dateien noch einmal und vergleicht sie mit dem Backup (restic restore --verify).");
        });
    }

    /// Zielordner wählen; `false`, wenn der Dialog abgebrochen wurde.
    fn pick_target(&mut self) -> bool {
        let Some(p) = rfd::FileDialog::new().set_title("Wiederherstellen nach").pick_folder() else { return false };
        self.snap.restore_target = p.to_string_lossy().into_owned();
        true
    }

    /// Dateien des gewählten Snapshots: Ordner durchsuchen, Datei suchen, wiederherstellen.
    fn files_pane(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, id: &str) {
        let mut enter = None;
        // `Some(None)` = ganzer Snapshot
        let mut restore: Option<Option<String>> = None;
        let mut search = false;
        let mut clear_search = false;
        let frame = Frame::new().fill(pal(ui).bg).inner_margin(Margin { left: 0, right: 0, top: 8, bottom: 0 });
        egui::Panel::bottom("restore_bar").frame(frame).show(ui, |ui| {
            self.restore_bar(ui, ctx);
        });
        // In schmalen Fenstern bekommen die Knöpfe eine eigene Zeile, sonst überdeckten sie „Vergleichen“
        let wide = ui.available_width() >= 660.0;
        let mut buttons = |app: &mut App, ui: &mut egui::Ui| {
            if ui.add_enabled(!app.busy, egui::Button::new("Alles wiederherstellen")).on_hover_text("Den ganzen Sicherungsstand").on_disabled_hover_text(RESTORE_WAIT).clicked() {
                restore = Some(None);
            }
            #[cfg(target_os = "linux")]
            app.browse_buttons(ui, ctx, id);
        };
        ui.horizontal(|ui| {
            self.pane_switch(ui);
            if wide {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| buttons(self, ui));
            }
        });
        if !wide {
            ui.horizontal_wrapped(|ui| buttons(self, ui));
        }
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut self.snap.find_term).hint_text("In diesem Stand suchen").desired_width(240.0));
            let enter_pressed = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let can_search = crate::restic::find_term_ok(&self.snap.find_term);
            search = ui.add_enabled(can_search, egui::Button::new("Suchen")).clicked() || (enter_pressed && can_search);
            if self.snap.found.is_some() && ui.button("Suche beenden").clicked() {
                clear_search = true;
            }
        });
        if let Some(f) = &self.snap.found {
            ui::hint(ui, &format!("{} Treffer{}", f.len(), if cfg!(windows) { " – Pfade beginnen mit dem Laufwerksbuchstaben" } else { "" }));
        } else {
            let parts = ui::crumbs(&self.snap.dir);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                for (i, (name, path)) in parts.iter().enumerate() {
                    if i > 1 {
                        ui.label(RichText::new("/").color(pal(ui).muted));
                    }
                    if i + 1 == parts.len() {
                        ui.label(name);
                    } else if ui.link(name).clicked() {
                        enter = Some(path.clone());
                    }
                }
            });
        }
        let searching = self.snap.found.is_some();
        let list: &[Node] = self.snap.found.as_deref().unwrap_or(&self.snap.nodes);
        // Beim Laden steht der Hinweis schon oben, nach einem Fehler dessen Grund
        if list.is_empty() && self.reading.is_none() && self.snap.read_msg.is_empty() {
            ui::hint(ui, if searching { "Nichts gefunden." } else { "Dieser Ordner ist leer oder in diesem Stand nicht vorhanden." });
        }
        // Nur die sichtbaren Zeilen aufbauen: Ein Ordner kann Tausende Einträge haben. Feste Spaltenbreiten, sonst
        // sprängen die Spalten beim Scrollen
        const ROW: f32 = 30.0;
        // Ohne Mindesthöhe, sonst überdeckt die Liste in kleinen Fenstern die Leiste darunter
        ui.spacing_mut().item_spacing.y = 0.0;
        egui::ScrollArea::vertical().id_salt(("nodes", &self.snap.dir, searching)).auto_shrink([false, false]).min_scrolled_height(0.0).show_rows(ui, ROW, list.len(), |ui, range| {
            for i in range {
                let n = &list[i];
                let dir = n.kind == "dir";
                // Treffer der Suche zeigen den vollen Pfad
                let name = if searching { &n.path } else { &n.name };
                let r = ui::row(ui, ROW, i, false, dir, name, |ui| {
                    let p = pal(ui);
                    let date_w = if ui.available_width() >= 560.0 { 120.0 } else { 0.0 };
                    let name_w = (ui.available_width() - 80.0 - 130.0 - date_w - 3.0 * ui.spacing().item_spacing.x).max(80.0);
                    ui::cell(ui, name_w, if dir { RichText::new(format!("{name}/")).color(p.accent) } else { RichText::new(name) });
                    if date_w > 0.0 {
                        let changed = if n.mtime.is_empty() { String::new() } else { ui::short_time(&n.mtime) };
                        ui::cell(ui, date_w, RichText::new(changed).color(p.muted).size(13.0));
                    }
                    ui::cell(ui, 80.0, RichText::new(size_text(dir, n.size)).color(p.muted).size(13.0));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.add_enabled(!self.busy, egui::Button::new(RichText::new("Wiederherstellen").size(13.0)).min_size(egui::vec2(0.0, 22.0)).small()).on_disabled_hover_text(RESTORE_WAIT).clicked() {
                            restore = Some(Some(n.path.clone()));
                        }
                    });
                });
                if dir && r.clicked() {
                    enter = Some(n.path.clone());
                    clear_search |= searching;
                }
            }
        });
        if clear_search {
            self.snap.found = None;
        }
        if search {
            let (cfg, term, snap) = (self.saved.clone(), self.snap.find_term.clone(), id.to_string());
            self.spawn_read(ctx, "Suche …", move |cancel| ReadMsg::Found(job::open(&cfg).and_then(|r| r.find(&snap, &term, FIND_LIMIT, cancel)).map_err(|e| format!("{e:#}"))));
        }
        if let Some(d) = enter {
            self.snap.dir = d;
            self.load_dir(ctx);
        }
        if let Some(include) = restore {
            self.request_restore(ctx, id.to_string(), include);
        }
    }

    /// Vergleicht den gewählten Snapshot mit einem anderen (`restic diff`).
    fn compare_pane(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, id: &str) {
        let others: Vec<(String, String)> = self.snap.snapshots.iter().filter(|s| s.id != id).map(|s| (s.id.clone(), format!("{}  {}", ui::day_time(&s.time), s.short_id))).collect();
        let mut run = false;
        ui.vertical(|ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label("Vergleichen mit");
                let shown = others.iter().find(|(i, _)| Some(i) == self.snap.compare_with.as_ref()).map(|(_, l)| l.clone()).unwrap_or_else(|| "Stand wählen …".into());
                egui::ComboBox::from_id_salt("compare_with").selected_text(shown).width(240.0).show_ui(ui, |ui| {
                    for (i, l) in &others {
                        ui.selectable_value(&mut self.snap.compare_with, Some(i.clone()), l);
                    }
                });
                if ui.add_enabled(self.snap.compare_with.is_some(), egui::Button::new("Vergleichen")).clicked() {
                    run = true;
                }
            });
            if let Some(d) = &self.snap.diff {
                const MAX: usize = 500;
                let (add, del, chg) = (d.iter().filter(|e| e.modifier == "+").count(), d.iter().filter(|e| e.modifier == "-").count(), d.iter().filter(|e| e.modifier != "+" && e.modifier != "-").count());
                ui.label(format!("{add} nur im gewählten Stand (+), {del} nur im anderen (−), {chg} geändert"));
                if d.is_empty() {
                    ui::hint(ui, "Keine Unterschiede.");
                }
                egui::ScrollArea::vertical().id_salt("diff").auto_shrink([false, true]).show(ui, |ui| {
                    for e in d.iter().take(MAX) {
                        let p = pal(ui);
                        let color = match e.modifier.as_str() {
                            "+" => p.ok,
                            "-" => p.err,
                            _ => p.warn,
                        };
                        ui.label(RichText::new(format!("{}  {}", if e.modifier == "-" { "−" } else { e.modifier.as_str() }, e.path)).monospace().color(color));
                    }
                    if d.len() > MAX {
                        ui::hint(ui, &format!("… und {} weitere", d.len() - MAX));
                    }
                });
            }
        });
        if run && let Some(other) = self.snap.compare_with.clone() {
            let (cfg, base) = (self.saved.clone(), id.to_string());
            self.snap.diff = None;
            self.spawn_read(ctx, "Vergleiche …", move |cancel| ReadMsg::Diff(job::open(&cfg).and_then(|r| r.diff(&other, &base, cancel)).map_err(|e| format!("{e:#}"))));
        }
    }

    fn load_dir(&mut self, ctx: &egui::Context) {
        let (cfg, id, dir) = (self.saved.clone(), self.snap.selected.clone().unwrap_or_default(), self.snap.dir.clone());
        let key = (id, dir);
        if let Some(n) = self.snap.node_cache.get(&key) {
            // Eine noch laufende Abfrage gehörte zum vorigen Ordner und würde diesen überschreiben
            self.cancel_read();
            self.snap.read_msg.clear();
            self.snap.nodes = n;
            return;
        }
        // Bis zur Antwort (oder bei einem Fehler) nicht die Dateien des vorigen Ordners unter dem neuen Pfad zeigen
        self.snap.nodes = Arc::default();
        self.spawn_read(ctx, "Lade Ordner …", move |cancel| {
            let r = job::open(&cfg).and_then(|r| r.ls(&key.0, &key.1, cancel)).map_err(|e| format!("{e:#}"));
            ReadMsg::Nodes(key, r)
        });
    }

    /// Stellt einen Pfad (`include`) oder den ganzen Snapshot wieder her: in den Zielordner oder, mit
    /// `restore_in_place`, an den Originalort (unter Windows je Laufwerk ein restic-Aufruf).
    fn restore(&mut self, ctx: &egui::Context, id: String, include: Option<String>) {
        use crate::restore::{RestoreJob, RestoreOptions};
        let (in_place, overwrite, verify) = (self.snap.restore_in_place, self.snap.restore_overwrite, self.snap.restore_verify);
        self.snap.restored_to = None;
        let jobs = if in_place {
            let paths = self.snap.snapshots.iter().find(|s| s.id == id).map(|s| s.paths.clone()).unwrap_or_default();
            match crate::restore::in_place_jobs(&id, include.as_deref(), &paths, cfg!(windows)) {
                Ok(j) => j,
                Err(e) => {
                    self.snap.status = format!("FEHLER: {e:#}");
                    return;
                }
            }
        } else {
            vec![RestoreJob { snapshot: id, target: self.snap.restore_target.clone(), include }]
        };
        // Leer = Originalort (dann gibt es keinen einzelnen Ordner zum Öffnen)
        let shown_target = if in_place { String::new() } else { self.snap.restore_target.clone() };
        self.snap.status = "Stelle wieder her …".into();
        let (cfg, cancel) = (self.saved.clone(), self.cancel.clone());
        self.spawn(ctx, "Stellt wieder her", move |tx| {
            let r = job::open(&cfg).and_then(|r| {
                for j in &jobs {
                    let opts = RestoreOptions { snapshot: &j.snapshot, target: &j.target, include: j.include.as_deref(), overwrite, verify, in_place };
                    r.restore(&opts, &cancel, |p| drop(tx.send(Msg::RestoreProgress(p as f32))))?;
                }
                Ok(())
            });
            let _ = tx.send(Msg::Restored(r.map(|_| shown_target).map_err(|e| format!("{e:#}"))));
        });
        self.cancellable = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_has_one_heading_per_period() {
        let h = |s: &str| ListRow::Heading(s.into());
        let rows = list_rows(&[0, 1, 3, 4], |i| if i < 2 { "Heute".into() } else { "Gestern".into() });
        assert_eq!(rows, [h("Heute"), ListRow::Snapshot(0), ListRow::Snapshot(1), h("Gestern"), ListRow::Snapshot(3), ListRow::Snapshot(4)]);
        assert!(list_rows(&[], |_| unreachable!()).is_empty());
    }

    #[test]
    fn only_open_hits_show_versions() {
        let v = crate::versions::FileVersion { snapshot: "a".into(), saved: String::new(), size: 1, mtime: String::new() };
        let f = FileHistory { path: "/x".into(), host: String::new(), dir: false, versions: vec![v.clone(), v] };
        assert_eq!(hit_rows(&[f.clone(), f], &HashSet::from([1])), [(0, None), (1, None), (1, Some(0)), (1, Some(1))]);
    }

    #[test]
    fn parent_of_snapshot_paths() {
        assert_eq!((parent_dir("/home/a/x.txt"), parent_dir("/x"), parent_dir("/")), ("/home/a".into(), "/".into(), "/".into()));
    }

    #[test]
    fn node_cache_is_bounded_and_keyed_by_snapshot() {
        let key = |s: &str, d: usize| (s.to_string(), format!("/{d}"));
        let mut c = NodeCache::default();
        c.insert(key("a", 0), Arc::default());
        assert!(c.get(&key("a", 0)).is_some());
        assert!(c.get(&key("b", 0)).is_none());
        for i in 0..NODE_CACHE_MAX * 2 {
            c.insert(key("a", i), Arc::default());
            assert!(c.0.len() <= NODE_CACHE_MAX);
        }
        assert!(c.get(&key("a", NODE_CACHE_MAX * 2 - 1)).is_some());
    }
}
