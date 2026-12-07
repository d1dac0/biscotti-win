//! iCalendar reading: multiple calendars, time zones, recurrence and a
//! bounded occurrence window.
//!
//! Ported from `IcsCalendarReader.cs` and the .NET recurrence handling, with
//! the same limits: 10 MB of input, 500 events per query, at most 2000
//! occurrences per calendar window.

use std::io::Cursor;
use std::path::Path;

use chrono::{DateTime, Duration, Local, NaiveDate, NaiveDateTime, TimeZone, Utc};
use chrono_tz::Tz;
use ical::parser::ical::component::IcalCalendar;
use ical::property::Property;
use rrule::RRuleSet;

use crate::error::{CalendarError, Result};
use crate::model::{CalendarInfo, CalendarMeeting, CalendarSchedule};

/// Maximum input size for one calendar document.
pub const MAX_FILE_BYTES: usize = 10 * 1024 * 1024;
/// Maximum occurrences expanded per calendar.
pub const MAX_OCCURRENCES: usize = 2_000;
/// Maximum events accepted from one calendar window.
pub const MAX_EVENTS: usize = 2_000;

fn find<'a>(properties: &'a [Property], name: &str) -> Option<&'a str> {
    properties
        .iter()
        .find(|property| property.name.eq_ignore_ascii_case(name) && property.value.is_some())
        .and_then(|property| property.value.as_deref())
}

fn find_all<'a>(properties: &'a [Property], name: &str) -> Vec<&'a str> {
    properties
        .iter()
        .filter(move |property| {
            property.name.eq_ignore_ascii_case(name) && property.value.is_some()
        })
        .filter_map(|property| property.value.as_deref())
        .collect()
}

fn param<'a>(properties: &'a [Property], property: &str, key: &str) -> Option<&'a str> {
    properties
        .iter()
        .find(|p| p.name.eq_ignore_ascii_case(property))?
        .params
        .as_ref()?
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(key))?
        .1
        .first()
        .map(String::as_str)
}

/// Unfolds iCalendar text escapes.
pub fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') | Some('N') => out.push('\n'),
            Some(',') => out.push(','),
            Some(';') => out.push(';'),
            Some('\\') => out.push('\\'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

/// Trims and strips control characters (except newlines/tabs), bounded.
pub fn clean(value: Option<&str>, max_chars: usize) -> Option<String> {
    let value = value?;
    if value.trim().is_empty() {
        return None;
    }
    let cleaned: String = value
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\r' | '\n' | '\t'))
        .take(max_chars)
        .collect();
    let cleaned = cleaned.trim().to_string();
    (!cleaned.is_empty()).then_some(cleaned)
}

/// A DTSTART-like value with its time zone context.
#[derive(Debug, Clone)]
struct EventTime {
    naive: NaiveDateTime,
    tz: Option<Tz>,
    utc: bool,
    date_only: bool,
}

impl EventTime {
    fn to_utc(&self) -> Option<DateTime<Utc>> {
        let midnight = self.naive;
        if self.utc {
            return Some(Utc.from_utc_datetime(&midnight));
        }
        if let Some(tz) = self.tz {
            if let Some(local) = tz.from_local_datetime(&midnight).earliest() {
                return Some(local.with_timezone(&Utc));
            }
        }
        Local
            .from_local_datetime(&midnight)
            .earliest()
            .map(|local| local.with_timezone(&Utc))
    }

    /// The DTSTART line used by the recurrence engine.
    fn rrule_dtstart(&self) -> String {
        if self.date_only {
            return format!("DTSTART:{}Z", self.naive.format("%Y%m%dT%H%M%S"));
        }
        if self.utc {
            return format!("DTSTART:{}Z", self.naive.format("%Y%m%dT%H%M%S"));
        }
        if let Some(tz) = self.tz {
            return format!(
                "DTSTART;TZID={}:{}",
                tz.name(),
                self.naive.format("%Y%m%dT%H%M%S")
            );
        }
        format!("DTSTART:{}Z", self.naive.format("%Y%m%dT%H%M%S"))
    }

    /// One date inside an EXDATE/RDATE line, matching DTSTART's zone style.
    fn rrule_value(&self, value: &str, tzid: Option<&str>) -> Option<String> {
        let parsed = parse_time(value, tzid)?;
        let utc = parsed.to_utc()?;
        if self.date_only {
            return Some(utc.format("%Y%m%dT%H%M%SZ").to_string());
        }
        Some(utc.format("%Y%m%dT%H%M%SZ").to_string())
    }
}

/// Parses an iCalendar date/date-time value.
fn parse_time(value: &str, tzid: Option<&str>) -> Option<EventTime> {
    let value = value.trim();
    let utc = value.ends_with('Z');
    let body = value.trim_end_matches('Z');
    let formats = ["%Y%m%dT%H%M%S", "%Y%m%dT%H%M"];
    for format in formats {
        if let Ok(naive) = NaiveDateTime::parse_from_str(body, format) {
            return Some(EventTime {
                naive,
                tz: tzid.and_then(|id| id.trim_matches('"').parse::<Tz>().ok()),
                utc,
                date_only: false,
            });
        }
    }
    if let Ok(date) = NaiveDate::parse_from_str(body, "%Y%m%d") {
        return Some(EventTime {
            naive: date.and_hms_opt(0, 0, 0)?,
            tz: None,
            utc: false,
            date_only: true,
        });
    }
    None
}

/// Parses an ISO-8601 duration (`PT1H30M`, `P1D`, `P1W`).
pub fn parse_duration(value: &str) -> Option<Duration> {
    let value = value.trim().to_ascii_uppercase();
    let mut chars = value.chars();
    if chars.next()? != 'P' {
        return None;
    }
    let mut total = Duration::zero();
    let mut number = String::new();
    let mut in_time = false;
    for c in chars {
        match c {
            'T' => {
                in_time = true;
                number.clear();
            }
            '0'..='9' => number.push(c),
            unit => {
                let n: i64 = number.parse().ok()?;
                number.clear();
                total += match unit {
                    'W' => Duration::weeks(n),
                    'D' => Duration::days(n),
                    'H' if in_time => Duration::hours(n),
                    'M' if in_time => Duration::minutes(n),
                    'S' if in_time => Duration::seconds(n),
                    _ => return None,
                };
            }
        }
    }
    Some(total)
}

/// Stable 16-hex fingerprint for a source key (FNV-1a 64-bit).
fn fingerprint(key: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in key.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016X}")
}

