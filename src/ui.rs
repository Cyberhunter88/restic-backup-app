//! Gemeinsames Aussehen: Theme, Karten, Badges und Formatierungshilfen.
use eframe::egui::{self, Color32, CornerRadius, Frame, Margin, RichText, Sense, Stroke};

/// Farben eines Designs. Abruf über `pal(ui)`, damit Hell und Dunkel überall gleich behandelt werden.
pub struct Palette {
    pub bg: Color32,
    pub sidebar: Color32,
    /// Hintergrund von Eingabefeldern
    input: Color32,
    button: Color32,
    button_hover: Color32,
    /// Jede zweite Zeile in Listen
    pub stripe: Color32,
    pub selected: Color32,
    pub border: Color32,
    /// Rand von Knöpfen, Feldern und Kästchen
    outline: Color32,
    pub text: Color32,
    pub muted: Color32,
    /// Akzent als Textfarbe (Links, Ordner)
    pub accent: Color32,
    pub ok: Color32,
    pub warn: Color32,
    pub err: Color32,
}

/// Fläche des Hauptknopfs; trägt in beiden Designs weiße Schrift.
const ACCENT_FILL: Color32 = Color32::from_rgb(36, 111, 119);

static DARK: Palette = Palette {
    bg: Color32::from_rgb(31, 32, 33),
    sidebar: Color32::from_rgb(25, 26, 27),
    input: Color32::from_rgb(22, 23, 24),
    button: Color32::from_rgb(52, 54, 55),
    button_hover: Color32::from_rgb(64, 66, 67),
    stripe: Color32::from_rgb(36, 37, 38),
    selected: Color32::from_rgb(37, 70, 74),
    border: Color32::from_rgb(60, 62, 63),
    outline: Color32::from_rgb(92, 95, 96),
    text: Color32::from_rgb(218, 219, 216),
    muted: Color32::from_rgb(156, 159, 158),
    accent: Color32::from_rgb(104, 184, 190),
    ok: Color32::from_rgb(130, 187, 141),
    warn: Color32::from_rgb(214, 170, 84),
    err: Color32::from_rgb(226, 130, 120),
};

static LIGHT: Palette = Palette {
    bg: Color32::from_rgb(248, 248, 246),
    sidebar: Color32::from_rgb(236, 236, 233),
    input: Color32::WHITE,
    button: Color32::from_rgb(228, 228, 224),
    button_hover: Color32::from_rgb(216, 217, 212),
    stripe: Color32::from_rgb(241, 241, 238),
    selected: Color32::from_rgb(204, 226, 228),
    border: Color32::from_rgb(208, 208, 203),
    outline: Color32::from_rgb(168, 170, 165),
    text: Color32::from_rgb(34, 37, 39),
    muted: Color32::from_rgb(93, 97, 99),
    accent: Color32::from_rgb(25, 98, 106),
    ok: Color32::from_rgb(40, 112, 60),
    warn: Color32::from_rgb(134, 90, 0),
    err: Color32::from_rgb(174, 50, 42),
};

/// Farben des gerade aktiven Designs.
pub fn pal(ui: &egui::Ui) -> &'static Palette {
    if ui.visuals().dark_mode { &DARK } else { &LIGHT }
}

