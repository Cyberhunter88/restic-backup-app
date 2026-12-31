//! Datum und Uhrzeit: Zustandsdateien und Zeitplan rechnen mit der Ortszeit ohne Zeitzone (`DateTime`), Zeitstempel
//! von restic sind Zeitpunkte mit Zeitzone (`ZonedDateTime`).
use jiff::tz::TimeZone;
pub use jiff::civil::DateTime;
pub use jiff::{SignedDuration, ZonedDateTime};

/// Format der Zeitstempel in den Zustandsdateien und im Protokoll.
pub const STAMP: &str = "%Y-%m-%d %H:%M:%S";

/// Jetzt, in Ortszeit.
pub fn now() -> DateTime {
    ZonedDateTime::now().datetime()
}

/// Liest einen Zeitstempel im Format `STAMP`.
pub fn parse_stamp(text: &str) -> Option<DateTime> {
    DateTime::strptime(STAMP, text).ok()
}

/// ISO-Zeitstempel von restic (`2026-11-05T02:00:01.123+01:00`), umgerechnet in die Ortszeit.
pub fn parse_iso(iso: &str) -> Option<ZonedDateTime> {
    Some(iso.parse::<jiff::Timestamp>().ok()?.to_zoned_datetime(TimeZone::system()))
}

/// Ganze Tage (je 24 Stunden) von `t` bis `now`; negativ, wenn `t` in der Zukunft liegt.
pub fn days_since(now: DateTime, t: DateTime) -> i64 {
    now.duration_since(t).as_hours() / 24
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stempel_hin_und_zurueck() {
        let t = parse_stamp("2026-03-05 07:08:09").unwrap();
        assert_eq!(t, jiff::civil::date(2026, 3, 5).at(7, 8, 9, 0));
        assert_eq!(t.strftime(STAMP).to_string(), "2026-03-05 07:08:09");
        assert_eq!(t.strftime("%d.%m.%Y %H:%M").to_string(), "05.03.2026 07:08");
        for kaputt in ["", "kaputt", "2026-13-01 00:00:00", "2026-02-30 00:00:00", "2026-03-05 07:08", "2026-03-05 07:08:09 x"] {
            assert_eq!(parse_stamp(kaputt), None, "{kaputt}");
        }
    }

    #[test]
    fn zeitstempel_von_restic() {
        let ms = |s: &str| parse_iso(s).map(|t| t.timestamp().as_millisecond());
        // restic schreibt bis zu neun Nachkommastellen und die Zeitzone des Rechners oder `Z`
        assert_eq!(ms("1970-01-01T01:00:01.123456789+01:00"), Some(1123));
        assert_eq!(ms("1970-01-01T00:00:01Z"), Some(1000));
        // Go-Nullzeit (fehlendes Änderungsdatum) ist lesbar, ohne Zeitzone gibt es keinen Zeitpunkt
        assert!(ms("0001-01-01T00:00:00Z").is_some_and(|v| v < 0));
        assert_eq!(ms("2026-11-05T02:00:01"), None);
        assert_eq!(ms("kaputt"), None);
    }

    #[test]
    fn ganze_tage() {
        let t = |s: &str| parse_stamp(s).unwrap();
        let now = t("2026-11-10 12:00:00");
        assert_eq!(days_since(now, t("2026-11-09 12:00:00")), 1);
        assert_eq!(days_since(now, t("2026-11-09 12:00:01")), 0);
        assert_eq!(days_since(now, t("2026-11-10 13:00:00")), 0);
        assert_eq!(days_since(now, t("2026-11-12 12:00:00")), -2);
    }
}
