use super::*;

impl App {
    /// Zustand und nächster Termin auf einen Blick.
    fn schedule_state(&self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        let next = schedule::next_slot(chrono::Local::now().naive_local(), &self.saved.schedule_times, &self.saved.schedule_days).ok().flatten();
        let (text, tone) = match &self.sched.status {
            None => ("Zustand wird abgefragt …".to_string(), Tone::Neutral),
            Some(s) if !s.installed => ("Nicht eingerichtet, Backups laufen nur von Hand".into(), Tone::Neutral),
            Some(s) if !s.active => ("Eingerichtet, aber im System deaktiviert".into(), Tone::Err),
            Some(_) => match (self.active_pause(), next) {
                (Some(until), _) => (format!("Pausiert bis {}", until.format("%d.%m.%Y %H:%M")), Tone::Warn),
                (None, Some(t)) => (format!("Aktiv, nächster Termin {}", t.format("%d.%m. um %H:%M")), Tone::Ok),
                (None, None) => ("Aktiv, aber ohne Termin (Uhrzeit oder Wochentag fehlt)".into(), Tone::Warn),
            },
        };
        ui::badge(ui, &text, tone);
        if self.cfg.schedule_times != self.saved.schedule_times || self.cfg.schedule_days != self.saved.schedule_days {
            ui.label(RichText::new("Die geänderten Zeiten gelten erst nach „Zeitplan aktivieren“.").color(pal(ui).warn));
        }
    }

