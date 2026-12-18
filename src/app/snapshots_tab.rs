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
        ui.heading("Snapshots");
        ui.add_space(4.0);
        let ctx = ui.ctx().clone();
        ui::card(ui, None, |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui.add_enabled(!self.busy, egui::Button::new("⟳  Neu laden")).clicked() {
                    self.load_snapshots(&ctx);
                }
                if ui.add_enabled(!self.busy, egui::Button::new("🔍  Repository prüfen")).on_hover_text("restic check").clicked() {
                    let cfg = self.cfg.clone();
                    self.status = "Prüfe Repository …".into();
                    let cancel = self.cancel.clone();
                    self.spawn(&ctx, move |tx| {
                        let r = job::open(&cfg).and_then(|r| r.check(&cancel));
                        // Eine abgebrochene Prüfung ist kein Ergebnis
                        if !cancel.load(Ordering::Relaxed) {
                            crate::config::write_last_check(r.is_ok());
                        }
                        let _ = tx.send(Msg::Info(r.map(|_| "Repository ist in Ordnung.".to_string()).map_err(|e| format!("{e:#}"))));
                    });
                    self.cancellable = true;
                }
                let all = self.snap.unlock_all;
                if ui
                    .add_enabled(!self.busy, egui::Button::new("🔓  Sperren entfernen"))
                    .on_hover_text(if all { "restic unlock --remove-all" } else { "restic unlock (nur veraltete Sperren)" })
                    .clicked()
                {
                    let cfg = self.cfg.clone();
                    self.status = "Entferne Sperren …".into();
                    self.spawn(&ctx, move |tx| {
                        let r = job::unlock_repo(&cfg, all);
                        let _ = tx.send(Msg::Info(r.map_err(|e| format!("{e:#}"))));
                    });
                }
                ui.checkbox(&mut self.snap.unlock_all, "auch aktive")
                    .on_hover_text("Entfernt ALLE Sperren, auch die eines gerade laufenden Backups (z. B. von einem anderen Rechner). Nur nutzen, wenn sicher nichts läuft.");
                ui::status(ui, &self.status);
                // Wiederherstellung, Prüfung und Suche lassen sich abbrechen
                if self.busy && self.cancellable {
                    if let Some(p) = self.task_progress {
                        ui.add(egui::ProgressBar::new(p).show_percentage().desired_width(160.0));
                    }
                    if ui.button("Abbrechen").clicked() {
                        self.cancel.store(true, Ordering::Relaxed);
                    }
                }
            });
            ui.add_enabled_ui(!self.snap.restore_in_place, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Wiederherstellen nach:");
                    ui.add(egui::TextEdit::singleline(&mut self.snap.restore_target).desired_width(ui.available_width() - 110.0).hint_text("Zielordner wählen"));
                    if ui.button("Wählen …").clicked() && let Some(p) = rfd::FileDialog::new().pick_folder() {
                        self.snap.restore_target = p.to_string_lossy().into_owned();
                    }
                });
            });
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut self.snap.restore_in_place, "Am Originalort wiederherstellen").on_hover_text("Schreibt die Dateien dorthin zurück, wo sie gesichert wurden (braucht restic 0.17 oder neuer). Vor dem Start wird nachgefragt.");
                ui.label("Vorhandene Dateien");
                egui::ComboBox::from_id_salt("restore_overwrite").selected_text(self.snap.restore_overwrite.label()).show_ui(ui, |ui| {
                    for o in crate::restore::Overwrite::ALL {
                        ui.selectable_value(&mut self.snap.restore_overwrite, o, o.label());
                    }
                });
                ui.checkbox(&mut self.snap.restore_verify, "Danach prüfen").on_hover_text("Liest die wiederhergestellten Dateien noch einmal und vergleicht sie mit dem Snapshot (restic restore --verify).");
            });
            ui::hint(ui, "Die Wahl für vorhandene Dateien wirkt ab restic 0.17; ältere Versionen überschreiben immer.");
            // Sicherheitsabfrage vor dem Zurückschreiben an den Originalort
            if let Some((_, include)) = self.snap.confirm_restore.clone() {
                ui.separator();
                let what = include.unwrap_or_else(|| "den ganzen Snapshot".into());
                ui.label(RichText::new(format!("{what} wirklich an den Originalort zurückschreiben? Vorhandene Dateien: {}.", self.snap.restore_overwrite.label())).color(WARN));
                ui.horizontal(|ui| {
                    if ui.add_enabled(!self.busy, egui::Button::new("Ja, wiederherstellen")).clicked() && let Some((id, include)) = self.snap.confirm_restore.take() {
                        self.restore(&ctx, id, include);
                    }
                    if ui.button("Nicht wiederherstellen").clicked() {
                        self.snap.confirm_restore = None;
                    }
                });
            }
            if let Some(path) = self.snap.restored_to.clone() && ui.link(format!("📂 {path} im Dateimanager öffnen")).clicked() {
                update::open_url(&path);
            }
        });

        let busy = self.busy;
        let mut to_select = None;
        let now = chrono::Local::now();
        let mut folders: Vec<String> = self.snap.snapshots.iter().flat_map(|s| s.paths.iter().cloned()).collect();
        folders.sort();
        folders.dedup();
        if self.snap.folder.as_ref().is_some_and(|f| !folders.contains(f)) {
            self.snap.folder = None;
        }
        // Einmal je Frame filtern (statt je Snapshot zweimal: für die Anzahl und für die Liste)
        let visible: Vec<usize> = (0..self.snap.snapshots.len()).filter(|&i| ui::snapshot_matches(&self.snap.snapshots[i], &self.snap.filter, self.snap.folder.as_deref(), self.snap.range, now)).collect();
        let shown = visible.len();
        let title = if shown == self.snap.snapshots.len() { format!("Sicherungen ({shown})") } else { format!("Sicherungen ({shown} von {})", self.snap.snapshots.len()) };
        ui::card(ui, Some(&title), |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.snap.filter).hint_text("🔍 Datum, Rechner oder Pfad").desired_width(220.0));
                egui::ComboBox::from_id_salt("snap_folder").selected_text(self.snap.folder.clone().unwrap_or_else(|| "Alle Ordner".into())).width(220.0).show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.snap.folder, None, "Alle Ordner");
                    for f in &folders {
                        ui.selectable_value(&mut self.snap.folder, Some(f.clone()), f);
                    }
                });
                for (r, name) in ui::SnapRange::ALL {
                    ui.selectable_value(&mut self.snap.range, r, name);
                }
            });
            egui::ScrollArea::vertical().id_salt("snaps").max_height(190.0).auto_shrink([false, true]).show(ui, |ui| {
                ui.add_enabled_ui(!busy, |ui| {
                    egui::Grid::new("snap_grid").num_columns(4).striped(true).min_col_width(80.0).show(ui, |ui| {
                        for h in ["ID", "Zeitpunkt", "Rechner", "Pfade"] {
                            ui.label(RichText::new(h).color(MUTED).size(13.0));
                        }
                        ui.end_row();
                        for s in visible.iter().map(|&i| &self.snap.snapshots[i]) {
                            let when = ui::short_time(&s.time);
                            let paths = s.paths.join(", ");
                            let sel = self.snap.selected.as_deref() == Some(&s.id);
                            if ui.selectable_label(sel, RichText::new(&s.short_id).monospace()).clicked() {
                                to_select = Some(s.id.clone());
                            }
                            ui.label(when);
                            ui.label(&s.hostname);
                            ui.label(RichText::new(paths).color(MUTED));
                            ui.end_row();
                        }
                    });
                });
            });
            if self.snap.snapshots.is_empty() && !self.busy {
                ui::hint(ui, "Keine Snapshots gefunden.");
            }
        });
        if let Some(id) = to_select {
            self.snap.selected = Some(id);
            self.snap.compare_with = None;
            self.snap.diff = None;
            self.snap.diff_msg.clear();
            self.snap.dir = "/".into();
            self.snap.found = None;
            self.load_dir(&ctx);
        }
        let Some(id) = self.snap.selected.clone() else {
            ui::hint(ui, "Wähle einen Snapshot, um seine Dateien zu durchsuchen.");
            return;
        };

        let mut enter = None;
        let mut restore = None;
        let mut search = false;
        let mut clear_search = false;
        let can_restore = !self.busy && (self.snap.restore_in_place || !self.snap.restore_target.is_empty());
        ui::card(ui, Some("Dateien im Snapshot"), |ui| {
            ui.horizontal(|ui| {
                if ui.add_enabled(self.snap.dir != "/" && !self.busy, egui::Button::new("↑")).on_hover_text("Eine Ebene hoch").clicked() {
                    let parent = std::path::Path::new(&self.snap.dir).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or("/".into());
                    self.snap.dir = if parent.is_empty() { "/".into() } else { parent };
                    self.load_dir(&ctx);
                }
                ui.label(RichText::new(&self.snap.dir).monospace());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add_enabled(can_restore, egui::Button::new("Ganzen Snapshot wiederherstellen")).on_disabled_hover_text("Zuerst ein Ziel wählen").clicked() {
                        restore = Some((None::<String>, true));
                    }
                });
            });
            ui.horizontal(|ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut self.snap.find_term).hint_text("🔍 Datei im Snapshot suchen (Name, * und ? möglich)").desired_width(340.0));
                let enter_pressed = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if (ui.add_enabled(!self.busy && !self.snap.find_term.trim().is_empty(), egui::Button::new("Suchen")).clicked() || enter_pressed) && !self.busy && !self.snap.find_term.trim().is_empty() {
                    search = true;
                }
                if self.snap.found.is_some() && ui.button("✖ Suche beenden").clicked() {
                    clear_search = true;
                }
            });
            if let Some(f) = &self.snap.found {
                ui::hint(ui, &format!("{} Treffer für „{}“ – Pfade beginnen bei Windows mit dem Laufwerksbuchstaben.", f.len(), self.snap.find_term.trim()));
            }
            let searching = self.snap.found.is_some();
            let list: &[Node] = self.snap.found.as_deref().unwrap_or(&self.snap.nodes);
            // Nur die sichtbaren Zeilen aufbauen: Ein Ordner kann Tausende Einträge haben. Feste Spaltenbreiten, sonst
            // sprängen die Spalten beim Scrollen
            let row_h = ui.spacing().interact_size.y.max(ui.text_style_height(&egui::TextStyle::Button) + 2.0 * ui.spacing().button_padding.y);
            egui::ScrollArea::vertical().id_salt(("nodes", &self.snap.dir, searching)).auto_shrink([false, false]).show_rows(ui, row_h, list.len(), |ui, range| {
                let name_w = (ui.available_width() - 260.0).max(120.0);
                for i in range {
                    let n = &list[i];
                    // Treffer der Suche zeigen den vollen Pfad
                    let name = if searching { &n.path } else { &n.name };
                    let cell = |ui: &mut egui::Ui, w: f32, add: &mut dyn FnMut(&mut egui::Ui)| {
                        ui.allocate_ui_with_layout(egui::vec2(w, row_h), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.set_min_width(w);
                            add(ui);
                        });
                    };
                    if i % 2 == 1 {
                        let row = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(ui.available_width(), row_h));
                        ui.painter().rect_filled(row, 2.0, ui.visuals().faint_bg_color);
                    }
                    ui.horizontal(|ui| {
                        cell(ui, name_w, &mut |ui| {
                            if n.kind != "dir" {
                                // Ein gekürztes Label zeigt den vollen Text selbst beim Überfahren
                                ui.add(egui::Label::new(name).truncate());
                            } else if ui.add_enabled(!self.busy, egui::Button::new(format!("📁 {name}")).frame(false).truncate()).on_hover_text(name).clicked() {
                                enter = Some(n.path.clone());
                                clear_search |= searching;
                            }
                        });
                        cell(ui, 90.0, &mut |ui| {
                            if n.kind != "dir" {
                                ui.label(RichText::new(ui::human_bytes(n.size)).color(MUTED));
                            }
                        });
                        if ui.add_enabled(can_restore, egui::Button::new("Wiederherstellen")).on_disabled_hover_text("Zuerst ein Ziel wählen").clicked() {
                            restore = Some((Some(n.path.clone()), false));
                        }
                    });
                }
            });
        });
        if clear_search {
            self.snap.found = None;
        }
        if search {
            let (cfg, term, snap) = (self.cfg.clone(), self.snap.find_term.clone(), id.clone());
            self.status = "Suche …".into();
            let cancel = self.cancel.clone();
            self.spawn(&ctx, move |tx| {
                let r = job::open(&cfg).and_then(|r| r.find(&snap, &term, FIND_LIMIT, &cancel));
                let _ = tx.send(Msg::Found(r.map_err(|e| format!("{e:#}"))));
            });
            self.cancellable = true;
        }
        if let Some(d) = enter {
            self.snap.dir = d;
            self.load_dir(&ctx);
        }
        if let Some((include, _)) = restore {
            if self.snap.restore_in_place {
                // Erst nach der Sicherheitsabfrage (oben im Tab)
                self.snap.confirm_restore = Some((id.clone(), include));
            } else {
                self.restore(&ctx, id.clone(), include);
            }
        }
        self.diff_card(ui, &ctx, &id);
    }

    /// Vergleicht den gewählten Snapshot mit einem anderen (`restic diff`).
    fn diff_card(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, id: &str) {
        let others: Vec<(String, String)> = self.snap.snapshots.iter().filter(|s| s.id != id).map(|s| (s.id.clone(), format!("{}  {}", s.short_id, ui::short_time(&s.time)))).collect();
        let busy = self.busy;
        let mut run = false;
        ui::card(ui, Some("Änderungen gegenüber einem anderen Snapshot"), |ui| {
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
                egui::ScrollArea::vertical().id_salt("diff").max_height(220.0).auto_shrink([false, true]).show(ui, |ui| {
                    for e in d.iter().take(MAX) {
                        let color = match e.modifier.as_str() {
                            "+" => OK,
                            "-" => ERR,
                            _ => WARN,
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