/// Reads a local `.ics` file into the window.
pub fn read_schedule_file(
    path: &Path,
    from: DateTime<Utc>,
    until: DateTime<Utc>,
) -> Result<CalendarSchedule> {
    let metadata = std::fs::metadata(path)
        .map_err(|_| CalendarError::Ics("The selected calendar file was not found.".to_string()))?;
    if metadata.len() as usize > MAX_FILE_BYTES {
        return Err(CalendarError::TooLarge);
    }
    let content = std::fs::read(path)?;
    let key = path
        .canonicalize()
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .to_ascii_uppercase();
    read_schedule(&content, from, until, &key)
}

/// Parses iCalendar content into the window `[from, until)`.
pub fn read_schedule(
    content: &[u8],
    from: DateTime<Utc>,
    until: DateTime<Utc>,
    source_key: &str,
) -> Result<CalendarSchedule> {
    if until <= from {
        return Err(CalendarError::Ics(
            "the calendar window must end after it starts".to_string(),
        ));
    }
    if content.len() > MAX_FILE_BYTES {
        return Err(CalendarError::TooLarge);
    }
    let text = String::from_utf8_lossy(content);
    let text = text.trim_start_matches('\u{feff}');
    let parser = ical::IcalParser::new(Cursor::new(text.as_bytes()));

    let mut calendars = Vec::new();
    let mut events = Vec::new();
    let mut any_calendar = false;
    for (index, parsed) in parser.enumerate() {
        let calendar: IcalCalendar =
            parsed.map_err(|error| CalendarError::Ics(format!("invalid iCalendar: {error}")))?;
        any_calendar = true;
        let fingerprint = fingerprint(source_key);
        let id = format!("ics:{fingerprint}:{index}");
        let title = clean(find(&calendar.properties, "X-WR-CALNAME"), 160)
            .unwrap_or_else(|| format!("Calendar {}", index + 1));
        calendars.push(CalendarInfo {
            id: id.clone(),
            title: title.clone(),
            source: "Local calendar file".to_string(),
        });

        let mut expanded = expand_calendar(&calendar, from, until, &id, &title)?;
        events.append(&mut expanded);
        if events.len() > MAX_EVENTS {
            return Err(CalendarError::TooLarge);
        }
    }
    if !any_calendar {
        return Err(CalendarError::Ics(
            "The selected file does not contain an iCalendar calendar.".to_string(),
        ));
    }

    events.sort_by_key(|event| event.starts_at);
    events.dedup_by(|a, b| a.event_id == b.event_id);
    Ok(CalendarSchedule::new(calendars, events))
}