/// Richtet beide Designs ein; welches gilt, bestimmt die Einstellung `theme`.
pub fn apply_theme(ctx: &egui::Context) {
    #[cfg(target_os = "linux")]
    detect_system_theme(ctx);
    for (theme, p) in [(egui::Theme::Dark, &DARK), (egui::Theme::Light, &LIGHT)] {
        ctx.style_mut_of(theme, |style| {
            let v = &mut style.visuals;
            v.panel_fill = p.bg;
            v.window_fill = p.bg;
            v.window_stroke = Stroke::new(1.0, p.border);
            v.window_corner_radius = CornerRadius::same(4);
            v.menu_corner_radius = CornerRadius::same(4);
            v.extreme_bg_color = p.input;
            v.text_edit_bg_color = Some(p.input);
            v.faint_bg_color = p.stripe;
            v.selection.bg_fill = p.selected;
            v.selection.stroke = Stroke::new(1.0, p.text);
            v.hyperlink_color = p.accent;
            v.weak_text_color = Some(p.muted);
            let w = &mut v.widgets;
            for w in [&mut w.noninteractive, &mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
                w.corner_radius = CornerRadius::same(4);
                w.fg_stroke = Stroke::new(1.0, p.text);
                w.expansion = 0.0;
            }
            w.noninteractive.bg_stroke = Stroke::new(1.0, p.border);
            for (w, fill, line) in [(&mut w.inactive, p.button, p.outline), (&mut w.hovered, p.button_hover, p.muted), (&mut w.active, p.selected, p.accent), (&mut w.open, p.button_hover, p.outline)] {
                w.weak_bg_fill = fill;
                w.bg_fill = fill;
                w.bg_stroke = Stroke::new(1.0, line);
            }
            style.spacing.item_spacing = egui::vec2(8.0, 7.0);
            style.spacing.button_padding = egui::vec2(11.0, 4.0);
            style.spacing.interact_size.y = 28.0;
            style.spacing.scroll.bar_width = 8.0;
            style.text_styles.insert(egui::TextStyle::Heading, egui::FontId::proportional(20.0));
            style.text_styles.insert(egui::TextStyle::Body, egui::FontId::proportional(14.5));
            style.text_styles.insert(egui::TextStyle::Button, egui::FontId::proportional(14.5));
            style.text_styles.insert(egui::TextStyle::Monospace, egui::FontId::monospace(13.0));
        });
    }
}

/// Liest die Antwort von `busctl` auf die Frage nach dem Farbschema (`v v u 1`): 1 = dunkel, 0 (keine Vorgabe) und
/// 2 = hell.
#[cfg(any(target_os = "linux", test))]
fn parse_color_scheme(out: &str) -> Option<egui::Theme> {
    match out.trim().rsplit_once("u ")?.1 {
        "1" => Some(egui::Theme::Dark),
        "0" | "2" => Some(egui::Theme::Light),
        _ => None,
    }
}

/// Linux: Unter X11/XWayland kennt winit das Systemdesign nicht, deshalb das Desktop-Portal fragen. Das Ergebnis gilt
/// als Rückfall für „wie das System“; ohne Antwort bleibt es beim bisherigen Design (anfangs dunkel).
#[cfg(target_os = "linux")]
pub fn detect_system_theme(ctx: &egui::Context) {
    let out = std::process::Command::new("busctl")
        .args(["--user", "--timeout=1", "call", "org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop", "org.freedesktop.portal.Settings", "Read", "ss", "org.freedesktop.appearance", "color-scheme"])
        .output();
    if let Some(theme) = out.ok().and_then(|o| parse_color_scheme(&String::from_utf8_lossy(&o.stdout))) {
        ctx.options_mut(|o| o.fallback_theme = theme);
    }
}

/// Abschnitt mit Überschrift und feiner Linie; ohne Überschrift nur der Inhalt mit Abstand.
pub fn section<R>(ui: &mut egui::Ui, title: &str, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.add_space(10.0);
    ui.vertical(|ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new(title).strong().size(15.5));
        rule(ui);
        ui.add_space(3.0);
        add(ui)
    })
    .inner
}

/// Feine Linie über die ganze Breite.
pub fn rule(ui: &mut egui::Ui) {
    ui.add(egui::Separator::default().horizontal().spacing(3.0));
}

/// Hauptknopf der Ansicht.
pub fn primary(text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text).color(Color32::WHITE)).fill(ACCENT_FILL).stroke(Stroke::NONE).min_size(egui::vec2(0.0, 30.0))
}

