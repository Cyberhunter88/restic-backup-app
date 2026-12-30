use super::*;

impl App {
    pub(super) fn about_tab(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().id_salt("about_scroll").auto_shrink(false).show(ui, |ui| {
        ui.heading("Info");
        ui::section(ui, "Darstellung", |ui| {
            ui.horizontal(|ui| {
                let mut theme = self.cfg.theme;
                for (t, name) in [(ThemeChoice::System, "Wie das System"), (ThemeChoice::Hell, "Hell"), (ThemeChoice::Dunkel, "Dunkel")] {
                    ui.radio_value(&mut theme, t, name);
                }
                if theme != self.cfg.theme {
                    self.set_option(|c| c.theme = theme);
                }
            });
        });
        ui::section(ui, "Meldungen und Hintergrund", |ui| {
            let mut notify = self.cfg.notify_success;
            if ui.checkbox(&mut notify, "Auch nach erfolgreichem Backup eine Desktop-Meldung senden").changed() {
                self.set_option(|c| c.notify_success = notify);
            }
            ui::hint(ui, if self.has_tray() {
                "Das X des Fensters lässt die App im Hintergrund weiterlaufen (Tray-Icon). Ganz beenden: „Beenden“ in der Seitenleiste oder im Tray-Menü."
            } else {
                "Das X des Fensters lässt die App im Hintergrund weiterlaufen. Kein Tray-Icon verfügbar: Das Fenster kommt zurück, wenn die App erneut gestartet wird. Ganz beenden: „Beenden“ in der Seitenleiste."
            });
        });
        ui::section(ui, "Version", |ui| {
            ui.horizontal(|ui| {
                ui.label(format!("restic Backup {}", env!("CARGO_PKG_VERSION")));
                if ui.button("Nach Updates suchen").clicked() {
                    let ctx = ui.ctx().clone();
                    self.check_update(&ctx, true);
                }
                if ui.link("Alle Versionen ansehen").clicked() {
                    update::open_url(update::RELEASES_URL);
                }
            });
            ui::status(ui, &self.update_msg);
            let mut check = self.cfg.check_updates;
            if ui.checkbox(&mut check, "Beim Start täglich nach einer neuen Version suchen").changed() {
                self.set_option(|c| c.check_updates = check);
            }
            ui::hint_long(ui, "hint_update", "Die Suche fragt nur die öffentliche GitHub-Release-Seite ab und sendet keine Daten.", "Update: neues Setup (Windows) bzw. .deb/AppImage (Linux) installieren. Einstellungen, Passwörter und Zeitplan bleiben erhalten.");
        });
        ui::section(ui, "Einstellungen übertragen", |ui| {
            ui::hint(ui, "Einstellungen als Datei sichern oder auf einen anderen Rechner übernehmen. Passwörter sind nicht enthalten.");
            ui.horizontal(|ui| {
                if ui.add_enabled(!self.busy, egui::Button::new("Exportieren …")).clicked() && let Some(p) = rfd::FileDialog::new().set_file_name("restic-backup-einstellungen.toml").add_filter("TOML", &["toml"]).save_file() {
                    self.status = match self.saved.export_to(&p) {
                        Ok(()) => format!("Exportiert nach {}.", p.display()),
                        Err(e) => format!("FEHLER: {e:#}"),
                    };
                }
                if ui.add_enabled(!self.busy, egui::Button::new("Importieren …")).clicked() && let Some(p) = rfd::FileDialog::new().add_filter("TOML", &["toml"]).pick_file() {
                    self.status = match Config::import_from(&p) {
                        Ok(c) => {
                            self.cfg = c;
                            "Warnung: Importiert, aber noch nicht gespeichert. Unter „Einstellungen“ die Passwörter eintragen und speichern, danach unter „Zeitplan“ übernehmen.".into()
                        }
                        Err(e) => format!("FEHLER: {e:#}"),
                    };
                }
            });
            ui::status(ui, &self.status);
        });
        ui::section(ui, "Tastenkürzel", |ui| {
            ui::labeled(ui, "Strg+S", RichText::new("Einstellungen speichern bzw. Zeitplan übernehmen"));
            ui::labeled(ui, "F5", RichText::new("Ansicht neu laden"));
            ui::labeled(ui, "Strg und + / −", RichText::new("Schrift größer oder kleiner"));
        });
        ui::section(ui, "Dateien", |ui| {
            if let Ok(p) = crate::config::config_path() {
                ui.label(RichText::new(format!("Konfiguration: {}", p.display())).monospace().size(12.5));
            }
            if let Ok(p) = crate::config::last_run_path() {
                ui.label(RichText::new(format!("Letztes Protokoll: {}", p.display())).monospace().size(12.5));
            }
        });
        });
    }
}
