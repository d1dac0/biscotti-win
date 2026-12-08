//! Calendar commands: protected connections and the upcoming-events query.
//!
//! Connection secrets (subscription URLs, Apple app-specific passwords) go
//! into `biscotti-core`'s protected envelope and are never sent back to the
//! frontend.

use std::sync::Arc;

use biscotti_calendar::connections::CalendarConnectionStore;
use biscotti_calendar::model::{CalendarMeeting, CalendarQuery};
use biscotti_calendar::providers::{
    source_for_connection, validate_feed_url, CalendarConnection, CalendarProvider, CalendarSource,
    CompositeSource, IcsFileSource,
};
use biscotti_calendar::service::CalendarService;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State};

use crate::commands::ShellStore;

/// The calendar service shared by the commands.
#[derive(Default)]
pub struct CalendarState {
    pub service: CalendarService,
}

/// A connection as the UI may see it: never the secret itself.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CalendarConnectionDto {
    pub id: String,
    pub provider: String,
    pub label: String,
    pub has_feed_url: bool,
    pub apple_account: Option<String>,
    /// True when a password is stored; the password itself is not returned.
    pub has_apple_password: bool,
}

/// What the add/update form sends.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarConnectionInput {
    pub id: Option<String>,
    pub provider: String,
    pub label: String,
    pub feed_url: Option<String>,
    pub apple_account: Option<String>,
    pub apple_password: Option<String>,
}

/// One upcoming event.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UpcomingEventDto {
    pub id: String,
    pub title: String,
    pub starts_at: String,
    pub ends_at: String,
    pub attendees: Vec<String>,
    pub location: Option<String>,
    pub calendar_title: String,
    pub platform: Option<String>,
    pub conference_url: Option<String>,
    pub is_all_day: bool,
}

/// The upcoming-events payload.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UpcomingEventsDto {
    pub events: Vec<UpcomingEventDto>,
    pub warnings: Vec<String>,
}

fn provider_name(provider: CalendarProvider) -> &'static str {
    match provider {
        CalendarProvider::Google => "google",
        CalendarProvider::Microsoft => "microsoft",
        CalendarProvider::ICloud => "icloud",
    }
}

fn parse_provider(value: &str) -> Result<CalendarProvider, String> {
    match value.trim().to_ascii_lowercase().as_str() {
        "google" => Ok(CalendarProvider::Google),
        "microsoft" => Ok(CalendarProvider::Microsoft),
        "icloud" => Ok(CalendarProvider::ICloud),
        other => Err(format!("Unsupported calendar provider: {other}")),
    }
}

/// Redacts a stored connection for the UI.
pub fn connection_view(connection: &CalendarConnection) -> CalendarConnectionDto {
    CalendarConnectionDto {
        id: connection.id.clone(),
        provider: provider_name(connection.provider).to_string(),
        label: connection.label.clone(),
        has_feed_url: connection.feed_url.is_some(),
        apple_account: connection.apple_account.clone(),
        has_apple_password: connection.apple_password.is_some(),
    }
}

/// Merges an input into the stored list, keeping secrets the form left empty.
pub fn merge_connection(
    existing: &[CalendarConnection],
    input: &CalendarConnectionInput,
) -> Result<CalendarConnection, String> {
    let provider = parse_provider(&input.provider)?;
    let label = input.label.trim();
    if label.is_empty() {
        return Err("Give the calendar a name.".to_string());
    }
    let previous = input
        .id
        .as_deref()
        .and_then(|id| existing.iter().find(|c| c.id == id));
    let id = input
        .id
        .clone()
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());

    let mut connection = CalendarConnection {
        id,
        provider,
        label: label.chars().take(160).collect(),
        feed_url: input
            .feed_url
            .clone()
            .filter(|value| !value.trim().is_empty())
            .or_else(|| previous.and_then(|c| c.feed_url.clone())),
        apple_account: input
            .apple_account
            .clone()
            .filter(|value| !value.trim().is_empty())
            .or_else(|| previous.and_then(|c| c.apple_account.clone())),
        apple_password: input
            .apple_password
            .clone()
            .filter(|value| !value.is_empty())
            .or_else(|| previous.and_then(|c| c.apple_password.clone())),
    };

    match connection.provider {
        CalendarProvider::Google | CalendarProvider::Microsoft => {
            let url = validate_feed_url(connection.provider, connection.feed_url.as_deref())
                .map_err(|error| error.to_string())?;
            connection.feed_url = Some(url.to_string());
            connection.apple_account = None;
            connection.apple_password = None;
        }
        CalendarProvider::ICloud => {
            if connection
                .apple_account
                .as_deref()
                .unwrap_or("")
                .trim()
                .is_empty()
                || connection
                    .apple_password
                    .as_deref()
                    .unwrap_or("")
                    .is_empty()
            {
                return Err("An Apple account and app-specific password are required.".to_string());
            }
            connection.feed_url = None;
        }
    }
    Ok(connection)
}