/// Ein/Aus-Schalter mit Beschriftung. Er zeigt `on` nur an; was ein Klick bewirkt, entscheidet der Aufrufer.
pub fn switch(ui: &mut egui::Ui, on: bool, label: &str) -> egui::Response {
    const TRACK: egui::Vec2 = egui::vec2(38.0, 20.0);
    let galley = ui.painter().layout_no_wrap(label.to_string(), egui::FontId::proportional(14.5), pal(ui).text);
    let (rect, r) = ui.allocate_exact_size(egui::vec2(TRACK.x + 10.0 + galley.size().x, ui.spacing().interact_size.y), Sense::click());
    let enabled = ui.is_enabled();
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Switch, enabled, on, label));
    let p = pal(ui);
    let track = egui::Rect::from_min_size(egui::pos2(rect.left(), rect.center().y - TRACK.y / 2.0), TRACK);
    let line = if r.has_focus() { p.accent } else if r.hovered() { p.muted } else { p.outline };
    ui.painter().rect(track, TRACK.y / 2.0, if on { ACCENT_FILL } else { p.button }, Stroke::new(1.0, line), egui::StrokeKind::Inside);
    let x = if on { track.right() - TRACK.y / 2.0 } else { track.left() + TRACK.y / 2.0 };
    ui.painter().circle_filled(egui::pos2(x, track.center().y), 6.5, if on { Color32::WHITE } else { p.muted });
    ui.painter().galley(egui::pos2(track.right() + 10.0, rect.center().y - galley.size().y / 2.0), galley, p.text);
    r
}

/// Beschriftung links, umbrechender Text rechts (ein `Grid` bricht nicht um, lange Texte liefen aus dem Fenster).
pub fn labeled(ui: &mut egui::Ui, label: &str, text: RichText) {
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(egui::vec2(135.0, 18.0), egui::Layout::left_to_right(egui::Align::Min), |ui| {
            ui.set_min_width(135.0);
            ui.label(label);
        });
        ui.add(egui::Label::new(text).wrap());
    });
}

/// Fortschrittsbalken mit Prozentzahl.
pub fn progress(value: f32, width: f32) -> egui::ProgressBar {
    egui::ProgressBar::new(value).show_percentage().desired_width(width).corner_radius(CornerRadius::same(4))
}

/// Farbiger Punkt mit Text.
pub fn badge(ui: &mut egui::Ui, text: &str, tone: Tone) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        dot(ui, tone);
        ui.label(text);
    });
}

fn dot(ui: &mut egui::Ui, tone: Tone) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(9.0, 18.0), Sense::hover());
    ui.painter().circle_filled(rect.center(), 4.0, tone.color(ui));
}

/// Dezenter Hilfetext.
pub fn hint(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).color(pal(ui).muted).size(13.0));
}

/// Kurzer Hinweis mit aufklappbarer Langfassung.
pub fn hint_long(ui: &mut egui::Ui, id: &str, short: &str, long: &str) {
    hint(ui, short);
    egui::CollapsingHeader::new(RichText::new("Mehr dazu").color(pal(ui).muted).size(13.0)).id_salt(id).show(ui, |ui| {
        hint(ui, long);
    });
}

/// Anklickbare Zeile über die ganze Breite: Hintergrund und Klickfläche; den Inhalt zeichnet `add` darüber.
/// `clickable = false` zeichnet nur den Streifen (Zeilen mit eigenen Knöpfen).
pub fn row(ui: &mut egui::Ui, height: f32, index: usize, selected: bool, clickable: bool, name: &str, add: impl FnOnce(&mut egui::Ui)) -> egui::Response {
    let sense = if clickable { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), height), sense);
    let enabled = ui.is_enabled();
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, selected, name));
    let p = pal(ui);
    let fill = if selected {
        p.selected
    } else if clickable && enabled && response.hovered() {
        p.button
    } else if index % 2 == 1 {
        p.stripe
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, 2.0, fill);
    if response.has_focus() {
        ui.painter().rect_stroke(rect, 2.0, Stroke::new(1.0, p.accent), egui::StrokeKind::Inside);
    }
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(egui::vec2(6.0, 0.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
    add(&mut child);
    response
}

/// Zelle fester Breite in einer `row`; zu langer Text wird gekürzt (voller Text beim Überfahren).
pub fn cell(ui: &mut egui::Ui, width: f32, text: RichText) {
    ui.allocate_ui_with_layout(egui::vec2(width, ui.available_height()), egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.set_min_width(width);
        ui.add(egui::Label::new(text).truncate().selectable(false));
    });
}

