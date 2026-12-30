use super::*;

/// Liste mit Löschknopf je Eintrag.
fn removable_list(ui: &mut egui::Ui, items: &mut Vec<String>) {
    let mut del = None;
    for (i, s) in items.iter().enumerate() {
        ui.horizontal(|ui| {
            if ui.add(egui::Button::new("×").frame(false)).on_hover_text("Entfernen").clicked() {
                del = Some(i);
            }
            ui.add(egui::Label::new(s).truncate());
        });
    }
    if let Some(i) = del {
        items.remove(i);
    }
}

/// Beschriftetes Textfeld in einem Grid.
pub(super) fn field(ui: &mut egui::Ui, label: &str, value: &mut String, hint: &str) {
    ui.label(label);
    ui.add(egui::TextEdit::singleline(value).desired_width(340.0).hint_text(hint));
    ui.end_row();
}

pub(super) fn secret_field(ui: &mut egui::Ui, label: &str, value: &mut String, hint: &str) {
    ui.label(label);
    ui.add(egui::TextEdit::singleline(value).password(true).desired_width(340.0).hint_text(hint));
    ui.end_row();
}

impl App {
    /// Notfall-Zugang: Ohne das Repository-Passwort ist das Backup wertlos, und es liegt nur im Schlüsselbund dieses
    /// Rechners. Anzeigen und Kopieren, dazu ein Hinweis, bis der Nutzer bestätigt, dass er es aufbewahrt.
    fn repo_password_backup(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let body = |app: &mut App, ui: &mut egui::Ui| {
            ui.label("Ohne das Repository-Passwort lässt sich das Backup nicht wiederherstellen, auch nicht von einem anderen Rechner. Es liegt nur im Schlüsselbund dieses Rechners: Bewahre es zusätzlich im Passwort-Manager oder auf Papier auf.");
            ui.horizontal_wrapped(|ui| {
                match app.form.shown_repo_pw.clone() {
                    None => {
                        if ui.button("Repository-Passwort anzeigen").clicked() {
                            app.show_repo_password(&ctx);
                        }
                    }
                    Some(pw) => {
                        ui.add(egui::TextEdit::singleline(&mut pw.as_str()).font(egui::TextStyle::Monospace).desired_width(260.0));
                        if ui.button("Kopieren").clicked() {
                            ctx.copy_text(pw);
                        }
                        if ui.button("Verbergen").clicked() {
                            app.form.shown_repo_pw = None;
                        }
                    }
                }
                let mut noted = app.cfg.repo_pw_noted;
                if ui.checkbox(&mut noted, "Ich habe das Passwort sicher aufbewahrt").changed() {
                    app.set_option(|c| c.repo_pw_noted = noted);
                }
            });
        };
        ui.add_space(4.0);
        if self.cfg.repo_pw_noted {
            egui::CollapsingHeader::new("Notfall: Repository-Passwort").id_salt("repo_pw_backup").show(ui, |ui| body(self, ui));
        } else {
            ui::notice(ui, Tone::Warn, |ui| body(self, ui));
        }
        ui.add_space(4.0);
    }