/// Expands one VCALENDAR's events into the window.
fn expand_calendar(
    calendar: &IcalCalendar,
    from: DateTime<Utc>,
    until: DateTime<Utc>,
    calendar_id: &str,
    calendar_title: &str,
) -> Result<Vec<CalendarMeeting>> {
    let mut occurrences = Vec::new();

    for event in &calendar.events {
        let properties = &event.properties;
        if find(properties, "STATUS").is_some_and(|status| status.eq_ignore_ascii_case("CANCELLED"))
        {
            continue;
        }
        let Some(start_raw) = find(properties, "DTSTART") else {
            continue;
        };
        let tzid = param(properties, "DTSTART", "TZID");
        let Some(start) = parse_time(start_raw, tzid) else {
            continue;
        };
        let Some(start_utc) = start.to_utc() else {
            continue;
        };

        let duration = event_duration(properties, &start, start_utc);
        let uid = find(properties, "UID").map(unescape).unwrap_or_else(|| {
            find(properties, "SUMMARY")
                .map(unescape)
                .unwrap_or_else(|| "event".to_string())
        });

        // Overrides of single occurrences are emitted separately; the master's
        // matching occurrence is skipped so it is not duplicated.
        let recurrence_id = find(properties, "RECURRENCE-ID")
            .and_then(|value| parse_time(value, param(properties, "RECURRENCE-ID", "TZID")))
            .and_then(|time| time.to_utc());

        let rrule = find(properties, "RRULE");
        let mut starts: Vec<DateTime<Utc>> = Vec::new();
        if let Some(rule) = rrule {
            starts.extend(expand_recurrence(
                properties, &start, rule, from, until, duration,
            ));
        } else if start_utc + duration > from && start_utc < until {
            starts.push(start_utc);
        }

        for occurrence_start in starts {
            if recurrence_id.is_some_and(|id| id == occurrence_start) {
                continue;
            }
            let meeting = build_meeting(
                properties,
                calendar_id,
                calendar_title,
                &uid,
                occurrence_start,
                occurrence_start + duration,
            );
            occurrences.push(meeting);
        }

        // A detached override is a real event at its own DTSTART.
        if recurrence_id.is_some() && start_utc + duration > from && start_utc < until {
            let meeting = build_meeting(
                properties,
                calendar_id,
                calendar_title,
                &format!("{uid}::override"),
                start_utc,
                start_utc + duration,
            );
            occurrences.push(meeting);
        }

        if occurrences.len() > MAX_OCCURRENCES {
            return Err(CalendarError::TooLarge);
        }
    }
    Ok(occurrences)
}

/// Duration from DTEND or DURATION, with a sensible default.
fn event_duration(
    properties: &[Property],
    start: &EventTime,
    start_utc: DateTime<Utc>,
) -> Duration {
    if let Some(end) = find(properties, "DTEND")
        .and_then(|value| parse_time(value, param(properties, "DTEND", "TZID")))
        .and_then(|time| time.to_utc())
    {
        let duration = end - start_utc;
        if duration > Duration::zero() {
            return duration;
        }
    }
    if let Some(duration) = find(properties, "DURATION").and_then(parse_duration) {
        if duration > Duration::zero() {
            return duration;
        }
    }
    if start.date_only {
        Duration::days(1)
    } else {
        Duration::hours(1)
    }
}

