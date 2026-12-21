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

impl App {
    pub(super) fn snapshots_tab(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        ui.horizontal(|ui| {
            ui.heading("Snapshots");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_enabled_ui(!self.busy && self.cfg.is_ready(), |ui| {
                    ui.menu_button("Wartung", |ui| self.maintenance_menu(ui, &ctx));
                    if ui.button("Neu laden").clicked() {
                        self.load_snapshots(&ctx);
                    }
                });
            });
        });
        if !self.cfg.is_ready() {
            ui.label("Hier stehen die gesicherten Stände, sobald NAS und Quellordner eingerichtet sind.");
            if ui.add(ui::primary("Zu den Einstellungen")).clicked() {
                self.goto(&ctx, Tab::Settings);
            }
            return;
        }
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
        self.snapshot_list(ui, &ctx);
        let Some(id) = self.snap.selected.clone() else {
            if !self.snap.snapshots.is_empty() {
                ui::hint(ui, "Wähle einen Snapshot, um seine Dateien anzusehen oder wiederherzustellen.");
            }
            return;
        };
        ui.add_space(6.0);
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
            if ui.button("Ordneransicht schließen").on_hover_text("Hängt die Snapshot-Ordner wieder aus").clicked()
                && let Some(m) = self.browse.take()
            {
                // Aushängen kann ein paar Sekunden dauern: nicht im Zeichen-Thread
                std::thread::spawn(move || drop(m));
            }
            if ui.button("Im Dateimanager öffnen").clicked() {
                update::open_url(&path.join("ids").join(&short_id).to_string_lossy());
            }
        } else if ui.add_enabled(!self.busy, egui::Button::new("Im Dateimanager öffnen")).on_hover_text("Zeigt die Snapshots als Ordner (restic mount, braucht FUSE)").clicked() {
            let cfg = self.cfg.clone();
            self.status = "Stelle Snapshots als Ordner bereit …".into();
            self.spawn(ctx, move |tx| {
                let r = crate::config::data_dir().and_then(|d| job::open(&cfg)?.mount_browse(&d.join("browse")));
                let _ = tx.send(Msg::Browse(r.map_err(|e| format!("{e:#}")), short_id));
            });
        }
    }

    /// Status der letzten bzw. laufenden Aufgabe, mit Fortschritt und „Abbrechen“.
    fn task_line(&self, ui: &mut egui::Ui) {
        if self.status.is_empty() && self.snap.restored_to.is_none() && !(self.busy && self.cancellable) {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            ui::status(ui, &self.status);
            // Wiederherstellung, Prüfung und Suche lassen sich abbrechen
            if self.busy && self.cancellable {
                if let Some(p) = self.task_progress {
                    ui.add(ui::progress(p, 160.0));
                }
                if ui.button("Abbrechen").clicked() {
                    self.cancel.store(true, Ordering::Relaxed);
                }
            }
            if let Some(path) = &self.snap.restored_to && ui.link("Ordner öffnen").on_hover_text(path).clicked() {
                update::open_url(path);
            }
        });
    }

    fn maintenance_menu(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        if ui.button("Repository prüfen").on_hover_text("restic check").clicked() {
            let cfg = self.cfg.clone();
            self.status = "Prüfe Repository …".into();
            let cancel = self.cancel.clone();
            self.spawn(ctx, move |tx| {
                let r = job::open(&cfg).and_then(|r| r.check(&cancel));
                // Eine abgebrochene Prüfung ist kein Ergebnis
                if !cancel.load(Ordering::Relaxed) {
                    crate::config::write_last_check(r.is_ok());
                }
                let _ = tx.send(Msg::Info(r.map(|_| "Repository ist in Ordnung.".to_string()).map_err(|e| format!("{e:#}"))));
            });
            self.cancellable = true;
        }
        if ui.button("Probe-Wiederherstellung").on_hover_text("Stellt einige zufällige Dateien des neuesten Snapshots in einen Prüfordner wieder her, prüft sie und löscht sie wieder").clicked() {
            let cfg = self.cfg.clone();
            self.status = "Probe-Wiederherstellung läuft …".into();
            let cancel = self.cancel.clone();
            self.spawn(ctx, move |tx| {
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
        let cfg = self.cfg.clone();
        self.status = "Entferne Sperren …".into();
        self.spawn(ctx, move |tx| {
            let _ = tx.send(Msg::Info(job::unlock_repo(&cfg, all).map_err(|e| format!("{e:#}"))));
        });
    }

    /// Filter und Liste der Snapshots; ein Klick auf eine Zeile wählt den Snapshot.
    fn snapshot_list(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let now = chrono::Local::now();
        let mut folders: Vec<String> = self.snap.snapshots.iter().flat_map(|s| s.paths.iter().cloned()).collect();
        folders.sort();
        folders.dedup();
        if self.snap.folder.as_ref().is_some_and(|f| !folders.contains(f)) {
            self.snap.folder = None;
        }
        ui.horizontal_wrapped(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.snap.filter).hint_text("Datum, Rechner, Pfad").desired_width(170.0));
            egui::ComboBox::from_id_salt("snap_folder").selected_text(self.snap.folder.clone().unwrap_or_else(|| "Alle Ordner".into())).width(150.0).truncate().show_ui(ui, |ui| {
                ui.selectable_value(&mut self.snap.folder, None, "Alle Ordner");
                for f in &folders {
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
        let visible: Vec<usize> = (0..self.snap.snapshots.len()).filter(|&i| ui::snapshot_matches(&self.snap.snapshots[i], &self.snap.filter, self.snap.folder.as_deref(), self.snap.range, now)).collect();
        let total = self.snap.snapshots.len();
        let mut to_select = None;
        if total == 0 {
            ui::hint(ui, if self.busy { "Wird geladen …" } else { "Keine Snapshots gefunden." });
        } else if visible.is_empty() {
            ui::hint(ui, "Kein Snapshot passt zum Filter.");
        } else {
            const ROW: f32 = 26.0;
            // Ohne Auswahl darf die Liste das Fenster füllen, sonst brauchen die Dateien Platz
            let height = if self.snap.selected.is_some() { (ui.available_height() * 0.3).clamp(ROW * 3.0, 260.0) } else { (ui.available_height() - 60.0).max(ROW * 3.0) };
            let muted = pal(ui).muted;
            let widths = |ui: &egui::Ui| (120.0, 110.0, (ui.available_width() - 120.0 - 110.0 - 75.0 - 3.0 * ui.spacing().item_spacing.x).max(60.0), 75.0);
            let line = |ui: &mut egui::Ui, cells: [RichText; 4]| {
                let (a, b, c, d) = widths(ui);
                for (w, t) in [a, b, c, d].into_iter().zip(cells) {
                    ui::cell(ui, w, t);
                }
            };
            ui::row(ui, 20.0, 0, false, false, "Spalten", |ui| line(ui, ["Zeitpunkt", "Rechner", "Ordner", "ID"].map(|h| RichText::new(h).color(muted).size(13.0))));
            ui.spacing_mut().item_spacing.y = 0.0;
            egui::ScrollArea::vertical().id_salt("snaps").max_height(height).auto_shrink([false, true]).show_rows(ui, ROW, visible.len(), |ui, range| {
                ui.add_enabled_ui(!self.busy, |ui| {
                    for i in range {
                        let s = &self.snap.snapshots[visible[i]];
                        let sel = self.snap.selected.as_deref() == Some(&s.id);
                        let when = ui::short_time(&s.time);
                        let r = ui::row(ui, ROW, i, sel, true, &when, |ui| {
                            line(ui, [RichText::new(&when), RichText::new(&s.hostname), RichText::new(s.paths.join(", ")), RichText::new(&s.short_id).monospace().size(12.5).color(muted)]);
                        });
                        if r.clicked() && !sel {
                            to_select = Some(s.id.clone());
                        }
                    }
                });
            });
            ui.spacing_mut().item_spacing.y = 7.0;
            ui.add_space(5.0);
            if visible.len() != total {
                ui::hint(ui, &format!("{} von {total} Snapshots", visible.len()));
            }
        }
        if let Some(id) = to_select {
            self.snap.selected = Some(id);
            self.snap.compare_with = None;
            self.snap.diff = None;
            self.snap.diff_msg.clear();
            self.snap.dir = "/".into();
            self.snap.found = None;
            self.snap.confirm_restore = None;
            self.load_dir(ctx);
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
                let what = include.unwrap_or_else(|| "Den ganzen Snapshot".into());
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
            ui.checkbox(&mut self.snap.restore_verify, "Danach prüfen").on_hover_text("Liest die wiederhergestellten Dateien noch einmal und vergleicht sie mit dem Snapshot (restic restore --verify).");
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
        ui.horizontal(|ui| {
            self.pane_switch(ui);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add_enabled(!self.busy, egui::Button::new("Ganzen Snapshot wiederherstellen")).clicked() {
                    restore = Some(None);
                }
                #[cfg(target_os = "linux")]
                self.browse_buttons(ui, ctx, id);
            });
        });
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut self.snap.find_term).hint_text("Datei suchen, * und ? möglich").desired_width(240.0));
            let enter_pressed = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let can_search = !self.busy && !self.snap.find_term.trim().is_empty();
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
                    } else if ui.add_enabled(!self.busy, egui::Link::new(name)).clicked() {
                        enter = Some(path.clone());
                    }
                }
            });
        }
        let searching = self.snap.found.is_some();
        let list: &[Node] = self.snap.found.as_deref().unwrap_or(&self.snap.nodes);
        if list.is_empty() {
            ui::hint(ui, if self.busy { "Wird geladen …" } else if searching { "Nichts gefunden." } else { "Dieser Ordner ist leer." });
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
                let r = ui::row(ui, ROW, i, false, dir && !self.busy, name, |ui| {
                    let p = pal(ui);
                    let name_w = (ui.available_width() - 80.0 - 130.0 - 2.0 * ui.spacing().item_spacing.x).max(80.0);
                    ui::cell(ui, name_w, if dir { RichText::new(format!("{name}/")).color(p.accent) } else { RichText::new(name) });
                    ui::cell(ui, 80.0, RichText::new(if dir { "Ordner".into() } else { ui::human_bytes(n.size) }).color(p.muted).size(13.0));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.add_enabled(!self.busy, egui::Button::new(RichText::new("Wiederherstellen").size(13.0)).min_size(egui::vec2(0.0, 22.0)).small()).clicked() {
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
            let (cfg, term, snap) = (self.cfg.clone(), self.snap.find_term.clone(), id.to_string());
            self.status = "Suche …".into();
            let cancel = self.cancel.clone();
            self.spawn(ctx, move |tx| {
                let r = job::open(&cfg).and_then(|r| r.find(&snap, &term, FIND_LIMIT, &cancel));
                let _ = tx.send(Msg::Found(r.map_err(|e| format!("{e:#}"))));
            });
            self.cancellable = true;
        }
        if let Some(d) = enter {
            self.snap.dir = d;
            self.load_dir(ctx);
        }
        if let Some(include) = restore {
            if self.snap.restore_in_place {
                // Erst nach der Rückfrage in `restore_bar`
                self.snap.confirm_restore = Some((id.to_string(), include));
            } else if !self.snap.restore_target.trim().is_empty() || self.pick_target() {
                self.restore(ctx, id.to_string(), include);
            }
        }
    }

    /// Vergleicht den gewählten Snapshot mit einem anderen (`restic diff`).
    fn compare_pane(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, id: &str) {
        let others: Vec<(String, String)> = self.snap.snapshots.iter().filter(|s| s.id != id).map(|s| (s.id.clone(), format!("{}  {}", s.short_id, ui::short_time(&s.time)))).collect();
        let busy = self.busy;
        let mut run = false;
        ui.vertical(|ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label("Vergleichen mit");
                let shown = others.iter().find(|(i, _)| Some(i) == self.snap.compare_with.as_ref()).map(|(_, l)| l.clone()).unwrap_or_else(|| "Snapshot wählen …".into());
                egui::ComboBox::from_id_salt("compare_with").selected_text(shown).width(240.0).show_ui(ui, |ui| {
                    for (i, l) in &others {
                        ui.selectable_value(&mut self.snap.compare_with, Some(i.clone()), l);
                    }
                });
                if ui.add_enabled(!busy && self.snap.compare_with.is_some(), egui::Button::new("Vergleichen")).clicked() {
                    run = true;
                }
            });
            ui::status(ui, &self.snap.diff_msg);
            if let Some(d) = &self.snap.diff {
                const MAX: usize = 500;
                let (add, del, chg) = (d.iter().filter(|e| e.modifier == "+").count(), d.iter().filter(|e| e.modifier == "-").count(), d.iter().filter(|e| e.modifier != "+" && e.modifier != "-").count());
                ui.label(format!("{add} nur im gewählten Snapshot (+), {del} nur im anderen (−), {chg} geändert"));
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
            let (cfg, base) = (self.cfg.clone(), id.to_string());
            self.snap.diff = None;
            self.snap.diff_msg = "Vergleiche …".into();
            self.spawn(ctx, move |tx| {
                let r = job::open(&cfg).and_then(|r| r.diff(&other, &base));
                let _ = tx.send(Msg::Diff(r.map_err(|e| format!("{e:#}"))));
            });
        }
    }

    fn load_dir(&mut self, ctx: &egui::Context) {
        let (cfg, id, dir) = (self.cfg.clone(), self.snap.selected.clone().unwrap_or_default(), self.snap.dir.clone());
        let key = (id, dir);
        if let Some(n) = self.snap.node_cache.get(&key) {
            self.snap.nodes = n;
            return;
        }
        // Bis zur Antwort (oder bei einem Fehler) nicht die Dateien des vorigen Ordners unter dem neuen Pfad zeigen
        self.snap.nodes = Arc::default();
        self.spawn(ctx, move |tx| {
            let r = job::open(&cfg).and_then(|r| r.ls(&key.0, &key.1));
            let _ = tx.send(Msg::Nodes(key, r.map_err(|e| format!("{e:#}"))));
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
                    self.status = format!("FEHLER: {e:#}");
                    return;
                }
            }
        } else {
            vec![RestoreJob { snapshot: id, target: self.snap.restore_target.clone(), include }]
        };
        // Leer = Originalort (dann gibt es keinen einzelnen Ordner zum Öffnen)
        let shown_target = if in_place { String::new() } else { self.snap.restore_target.clone() };
        self.status = "Stelle wieder her …".into();
        let (cfg, cancel) = (self.cfg.clone(), self.cancel.clone());
        self.spawn(ctx, move |tx| {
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
