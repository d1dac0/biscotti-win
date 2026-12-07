//! Tauri commands over the Rust crates.
//!
//! This slice registers the meeting store: the UI lists real meetings from
//! `%LOCALAPPDATA%\BiscottiWin` instead of fixtures. The DTOs are camelCase
//! for the frontend; the on-disk models stay PascalCase.

use biscotti_core::models::Meeting;
use biscotti_core::Store;
use serde::Serialize;
use tauri::{App, Manager, State};

/// State shared by the commands.
pub struct ShellStore {
    pub store: Store,
}

/// A person shown in a meeting row.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PersonRow {
    pub name: String,
    pub email: String,
}

/// One meeting row for Home and the meetings list.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MeetingRow {
    pub id: String,
    pub title: String,
    pub started_utc: String,
    pub ended_utc: Option<String>,
    pub duration_seconds: f64,
    pub participants: Vec<PersonRow>,
    pub participant_count: usize,
    pub summary: Option<String>,
    pub tags: Vec<String>,
    pub transcript_line_count: usize,
}

/// Maps a stored meeting to the row DTO.
pub fn meeting_row(meeting: &Meeting) -> MeetingRow {
    let mut participants: Vec<PersonRow> = Vec::new();
    for name in &meeting.calendar_attendees {
        push_person(&mut participants, name);
    }
    for line in meeting.transcript.0.iter() {
        if !line.speaker.is_empty() && !line.speaker.eq_ignore_ascii_case("you") {
            push_person(&mut participants, &line.speaker);
        }
    }

    let duration_seconds = match meeting.ended_utc {
        Some(end) => (end - meeting.started_utc).num_seconds().max(0) as f64,
        None => meeting
            .transcript
            .0
            .iter()
            .map(|line| line.end_seconds)
            .fold(0.0, f64::max),
    };

    MeetingRow {
        id: meeting.id.to_string(),
        title: meeting.title.clone(),
        started_utc: meeting.started_utc.to_rfc3339(),
        ended_utc: meeting.ended_utc.map(|end| end.to_rfc3339()),
        duration_seconds,
        participant_count: participants.len(),
        participants,
        summary: meeting.summary.clone(),
        tags: meeting.tags.clone(),
        transcript_line_count: meeting.transcript.len(),
    }
}

fn push_person(people: &mut Vec<PersonRow>, name: &str) {
    let name = name.trim();
    if name.is_empty() || people.iter().any(|p| p.name.eq_ignore_ascii_case(name)) {
        return;
    }
    people.push(PersonRow {
        name: name.to_string(),
        email: String::new(),
    });
}

/// Registers the store used by the commands.
pub fn setup(app: &mut App) -> Result<(), Box<dyn std::error::Error>> {
    let store = Store::open_default()?;
    app.manage(ShellStore { store });
    Ok(())
}

/// All saved meetings, newest first.
#[tauri::command]
pub fn list_meetings(state: State<ShellStore>) -> Result<Vec<MeetingRow>, String> {
    let list = state.store.list().map_err(|error| error.to_string())?;
    Ok(list.meetings.iter().map(meeting_row).collect())
}

/// Settings for the shell (plaintext, never contains transcripts).
#[tauri::command]
pub fn get_settings(state: State<ShellStore>) -> biscotti_core::AppSettings {
    state.store.load_settings()
}

/// Saves settings; returns what was persisted.
#[tauri::command]
pub fn save_settings(
    state: State<ShellStore>,
    settings: biscotti_core::AppSettings,
) -> Result<biscotti_core::AppSettings, String> {
    state
        .store
        .save_settings(&settings)
        .map_err(|error| error.to_string())?;
    Ok(state.store.load_settings())
}

#[cfg(test)]
mod tests {
    use super::*;
    use biscotti_core::models::TranscriptSegment;

    #[test]
    fn rows_map_people_duration_and_metadata() {
        let mut meeting = Meeting::new("Port review");
        meeting.started_utc = chrono::DateTime::from_timestamp(1_800_000_000, 0).unwrap();
        meeting.ended_utc = Some(meeting.started_utc + chrono::Duration::minutes(30));
        meeting.summary = Some("We reviewed.".into());
        meeting.tags = vec!["work".into()];
        meeting.calendar_attendees = vec!["Maya Chen".into()];
        meeting.transcript.push(TranscriptSegment {
            speaker: "You".into(),
            text: "hi".into(),
            start_seconds: 0.0,
            end_seconds: 5.0,
            ..TranscriptSegment::default()
        });
        meeting.transcript.push(TranscriptSegment {
            speaker: "Speaker 1".into(),
            text: "hello".into(),
            start_seconds: 5.0,
            end_seconds: 9.0,
            ..TranscriptSegment::default()
        });

        let row = meeting_row(&meeting);
        assert_eq!(row.title, "Port review");
        assert_eq!(row.duration_seconds, 1_800.0);
        assert_eq!(row.transcript_line_count, 2);
        assert_eq!(row.summary.as_deref(), Some("We reviewed."));
        assert_eq!(row.tags, vec!["work"]);
        let names: Vec<&str> = row.participants.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, vec!["Maya Chen", "Speaker 1"]);
        assert_eq!(row.participant_count, 2);
    }

    #[test]
    fn rows_fall_back_to_transcript_duration_when_unfinished() {
        let mut meeting = Meeting::new("Live");
        meeting.transcript.push(TranscriptSegment {
            speaker: "You".into(),
            text: "hi".into(),
            start_seconds: 3.0,
            end_seconds: 42.5,
            ..TranscriptSegment::default()
        });
        let row = meeting_row(&meeting);
        assert_eq!(row.duration_seconds, 42.5);
        assert!(row.ended_utc.is_none());
        assert_eq!(row.participant_count, 0, "You is not a participant");
    }
}