/// Maps a calendar meeting to the UI row.
pub fn event_view(meeting: &CalendarMeeting) -> UpcomingEventDto {
    UpcomingEventDto {
        id: meeting.event_id.clone(),
        title: meeting.title.clone(),
        starts_at: meeting.starts_at.to_rfc3339(),
        ends_at: meeting.ends_at.to_rfc3339(),
        attendees: meeting.attendees.clone(),
        location: meeting.location.clone(),
        calendar_title: meeting.calendar_title.clone(),
        platform: meeting.platform().map(|p| p.label().to_string()),
        conference_url: meeting.conference_url().map(|url| url.to_string()),
        is_all_day: meeting.is_all_day,
    }
}

fn connection_store() -> CalendarConnectionStore {
    CalendarConnectionStore::app_data_default()
}

/// Connections the user configured (secrets redacted).
#[tauri::command]
pub fn list_calendar_connections() -> Result<Vec<CalendarConnectionDto>, String> {
    let connections = connection_store().load().map_err(|e| e.to_string())?;
    Ok(connections.iter().map(connection_view).collect())
}

/// Adds or updates a connection and returns the new list.
#[tauri::command]
pub fn save_calendar_connection(
    app: AppHandle,
    input: CalendarConnectionInput,
) -> Result<Vec<CalendarConnectionDto>, String> {
    let store = connection_store();
    let mut connections = store.load().map_err(|e| e.to_string())?;
    let connection = merge_connection(&connections, &input)?;
    match connections.iter_mut().find(|c| c.id == connection.id) {
        Some(existing) => *existing = connection,
        None => connections.push(connection),
    }
    store.save(&connections).map_err(|e| e.to_string())?;
    refresh_tray_later(&app);
    Ok(connections.iter().map(connection_view).collect())
}

/// Removes a connection and returns the new list.
#[tauri::command]
pub fn delete_calendar_connection(
    app: AppHandle,
    id: String,
) -> Result<Vec<CalendarConnectionDto>, String> {
    let store = connection_store();
    let mut connections = store.load().map_err(|e| e.to_string())?;
    connections.retain(|connection| connection.id != id);
    store.save(&connections).map_err(|e| e.to_string())?;
    refresh_tray_later(&app);
    Ok(connections.iter().map(connection_view).collect())
}

/// Refreshes every configured calendar and returns the next seven days.
#[tauri::command(async)]
pub fn upcoming_events(
    shell: State<ShellStore>,
    calendar: State<CalendarState>,
) -> Result<UpcomingEventsDto, String> {
    upcoming(&shell, &calendar)
}

