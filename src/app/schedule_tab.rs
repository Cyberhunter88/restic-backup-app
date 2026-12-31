use super::*;

/// Schnellauswahl der Uhrzeiten (auch in der Einrichtung). Einmal täglich liegt am Mittag: Nachts ist ein PC meist aus,
/// und das Nachholen fiele dann jeden Morgen in den Start des Rechners.
pub(super) const PRESETS: [(&str, &[&str]); 5] = [
    ("1× täglich", &["12:00"]),
    ("2× täglich", &["08:00", "20:00"]),
    ("Alle 6 Stunden", &["00:00", "06:00", "12:00", "18:00"]),
    ("Alle 3 Stunden", &["00:00", "03:00", "06:00", "09:00", "12:00", "15:00", "18:00", "21:00"]),
    ("Stündlich", &["00:00", "01:00", "02:00", "03:00", "04:00", "05:00", "06:00", "07:00", "08:00", "09:00", "10:00", "11:00", "12:00", "13:00", "14:00", "15:00", "16:00", "17:00", "18:00", "19:00", "20:00", "21:00", "22:00", "23:00"]),
];

impl App {
    /// Schalter, Zustand und nächster Termin auf einen Blick.
    fn schedule_state(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        ui.add_space(4.0);
        let on = self.schedule_on();
        let ready = self.saved.is_ready() && self.cfg_error.is_none();
        let clicked = ui
            .add_enabled_ui(!self.busy && (ready || on), |ui| ui::switch(ui, on, "Automatisch sichern").on_disabled_hover_text(if ready { "Geht, sobald die laufende Aufgabe fertig ist." } else { "Zuerst das Backup einrichten (Tab „Backup“)." }).clicked())
            .inner;
        if clicked {
            if on {
                self.remove_schedule(&ctx);
            } else if let Err(e) = self.install_schedule(&ctx) {
                self.status = format!("FEHLER: {e:#}");
            }
        }
        if !ready && !on {
            ui::hint(ui, "Der Zeitplan lässt sich einschalten, sobald NAS, Freigabe und Ordner gespeichert sind.");
        }
        let next = schedule::next_slot(crate::clock::now(), &self.saved.schedule_times, &self.saved.schedule_days).ok().flatten();
        if let Some(p) = self.schedule_problem() {
            ui.label(RichText::new(p).color(pal(ui).warn));
        } else if on {
            let (text, tone) = match (self.active_pause(), next) {
                (Some(until), _) => (format!("Pausiert bis {}", until.strftime("%d.%m.%Y %H:%M")), Tone::Warn),
                (None, Some(t)) => (format!("Nächster Termin {}", t.strftime("%d.%m. um %H:%M")), Tone::Ok),
                (None, None) => ("Kein Termin: Uhrzeit oder Wochentag fehlt".into(), Tone::Warn),
            };
            ui::badge(ui, &text, tone);
        } else if ready {
            ui::hint(ui, "Aus. Backups laufen nur von Hand.");
        }
        ui::status(ui, &self.status);
    }

    /// Übernimmt geänderte Zeiten: speichern und, wenn der Zeitplan an ist, im System erneuern.
    pub(super) fn apply_schedule(&mut self, ctx: &egui::Context) {
        let r = if self.schedule_on() { self.install_schedule(ctx) } else { self.save_schedule().map(|()| self.status = "Gespeichert. Der Zeitplan ist ausgeschaltet.".into()) };
        if let Err(e) = r {
            self.status = format!("FEHLER: {e:#}");
        }
    }

