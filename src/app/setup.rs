//! Geführte Einrichtung im Backup-Tab: NAS, Repository, Ordner, Zeitplan, Abschluss. Sie füllt dieselben Felder wie der
//! Tab „Einstellungen“ und speichert erst im letzten Schritt; jeder Schritt prüft seine Angaben, bevor es weitergeht.
use super::schedule_tab::PRESETS;
use super::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Step {
    Nas,
    Repo,
    Folders,
    Schedule,
    Finish,
}

impl Step {
    const ALL: [(Step, &'static str); 5] = [(Step::Nas, "NAS"), (Step::Repo, "Repository"), (Step::Folders, "Ordner"), (Step::Schedule, "Zeitplan"), (Step::Finish, "Fertig")];

    fn number(self) -> usize {
        Self::ALL.iter().position(|(s, _)| *s == self).unwrap_or(0) + 1
    }

    fn back(self) -> Option<Step> {
        self.number().checked_sub(2).map(|i| Self::ALL[i].0)
    }
}

pub(super) struct Setup {
    step: Step,
    /// Neues Repository anlegen statt ein vorhandenes zu benutzen
    new_repo: bool,
    /// Wiederholung des neuen Repository-Passworts
    repeat_pw: String,
    /// Übliche Ausschlüsse übernehmen
    excludes: bool,
    /// Gewählter Eintrag aus `PRESETS`; `None` = nur von Hand sichern
    preset: Option<usize>,
    msg: String,
}

impl Setup {
    pub(super) fn new() -> Self {
        Self { step: Step::Nas, new_repo: true, repeat_pw: String::new(), excludes: true, preset: Some(0), msg: String::new() }
    }
}

/// Was die Prüfung des Repositorys für die Wahl „neu“ bzw. „vorhanden“ bedeutet: `Ok` = weiter.
fn repo_verdict(new_repo: bool, found: Option<usize>) -> Result<(), &'static str> {
    match (new_repo, found) {
        (true, None) | (false, Some(_)) => Ok(()),
        (true, Some(_)) => Err("Warnung: In diesem Ordner liegt schon ein Repository, und das Passwort passt. Wähle „Vorhandenes Repository benutzen“ oder einen anderen Unterordner."),
        (false, None) => Err("FEHLER: In diesem Ordner liegt kein Repository. Unterordner prüfen oder ein neues anlegen."),
    }
}

/// Persönliche Ordner des Benutzers als Vorschläge: `(Name, Pfad)`.
fn suggested_folders() -> Vec<(String, String)> {
    let Some(d) = directories::UserDirs::new() else { return vec![] };
    [d.document_dir(), d.picture_dir(), d.desktop_dir(), d.video_dir(), d.audio_dir()]
        .into_iter()
        .flatten()
        .filter(|p| p.is_dir() && *p != d.home_dir())
        .map(|p| (p.file_name().unwrap_or_default().to_string_lossy().into_owned(), p.to_string_lossy().into_owned()))
        .collect()
}

impl App {
    /// Begrüßung, solange nichts eingerichtet ist.
    pub(super) fn welcome(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Willkommen! Noch ist kein Backup eingerichtet.").size(17.0));
        ui.label("Du brauchst die Adresse deines NAS, den Namen einer Freigabe und die Zugangsdaten dafür. Die Einrichtung führt in fünf Schritten bis zum ersten Backup.");
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.add_enabled(!self.busy, ui::primary("Einrichtung starten")).clicked() {
                self.setup = Some(Setup::new());
            }
            if ui.button("Alles selbst einstellen").clicked() {
                self.goto(ui.ctx(), Tab::Settings);
            }
        });
        ui.add_space(4.0);
        ui::hint(ui, "Einstellungen von einem anderen Rechner übernehmen: Info → Einstellungen übertragen.");
        if self.unsaved_settings() {
            ui.label(RichText::new("In den Einstellungen gibt es Eingaben, die noch nicht gespeichert sind.").color(pal(ui).warn));
        }
    }

    pub(super) fn setup_view(&mut self, ui: &mut egui::Ui) {
        let Some(mut s) = self.setup.take() else { return };
        let ctx = ui.ctx().clone();
        let mut keep = true;
        ui.horizontal(|ui| {
            ui.heading("Einrichtung");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add_enabled(!self.busy, egui::Button::new("Schließen")).on_hover_text("Die Eingaben bleiben in den Einstellungen stehen, bis du sie speicherst oder verwirfst.").clicked() {
                    keep = false;
                }
            });
        });
        ui.horizontal_wrapped(|ui| {
            for (step, name) in Step::ALL {
                let text = RichText::new(format!("{}. {name}", step.number())).size(13.0);
                ui.label(if step == s.step { text.strong().color(pal(ui).accent) } else { text.color(pal(ui).muted) });
            }
        });
        ui::rule(ui);
        // Knöpfe bleiben unten sichtbar, der Rest scrollt
        let frame = Frame::new().fill(pal(ui).bg).inner_margin(Margin::symmetric(0, 8));
        egui::Panel::bottom("setup_bar").frame(frame).show(ui, |ui| {
            if self.busy {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(self.task);
                });
            } else {
                ui::status(ui, &s.msg);
            }
            ui.horizontal(|ui| {
                if let Some(back) = s.step.back() && ui.add_enabled(!self.busy, egui::Button::new("Zurück")).clicked() {
                    s.step = back;
                    s.msg.clear();
                }
                match s.step {
                    Step::Finish => {
                        if ui.add_enabled(!self.busy, ui::primary("Speichern und erstes Backup starten")).clicked() {
                            keep = !self.finish_setup(&mut s, &ctx, true);
                        }
                        if ui.add_enabled(!self.busy, egui::Button::new("Nur speichern")).clicked() {
                            keep = !self.finish_setup(&mut s, &ctx, false);
                        }
                    }
                    _ => {
                        if ui.add_enabled(!self.busy, ui::primary("Weiter")).clicked() {
                            self.setup_next(&mut s, &ctx);
                        }
                    }
                }
            });
        });
        egui::ScrollArea::vertical().id_salt(("setup", s.step.number())).auto_shrink(false).show(ui, |ui| {
            ui.add_enabled_ui(!self.busy, |ui| match s.step {
                Step::Nas => self.setup_nas(ui),
                Step::Repo => self.setup_repo(ui, &mut s),
                Step::Folders => self.setup_folders(ui, &mut s),
                Step::Schedule => setup_schedule(ui, &mut s),
                Step::Finish => self.setup_finish(ui, &s),
            });
        });
        if keep {
            self.setup = Some(s);
        }
    }

    fn setup_nas(&mut self, ui: &mut egui::Ui) {
        ui.label("Wo soll gesichert werden? „Weiter“ prüft die Verbindung.");
        ui.add_space(4.0);
        self.nas_fields(ui);
        #[cfg(unix)]
        if !self.sched.mount_ready {
            ui::hint(ui, "Beim ersten Verbinden fragt Linux einmal nach deinem Benutzer-Passwort. Danach geht es ohne Rückfrage, auch bei geplanten Backups.");
        }
    }

    fn setup_repo(&mut self, ui: &mut egui::Ui, s: &mut Setup) {
        ui.label("Das Repository ist der verschlüsselte Ordner auf dem NAS, in dem alle Sicherungsstände liegen.");
        ui.add_space(4.0);
        ui.radio_value(&mut s.new_repo, true, "Neues Repository anlegen");
        ui.radio_value(&mut s.new_repo, false, "Vorhandenes Repository benutzen");
        ui.add_space(4.0);
        egui::Grid::new("setup_repo").num_columns(2).min_col_width(135.0).spacing([14.0, 10.0]).show(ui, |ui| {
            super::settings_tab::field(ui, "Unterordner", &mut self.cfg.subpath, "Ordner in der Freigabe");
            super::settings_tab::secret_field(ui, "Repository-Passwort", &mut self.form.repo_pw, "");
            if s.new_repo {
                super::settings_tab::secret_field(ui, "Wiederholen", &mut s.repeat_pw, "");
            }
        });
        if s.new_repo {
            ui.add_space(4.0);
            ui::notice(ui, Tone::Warn, |ui| {
                ui.label("Bewahre dieses Passwort auch außerhalb des Rechners auf, z. B. im Passwort-Manager oder auf Papier. Ohne es kann niemand das Backup wiederherstellen.");
                ui.checkbox(&mut self.cfg.repo_pw_noted, "Ich habe das Passwort sicher aufbewahrt");
            });
        }
    }

    fn setup_folders(&mut self, ui: &mut egui::Ui, s: &mut Setup) {
        ui.label("Welche Ordner sollen gesichert werden? Unterordner gehören immer dazu.");
        ui.add_space(4.0);
        self.source_list(ui);
        let missing: Vec<_> = suggested_folders().into_iter().filter(|(_, p)| !self.cfg.sources.contains(p)).collect();
        if !missing.is_empty() {
            ui.add_space(4.0);
            ui::hint(ui, "Vorschläge");
            ui.horizontal_wrapped(|ui| {
                for (name, path) in missing {
                    if ui.button(format!("+ {name}")).on_hover_text(&path).clicked() {
                        self.cfg.sources.push(path);
                    }
                }
            });
        }
        ui.add_space(8.0);
        ui.checkbox(&mut s.excludes, "Übliche Ausschlüsse übernehmen (Caches, temporäre Dateien, Papierkorb)").on_hover_text("Die Liste steht danach unter Einstellungen → Ausschlüsse und lässt sich dort ändern.");
    }

    fn setup_finish(&mut self, ui: &mut egui::Ui, s: &Setup) {
        ui.label("Bereit. So wird gesichert:");
        ui.add_space(4.0);
        let repo = if s.new_repo { "wird neu angelegt" } else { "vorhanden" };
        let plan = s.preset.map_or("nur von Hand".to_string(), |i| PRESETS[i].0.to_string());
        egui::Grid::new("setup_facts").num_columns(2).min_col_width(135.0).spacing([14.0, 8.0]).show(ui, |ui| {
            for (label, value) in [("NAS", format!("{} / {}", self.cfg.host.trim(), self.cfg.share.trim())), ("Repository", format!("{} ({repo})", self.cfg.subpath)), ("Ordner", self.cfg.sources.join("\n")), ("Zeitplan", plan), ("Aufbewahrung", ui::retention_text(self.cfg.retention()))] {
                ui.label(RichText::new(label).color(pal(ui).muted));
                ui.label(value);
                ui.end_row();
            }
        });
        ui.add_space(4.0);
        ui::hint(ui, "Das erste Backup überträgt alles und dauert am längsten. Danach werden nur noch Änderungen gesichert.");
    }

    /// „Weiter“: Angaben des Schritts prüfen. NAS und Repository prüft ein Thread, dessen Antwort den Schritt wechselt.
    fn setup_next(&mut self, s: &mut Setup, ctx: &egui::Context) {
        s.msg.clear();
        let mut fail = |m: &str| s.msg = format!("FEHLER: {m}");
        match s.step {
            Step::Nas => {
                if self.cfg.host.trim().is_empty() || self.cfg.share.trim().is_empty() {
                    return fail("NAS-Adresse und Freigabe eintragen.");
                }
                let (cfg, pw) = self.typed_config();
                self.spawn(ctx, "Prüft die Verbindung zum NAS …", move |tx| {
                    let _ = tx.send(Msg::SetupNas(job::check_nas(&cfg, &pw).map_err(|e| format!("{e:#}"))));
                });
            }
            Step::Repo => {
                if s.new_repo && self.form.repo_pw != s.repeat_pw {
                    return fail("Die beiden Passwörter sind verschieden.");
                }
                if s.new_repo && self.form.repo_pw.is_empty() {
                    return fail("Ein Passwort für das Repository festlegen.");
                }
                let (cfg, pw) = self.typed_config();
                self.spawn(ctx, "Prüft das Repository …", move |tx| {
                    let _ = tx.send(Msg::SetupRepo(job::check_repo(&cfg, &pw).map_err(|e| format!("{e:#}"))));
                });
            }
            Step::Folders if self.cfg.sources.is_empty() => fail("Mindestens einen Ordner auswählen."),
            Step::Folders => s.step = Step::Schedule,
            Step::Schedule => s.step = Step::Finish,
            Step::Finish => {}
        }
    }

    pub(super) fn setup_nas_done(&mut self, r: Result<bool, String>) {
        self.reload_schedule_files();
        let Some(s) = &mut self.setup else { return };
        match r {
            Ok(tested) => {
                s.step = Step::Repo;
                s.msg = if tested { "Verbindung zum NAS steht.".into() } else { "Warnung: Verbindung steht. Die Freigabe war schon verbunden, das Passwort wurde deshalb nicht geprüft.".into() };
            }
            Err(e) => s.msg = format!("FEHLER: {e}"),
        }
    }

    pub(super) fn setup_repo_done(&mut self, r: Result<job::RepoCheck, String>) {
        let Some(s) = &mut self.setup else { return };
        match r.map(|c| repo_verdict(s.new_repo, c.snapshots).map(|()| c.snapshots)) {
            Ok(Ok(found)) => {
                s.step = Step::Folders;
                s.msg = found.map_or(String::new(), |n| format!("Repository gefunden, Sicherungsstände: {n}."));
            }
            Ok(Err(m)) => s.msg = m.into(),
            Err(e) => s.msg = format!("FEHLER: {e}"),
        }
    }

    /// Speichert alles, richtet den Zeitplan ein und startet auf Wunsch das erste Backup. `true` = fertig.
    fn finish_setup(&mut self, s: &mut Setup, ctx: &egui::Context, backup: bool) -> bool {
        let before = self.cfg.clone();
        self.cfg.allow_init = s.new_repo;
        if s.excludes {
            crate::config::add_excludes(&mut self.cfg.excludes, &crate::config::common_excludes().join("\n"));
        }
        if let Some(i) = s.preset {
            self.cfg.schedule_times = PRESETS[i].1.iter().map(|t| t.to_string()).collect();
            self.cfg.schedule_days = [true; 7];
        }
        let saved = self.save_settings().and_then(|()| if s.preset.is_some() { self.install_schedule(ctx) } else { Ok(()) });
        if let Err(e) = saved {
            self.cfg = before;
            s.msg = format!("FEHLER: {e:#}");
            return false;
        }
        self.init_once = s.new_repo;
        // Läuft das Einrichten des Zeitplans noch, beginnt das Backup direkt danach
        self.pending_backup = backup;
        true
    }
}

