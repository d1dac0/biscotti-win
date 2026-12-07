//! Meetings, calendars, schedules and conference links.

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use url::Url;

/// The seven-day window the app queries.
pub const UPCOMING_WINDOW: Duration = Duration::days(7);
/// Maximum events returned by a query.
pub const MAX_QUERY_EVENTS: usize = 500;

/// One calendar inside a schedule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalendarInfo {
    pub id: String,
    pub title: String,
    pub source: String,
}

/// A calendar event offered for an explicit user-started recording.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CalendarMeeting {
    pub event_id: String,
    pub title: String,
    pub starts_at: DateTime<Utc>,
    pub ends_at: DateTime<Utc>,
    #[serde(default)]
    pub attendees: Vec<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub location: Option<String>,
    #[serde(default)]
    pub calendar_id: String,
    #[serde(default)]
    pub calendar_title: String,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub is_all_day: bool,
    #[serde(default)]
    pub total_attendees: Option<u32>,
}

impl CalendarMeeting {
    /// The first recognized conference link in the URL, location or notes.
    pub fn conference_url(&self) -> Option<Url> {
        conference_link(&[
            self.url.as_deref(),
            self.location.as_deref(),
            self.description.as_deref(),
        ])
    }

    /// The conference platform of that link, if recognized.
    pub fn platform(&self) -> Option<ConferencePlatform> {
        conference_platform(self.conference_url().as_ref())
    }

    /// Whether this event looks like a meeting worth recording.
    ///
    /// A conference link, or at least two known attendees, and not all-day.
    pub fn is_meeting_like(&self) -> bool {
        !self.is_all_day
            && (self.conference_url().is_some()
                || self.total_attendees.unwrap_or(self.attendees.len() as u32) >= 2)
    }

    /// `Jun 9, 2026 · 2:00 PM – 3:00 PM` in local time.
    pub fn when_display(&self) -> String {
        let start = self.starts_at.with_timezone(&chrono::Local);
        let end = self.ends_at.with_timezone(&chrono::Local);
        format!(
            "{} · {} – {}",
            start.format("%b %-d, %Y"),
            start.format("%-I:%M %p"),
            end.format("%-I:%M %p")
        )
    }

    /// `when · platform-or-calendar` for compact rows.
    pub fn row_detail(&self) -> String {
        format!(
            "{} · {}",
            self.when_display(),
            self.platform()
                .map(|p| p.label().to_string())
                .unwrap_or_else(|| self.calendar_title.clone())
        )
    }
}

/// Everything one refresh produced.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CalendarSchedule {
    pub calendars: Vec<CalendarInfo>,
    pub events: Vec<CalendarMeeting>,
    pub warnings: Vec<String>,
}

impl CalendarSchedule {
    pub fn new(calendars: Vec<CalendarInfo>, events: Vec<CalendarMeeting>) -> Self {
        Self {
            calendars,
            events,
            warnings: Vec::new(),
        }
    }
}

/// Recognized video-conference providers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConferencePlatform {
    GoogleMeet,
    Teams,
    Zoom,
    Webex,
}

impl ConferencePlatform {
    pub fn label(self) -> &'static str {
        match self {
            Self::GoogleMeet => "Google Meet",
            Self::Teams => "Teams",
            Self::Zoom => "Zoom",
            Self::Webex => "Webex",
        }
    }
}

/// Finds the first recognized HTTPS conference link in the given texts.
pub fn conference_link(values: &[Option<&str>]) -> Option<Url> {
    for value in values.iter().flatten() {
        let lowered = value.to_ascii_lowercase();
        let mut search = 0;
        while let Some(index) = lowered[search..].find("https://") {
            let start = search + index;
            let rest = &value[start..];
            let end = rest
                .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\''))
                .unwrap_or(rest.len());
            let candidate = rest[..end].trim_end_matches(['.', ',', ';', ')', ']', '}']);
            if let Ok(url) = Url::parse(candidate) {
                if conference_platform(Some(&url)).is_some() {
                    return Some(url);
                }
            }
            search = start + end.max(1);
        }
    }
    None
}