/// The upcoming query shared by the UI command and the tray refresher.
pub fn upcoming(
    shell: &ShellStore,
    calendar: &CalendarState,
) -> Result<UpcomingEventsDto, String> {
    let settings = shell.store.load_settings();
    let connections = connection_store().load().map_err(|e| e.to_string())?;
    let mut sources: Vec<(String, Arc<dyn CalendarSource>)> = Vec::new();
    for connection in connections {
        let label = connection.label.clone();
        let source = source_for_connection(connection).map_err(|e| e.to_string())?;
        sources.push((label, source));
    }
    if let Some(path) = settings.calendar_file_path.clone() {
        sources.push((
            "Local calendar".to_string(),
            Arc::new(IcsFileSource::new(path)),
        ));
    }
    if sources.is_empty() {
        return Ok(UpcomingEventsDto::default());
    }

    calendar.service.configure(
        Some(Arc::new(CompositeSource::new(sources))),
        settings.enabled_calendar_ids.clone(),
    );
    let now = Utc::now();
    // A stale refresh is discarded by the service, so read its snapshot.
    calendar.service.refresh(now).map_err(|e| e.to_string())?;
    let schedule = calendar.service.schedule();
    Ok(UpcomingEventsDto {
        events: CalendarQuery::upcoming(&schedule, now, None)
            .iter()
            .map(event_view)
            .collect(),
        warnings: schedule.warnings,
    })
}

/// Registers the calendar state.
pub fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    app.manage(CalendarState::default());
    Ok(())
}

/// Refreshes calendar sources for the tray.
pub fn refresh_for_tray(app: &AppHandle) -> Result<(), String> {
    let shell = app.state::<ShellStore>();
    let calendar = app.state::<CalendarState>();
    upcoming(&shell, &calendar).map(|_| ())
}

/// Refreshes the tray offers in the background after a connection change.
pub fn refresh_tray_later(app: &AppHandle) {
    let handle = app.clone();
    std::thread::spawn(move || {
        if let Err(error) = refresh_for_tray(&handle) {
            eprintln!("Biscotti: calendar tray refresh failed: {error}");
        }
        crate::integration::refresh_tray(&handle);
    });
}

/// Upcoming events the tray offers, respecting the tray preference.
pub fn tray_offers(app: &AppHandle) -> Vec<crate::integration::TrayOffer> {
    let shell = app.state::<ShellStore>();
    if !shell.store.load_settings().calendar_tray_navigation {
        return Vec::new();
    }
    let calendar = app.state::<CalendarState>();
    let now = Utc::now();
    tray_offers_from(
        calendar.service.upcoming(now),
        now,
        crate::integration::TRAY_EVENT_HORIZON_HOURS,
        crate::integration::TRAY_EVENT_LIMIT,
    )
}

/// Filters and labels upcoming events for the tray menu.
fn tray_offers_from(
    events: Vec<CalendarMeeting>,
    now: chrono::DateTime<Utc>,
    horizon_hours: i64,
    limit: usize,
) -> Vec<crate::integration::TrayOffer> {
    let horizon = now + chrono::Duration::hours(horizon_hours);
    events
        .into_iter()
        .filter(|event| !event.is_all_day && event.ends_at >= now && event.starts_at <= horizon)
        .take(limit)
        .map(|event| crate::integration::TrayOffer {
            id: event.event_id,
            label: format!(
                "{} · {}",
                event.starts_at.with_timezone(&chrono::Local).format("%H:%M"),
                truncate(&event.title, 34)
            ),
            title: event.title,
        })
        .collect()
}