fn setup_schedule(ui: &mut egui::Ui, s: &mut Setup) {
    ui.label("Wie oft soll automatisch gesichert werden?");
    ui.add_space(4.0);
    for (i, (name, times)) in PRESETS.iter().enumerate() {
        ui.radio_value(&mut s.preset, Some(i), if times.len() <= 4 { format!("{name} ({})", times.join(", ")) } else { (*name).to_string() });
    }
    ui.radio_value(&mut s.preset, None, "Gar nicht, ich starte Backups von Hand");
    ui.add_space(4.0);
    ui::hint(ui, "War der Rechner zur geplanten Zeit aus, wird das Backup nachgeholt. Uhrzeiten und Wochentage lassen sich später im Tab „Zeitplan“ ändern.");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_are_numbered_and_go_back() {
        assert_eq!((Step::Nas.number(), Step::Finish.number()), (1, 5));
        assert_eq!((Step::Nas.back(), Step::Repo.back(), Step::Finish.back()), (None, Some(Step::Nas), Some(Step::Schedule)));
    }

    #[test]
    fn repo_choice_must_match_what_is_there() {
        assert!(repo_verdict(true, None).is_ok() && repo_verdict(false, Some(0)).is_ok());
        assert_eq!(ui::status_tone(repo_verdict(true, Some(3)).unwrap_err()), Tone::Warn);
        assert_eq!(ui::status_tone(repo_verdict(false, None).unwrap_err()), Tone::Err);
    }
}