/// Rahmen ohne Füllung für Rückfragen und Fehler, die auffallen müssen.
pub fn notice<R>(ui: &mut egui::Ui, tone: Tone, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    Frame::new()
        .stroke(Stroke::new(1.0, tone.color(ui)))
        .corner_radius(CornerRadius::same(4))
        .inner_margin(Margin::symmetric(12, 9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// Bedeutung einer Meldung; die Farbe hängt vom Design ab.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tone {
    Ok,
    Warn,
    Err,
    /// Läuft noch oder weder gut noch schlecht
    Neutral,
}

impl Tone {
    pub fn color(self, ui: &egui::Ui) -> Color32 {
        let p = pal(ui);
        match self {
            Tone::Ok => p.ok,
            Tone::Warn => p.warn,
            Tone::Err => p.err,
            Tone::Neutral => p.muted,
        }
    }
}

/// Bedeutung passend zum Inhalt einer Statusmeldung.
pub fn status_tone(msg: &str) -> Tone {
    if msg.to_lowercase().starts_with("fehler") {
        Tone::Err
    } else if msg.starts_with("Warnung") {
        Tone::Warn
    } else if msg.ends_with('…') || msg.starts_with("Abgebrochen") {
        Tone::Neutral
    } else {
        Tone::Ok
    }
}

/// Statusmeldung farbig anzeigen (nichts bei leerem Text).
pub fn status(ui: &mut egui::Ui, msg: &str) {
    if !msg.is_empty() {
        ui.label(RichText::new(msg).color(status_tone(msg).color(ui)));
    }
}

/// Protokoll des letzten Laufs als Satz, z. B. „Letztes Backup vor 3 Std. erfolgreich“. `overdue` entscheidet, ob ein
/// erfolgreicher Lauf zu diesem Zeitpunkt schon zu alt ist.
pub fn last_run_sentence(log: &str, now: chrono::NaiveDateTime, overdue: impl Fn(chrono::NaiveDateTime) -> bool) -> (String, Tone) {
    let head = log.lines().next().unwrap_or_default();
    let (result, mut tone) = if head.contains("ERFOLGREICH") {
        if log.lines().last().is_some_and(|l| l.contains("mit Warnungen")) { ("mit Warnungen abgeschlossen", Tone::Warn) } else { ("erfolgreich", Tone::Ok) }
    } else if head.contains("ABGEBROCHEN") {
        ("abgebrochen", Tone::Warn)
    } else {
        ("fehlgeschlagen", Tone::Err)
    };
    match run_time(head) {
        Some(t) => {
            if tone == Tone::Ok && overdue(t) {
                tone = Tone::Warn;
            }
            (format!("Letztes Backup {} {result}", age_text(t, now)), tone)
        }
        None => (format!("Letztes Backup {result}"), tone),
    }
}

/// Zeitstempel aus Verlauf und Protokoll (`JJJJ-MM-TT HH:MM:SS`) als `TT.MM. HH:MM`.
pub fn log_time(time: &str) -> String {
    chrono::NaiveDateTime::parse_from_str(time, "%Y-%m-%d %H:%M:%S").map_or(time.to_string(), |t| t.format("%d.%m. %H:%M").to_string())
}

/// Fortschrittszeile eines Backups: verarbeitete Menge, Durchschnittstempo und, wenn restic vorab gezählt hat,
/// die geschätzte Restzeit. Ohne Vorabzählung (`--no-scan`) gibt es keine Gesamtmenge und keine Restzeit.
pub fn progress_line(files_done: u64, total_files: u64, bytes_done: u64, total_bytes: u64, secs_elapsed: u64, secs_remaining: u64) -> String {
    let mut s = if total_bytes > 0 {
        format!("{} von {}", human_bytes(bytes_done), human_bytes(total_bytes))
    } else {
        format!("{} Dateien, {} verarbeitet", count(files_done), human_bytes(bytes_done))
    };
    if total_files > 0 {
        s = format!("{} von {} Dateien, {s}", count(files_done), count(total_files));
    }
    // Erst nach ein paar Sekunden ist das Tempo aussagekräftig
    if secs_elapsed >= 5 {
        s.push_str(&format!(" · {}/s", human_bytes(bytes_done / secs_elapsed)));
    }
    if secs_remaining > 0 {
        s.push_str(&match secs_remaining {
            0..60 => " · gleich fertig".to_string(),
            60..3600 => format!(" · noch ca. {} min", secs_remaining.div_ceil(60)),
            _ => format!(" · noch ca. {} h {} min", secs_remaining / 3600, (secs_remaining % 3600) / 60),
        });
    }
    s
}

/// Aufbewahrung in Worten, z. B. „7 Tage, 4 Wochen, 6 Monate“ (Nullen entfallen).
pub fn retention_text(keep: crate::restic::Retention) -> String {
    let parts: Vec<String> = [(keep.daily, "Tag", "Tage"), (keep.weekly, "Woche", "Wochen"), (keep.monthly, "Monat", "Monate"), (keep.yearly, "Jahr", "Jahre")].into_iter().filter(|(n, ..)| *n > 0).map(|(n, one, many)| format!("{n} {}", if n == 1 { one } else { many })).collect();
    if parts.is_empty() { "keine Regel".into() } else { parts.join(", ") }
}

/// Teile eines Snapshot-Pfads mit ihrem vollen Pfad: `/home/jonas` → `/`, `home`, `jonas`.
pub fn crumbs(path: &str) -> Vec<(String, String)> {
    let mut out = vec![("/".to_string(), "/".to_string())];
    let mut full = String::new();
    for part in path.split('/').filter(|p| !p.is_empty()) {
        full = format!("{full}/{part}");
        out.push((part.to_string(), full.clone()));
    }
    out
}

/// Zahl von Bytes lesbar formatieren (1024er-Schritte, Komma als Dezimalzeichen).
pub fn human_bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 { format!("{n} B") } else { format!("{v:.1} {}", UNITS[i]).replace('.', ",") }
}

/// ISO-Zeitstempel von restic (`2026-11-05T02:00:01.123+01:00`) als `05.11.2026 02:00`.
pub fn short_time(iso: &str) -> String {
    match chrono::DateTime::parse_from_rfc3339(iso) {
        Ok(t) => t.with_timezone(&chrono::Local).format("%d.%m.%Y %H:%M").to_string(),
        Err(_) => iso.chars().take(16).collect::<String>().replace('T', " "),
    }
}

/// Zeitraum-Filter für die Snapshot-Liste.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum SnapRange {
    All,
    Days7,
    Days30,
    Year,
}