    pub(super) fn schedule_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading("Zeitplan");
        if self.busy {
            ui::hint(ui, "Gesperrt, solange ein Lauf aktiv ist.");
        }
        let locked = self.busy;
        egui::ScrollArea::vertical().id_salt("schedule_scroll").auto_shrink(false).show(ui, |ui| {
            ui.add_enabled_ui(!locked, |ui| {
            self.schedule_state(ui);
            ui::section(ui, "Wann soll gesichert werden?", |ui| {
                ui.label("Schnellauswahl");
                ui.horizontal_wrapped(|ui| {
                    for (name, times) in [
                        ("1× täglich", &["02:00"][..]),
                        ("2× täglich", &["08:00", "20:00"]),
                        ("Alle 6 Stunden", &["00:00", "06:00", "12:00", "18:00"]),
                        ("Alle 3 Stunden", &["00:00", "03:00", "06:00", "09:00", "12:00", "15:00", "18:00", "21:00"]),
                        ("Stündlich", &["00:00", "01:00", "02:00", "03:00", "04:00", "05:00", "06:00", "07:00", "08:00", "09:00", "10:00", "11:00", "12:00", "13:00", "14:00", "15:00", "16:00", "17:00", "18:00", "19:00", "20:00", "21:00", "22:00", "23:00"]),
                    ] {
                        if ui.button(name).clicked() {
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
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui.add(ui::primary("Zeitplan aktivieren")).clicked() {
                        // Das Einrichten selbst (PowerShell bzw. systemctl) läuft im Hintergrund, damit das Fenster
                        // nicht einfriert; `Msg::SchedDone` bringt den Statustext und lädt die Diagnose neu
                        match self.save_config() {
                            Err(e) => self.status = format!("FEHLER: {e:#}"),
                            Ok(()) => {
                                let (times, days, opts, summary) = (self.cfg.schedule_times.clone(), self.cfg.schedule_days, self.sched_opts(), self.schedule_summary());
                                #[cfg(unix)]
                                let cfg = self.cfg.clone();
                                self.status = "Richte Zeitplan ein …".into();
                                self.spawn(ui.ctx(), move |tx| {
                                    let msg = match schedule::install(&times, &days, opts) {
                                        Ok(()) => format!("Zeitplan aktiv: {summary}."),
                                        Err(e) => format!("FEHLER: {e:#}"),
                                    };
                                    // Geplante Läufe können keinen Passwort-Dialog bestätigen: das Einbinden gleich mit einrichten
                                    #[cfg(unix)]
                                    let msg = match smb::setup_fstab(&cfg) {
                                        Err(e) if !msg.starts_with("FEHLER") => format!("Warnung: Zeitplan aktiv, aber das Einbinden ohne Rückfrage ist nicht eingerichtet ({e:#}). Geplante Läufe können die Freigabe so nicht einbinden – siehe „Automatisches Einbinden (Linux)“ unten."),
                                        _ => msg,
                                    };
                                    let _ = tx.send(Msg::SchedDone(msg));
                                });
                            }
                        }
                    }
                    if ui.add_enabled(self.sched.activated || self.sched.status.as_ref().is_none_or(|s| s.installed), egui::Button::new("Zeitplan entfernen")).clicked() {
                        self.status = "Entferne Zeitplan …".into();
                        self.spawn(ui.ctx(), move |tx| {
                            let msg = match schedule::remove() {
                                Ok(()) => "Zeitplan entfernt.".to_string(),
                                Err(e) => format!("FEHLER: {e:#}"),
                            };
                            let _ = tx.send(Msg::SchedDone(msg));
                        });
                    }
                });
                ui::status(ui, &self.status);
                ui::hint_long(
                    ui,
                    "hint_catchup",
                    "Änderungen gelten erst nach „Zeitplan aktivieren“. Verpasste Läufe werden nachgeholt.",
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
                ui::hint(ui, "Gilt nach „Zeitplan aktivieren“ bzw. „Speichern“. Die Warnung erscheint als Desktop-Meldung, höchstens einmal täglich.");
                ui.separator();
                match self.active_pause() {
                    Some(until) => {
                        ui.label(RichText::new(format!("Zeitplan pausiert bis {}", until.format("%d.%m.%Y %H:%M"))).color(pal(ui).warn));
                    }
                    None => {
                        ui.label("Der Zeitplan ist nicht pausiert.");
                    }
                }
                ui.horizontal(|ui| {
                    let now = chrono::Local::now().naive_local();
                    if ui.button("Bis morgen früh pausieren").clicked() {
                        self.set_pause(Some(ui::tomorrow_morning(now)));
                    }
                    if ui.button("1 Woche pausieren").clicked() {
                        self.set_pause(Some(now + chrono::Duration::days(7)));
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
            ui::section(ui, "Automatisches Einbinden (Linux)", |ui| {
                if self.sched.mount_ready {
                    ui.label(RichText::new("Eingerichtet: Die Freigabe wird ohne Passwort-Abfrage eingebunden, auch im Zeitplan.").color(pal(ui).ok));
                } else {
                    ui.label(RichText::new("Noch nicht eingerichtet: Jedes Einbinden fragt nach deinem Benutzer-Passwort, geplante Läufe scheitern.").color(pal(ui).warn));
                    if ui.add_enabled(!self.busy, egui::Button::new("Jetzt einrichten")).on_hover_text("Fragt einmalig nach deinem Benutzer-Passwort und trägt die Freigabe in /etc/fstab ein.").clicked() {
                        let cfg = self.cfg.clone();
                        self.status = "Richte das Einbinden ein …".into();
                        self.spawn(ui.ctx(), move |tx| {
                            let _ = tx.send(Msg::SchedDone(match smb::setup_fstab(&cfg) {
                                Ok(()) => "Einbinden eingerichtet: ab jetzt ohne Passwort-Abfrage.".into(),
                                Err(e) => format!("FEHLER: {e:#}"),
                            }));
                        });
                    }
                }
                ui::hint_long(ui, "hint_fstab", "Die Einrichtung geschieht einmalig und automatisch beim ersten Einbinden aus dem Fenster.", "Die App trägt dafür eine Zeile mit „user,noauto“ in /etc/fstab ein (die alte Datei bleibt als /etc/fstab.restic-backup-app.bak erhalten). Ändern sich NAS, Freigabe oder Benutzer, wird die Zeile beim nächsten Einbinden ersetzt. Von Hand ginge es mit dieser Zeile:");
                let mut line = smb::fstab_line(&self.cfg).unwrap_or_default();
                ui.add(egui::TextEdit::multiline(&mut line).code_editor().desired_rows(2).desired_width(f32::INFINITY));
            });
            // Bei Problemen von selbst offen (Zustand in der ID, wie beim Protokoll im Backup-Tab)
            let trouble = self.sched.failures.is_some() || !self.sched.mount_ready || self.sched.status.as_ref().is_some_and(|s| s.installed && (!s.active || !s.exe_exists));
            ui.add_space(10.0);
            egui::CollapsingHeader::new(RichText::new("Diagnose").strong().size(15.5)).id_salt(("diag", trouble)).default_open(trouble).show(ui, |ui| {
                egui::Grid::new("sched_diag").num_columns(2).spacing([18.0, 6.0]).show(ui, |ui| {
                    ui.label("Zeitplan im System");
                    match &self.sched.status {
                        None => ui.label(RichText::new("wird abgefragt …").color(pal(ui).muted)),
                        Some(s) if !s.installed => ui.label(RichText::new("nicht eingerichtet").color(pal(ui).warn)),
                        Some(s) if !s.active => ui.label(RichText::new("eingerichtet, aber deaktiviert").color(pal(ui).err)),
                        Some(_) => ui.label(RichText::new("aktiv").color(pal(ui).ok)),
                    };
                    ui.end_row();
                    if let Some(s) = self.sched.status.as_ref().filter(|s| s.installed) {
                        if let Some(exe) = &s.exe {
                            ui.label("Programmdatei");
                            if s.exe_exists {
                                ui.label(RichText::new(exe).color(pal(ui).muted));
                            } else {
                                ui.label(RichText::new(format!("{exe} – fehlt! „Zeitplan aktivieren“ richtet ihn neu ein.")).color(pal(ui).err));
                            }
                            ui.end_row();
                        }
                        ui.label("Letzter Start");
                        ui.label(match (&s.last_run, &s.result) {
                            (Some(t), Some(r)) => format!("{t} ({r})"),
                            (Some(t), None) => t.clone(),
                            (None, Some(r)) => r.clone(),
                            (None, None) => "noch keiner".into(),
                        });
                        ui.end_row();
                    }
                    ui.label("Letztes Backup");
                    ui.label(self.sched.last_success.map_or("noch keins".to_string(), |t| t.format("%d.%m.%Y %H:%M").to_string()));
                    ui.end_row();
                    if let Some((count, failed)) = self.sched.failures {
                        let next = failed + chrono::Duration::minutes(crate::scheduled::retry_delay_minutes(count));
                        ui.label("Fehlversuche");
                        ui.label(RichText::new(format!("{count} in Folge, zuletzt {} – nächster Versuch ab {}", failed.format("%d.%m. %H:%M"), next.format("%H:%M"))).color(pal(ui).warn));
                        ui.end_row();
                    }
                    if !self.sched.mount_ready {
                        ui.label("Einbinden");
                        ui.label(RichText::new("nicht eingerichtet – geplante Läufe können die Freigabe nicht einbinden (siehe „Automatisches Einbinden“ unten)").color(pal(ui).err));
                        ui.end_row();
                    }
                });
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
        });
    }
}