    pub(super) fn settings_tab(&mut self, ui: &mut egui::Ui) {
        // Speichern-Leiste bleibt unten sichtbar, der Rest scrollt
        egui::Panel::bottom("save_bar").frame(Frame::new().fill(pal(ui).bg).inner_margin(Margin::symmetric(0, 8))).show(ui, |ui| {
            ui.horizontal(|ui| {
                let unsaved = self.unsaved_settings();
                // Nach einer unlesbaren Datei muss sich auch ein unveränderter Stand speichern lassen
                if ui.add_enabled((unsaved || self.cfg_error.is_some()) && !self.busy, ui::primary("Speichern")).on_hover_text("Strg+S").clicked() {
                    self.save_clicked();
                }
                if unsaved && ui.button("Verwerfen").on_hover_text("Zurück zum gespeicherten Stand").clicked() {
                    self.cfg = self.saved.with_schedule_of(&self.cfg);
                    self.form.smb_pw.clear();
                    self.form.repo_pw.clear();
                    self.status.clear();
                }
                if unsaved && self.busy {
                    ui.label(RichText::new("Speichern geht, sobald die laufende Aufgabe fertig ist.").color(pal(ui).muted));
                } else if unsaved && !self.status.starts_with("FEHLER") {
                    ui.label(RichText::new("Nicht gespeicherte Änderungen").color(pal(ui).warn));
                } else {
                    ui::status(ui, &self.status);
                }
            });
        });
        ui.heading("Einstellungen");
        self.config_error_card(ui);
        egui::ScrollArea::vertical().id_salt("settings_scroll").auto_shrink(false).show(ui, |ui| {
            ui::section(ui, "Ordner, die gesichert werden", |ui| {
                self.source_list(ui);
            });

            ui::section(ui, "NAS-Verbindung", |ui| {
                self.nas_fields(ui);
            });

            ui::section(ui, "Repository", |ui| {
                egui::Grid::new("repo").num_columns(2).min_col_width(135.0).spacing([14.0, 10.0]).show(ui, |ui| {
                    field(ui, "Unterordner", &mut self.cfg.subpath, "Ordner in der Freigabe");
                    secret_field(ui, "Repository-Passwort", &mut self.form.repo_pw, "leer = unverändert");
                });
                self.repo_password_backup(ui);
                ui.checkbox(&mut self.cfg.allow_init, "Neues Repository anlegen, falls dort keins liegt");
                ui.horizontal_wrapped(|ui| {
                    if ui.add_enabled(!self.busy, egui::Button::new("Verbindung prüfen")).on_hover_text("Prüft NAS, Freigabe und Repository mit den Angaben oben, auch wenn sie noch nicht gespeichert sind.").clicked() {
                        self.form.repo_msg = "Prüfe Verbindung …".into();
                        let (cfg, pw) = self.typed_config();
                        self.spawn(ui.ctx(), "Prüft Verbindung …", move |tx| {
                            let _ = tx.send(Msg::RepoInfo(job::describe_repo(&cfg, &pw).map_err(|e| format!("{e:#}"))));
                        });
                    }
                    ui::status(ui, &self.form.repo_msg);
                });
                ui::hint(ui, "Das Repository ist der verschlüsselte Ordner auf dem NAS mit allen Sicherungsständen. Ein vorhandenes lässt sich weiterbenutzen: Unterordner und Passwort eintragen, dann „Verbindung prüfen“.");
            });

            ui::section(ui, "Ausschlüsse", |ui| {
                ui::hint(ui, "Muster wie *.tmp oder **/node_modules, eines pro Zeile.");
                let outdated = crate::config::outdated_excludes(&self.cfg.excludes);
                if !outdated.is_empty() {
                    ui::notice(ui, Tone::Warn, |ui| {
                        ui.label(format!(
                            "Diese Muster aus früheren „Übliche Ausschlüsse“ schließen auch eigene Daten aus: {}. „target“ trifft jeden Ordner dieses Namens, „.gradle“ auch gradle.properties, „Packages“ auch Daten von Store-Apps (z. B. Kurznotizen).",
                            outdated.join(", ")
                        ));
                        if ui.button("Durch genauere Muster ersetzen").clicked() {
                            crate::config::replace_outdated_excludes(&mut self.cfg.excludes);
                        }
                    });
                }
                removable_list(ui, &mut self.cfg.excludes);
                ui.add(egui::TextEdit::multiline(&mut self.form.new_exclude).hint_text("Muster hier einfügen (ein Muster pro Zeile)").desired_rows(3).desired_width(f32::INFINITY));
                ui.horizontal(|ui| {
                    if ui.button("Hinzufügen").clicked() && !self.form.new_exclude.trim().is_empty() {
                        crate::config::add_excludes(&mut self.cfg.excludes, &self.form.new_exclude);
                        self.form.new_exclude.clear();
                    }
                    if ui.button(format!("Übliche Ausschlüsse ({})", crate::config::SYSTEM_NAME)).clicked() {
                        crate::config::add_excludes(&mut self.cfg.excludes, &crate::config::common_excludes().join("\n"));
                    }
                });
            });

            ui::section(ui, "Aufbewahrung", |ui| {
                ui.horizontal(|ui| {
                    ui.label("Täglich");
                    ui.add(egui::DragValue::new(&mut self.cfg.keep_daily).range(0..=999));
                    ui.label("Wöchentlich");
                    ui.add(egui::DragValue::new(&mut self.cfg.keep_weekly).range(0..=999));
                    ui.label("Monatlich");
                    ui.add(egui::DragValue::new(&mut self.cfg.keep_monthly).range(0..=999));
                    ui.label("Jährlich");
                    ui.add(egui::DragValue::new(&mut self.cfg.keep_yearly).range(0..=999));
                });
                ui::hint(ui, "So viele Sicherungsstände bleiben je Zeitraum erhalten, ältere werden nach jedem Backup entfernt.");
            });

            ui.add_space(10.0);
            egui::CollapsingHeader::new(RichText::new("Erweitert").strong().size(15.5)).id_salt("advanced").show(ui, |ui| {
                egui::Grid::new("advanced_grid").num_columns(2).min_col_width(135.0).spacing([14.0, 8.0]).show(ui, |ui| {
                    field(ui, "restic-Programm", &mut self.cfg.restic_bin, "restic");
                    field(ui, "Rechnername", &mut self.cfg.backup_host, "leer = Name dieses Rechners (fest wählen, falls er sich ändert)");
                });
                ui.add_space(4.0);
                ui.checkbox(&mut self.cfg.separate_snapshots, "Jeden Ordner als eigenen Sicherungsstand führen");
                ui::hint_long(ui, "hint_sep", "Die Aufbewahrung gilt dann je Ordner.", "Z. B. getrennte Stände (restic: Snapshots) für C:\\Users\\admin und C:\\Users\\xyz. Vorhandene gemeinsame Stände bleiben bestehen und müssen bei Bedarf von Hand gelöscht werden.");
                ui.checkbox(&mut self.cfg.exclude_caches, "Ordner mit CACHEDIR.TAG ausschließen");
                #[cfg(unix)]
                ui.checkbox(&mut self.cfg.one_file_system, "Nicht in andere Laufwerke und Netzfreigaben wechseln")
                    .on_hover_text("Gemountete Laufwerke, USB-Platten und Netzfreigaben unterhalb eines gewählten Ordners werden nicht mitgesichert. Gewählte Ordner selbst werden immer gesichert.");
                ui.checkbox(&mut self.cfg.no_scan, "Schneller sichern: Dateien nicht vorab zählen (keine Prozentanzeige)");
                ui.horizontal(|ui| {
                    ui.label("Dateien größer als");
                    ui.add(egui::TextEdit::singleline(&mut self.cfg.exclude_larger_than).hint_text("z. B. 500M").desired_width(90.0));
                    ui::hint(ui, "leer = kein Limit");
                });
                ui.add_space(4.0);
                ui.label("Ordner mit Markerdatei ausschließen");
                removable_list(ui, &mut self.cfg.exclude_if_present);
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.form.new_marker).hint_text(".nobackup").desired_width(220.0));
                    if ui.button("Marker hinzufügen").clicked() && !self.form.new_marker.trim().is_empty() {
                        self.cfg.exclude_if_present.push(self.form.new_marker.trim().to_string());
                        self.form.new_marker.clear();
                    }
                });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label("Repository prüfen alle");
                    ui.add(egui::DragValue::new(&mut self.cfg.check_interval_days).range(0..=365));
                    ui.label("Tage");
                    ui.label("Anteil der Daten");
                    ui.add(egui::DragValue::new(&mut self.cfg.check_subset_percent).range(1..=100).suffix(" %"));
                });
                ui::hint(ui, "Der Zeitplan-Lauf prüft nach dem Backup einen Teil der Repository-Daten (0 Tage = aus). Ein Fehler wird als Warnung gemeldet.");
                ui.horizontal(|ui| {
                    ui.label("Warnen, wenn auf dem NAS weniger als");
                    ui.add(egui::DragValue::new(&mut self.cfg.warn_free_gb).range(0..=100_000).suffix(" GB"));
                    ui.label("frei sind (0 = aus)");
                });
            });
        });
    }

    pub(super) fn save_clicked(&mut self) {
        self.status = match self.save_settings() {
            Ok(()) => "Gespeichert.".into(),
            Err(e) => format!("FEHLER: {e:#}"),
        };
    }

    /// Einstellungen und Passwörter so, wie sie gerade im Formular stehen (für Prüfungen vor dem Speichern).
    pub(super) fn typed_config(&self) -> (Config, job::Passwords) {
        let mut cfg = self.cfg.clone();
        for s in [&mut cfg.host, &mut cfg.share, &mut cfg.smb_user] {
            *s = s.trim().to_string();
        }
        (cfg, job::Passwords::typed(&self.form.smb_pw, &self.form.repo_pw))
    }

    /// Gewählte Quellordner mit „Ordner hinzufügen“ (auch in der Einrichtung).
    pub(super) fn source_list(&mut self, ui: &mut egui::Ui) {
        if self.cfg.sources.is_empty() {
            ui::hint(ui, "Noch keine Ordner ausgewählt.");
        }
        removable_list(ui, &mut self.cfg.sources);
        if ui.button("Ordner hinzufügen …").clicked() && let Some(p) = rfd::FileDialog::new().pick_folder() {
            let p = p.to_string_lossy().into_owned();
            if !self.cfg.sources.contains(&p) {
                self.cfg.sources.push(p);
            }
        }
    }

    /// Zugang zur Freigabe (auch in der Einrichtung).
    pub(super) fn nas_fields(&mut self, ui: &mut egui::Ui) {
        // Ohne gespeicherte Einrichtung gibt es noch kein Passwort, das „unverändert“ bleiben könnte
        let pw_hint = if self.saved.is_ready() { "leer = unverändert" } else { "" };
        egui::Grid::new("nas").num_columns(2).min_col_width(135.0).spacing([14.0, 10.0]).show(ui, |ui| {
            field(ui, "NAS-Adresse", &mut self.cfg.host, "z. B. nas.local oder 192.168.1.10");
            field(ui, "Freigabe", &mut self.cfg.share, "z. B. backup");
            field(ui, "Benutzer", &mut self.cfg.smb_user, "Anmeldename auf dem NAS");
            secret_field(ui, "Passwort", &mut self.form.smb_pw, pw_hint);
        });
    }
}
