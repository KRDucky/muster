//! iCalendar (RFC 5545) text for exporting events (Backend 08).
//!
//! Each event is one `VEVENT` whose start is local time in its IANA zone
//! (`DTSTART;TZID=America/Chicago:…`), so calendar apps keep repeats at the
//! same local time across daylight saving, as Muster does. Each zone used is
//! defined by a `VTIMEZONE` listing its offset changes over the exported
//! span, as PostgreSQL's time-zone database knows them (RFC 5545 requires
//! one per `TZID`). Repetition becomes an `RRULE`; monthly events on
//! the 29th to 31st use `BYSETPOS` so they fall on the last day of shorter
//! months, as Muster expands them.

use time::{OffsetDateTime, format_description::FormatItem, macros::format_description};

const LOCAL: &[FormatItem<'static>] =
    format_description!("[year][month][day]T[hour][minute][second]");

/// What one exported event needs.
pub(crate) struct IcsEvent<'a> {
    pub id: uuid::Uuid,
    pub title: &'a str,
    pub description: &'a str,
    pub location: &'a str,
    /// The first occurrence, as local time in `time_zone`.
    pub local_start: time::PrimitiveDateTime,
    pub time_zone: &'a str,
    pub duration_minutes: i32,
    /// `daily`, `weekly` or `monthly`, with its interval and end.
    pub frequency: Option<&'a str>,
    pub interval: i32,
    pub until: Option<OffsetDateTime>,
    pub count: Option<i32>,
    pub updated_at: OffsetDateTime,
}

/// A time zone's offsets over the exported span.
pub(crate) struct Zone {
    pub name: String,
    /// Where the span starts, in local time, and the offset then (seconds
    /// east of UTC).
    pub start: time::PrimitiveDateTime,
    pub offset: i32,
    /// Each change: the local time it happens at (before the change), and
    /// the offsets before and after.
    pub changes: Vec<(time::PrimitiveDateTime, i32, i32)>,
}

/// A `VCALENDAR` holding `zones` and `events`, with CRLF line ends and
/// folded lines.
pub(crate) fn calendar(zones: &[Zone], events: &[IcsEvent<'_>], host: &str) -> String {
    let mut out = String::new();
    let mut line = |text: String| fold(&mut out, &text);
    line("BEGIN:VCALENDAR".into());
    line("VERSION:2.0".into());
    line("PRODID:-//Muster//Muster//EN".into());
    line("CALSCALE:GREGORIAN".into());
    for zone in zones {
        line("BEGIN:VTIMEZONE".into());
        line(format!("TZID:{}", zone.name));
        let observances = std::iter::once((zone.start, zone.offset, zone.offset))
            .chain(zone.changes.iter().copied());
        for (at, from, to) in observances {
            let kind = if to > from { "DAYLIGHT" } else { "STANDARD" };
            line(format!("BEGIN:{kind}"));
            line(format!(
                "DTSTART:{}",
                at.format(LOCAL).expect("a valid date formats")
            ));
            line(format!("TZOFFSETFROM:{}", offset(from)));
            line(format!("TZOFFSETTO:{}", offset(to)));
            line(format!("END:{kind}"));
        }
        line("END:VTIMEZONE".into());
    }
    for event in events {
        line("BEGIN:VEVENT".into());
        line(format!("UID:{}@{}", event.id, escape(host)));
        line(format!("DTSTAMP:{}", utc(event.updated_at)));
        line(format!(
            "DTSTART;TZID={}:{}",
            event.time_zone,
            event
                .local_start
                .format(LOCAL)
                .expect("a valid date formats")
        ));
        line(format!("DURATION:PT{}M", event.duration_minutes));
        if let Some(rule) = rrule(event) {
            line(rule);
        }
        line(format!("SUMMARY:{}", escape(event.title)));
        if !event.description.is_empty() {
            line(format!("DESCRIPTION:{}", escape(event.description)));
        }
        if !event.location.is_empty() {
            line(format!("LOCATION:{}", escape(event.location)));
        }
        line("END:VEVENT".into());
    }
    line("END:VCALENDAR".into());
    out
}

/// `+hhmm`, or `+hhmmss` for offsets with seconds.
fn offset(seconds: i32) -> String {
    let sign = if seconds < 0 { '-' } else { '+' };
    let seconds = seconds.unsigned_abs();
    let (hours, minutes, rest) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if rest == 0 {
        format!("{sign}{hours:02}{minutes:02}")
    } else {
        format!("{sign}{hours:02}{minutes:02}{rest:02}")
    }
}

fn utc(at: OffsetDateTime) -> String {
    format!(
        "{}Z",
        at.to_offset(time::UtcOffset::UTC)
            .format(LOCAL)
            .expect("a valid date formats")
    )
}

fn rrule(event: &IcsEvent<'_>) -> Option<String> {
    let frequency = match event.frequency? {
        "daily" => "DAILY",
        "weekly" => "WEEKLY",
        _ => "MONTHLY",
    };
    let mut rule = format!("RRULE:FREQ={frequency};INTERVAL={}", event.interval);
    let day = event.local_start.day();
    if frequency == "MONTHLY" && day > 28 {
        let days: Vec<String> = (28..=day).map(|day| day.to_string()).collect();
        rule.push_str(&format!(";BYMONTHDAY={};BYSETPOS=-1", days.join(",")));
    }
    if let Some(until) = event.until {
        rule.push_str(&format!(";UNTIL={}", utc(until)));
    }
    if let Some(count) = event.count {
        rule.push_str(&format!(";COUNT={count}"));
    }
    Some(rule)
}

/// Escapes a TEXT value (RFC 5545 3.3.11).
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            ';' => out.push_str("\\;"),
            ',' => out.push_str("\\,"),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            c => out.push(c),
        }
    }
    out
}