/// Expands a recurring event inside the window.
fn expand_recurrence(
    properties: &[Property],
    start: &EventTime,
    rule: &str,
    from: DateTime<Utc>,
    until: DateTime<Utc>,
    duration: Duration,
) -> Vec<DateTime<Utc>> {
    let mut spec = start.rrule_dtstart();
    spec.push('\n');
    spec.push_str("RRULE:");
    spec.push_str(rule.trim());
    spec.push('\n');
    for (name, value) in [
        ("EXDATE", find_all(properties, "EXDATE")),
        ("RDATE", find_all(properties, "RDATE")),
    ] {
        for line in value {
            let tzid = param(properties, name, "TZID");
            let values: Vec<String> = line
                .split(',')
                .filter_map(|item| start.rrule_value(item, tzid))
                .collect();
            if !values.is_empty() {
                spec.push_str(&format!("{name}:{}\n", values.join(",")));
            }
        }
    }

    let Ok(set) = spec.parse::<RRuleSet>() else {
        // A malformed rule must not drop the event entirely: keep its first
        // occurrence when it falls in the window.
        let first = start.to_utc();
        return first
            .filter(|s| *s + duration > from && *s < until)
            .into_iter()
            .collect();
    };

    let mut starts = Vec::new();
    for occurrence in set.into_iter().take(MAX_OCCURRENCES) {
        let utc = occurrence.with_timezone(&Utc);
        if utc >= until {
            break;
        }
        if utc + duration > from {
            starts.push(utc);
        }
    }
    starts
}

