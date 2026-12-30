use super::*;

/// Zeile aus Beschriftung und Inhalt in der Übersicht.
fn fact(ui: &mut egui::Ui, label: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.vertical(|ui| ui.label(RichText::new(label).color(pal(ui).muted)));
    ui.vertical(add);
    ui.end_row();
}

impl App {
    pub(super) fn backup_tab(&mut self, ui: &mut egui::Ui) {
        if self.setup.is_some() {
            return self.setup_view(ui);
        }
        egui::ScrollArea::vertical().id_salt("backup_scroll").auto_shrink(false).show(ui, |ui| {
            ui.heading("Backup");
            ui.add_space(6.0);
            self.config_error_card(ui);
            if !self.saved.is_ready() {
                if self.cfg_error.is_none() {
                    self.welcome(ui);
                }
                return;
            }
            self.schedule_notice(ui);
            self.backup_state(ui);
            self.backup_overview(ui);

            // Der neueste Lauf steht schon oben
            if self.history.len() > 1 {
                ui::section(ui, "Frühere Läufe", |ui| {
                    self.history_list(ui);
                });
            }
            self.backup_log(ui);
        });
    }

    /// Der Zeitplan ist an, wird aber nicht sichern: Das gehört hierher und nicht nur in den Tab „Zeitplan“.
    fn schedule_notice(&mut self, ui: &mut egui::Ui) {
        let Some(problem) = self.schedule_problem() else { return };
        ui::notice(ui, Tone::Warn, |ui| {
            ui.label(problem);
            if ui.button("Zum Zeitplan").clicked() {
                self.goto(ui.ctx(), Tab::Schedule);
            }
        });
        ui.add_space(6.0);
    }