/// Classifies a conference URL; only clean HTTPS links count.
pub fn conference_platform(url: Option<&Url>) -> Option<ConferencePlatform> {
    let url = url?;
    if url.scheme() != "https"
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.path().len() <= 1
    {
        return None;
    }
    let host = url.host_str()?.to_ascii_lowercase();
    if host == "meet.google.com" {
        return Some(ConferencePlatform::GoogleMeet);
    }
    if matches!(
        host.as_str(),
        "teams.microsoft.com" | "teams.live.com" | "teams.cloud.microsoft"
    ) {
        return Some(ConferencePlatform::Teams);
    }
    if host == "zoom.us"
        || host.ends_with(".zoom.us")
        || host == "zoom.com"
        || host.ends_with(".zoom.com")
    {
        return Some(ConferencePlatform::Zoom);
    }
    if host.ends_with(".webex.com") {
        return Some(ConferencePlatform::Webex);
    }
    None
}

/// Queries over a schedule, mirroring the .NET `CalendarQuery`.
pub struct CalendarQuery;

impl CalendarQuery {
    /// Meeting-like events in the next seven days, filtered by calendar ids.
    pub fn upcoming(
        schedule: &CalendarSchedule,
        now: DateTime<Utc>,
        enabled_ids: Option<&[String]>,
    ) -> Vec<CalendarMeeting> {
        let until = now + UPCOMING_WINDOW;
        let mut events: Vec<CalendarMeeting> = schedule
            .events
            .iter()
            .filter(|event| {
                event.is_meeting_like()
                    && event.ends_at > now
                    && event.starts_at < until
                    && enabled_ids.is_none_or(|ids| ids.contains(&event.calendar_id))
            })
            .cloned()
            .collect();
        events.sort_by_key(|event| event.starts_at);
        events.dedup_by(|a, b| a.event_id == b.event_id);
        events.truncate(MAX_QUERY_EVENTS);
        events
    }

    /// Non-all-day events within 90 minutes of a moment, closest first.
    pub fn near(
        schedule: &CalendarSchedule,
        date: DateTime<Utc>,
        enabled_ids: Option<&[String]>,
    ) -> Vec<CalendarMeeting> {
        let mut events: Vec<CalendarMeeting> = schedule
            .events
            .iter()
            .filter(|event| {
                !event.is_all_day
                    && (event.starts_at - date).num_minutes().abs() <= 90
                    && enabled_ids.is_none_or(|ids| ids.contains(&event.calendar_id))
            })
            .cloned()
            .collect();
        events.sort_by_key(|event| (event.starts_at - date).abs());
        events.dedup_by(|a, b| a.event_id == b.event_id);
        events
    }