impl SnapRange {
    pub const ALL: [(SnapRange, &'static str); 4] = [(SnapRange::All, "Alle Zeiträume"), (SnapRange::Days7, "7 Tage"), (SnapRange::Days30, "30 Tage"), (SnapRange::Year, "1 Jahr")];

    fn days(self) -> Option<i64> {
        match self {
            SnapRange::All => None,
            SnapRange::Days7 => Some(7),
            SnapRange::Days30 => Some(30),
            SnapRange::Year => Some(365),
        }
    }
}

/// Passt ein Snapshot zu Textfilter, Ordner und Zeitraum? Alle Filter wirken zusammen (UND).
pub fn snapshot_matches(s: &crate::restic::Snapshot, needle: &str, folder: Option<&str>, range: SnapRange, now: chrono::DateTime<chrono::Local>) -> bool {
    if let Some(f) = folder && !s.paths.iter().any(|p| p == f) {
        return false;
    }
    if let (Some(days), Ok(t)) = (range.days(), chrono::DateTime::parse_from_rfc3339(&s.time)) && now.signed_duration_since(t).num_days() >= days {
        return false;
    }
    let needle = needle.to_lowercase();
    needle.is_empty() || [short_time(&s.time), s.hostname.clone(), s.paths.join(", "), s.short_id.clone()].iter().any(|f| f.to_lowercase().contains(&needle))
}

/// Zeitpunkt aus der Kopfzeile des Protokolls (`2026-11-05 08:39:31 – ERFOLGREICH`).
fn run_time(head: &str) -> Option<chrono::NaiveDateTime> {
    chrono::NaiveDateTime::parse_from_str(head.get(..19)?, "%Y-%m-%d %H:%M:%S").ok()
}

/// Alter als Text, z. B. „vor 3 Std.“.
pub fn age_text(t: chrono::NaiveDateTime, now: chrono::NaiveDateTime) -> String {
    let d = now.signed_duration_since(t);
    if d.num_minutes() < 1 {
        "gerade eben".to_string()
    } else if d.num_hours() < 1 {
        format!("vor {} Min.", d.num_minutes())
    } else if d.num_hours() < 48 {
        format!("vor {} Std.", d.num_hours())
    } else {
        format!("vor {} Tagen", d.num_days())
    }
}

/// Alter eines Snapshots (ISO-Zeitstempel); leer, wenn er sich nicht lesen lässt.
pub fn iso_age(iso: &str, now: chrono::DateTime<chrono::Local>) -> String {
    chrono::DateTime::parse_from_rfc3339(iso).map_or(String::new(), |t| age_text(t.with_timezone(&chrono::Local).naive_local(), now.naive_local()))
}

/// Überschrift, unter der ein Snapshot in der Liste steht: „Heute“, „Gestern“, „Letzte 7 Tage“, sonst der Monat.
pub fn snapshot_group(iso: &str, now: chrono::DateTime<chrono::Local>) -> String {
    use chrono::Datelike;
    const MONTHS: [&str; 12] = ["Januar", "Februar", "März", "April", "Mai", "Juni", "Juli", "August", "September", "Oktober", "November", "Dezember"];
    let Ok(t) = chrono::DateTime::parse_from_rfc3339(iso) else { return "Ohne Datum".into() };
    let day = t.with_timezone(&chrono::Local).date_naive();
    match now.date_naive().signed_duration_since(day).num_days() {
        ..=0 => "Heute".into(),
        1 => "Gestern".into(),
        2..=7 => "Letzte 7 Tage".into(),
        _ => format!("{} {}", MONTHS[day.month0() as usize], day.year()),
    }
}

/// ISO-Zeitstempel mit Wochentag: `Mi 05.11.2026 02:00`.
pub fn day_time(iso: &str) -> String {
    use chrono::Datelike;
    const DAYS: [&str; 7] = ["Mo", "Di", "Mi", "Do", "Fr", "Sa", "So"];
    match chrono::DateTime::parse_from_rfc3339(iso) {
        Ok(t) => {
            let t = t.with_timezone(&chrono::Local);
            format!("{} {}", DAYS[t.weekday().num_days_from_monday() as usize], t.format("%d.%m.%Y %H:%M"))
        }
        Err(_) => short_time(iso),
    }
}

/// Zusammenfassung eines Laufs für den Verlauf, ohne die technische Snapshot-Kennung davor.
pub fn run_summary(s: &str) -> &str {
    s.strip_prefix("Snapshot ").and_then(|r| r.split_once(": ")).map_or(s, |(_, rest)| rest)
}

/// Ganze Zahl mit Tausenderpunkten.
pub fn count(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push('.');
        }
        out.push(c);
    }
    out
}