#[allow(clippy::too_many_arguments)]
fn build_meeting(
    properties: &[Property],
    calendar_id: &str,
    calendar_title: &str,
    uid: &str,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
) -> CalendarMeeting {
    let summary = find(properties, "SUMMARY").map(unescape);
    let title = clean(summary.as_deref(), 160).unwrap_or_else(|| "Untitled meeting".to_string());
    let description_text = find(properties, "DESCRIPTION").map(unescape);
    let description = clean(description_text.as_deref(), 2_000);
    let location_text = find(properties, "LOCATION").map(unescape);
    let location = clean(location_text.as_deref(), 300);
    let url = clean(find(properties, "URL"), 2_000);

    let mut attendees: Vec<String> = Vec::new();
    let mut total_attendees = 0u32;
    for property in properties {
        if !property.name.eq_ignore_ascii_case("ATTENDEE") {
            continue;
        }
        total_attendees += 1;
        let raw = property.value.as_deref().unwrap_or("");
        let name = property
            .params
            .as_ref()
            .and_then(|parameters| {
                parameters
                    .iter()
                    .find(|(key, _)| key.eq_ignore_ascii_case("CN"))
                    .and_then(|(_, values)| values.first().cloned())
            })
            .or_else(|| {
                Some(
                    raw.trim_start_matches("mailto:")
                        .trim_start_matches("MAILTO:")
                        .to_string(),
                )
            });
        if let Some(name) = clean(name.as_deref(), 100) {
            if !attendees
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(&name))
            {
                attendees.push(name);
            }
        }
    }
    attendees.truncate(50);

    let is_all_day = find(properties, "DTSTART")
        .and_then(|value| parse_time(value, param(properties, "DTSTART", "TZID")))
        .is_some_and(|time| time.date_only);

    CalendarMeeting {
        event_id: format!("{calendar_id}:{uid}:{}", start.timestamp_millis()),
        title,
        starts_at: start,
        ends_at: end,
        attendees,
        description,
        location,
        calendar_id: calendar_id.to_string(),
        calendar_title: calendar_title.to_string(),
        url,
        is_all_day,
        total_attendees: Some(total_attendees),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window() -> (DateTime<Utc>, DateTime<Utc>) {
        let from = Utc.with_ymd_and_hms(2026, 12, 7, 0, 0, 0).unwrap();
        (from, from + Duration::days(7))
    }

    #[test]
    fn durations_parse() {
        assert_eq!(parse_duration("PT1H30M"), Some(Duration::minutes(90)));
        assert_eq!(parse_duration("P1D"), Some(Duration::days(1)));
        assert_eq!(parse_duration("P1W"), Some(Duration::weeks(1)));
        assert_eq!(parse_duration("PT45S"), Some(Duration::seconds(45)));
        assert_eq!(parse_duration("nope"), None);
    }

    #[test]
    fn text_unescapes() {
        assert_eq!(unescape("a\\, b\\; c\\nd\\\\e"), "a, b; c\nd\\e");
    }

    #[test]
    fn a_simple_event_lands_in_the_window() {
        let (from, until) = window();
        let ics = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Test//EN\r\nX-WR-CALNAME:Work\r\nBEGIN:VEVENT\r\nUID:a\r\nDTSTART:20261207T140000Z\r\nDTEND:20261207T150000Z\r\nSUMMARY:Standup\r\nATTENDEE;CN=Maya Chen:mailto:maya@example.com\r\nATTENDEE:mailto:jonas@example.com\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let schedule = read_schedule(ics.as_bytes(), from, until, "test").unwrap();
        assert_eq!(schedule.calendars.len(), 1);
        assert_eq!(schedule.calendars[0].title, "Work");
        assert_eq!(schedule.events.len(), 1);
        let event = &schedule.events[0];
        assert_eq!(event.title, "Standup");
        assert_eq!(event.attendees, vec!["Maya Chen", "jonas@example.com"]);
        assert_eq!(event.total_attendees, Some(2));
        assert_eq!(
            event.starts_at,
            Utc.with_ymd_and_hms(2026, 12, 7, 14, 0, 0).unwrap()
        );
    }

    #[test]
    fn time_zone_ids_are_resolved() {
        let (from, until) = window();
        let ics = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:tz\r\nDTSTART;TZID=America/New_York:20261207T090000\r\nDTEND;TZID=America/New_York:20261207T100000\r\nSUMMARY:NY morning\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let schedule = read_schedule(ics.as_bytes(), from, until, "test").unwrap();
        // 09:00 New York in December is 14:00 UTC.
        assert_eq!(
            schedule.events[0].starts_at,
            Utc.with_ymd_and_hms(2026, 12, 7, 14, 0, 0).unwrap()
        );
    }

    #[test]
    fn weekly_recurrence_expands_within_the_window() {
        let (from, until) = window();
        let ics = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:weekly\r\nDTSTART:20261201T140000Z\r\nDTEND:20261201T150000Z\r\nRRULE:FREQ=WEEKLY;BYDAY=MO\r\nSUMMARY:Weekly sync\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let schedule = read_schedule(ics.as_bytes(), from, until, "test").unwrap();
        // Dec 7 and Dec 14 are Mondays: one in a 7-day window from Dec 7.
        assert_eq!(schedule.events.len(), 1);
        assert_eq!(
            schedule.events[0].starts_at,
            Utc.with_ymd_and_hms(2026, 12, 7, 14, 0, 0).unwrap()
        );
    }

    #[test]
    fn exception_dates_are_honoured() {
        let (from, until) = window();
        let ics = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:ex\r\nDTSTART:20261207T140000Z\r\nDTEND:20261207T150000Z\r\nRRULE:FREQ=DAILY;COUNT=5\r\nEXDATE:20261208T140000Z\r\nSUMMARY:Daily\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let schedule = read_schedule(ics.as_bytes(), from, until, "test").unwrap();
        let starts: Vec<_> = schedule.events.iter().map(|e| e.starts_at).collect();
        assert!(!starts.contains(&Utc.with_ymd_and_hms(2026, 12, 8, 14, 0, 0).unwrap()));
        assert_eq!(starts.len(), 4);
    }

    #[test]
    fn cancelled_and_out_of_window_events_are_skipped() {
        let (from, until) = window();
        let ics = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:c\r\nDTSTART:20261207T140000Z\r\nSTATUS:CANCELLED\r\nSUMMARY:Cancelled\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:o\r\nDTSTART:20270101T140000Z\r\nSUMMARY:Next year\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let schedule = read_schedule(ics.as_bytes(), from, until, "test").unwrap();
        assert!(schedule.events.is_empty());
    }

    #[test]
    fn all_day_events_are_marked() {
        let (from, until) = window();
        let ics = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:day\r\nDTSTART;VALUE=DATE:20261208\r\nSUMMARY:Offsite\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let schedule = read_schedule(ics.as_bytes(), from, until, "test").unwrap();
        assert!(schedule.events[0].is_all_day);
    }

    #[test]
    fn oversized_input_is_rejected() {
        let (from, until) = window();
        let content = vec![b'a'; MAX_FILE_BYTES + 1];
        assert!(matches!(
            read_schedule(&content, from, until, "test"),
            Err(CalendarError::TooLarge)
        ));
    }

    #[test]
    fn non_calendar_input_is_rejected() {
        let (from, until) = window();
        assert!(read_schedule(b"hello", from, until, "test").is_err());
    }
}