    /// The best meeting to associate with a recording that started at `date`.
    pub fn best_match(events: &[CalendarMeeting], date: DateTime<Utc>) -> Option<CalendarMeeting> {
        let mut candidates: Vec<&CalendarMeeting> = events
            .iter()
            .filter(|event| {
                event.is_meeting_like()
                    && event.ends_at > date
                    && event.starts_at <= date + Duration::minutes(10)
            })
            .collect();
        candidates.sort_by(|a, b| {
            let score = |event: &CalendarMeeting| {
                (if event.conference_url().is_some() {
                    2
                } else {
                    0
                }) + (if event.starts_at <= date { 1 } else { 0 })
            };
            score(b)
                .cmp(&score(a))
                .then_with(|| (a.starts_at - date).abs().cmp(&(b.starts_at - date).abs()))
        });
        candidates.first().map(|event| (*event).clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(title: &str, start_hours: i64, attendees: Vec<&str>) -> CalendarMeeting {
        let start = DateTime::from_timestamp(1_800_000_000 + start_hours * 3600, 0).unwrap();
        CalendarMeeting {
            event_id: format!("{title}-{start_hours}"),
            title: title.into(),
            starts_at: start,
            ends_at: start + Duration::hours(1),
            attendees: attendees.into_iter().map(str::to_string).collect(),
            description: None,
            location: None,
            calendar_id: "cal".into(),
            calendar_title: "Work".into(),
            url: None,
            is_all_day: false,
            total_attendees: None,
        }
    }

    #[test]
    fn conference_links_are_recognized_by_host() {
        assert_eq!(
            conference_platform(
                Url::parse("https://meet.google.com/abc-defg-hij")
                    .ok()
                    .as_ref()
            ),
            Some(ConferencePlatform::GoogleMeet)
        );
        assert_eq!(
            conference_platform(Url::parse("https://us02web.zoom.us/j/123").ok().as_ref()),
            Some(ConferencePlatform::Zoom)
        );
        assert_eq!(
            conference_platform(
                Url::parse("https://teams.microsoft.com/l/meetup-join/x")
                    .ok()
                    .as_ref()
            ),
            Some(ConferencePlatform::Teams)
        );
        assert_eq!(
            conference_platform(Url::parse("https://acme.webex.com/meet/x").ok().as_ref()),
            Some(ConferencePlatform::Webex)
        );
    }

    #[test]
    fn unsafe_or_unknown_links_are_rejected() {
        for url in [
            "http://meet.google.com/abc",       // not https
            "https://meet.google.com/",         // no meeting path
            "https://user@meet.google.com/abc", // userinfo
            "https://meet.google.com:8443/abc", // non-default port
            "https://example.com/abc",          // unknown platform
        ] {
            let parsed = Url::parse(url).unwrap();
            assert_eq!(conference_platform(Some(&parsed)), None, "{url}");
        }
    }

    #[test]
    fn finds_a_link_inside_text_and_trims_punctuation() {
        let link = conference_link(&[
            Some("Join here: https://meet.google.com/abc-defg-hij."),
            Some("https://zoom.us/j/1"),
        ])
        .unwrap();
        assert_eq!(link.as_str(), "https://meet.google.com/abc-defg-hij");
    }

    #[test]
    fn meeting_like_needs_a_conference_link_or_two_attendees() {
        assert!(!event("solo", 0, vec!["a"]).is_meeting_like());
        assert!(event("pair", 0, vec!["a", "b"]).is_meeting_like());
        let mut with_link = event("link", 0, vec![]);
        with_link.location = Some("https://zoom.us/j/42".into());
        assert!(with_link.is_meeting_like());
        let mut all_day = event("day", 0, vec!["a", "b"]);
        all_day.is_all_day = true;
        assert!(!all_day.is_meeting_like());
    }

    #[test]
    fn upcoming_filters_window_calendars_and_sorts() {
        let now = DateTime::from_timestamp(1_800_000_000, 0).unwrap();
        let schedule = CalendarSchedule::new(
            vec![CalendarInfo {
                id: "cal".into(),
                title: "Work".into(),
                source: "test".into(),
            }],
            vec![
                event("later", 3, vec!["a", "b"]),
                event("sooner", 1, vec!["a", "b"]),
                event("past", -5, vec!["a", "b"]),
                event("far", 24 * 8, vec!["a", "b"]),
            ],
        );
        let upcoming = CalendarQuery::upcoming(&schedule, now, None);
        let titles: Vec<&str> = upcoming.iter().map(|e| e.title.as_str()).collect();
        assert_eq!(titles, vec!["sooner", "later"]);

        let none = CalendarQuery::upcoming(&schedule, now, Some(&["other".to_string()]));
        assert!(none.is_empty());
    }

    #[test]
    fn best_match_prefers_conference_and_started_events() {
        let now = DateTime::from_timestamp(1_800_000_000, 0).unwrap();
        let mut plain = event("plain", 0, vec!["a", "b"]);
        plain.starts_at = now + Duration::minutes(5);
        plain.ends_at = now + Duration::minutes(65);
        let mut with_link = event("linked", 0, vec!["a", "b"]);
        with_link.starts_at = now - Duration::minutes(1);
        with_link.ends_at = now + Duration::minutes(59);
        with_link.url = Some("https://meet.google.com/abc".into());
        let best = CalendarQuery::best_match(&[plain, with_link], now).unwrap();
        assert_eq!(best.title, "linked");
    }
}