/// Morgen früh um 6 Uhr (Ende der Kurz-Pause).
pub fn tomorrow_morning(now: chrono::NaiveDateTime) -> chrono::NaiveDateTime {
    (now.date() + chrono::Duration::days(1)).and_hms_opt(6, 0, 0).unwrap_or(now)
}

/// Lässt sich das Fenster verstecken? Unter Wayland geht das nicht (winit ignoriert den Befehl); deshalb läuft das
/// Fenster dort über XWayland (`prefer_x11`), solange ein X-Server da ist.
pub fn can_hide_window() -> bool {
    !cfg!(target_os = "linux") || !env_set("WAYLAND_DISPLAY") || env_set("DISPLAY")
}

/// Linux mit Wayland und XWayland: Das Fenster soll X11 nutzen, damit das X es verstecken kann.
#[cfg(target_os = "linux")]
pub fn prefer_x11() -> bool {
    env_set("WAYLAND_DISPLAY") && env_set("DISPLAY")
}

fn env_set(name: &str) -> bool {
    std::env::var_os(name).is_some_and(|v| !v.is_empty())
}

/// Befehl, der das Fenster in den Hintergrund schickt: verstecken, notfalls (reines Wayland) minimieren.
pub fn hide_command() -> egui::ViewportCommand {
    if can_hide_window() { egui::ViewportCommand::Visible(false) } else { egui::ViewportCommand::Minimized(true) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_lesbar() {
        assert_eq!(human_bytes(0), "0 B");
        assert_eq!(human_bytes(1023), "1023 B");
        assert_eq!(human_bytes(1536), "1,5 KB");
        assert_eq!(human_bytes(5 * 1024 * 1024 * 1024), "5,0 GB");
        assert_eq!((count(7), count(999), count(48211), count(1234567)), ("7".into(), "999".into(), "48.211".into(), "1.234.567".into()));
    }

    #[test]
    fn zeit_kurz() {
        assert_eq!(short_time("kaputt-und-lang-genug-zum-kuerzen"), "kaputt-und-lang-");
        assert!(short_time("2026-11-05T02:00:01+00:00").contains("2026"));
    }

    #[test]
    fn alter_des_laufs() {
        let now = chrono::NaiveDate::from_ymd_opt(2026, 11, 5).unwrap().and_hms_opt(12, 0, 0).unwrap();
        let t = |s: &str| run_time(s).unwrap();
        assert_eq!(age_text(t("2026-11-05 11:30:00 – ERFOLGREICH"), now), "vor 30 Min.");
        assert_eq!(age_text(t("2026-11-04 12:00:00 – FEHLER"), now), "vor 24 Std.");
        assert_eq!(age_text(t("2026-11-02 12:00:00 – ERFOLGREICH"), now), "vor 3 Tagen");
        assert_eq!(run_time("kaputt"), None);
    }

    fn snap(time: &str, paths: &[&str]) -> crate::restic::Snapshot {
        crate::restic::Snapshot { id: "abc123".into(), short_id: "abc123".into(), time: time.into(), hostname: "pc".into(), paths: paths.iter().map(|p| p.to_string()).collect() }
    }

    #[test]
    fn snapshot_filter() {
        let now = chrono::DateTime::parse_from_rfc3339("2026-11-05T12:00:00+00:00").unwrap().with_timezone(&chrono::Local);
        let neu = snap("2026-11-04T12:00:00+00:00", &["/a"]);
        let alt = snap("2026-08-01T12:00:00+00:00", &["/b"]);
        assert!(snapshot_matches(&neu, "", None, SnapRange::All, now));
        assert!(snapshot_matches(&neu, "", None, SnapRange::Days7, now));
        assert!(!snapshot_matches(&alt, "", None, SnapRange::Days30, now));
        assert!(snapshot_matches(&alt, "", None, SnapRange::Year, now));
        assert!(snapshot_matches(&alt, "", Some("/b"), SnapRange::All, now));
        assert!(!snapshot_matches(&alt, "", Some("/a"), SnapRange::All, now));
        assert!(snapshot_matches(&neu, "PC", None, SnapRange::All, now));
        assert!(!snapshot_matches(&neu, "xyz", None, SnapRange::All, now));
        // kombiniert: Ordner passt, Text nicht
        assert!(!snapshot_matches(&neu, "xyz", Some("/a"), SnapRange::All, now));
    }

    #[test]
    fn snapshot_gruppen_und_verlauf() {
        use chrono::TimeZone;
        let now = chrono::Local.with_ymd_and_hms(2026, 11, 5, 12, 0, 0).unwrap();
        let g = |days: i64| snapshot_group(&(now - chrono::Duration::days(days)).to_rfc3339(), now);
        assert_eq!((g(0), g(1), g(7), g(8)), ("Heute".into(), "Gestern".into(), "Letzte 7 Tage".into(), "Oktober 2026".into()));
        assert_eq!(snapshot_group("kaputt", now), "Ohne Datum");
        assert_eq!(day_time(&now.to_rfc3339()), "Do 05.11.2026 12:00");
        assert_eq!(iso_age(&(now - chrono::Duration::hours(3)).to_rfc3339(), now), "vor 3 Std.");
        assert_eq!(run_summary("Snapshot 01ab34cd: 11 neue Dateien, 2,0 KB hinzugefügt"), "11 neue Dateien, 2,0 KB hinzugefügt");
        assert_eq!(run_summary("FEHLER: a: b"), "FEHLER: a: b");
    }

    #[test]
    fn pause_bis_morgen() {
        let now = chrono::NaiveDate::from_ymd_opt(2026, 11, 5).unwrap().and_hms_opt(22, 30, 0).unwrap();
        assert_eq!(tomorrow_morning(now), chrono::NaiveDate::from_ymd_opt(2026, 11, 6).unwrap().and_hms_opt(6, 0, 0).unwrap());
    }

    #[test]
    fn statusarten() {
        assert_eq!(status_tone("FEHLER: x"), Tone::Err);
        assert_eq!(status_tone("Fehler beim Zugriff: x"), Tone::Err);
        assert_eq!(status_tone("Warnung: x"), Tone::Warn);
        assert_eq!(status_tone("Gespeichert."), Tone::Ok);
        assert_eq!(status_tone("Suche …"), Tone::Neutral);
        assert_eq!(status_tone("Abgebrochen."), Tone::Neutral);
    }

    #[test]
    fn systemdesign_aus_portal_antwort() {
        assert_eq!(parse_color_scheme("v v u 1\n"), Some(egui::Theme::Dark));
        assert_eq!(parse_color_scheme("v u 2"), Some(egui::Theme::Light));
        assert_eq!(parse_color_scheme("v v u 0"), Some(egui::Theme::Light));
        assert_eq!(parse_color_scheme(""), None);
        assert_eq!(parse_color_scheme("v v u 10"), None);
    }

    #[test]
    fn letzter_lauf_als_satz() {
        let now = chrono::NaiveDate::from_ymd_opt(2026, 11, 5).unwrap().and_hms_opt(12, 0, 0).unwrap();
        let s = |l: &str| last_run_sentence(l, now, |t| now.signed_duration_since(t).num_days() >= 3);
        assert_eq!(s("2026-11-05 09:00:00 – ERFOLGREICH\nBackup abgeschlossen."), ("Letztes Backup vor 3 Std. erfolgreich".into(), Tone::Ok));
        assert_eq!(s("2026-11-05 09:00:00 – ERFOLGREICH\nBackup mit Warnungen abgeschlossen.").1, Tone::Warn);
        assert_eq!(s("2026-11-01 09:00:00 – ERFOLGREICH").1, Tone::Warn);
        assert_eq!(s("2026-11-05 09:00:00 – FEHLER\nx"), ("Letztes Backup vor 3 Std. fehlgeschlagen".into(), Tone::Err));
    }

    #[test]
    fn aufbewahrung_und_pfadteile() {
        let keep = |daily, weekly, monthly, yearly| crate::restic::Retention { daily, weekly, monthly, yearly };
        assert_eq!(retention_text(keep(7, 1, 0, 0)), "7 Tage, 1 Woche");
        assert_eq!(retention_text(keep(0, 0, 6, 2)), "6 Monate, 2 Jahre");
        assert_eq!(retention_text(keep(0, 0, 0, 0)), "keine Regel");
        // Ohne Vorabzählung: Menge und Tempo (erst ab 5 s)
        assert_eq!(progress_line(10, 0, 4096, 0, 2, 0), "10 Dateien, 4,0 KB verarbeitet");
        assert_eq!(progress_line(10, 0, 10 * 1024 * 1024, 0, 10, 0), "10 Dateien, 10,0 MB verarbeitet · 1,0 MB/s");
        // Mit Vorabzählung: auch Gesamtmenge und Restzeit
        assert_eq!(progress_line(5, 20, 1024, 4096, 0, 90), "5 von 20 Dateien, 1,0 KB von 4,0 KB · noch ca. 2 min");
        assert_eq!(progress_line(5, 20, 1024, 4096, 0, 3720), "5 von 20 Dateien, 1,0 KB von 4,0 KB · noch ca. 1 h 2 min");
        assert_eq!(progress_line(5, 20, 1024, 4096, 0, 30), "5 von 20 Dateien, 1,0 KB von 4,0 KB · gleich fertig");
        assert_eq!(crumbs("/"), [("/".to_string(), "/".to_string())]);
        assert_eq!(crumbs("/home/a").last().unwrap(), &("a".to_string(), "/home/a".to_string()));
    }
}