fn truncate(value: &str, max_chars: usize) -> String {
    let mut chars = value.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    fn connection() -> CalendarConnection {
        CalendarConnection {
            id: "one".into(),
            provider: CalendarProvider::Google,
            label: "Work".into(),
            feed_url: Some("https://calendar.google.com/calendar/ical/secret/basic.ics".into()),
            apple_account: None,
            apple_password: None,
        }
    }

    #[test]
    fn views_never_carry_secrets() {
        let view = connection_view(&connection());
        assert!(view.has_feed_url);
        let json = serde_json::to_string(&view).unwrap();
        assert!(!json.contains("secret"));
    }

    #[test]
    fn a_new_google_connection_requires_a_valid_feed() {
        let input = CalendarConnectionInput {
            id: None,
            provider: "google".into(),
            label: "Work".into(),
            feed_url: Some("https://evil.com/x.ics".into()),
            apple_account: None,
            apple_password: None,
        };
        assert!(merge_connection(&[], &input).is_err());

        let good = CalendarConnectionInput {
            feed_url: Some("https://calendar.google.com/calendar/ical/abc/basic.ics".into()),
            ..input
        };
        let merged = merge_connection(&[], &good).unwrap();
        assert_eq!(merged.provider, CalendarProvider::Google);
    }

    #[test]
    fn updating_keeps_the_old_secret_when_the_form_is_blank() {
        let existing = vec![connection()];
        let input = CalendarConnectionInput {
            id: Some("one".into()),
            provider: "google".into(),
            label: "Renamed".into(),
            feed_url: None,
            apple_account: None,
            apple_password: None,
        };
        let merged = merge_connection(&existing, &input).unwrap();
        assert_eq!(merged.label, "Renamed");
        assert_eq!(merged.feed_url, connection().feed_url);
    }

    #[test]
    fn icloud_needs_account_and_password() {
        let input = CalendarConnectionInput {
            id: None,
            provider: "icloud".into(),
            label: "Apple".into(),
            feed_url: None,
            apple_account: Some("me@example.com".into()),
            apple_password: None,
        };
        assert!(merge_connection(&[], &input).is_err());
    }

    #[test]
    fn events_map_platform_and_link() {
        let meeting = CalendarMeeting {
            event_id: "e".into(),
            title: "Sync".into(),
            starts_at: Utc::now(),
            ends_at: Utc::now() + Duration::minutes(30),
            attendees: vec!["Maya Chen".into()],
            description: Some("Join https://meet.google.com/abc-defg-hij".into()),
            location: None,
            calendar_id: "c".into(),
            calendar_title: "Work".into(),
            url: None,
            is_all_day: false,
            total_attendees: Some(1),
        };
        let view = event_view(&meeting);
        assert_eq!(view.platform.as_deref(), Some("Google Meet"));
        assert!(view
            .conference_url
            .unwrap()
            .starts_with("https://meet.google.com/"));
    }

    fn tray_meeting(
        now: chrono::DateTime<Utc>,
        title: &str,
        start_minutes: i64,
        all_day: bool,
    ) -> CalendarMeeting {
        CalendarMeeting {
            event_id: title.into(),
            title: title.into(),
            starts_at: now + Duration::minutes(start_minutes),
            ends_at: now + Duration::minutes(start_minutes + 30),
            attendees: vec!["Maya Chen".into()],
            description: None,
            location: None,
            calendar_id: "c".into(),
            calendar_title: "Work".into(),
            url: None,
            is_all_day: all_day,
            total_attendees: Some(2),
        }
    }

    #[test]
    fn tray_offers_keep_imminent_timed_events() {
        let now = chrono::DateTime::parse_from_rfc3339("2026-12-07T15:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let offers = tray_offers_from(
            vec![
                tray_meeting(now, "In progress", -5, false),
                tray_meeting(now, "Soon", 30, false),
                tray_meeting(now, "All day", 60, true),
                tray_meeting(now, "Tomorrow", 13 * 60, false),
            ],
            now,
            12,
            3,
        );
        let titles: Vec<&str> = offers.iter().map(|offer| offer.title.as_str()).collect();
        assert_eq!(titles, vec!["In progress", "Soon"]);
        assert!(offers[0].label.contains("In progress"));
        assert_eq!(offers[0].id, "In progress");
    }

    #[test]
    fn tray_offers_respect_the_limit_and_shorten_titles() {
        let now = Utc::now();
        let offers = tray_offers_from(
            vec![
                tray_meeting(now, "A", 1, false),
                tray_meeting(now, "B", 2, false),
                tray_meeting(now, "C", 3, false),
                tray_meeting(now, "D", 4, false),
            ],
            now,
            12,
            3,
        );
        assert_eq!(offers.len(), 3);
        assert_eq!(truncate("a very long meeting title", 6), "a very…");
        assert_eq!(truncate("short", 10), "short");
    }
}