    /// Verlauf ohne den neuesten Lauf; ein Klick zeigt den vollen Text (Fehlermeldungen sind oft länger als die Zeile).
    fn history_list(&mut self, ui: &mut egui::Ui) {
        let mut toggle = None;
        for (i, h) in self.history.iter().enumerate().skip(1) {
            let (name, tone) = match h.result {
                crate::config::RunResult::Ok => ("Erfolgreich", Tone::Ok),
                crate::config::RunResult::Cancelled => ("Abgebrochen", Tone::Warn),
                crate::config::RunResult::Failed => ("Fehlgeschlagen", Tone::Err),
            };
            let summary = ui::run_summary(&h.summary);
            let open = self.open_run == Some(i);
            let r = ui::row(ui, 26.0, i, open, true, &format!("{} {name}", h.time), |ui| {
                ui::cell(ui, 120.0, RichText::new(ui::log_time(&h.time)).color(pal(ui).muted));
                ui.allocate_ui_with_layout(egui::vec2(125.0, ui.available_height()), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.set_min_width(125.0);
                    ui::badge(ui, name, tone);
                });
                ui::cell(ui, ui.available_width(), RichText::new(summary));
            });
            if r.clicked() {
                toggle = Some(if open { None } else { Some(i) });
            }
            if open {
                egui::Frame::new().inner_margin(Margin { left: 12, right: 6, top: 4, bottom: 8 }).show(ui, |ui| {
                    ui.add(egui::Label::new(&h.summary).wrap());
                });
            }
        }
        if let Some(t) = toggle {
            self.open_run = t;
        }
    }

    /// Oberer Bereich: laufendes Backup mit Fortschritt, sonst letzter Lauf, nächster Termin und Startknopf.
    fn backup_state(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let bar_width = |ui: &egui::Ui| (ui.available_width() - 110.0).max(80.0);
        if self.backup_running {
            // Aktueller Schritt als Titel
            let title = self.log.iter().rev().find(|l| !l.starts_with("Snapshot")).cloned().unwrap_or_else(|| "Backup startet …".into());
            ui.label(RichText::new(title).size(17.0));
            ui.horizontal(|ui| {
                // Ohne Vorabzählung gibt es keinen Prozentwert: dann nur der Text
                if self.progress_scanned || self.progress_text.is_empty() {
                    let w = if self.progress_text.is_empty() { bar_width(ui) } else { 200.0 };
                    ui.add(ui::progress(self.progress, w));
                }
                if !self.progress_text.is_empty() {
                    ui.label(&self.progress_text);
                }
                let cancelling = self.cancel.load(Ordering::Relaxed);
                if ui.add_enabled(!cancelling, egui::Button::new("Abbrechen")).clicked() {
                    self.cancel.store(true, Ordering::Relaxed);
                }
            });
            return;
        }
        // Backup in einem anderen Prozess (Zeitplan): anzeigen und abbrechen lassen
        if let Some(run) = self.external_run.clone() {
            let title = match run.started {
                Some(t) => format!("Zeitplan-Backup läuft seit {}", t.format("%H:%M")),
                None => "Zeitplan-Backup läuft".to_string(),
            };
            ui.label(RichText::new(title).size(17.0));
            if !run.text.is_empty() {
                ui::hint(ui, &run.text);
            }
            ui.horizontal(|ui| {
                if run.detail.is_empty() {
                    ui.add(ui::progress(run.percent, bar_width(ui)));
                } else {
                    ui.label(&run.detail);
                }
                if ui.add_enabled(!self.external_cancel, egui::Button::new("Abbrechen")).clicked() {
                    crate::config::request_cancel();
                    self.external_cancel = true;
                }
            });
            if self.external_cancel {
                ui::hint(ui, "Abbruch angefordert – der Lauf endet nach dem aktuellen Schritt.");
            }
            return;
        }

        let now = chrono::Local::now().naive_local();
        let (text, tone) = self.last_run.as_deref().map_or(("Noch kein Backup gelaufen".to_string(), Tone::Neutral), |l| ui::last_run_sentence(l, now, |t| crate::scheduled::is_overdue(now, t, &self.saved, self.sched.activated)));
        ui.horizontal_wrapped(|ui| {
            let color = if tone == Tone::Ok { pal(ui).text } else { tone.color(ui) };
            ui.label(RichText::new(text).size(17.0).color(color));
        });
        // Bei einem Fehlschlag den Grund gleich nennen
        if tone == Tone::Err && let Some(reason) = self.last_run.as_deref().and_then(|l| l.lines().find_map(|l| l.strip_prefix("FEHLER: "))) {
            ui.label(reason);
        }
        if let Some(until) = self.active_pause() {
            ui.label(RichText::new(format!("Zeitplan pausiert bis {}", until.format("%d.%m. %H:%M"))).color(pal(ui).warn));
        } else if !self.sched.activated {
            ui::hint(ui, "Kein Zeitplan eingerichtet, Backups laufen nur von Hand.");
        } else if let Ok(Some(t)) = schedule::next_slot(now, &self.saved.schedule_times, &self.saved.schedule_days) {
            ui::hint(ui, &format!("Nächster Termin: {}", t.format("%d.%m. um %H:%M")));
        }
        ui.add_space(5.0);
        if ui.add_enabled(!self.busy, ui::primary("Backup starten")).on_disabled_hover_text("Geht, sobald die laufende Aufgabe fertig ist.").clicked() {
            self.start_backup(&ctx);
        }
        if self.unsaved_settings() {
            ui::hint(ui, "Nicht gespeicherte Änderungen in den Einstellungen gelten für das Backup noch nicht.");
        }
        ui::status(ui, &self.status);
        // Der Start kann schon an ungültigen Einstellungen scheitern
        if let Some(e) = self.log.last().filter(|l| l.starts_with("FEHLER") && tone != Tone::Err) {
            ui::status(ui, e);
        }
    }

    fn backup_overview(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        ui::section(ui, "Übersicht", |ui| {
            egui::Grid::new("facts").num_columns(2).min_col_width(110.0).spacing([18.0, 7.0]).show(ui, |ui| {
                // Niedrige Zeilen, damit Beschriftung und Wert auf einer Höhe stehen
                ui.spacing_mut().interact_size.y = 20.0;
                fact(ui, "Ordner", |ui| {
                    const SHOWN: usize = 4;
                    for s in self.saved.sources.iter().take(SHOWN) {
                        ui.add(egui::Label::new(s).truncate());
                    }
                    if self.saved.sources.len() > SHOWN {
                        ui::hint(ui, &format!("und {} weitere", self.saved.sources.len() - SHOWN));
                    }
                });
                fact(ui, "Zeitplan", |ui| {
                    ui.label(if self.sched.activated { schedule_summary(&self.saved) } else { "nicht eingerichtet".into() });
                });
                fact(ui, "Aufbewahrung", |ui| {
                    ui.label(ui::retention_text(self.saved.retention()));
                });
                fact(ui, "Repository", |ui| {
                    ui.horizontal_wrapped(|ui| {
                        match &self.overview {
                            Some(o) => {
                                ui.label(format!("{} in {} Sicherungsständen", ui::human_bytes(o.size), o.snapshots));
                                if let Some(f) = o.free {
                                    let low = job::low_space_warning(Some(f), self.saved.warn_free_gb).is_some();
                                    let text = RichText::new(format!("{} frei auf dem NAS{}", ui::human_bytes(f), if low { ", wird knapp" } else { "" }));
                                    ui.label(text.color(if low { pal(ui).warn } else { pal(ui).muted }));
                                }
                            }
                            None => ui::hint(ui, "Größe noch nicht geladen"),
                        }
                        if ui.add_enabled(self.overview_task.is_none(), egui::Button::new(if self.overview.is_some() { "Aktualisieren" } else { "Laden" }).small()).on_hover_text("Verbindet kurz mit dem NAS (F5)").clicked() {
                            self.load_overview(&ctx);
                        }
                    });
                    ui::status(ui, &self.overview_msg);
                });
                let due = crate::config::check_due(self.last_check.as_ref(), self.saved.check_interval_days, chrono::Local::now().naive_local());
                match &self.last_check {
                    Some(c) => fact(ui, "Letzte Prüfung", |ui| {
                        let text = RichText::new(format!("{}{}", c.time.format("%d.%m.%Y %H:%M"), if c.ok { "" } else { ", fehlgeschlagen" }));
                        ui.label(if !c.ok { text.color(pal(ui).err) } else if due { text.color(pal(ui).warn) } else { text });
                    }),
                    None if self.saved.check_interval_days > 0 => fact(ui, "Letzte Prüfung", |ui| ui::hint(ui, "noch keine, läuft automatisch mit dem Zeitplan")),
                    None => {}
                }
                if let Some(v) = &self.new_version {
                    fact(ui, "Update", |ui| {
                        if ui.link(format!("Version {v} ist verfügbar")).clicked() {
                            update::open_url(update::RELEASES_URL);
                        }
                    });
                }
            });
        });
    }

    fn backup_log(&self, ui: &mut egui::Ui) {
        let from_disk: Vec<String>;
        let lines: &[String] = if self.log.is_empty() {
            from_disk = self.last_run.as_deref().map(|l| l.lines().skip(1).map(String::from).collect()).unwrap_or_default();
            &from_disk
        } else {
            &self.log
        };
        if lines.is_empty() {
            return;
        }
        // Bei Lauf oder Fehler offen. Der Zustand steckt in der ID, damit ein Wechsel das Protokoll von selbst öffnet
        // und es sich trotzdem von Hand auf- und zuklappen lässt
        let open = self.backup_running || lines.iter().any(|l| l.starts_with("FEHLER") || l.starts_with("Warnung"));
        ui.add_space(10.0);
        egui::CollapsingHeader::new(RichText::new("Protokoll").strong().size(15.5)).id_salt(("log", open)).default_open(open).show(ui, |ui| {
            egui::ScrollArea::vertical().id_salt("log").stick_to_bottom(true).auto_shrink([false, true]).max_height(240.0).show(ui, |ui| {
                for l in lines {
                    let p = pal(ui);
                    let color = if l.starts_with("FEHLER") { p.err } else if l.starts_with("Warnung") { p.warn } else { p.text };
                    ui.label(RichText::new(l).monospace().color(color));
                }
            });
        });
    }
}