    pub(super) fn schedule_tab(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        // Nur bei offenen Änderungen, dann aber immer sichtbar
        if self.unsaved_schedule() {
            egui::Panel::bottom("schedule_bar").frame(Frame::new().fill(pal(ui).bg).inner_margin(Margin::symmetric(0, 8))).show(ui, |ui| {
                ui.horizontal(|ui| {
                    if ui.add_enabled(!self.busy, ui::primary("Übernehmen")).on_hover_text("Strg+S").on_disabled_hover_text("Geht, sobald die laufende Aufgabe fertig ist.").clicked() {
                        self.apply_schedule(&ctx);
                    }
                    if ui.button("Verwerfen").on_hover_text("Zurück zum gespeicherten Zeitplan").clicked() {
                        self.cfg = self.cfg.with_schedule_of(&self.saved);
                        self.status.clear();
                    }
                    ui.label(RichText::new("Nicht übernommene Änderungen").color(pal(ui).warn));
                });
            });
        }
        ui.heading("Zeitplan");
        egui::ScrollArea::vertical().id_salt("schedule_scroll").auto_shrink(false).show(ui, |ui| {
            self.schedule_state(ui);
            ui::section(ui, "Wann soll gesichert werden?", |ui| {
                ui.label("Schnellauswahl");
                ui.horizontal_wrapped(|ui| {
                    for (name, times) in PRESETS {
                        if ui.add(egui::Button::new(name).selected(self.cfg.schedule_times == times)).clicked() {
                            self.cfg.schedule_times = times.iter().map(|t| t.to_string()).collect();
                        }
                    }
                });
                ui.add_space(4.0);
                ui.label("Uhrzeiten");
                let mut del = None;
                ui.horizontal_wrapped(|ui| {
                    for (i, t) in self.cfg.schedule_times.iter().enumerate() {
                        if ui.button(format!("{t}  ×")).on_hover_text("Entfernen").clicked() {
                            del = Some(i);
                        }
                    }
                });
                if let Some(i) = del {
                    self.cfg.schedule_times.remove(i);
                }
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.sched.new_time).hint_text("HH:MM").desired_width(80.0));
                    if ui.button("Uhrzeit hinzufügen").clicked() {
                        match schedule::parse_time(self.sched.new_time.trim()) {
                            Ok((h, m)) => {
                                let t = format!("{h:02}:{m:02}");
                                if !self.cfg.schedule_times.contains(&t) {
                                    self.cfg.schedule_times.push(t);
                                    self.cfg.schedule_times.sort();
                                }
                                self.status.clear();
                            }
                            Err(_) => self.status = "FEHLER: Uhrzeit bitte als HH:MM angeben (z. B. 14:30).".into(),
                        }
                    }
                });
                ui.add_space(4.0);
                ui.label("Wochentage");
                ui.horizontal(|ui| {
                    for (i, d) in ["Mo", "Di", "Mi", "Do", "Fr", "Sa", "So"].iter().enumerate() {
                        ui.toggle_value(&mut self.cfg.schedule_days[i], *d);
                    }
                });
                ui::hint_long(
                    ui,
                    "hint_catchup",
                    "Verpasste Läufe werden nachgeholt, z. B. wenn der Rechner aus war.",
                    "Der Zeitplan startet das Programm zu den Uhrzeiten, bei der Anmeldung, beim Entsperren und alle 10 Minuten (Windows zusätzlich beim Aufwachen und sobald ein Netzwerk verbunden ist); gesichert wird nur, wenn seit dem letzten geplanten Termin noch kein Backup gelang. War der Rechner aus, wird also einmal nachgeholt (auch nach Tagen). Ist das NAS nicht erreichbar (z. B. unterwegs), wird der Lauf übersprungen und später erneut versucht – ohne Fehler im Verlauf. Schlägt ein Lauf fehl, versucht es der Zeitplan nach 5 Minuten erneut, danach nach 15 Minuten, einer Stunde und dann alle zwei Stunden; eine Desktop-Meldung kommt erst beim zweiten Fehlschlag in Folge. Ein abgebrochenes Backup zählt nicht als Fehlschlag. Nach einer Programm-Aktualisierung wird der Zeitplan beim Start der App automatisch erneuert.",
                );
                #[cfg(windows)]
                ui::hint(ui, "Der Taskplaner-Task läuft unter deinem Benutzer und nutzt die Freigabe direkt per UNC-Pfad.");
            });
            ui::section(ui, "Laptop und Pause", |ui| {
                ui.checkbox(&mut self.cfg.only_on_ac, "Nur am Netzteil sichern");
                #[cfg(windows)]
                ui.checkbox(&mut self.cfg.wake_to_run, "Rechner zu den Uhrzeiten aus dem Standby wecken").on_hover_text("Windows weckt den Rechner nur, wenn in den Energieoptionen „Zeitgeber zur Aktivierung zulassen“ eingeschaltet ist.");
                ui.horizontal(|ui| {
                    ui.label("Warnen nach");
                    ui.add(egui::DragValue::new(&mut self.cfg.warn_after_days).range(0..=60).suffix(" Tagen"));
                    ui.label("ohne Backup (0 = aus)");
                });
                ui::hint(ui, "Die Warnung erscheint als Desktop-Meldung, höchstens einmal täglich.");
                ui.separator();
                match self.active_pause() {
                    Some(until) => {
                        ui.label(RichText::new(format!("Zeitplan pausiert bis {}", until.strftime("%d.%m.%Y %H:%M"))).color(pal(ui).warn));
                    }
                    None => ui::hint(ui, "Eine Pause hält nur den Zeitplan an, von Hand geht ein Backup immer."),
                }
                ui.horizontal(|ui| {
                    let now = crate::clock::now();
                    if ui.button("Bis morgen früh pausieren").clicked() {
                        self.set_pause(Some(ui::tomorrow_morning(now)));
                    }
                    if ui.button("1 Woche pausieren").clicked() {
                        self.set_pause(Some(now + crate::clock::SignedDuration::from_hours(24 * 7)));
                    }
                    if ui.add_enabled(self.active_pause().is_some(), egui::Button::new("Fortsetzen")).clicked() {
                        self.set_pause(None);
                    }
                });
            });
            ui::section(ui, "Autostart", |ui| {
                if ui.checkbox(&mut self.autostart, "Programm beim Anmelden automatisch starten (minimiert)").changed() {
                    self.status = match crate::autostart::set(self.autostart) {
                        Ok(()) if self.autostart => "Autostart eingerichtet.".into(),
                        Ok(()) => "Autostart entfernt.".into(),
                        Err(e) => {
                            self.autostart = crate::autostart::is_enabled();
                            format!("FEHLER: {e:#}")
                        }
                    };
                }
                ui::hint(ui, "Der Zeitplan läuft unabhängig vom Autostart.");
                #[cfg(unix)]
                ui::hint_long(ui, "hint_linger", "Linux: Der Timer läuft nur bei angemeldetem Benutzer.", "Für Backups auch ohne Anmeldung: sudo loginctl enable-linger $USER");
            });
            #[cfg(unix)]
            ui::section(ui, "Verbindung zum NAS (Linux)", |ui| {
                if self.sched.mount_ready {
                    ui.label(RichText::new("Die Freigabe wird ohne Passwort-Abfrage verbunden, auch bei geplanten Backups.").color(pal(ui).ok));
                } else {
                    ui.label(RichText::new("Jedes Verbinden fragt noch nach deinem Benutzer-Passwort, geplante Backups scheitern daran.").color(pal(ui).warn));
                    if ui.add_enabled(!self.busy, egui::Button::new("Jetzt einrichten")).on_hover_text("Fragt einmalig nach deinem Benutzer-Passwort und trägt die Freigabe in /etc/fstab ein.").clicked() {
                        let cfg = self.saved.clone();
                        self.status = "Richte die Verbindung ein …".into();
                        self.spawn(ui.ctx(), "Richtet Verbindung ein …", move |tx| {
                            let _ = tx.send(Msg::SchedDone(match smb::setup_fstab(&cfg) {
                                Ok(()) => "Eingerichtet: ab jetzt ohne Passwort-Abfrage.".into(),
                                Err(e) => format!("FEHLER: {e:#}"),
                            }));
                        });
                    }
                }
                egui::CollapsingHeader::new(RichText::new("Mehr dazu").color(pal(ui).muted).size(13.0)).id_salt("hint_fstab").show(ui, |ui| {
                    ui::hint(ui, "Die Einrichtung geschieht einmalig und automatisch beim ersten Verbinden aus dem Fenster. Die App trägt dafür eine Zeile mit „user,noauto“ in /etc/fstab ein (die alte Datei bleibt als /etc/fstab.restic-backup-app.bak erhalten). Ändern sich NAS, Freigabe oder Benutzer, wird die Zeile beim nächsten Verbinden ersetzt. Von Hand ginge es mit dieser Zeile:");
                    let mut line = smb::fstab_line(&self.saved).unwrap_or_default();
                    ui.add(egui::TextEdit::multiline(&mut line).code_editor().desired_rows(2).desired_width(f32::INFINITY));
                });
            });
            // Bei Problemen von selbst offen (Zustand in der ID, wie beim Protokoll im Backup-Tab)
            let trouble = self.sched.failures.is_some() || self.schedule_problem().is_some();
            ui.add_space(10.0);
            egui::CollapsingHeader::new(RichText::new("Diagnose").strong().size(15.5)).id_salt(("diag", trouble)).default_open(trouble).show(ui, |ui| {
                self.schedule_facts(ui);
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui.button("Zeitplan prüfen").on_hover_text("Zeigt, was ein Zeitplan-Lauf jetzt täte. Startet kein Backup.").clicked() {
                        self.check_schedule(ui.ctx());
                    }
                    if ui.button("Aktualisieren").clicked() {
                        self.load_schedule_status(ui.ctx());
                    }
                });
                // Die Auskunft ist kein Erfolg, nur Fehler und Warnungen bekommen Farbe
                if !self.sched.check.is_empty() {
                    let color = match ui::status_tone(&self.sched.check) {
                        Tone::Ok => pal(ui).text,
                        t => t.color(ui),
                    };
                    ui.label(RichText::new(&self.sched.check).color(color));
                }
                ui.separator();
                ui.label(RichText::new("Letzte Entscheidungen des Zeitplans").color(pal(ui).muted).size(13.0));
                if self.sched.log.is_empty() {
                    ui::hint(ui, "Noch keine Einträge.");
                }
                for (time, msg) in &self.sched.log {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(ui::log_time(time)).monospace().color(pal(ui).muted).size(13.0));
                        ui.label(RichText::new(msg).size(13.0));
                    });
                }
            });
        });
    }

    /// Kennzahlen der Diagnose. Lange Werte (Pfade, Hinweise) brechen um.
    fn schedule_facts(&self, ui: &mut egui::Ui) {
        let p = pal(ui);
        let plain = |t: String| RichText::new(t);
        ui::labeled(ui, "Zeitplan im System", match &self.sched.status {
            None => RichText::new("wird abgefragt …").color(p.muted),
            Some(s) if !s.installed => RichText::new("nicht eingerichtet").color(p.muted),
            Some(s) if !s.active => RichText::new("eingerichtet, aber deaktiviert").color(p.err),
            Some(_) => RichText::new("aktiv").color(p.ok),
        });
        if let Some(s) = self.sched.status.as_ref().filter(|s| s.installed) {
            if let Some(exe) = &s.exe {
                ui::labeled(ui, "Programmdatei", if s.exe_exists { RichText::new(exe).color(p.muted) } else { RichText::new(format!("{exe} fehlt! Schalte den Zeitplan aus und wieder ein.")).color(p.err) });
            }
            ui::labeled(ui, "Letzter Start", plain(match (&s.last_run, &s.result) {
                (Some(t), Some(r)) => format!("{t} ({r})"),
                (Some(t), None) => t.clone(),
                (None, Some(r)) => r.clone(),
                (None, None) => "noch keiner".into(),
            }));
        }
        ui::labeled(ui, "Letztes Backup", plain(self.sched.last_success.map_or("noch keins".to_string(), |t| t.strftime("%d.%m.%Y %H:%M").to_string())));
        if let Some((count, failed)) = self.sched.failures {
            let next = failed + crate::clock::SignedDuration::from_mins(crate::scheduled::retry_delay_minutes(count));
            ui::labeled(ui, "Fehlversuche", RichText::new(format!("{count} in Folge, zuletzt {}, nächster Versuch ab {}", failed.strftime("%d.%m. %H:%M"), next.strftime("%H:%M"))).color(p.warn));
        }
        if !self.sched.mount_ready {
            ui::labeled(ui, "Verbindung", RichText::new("noch nicht eingerichtet (siehe „Verbindung zum NAS“ oben)").color(p.err));
        }
    }
}