/// Appends `text` as a content line folded at 75 octets (RFC 5545 3.1),
/// never inside a UTF-8 character.
fn fold(out: &mut String, text: &str) {
    let mut width = 0;
    for c in text.chars() {
        let len = c.len_utf8();
        if width + len > 75 {
            out.push_str("\r\n ");
            width = 1;
        }
        out.push(c);
        width += len;
    }
    out.push_str("\r\n");
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::datetime;

    fn event<'a>() -> IcsEvent<'a> {
        IcsEvent {
            id: uuid::Uuid::nil(),
            title: "Op Anvil; night, part 1",
            description: "Line one\nLine two \\ done",
            location: "",
            local_start: datetime!(2026-10-23 19:00),
            time_zone: "America/Chicago",
            duration_minutes: 120,
            frequency: Some("weekly"),
            interval: 2,
            until: None,
            count: Some(5),
            updated_at: datetime!(2026-12-05 12:00 UTC),
        }
    }

    #[test]
    fn writes_a_repeating_event_in_its_zone() {
        let text = calendar(&[], &[event()], "muster.example");
        let lines: Vec<&str> = text.split("\r\n").collect();
        assert_eq!(lines[0], "BEGIN:VCALENDAR");
        assert!(lines.contains(&"UID:00000000-0000-0000-0000-000000000000@muster.example"));
        assert!(lines.contains(&"DTSTAMP:20261205T120000Z"));
        assert!(lines.contains(&"DTSTART;TZID=America/Chicago:20261023T190000"));
        assert!(lines.contains(&"DURATION:PT120M"));
        assert!(lines.contains(&"RRULE:FREQ=WEEKLY;INTERVAL=2;COUNT=5"));
        assert!(lines.contains(&"SUMMARY:Op Anvil\\; night\\, part 1"));
        assert!(lines.contains(&"DESCRIPTION:Line one\\nLine two \\\\ done"));
        assert!(!text.contains("LOCATION"));
        assert!(text.ends_with("END:VEVENT\r\nEND:VCALENDAR\r\n"));
    }

    #[test]
    fn zones_list_their_offset_changes() {
        let chicago = Zone {
            name: "America/Chicago".into(),
            start: datetime!(2026-10-22 0:00),
            offset: -5 * 3600,
            changes: vec![
                (datetime!(2026-11-01 2:00), -5 * 3600, -6 * 3600),
                (datetime!(2027-03-14 2:00), -6 * 3600, -5 * 3600),
            ],
        };
        let kolkata = Zone {
            name: "Asia/Kolkata".into(),
            start: datetime!(2026-10-22 0:00),
            offset: 19800,
            changes: Vec::new(),
        };
        let text = calendar(&[chicago, kolkata], &[event()], "h");
        let zones = text.split("BEGIN:VEVENT").next().unwrap();
        assert_eq!(
            zones,
            "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Muster//Muster//EN\r\nCALSCALE:GREGORIAN\r\n\
             BEGIN:VTIMEZONE\r\nTZID:America/Chicago\r\n\
             BEGIN:STANDARD\r\nDTSTART:20261022T000000\r\nTZOFFSETFROM:-0500\r\nTZOFFSETTO:-0500\r\nEND:STANDARD\r\n\
             BEGIN:STANDARD\r\nDTSTART:20261101T020000\r\nTZOFFSETFROM:-0500\r\nTZOFFSETTO:-0600\r\nEND:STANDARD\r\n\
             BEGIN:DAYLIGHT\r\nDTSTART:20270314T020000\r\nTZOFFSETFROM:-0600\r\nTZOFFSETTO:-0500\r\nEND:DAYLIGHT\r\n\
             END:VTIMEZONE\r\n\
             BEGIN:VTIMEZONE\r\nTZID:Asia/Kolkata\r\n\
             BEGIN:STANDARD\r\nDTSTART:20261022T000000\r\nTZOFFSETFROM:+0530\r\nTZOFFSETTO:+0530\r\nEND:STANDARD\r\n\
             END:VTIMEZONE\r\n"
        );
        assert_eq!(offset(-(4 * 3600 + 56 * 60 + 2)), "-045602");
    }

    #[test]
    fn one_off_events_have_no_rule() {
        let mut one_off = event();
        one_off.frequency = None;
        one_off.count = None;
        assert!(!calendar(&[], &[one_off], "h").contains("RRULE"));
    }

    #[test]
    fn late_month_days_fall_back_to_the_last_day() {
        let mut monthly = event();
        monthly.frequency = Some("monthly");
        monthly.interval = 1;
        monthly.count = None;
        monthly.until = Some(datetime!(2027-06-30 0:00 UTC));
        monthly.local_start = datetime!(2026-01-31 20:00);
        assert!(calendar(&[], &[monthly], "h").replace("\r\n ", "").contains(
            "RRULE:FREQ=MONTHLY;INTERVAL=1;BYMONTHDAY=28,29,30,31;BYSETPOS=-1;UNTIL=20270630T000000Z"
        ));
        let mut early = event();
        early.frequency = Some("monthly");
        early.local_start = datetime!(2026-01-15 20:00);
        assert!(calendar(&[], &[early], "h").contains("RRULE:FREQ=MONTHLY;INTERVAL=2;COUNT=5\r\n"));
    }

    #[test]
    fn daily_events_repeat_daily() {
        let mut daily = event();
        daily.frequency = Some("daily");
        daily.interval = 1;
        daily.count = None;
        assert!(calendar(&[], &[daily], "h").contains("RRULE:FREQ=DAILY;INTERVAL=1\r\n"));
    }

    #[test]
    fn continuation_lines_fit_too() {
        let mut long = event();
        let title = "a".repeat(300);
        long.title = &title;
        let text = calendar(&[], &[long], "h");
        for physical in text.split("\r\n") {
            assert!(
                physical.len() <= 75,
                "{} octets: {physical}",
                physical.len()
            );
        }
        assert!(
            text.replace("\r\n ", "")
                .contains(&format!("SUMMARY:{title}\r\n"))
        );
    }

    #[test]
    fn long_lines_fold_without_splitting_characters() {
        let mut long = event();
        let title = "é".repeat(60);
        long.title = &title;
        let text = calendar(&[], &[long], "h");
        let summary = text
            .split("\r\nSUMMARY:")
            .nth(1)
            .unwrap()
            .split("\r\nDESCRIPTION")
            .next()
            .unwrap();
        for physical in format!("SUMMARY:{summary}").split("\r\n") {
            assert!(physical.len() <= 75, "{physical}");
        }
        assert_eq!(summary.replace("\r\n ", ""), title);
    }
}
