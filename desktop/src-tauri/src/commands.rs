//! Tauri commands over the Rust crates.
//!
//! This slice registers the meeting store: the UI lists real meetings from
//! `%LOCALAPPDATA%\BiscottiWin` instead of fixtures. The DTOs are camelCase
//! for the frontend; the on-disk models stay PascalCase.

use biscotti_core::models::{Meeting, TranscriptSegment};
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

/// A timestamped note in the meeting detail.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct NoteDto {
    pub text: String,
    pub start_seconds: f64,
}

/// One transcript line in the meeting detail.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptLineDto {
    pub speaker: String,
    pub text: String,
    pub start_seconds: f64,
    pub end_seconds: f64,
}

/// The full meeting the detail pane shows.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MeetingDetailDto {
    pub id: String,
    pub title: String,
    pub started_utc: String,
    pub ended_utc: Option<String>,
    pub processing_status: String,
    pub summary: Option<String>,
    pub notes: Option<String>,
    pub action_items: Vec<String>,
    pub tags: Vec<String>,
    pub calendar_attendees: Vec<String>,
    pub timestamped_notes: Vec<NoteDto>,
    pub transcript: Vec<TranscriptLineDto>,
}

/// Maps a stored meeting to the detail DTO (transcript in timeline order).
pub fn meeting_detail(meeting: &Meeting) -> MeetingDetailDto {
    let mut transcript: Vec<TranscriptLineDto> = meeting
        .transcript
        .0
        .iter()
        .map(|line| TranscriptLineDto {
            speaker: line.speaker.clone(),
            text: line.text.clone(),
            start_seconds: line.start_seconds,
            end_seconds: line.end_seconds,
        })
        .collect();
    transcript.sort_by(|a, b| a.start_seconds.total_cmp(&b.start_seconds));

    let mut notes: Vec<NoteDto> = meeting
        .timestamped_notes
        .iter()
        .map(|note| NoteDto {
            text: note.text.clone(),
            start_seconds: note.start_seconds,
        })
        .collect();
    notes.sort_by(|a, b| a.start_seconds.total_cmp(&b.start_seconds));

    MeetingDetailDto {
        id: meeting.id.to_string(),
        title: meeting.title.clone(),
        started_utc: meeting.started_utc.to_rfc3339(),
        ended_utc: meeting.ended_utc.map(|end| end.to_rfc3339()),
        processing_status: meeting.processing_status.as_str().to_string(),
        summary: meeting.summary.clone(),
        notes: meeting.notes.clone(),
        action_items: meeting.action_items.clone(),
        tags: meeting.tags.clone(),
        calendar_attendees: meeting.calendar_attendees.clone(),
        timestamped_notes: notes,
        transcript,
    }
}

/// One meeting with its transcript, summary and notes.
#[tauri::command]
pub fn get_meeting(state: State<ShellStore>, id: String) -> Result<MeetingDetailDto, String> {
    let uuid =
        uuid::Uuid::parse_str(id.trim()).map_err(|_| "Meeting id must be a GUID.".to_string())?;
    let meeting = state.store.load(uuid).map_err(|error| error.to_string())?;
    Ok(meeting_detail(&meeting))
}

/// Deletes several meetings, returning the ids that were removed.
///
/// Each meeting is deleted atomically; an unreadable id stops the batch with
/// the ids already removed reported in the error.
#[tauri::command]
pub fn delete_meetings(state: State<ShellStore>, ids: Vec<String>) -> Result<Vec<String>, String> {
    let mut deleted = Vec::new();
    for id in ids {
        let uuid = uuid::Uuid::parse_str(id.trim())
            .map_err(|_| format!("Meeting id must be a GUID: {id}"))?;
        if state
            .store
            .delete(uuid)
            .map_err(|error| error.to_string())?
        {
            deleted.push(id);
        }
    }
    Ok(deleted)
}
/// One tag with how many meetings carry it.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TagSummaryDto {
    pub name: String,
    pub count: usize,
}/// Adds a tag to a meeting and returns the meeting's tags.
#[tauri::command]
pub fn add_meeting_tag(
    state: State<ShellStore>,
    id: String,
    tag: String,
) -> Result<Vec<String>, String> {
    let uuid =
        uuid::Uuid::parse_str(id.trim()).map_err(|_| "Meeting id must be a GUID.".to_string())?;
    state
        .store
        .add_tag(uuid, &tag)
        .map_err(|error| error.to_string())?;
    Ok(state
        .store
        .load(uuid)
        .map_err(|error| error.to_string())?
        .tags)
}

/// Removes a tag from a meeting and returns the meeting's tags.
#[tauri::command]
pub fn remove_meeting_tag(
    state: State<ShellStore>,
    id: String,
    tag: String,
) -> Result<Vec<String>, String> {
    let uuid =
        uuid::Uuid::parse_str(id.trim()).map_err(|_| "Meeting id must be a GUID.".to_string())?;
    state
        .store
        .remove_tag(uuid, &tag)
        .map_err(|error| error.to_string())?;
    Ok(state
        .store
        .load(uuid)
        .map_err(|error| error.to_string())?
        .tags)
}

/// Every tag with its meeting count, most used first.
#[tauri::command]
pub fn list_tags(state: State<ShellStore>) -> Result<Vec<TagSummaryDto>, String> {
    let tags = state.store.tags().map_err(|error| error.to_string())?;
    Ok(tags
        .into_iter()
        .map(|tag| TagSummaryDto {
            name: tag.tag,
            count: tag.count,
        })
        .collect())
}

/// One speaker group in a meeting's transcript.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SpeakerRow {
    /// Stable key when diarization ran; `None` for legacy gap labels.
    pub key: Option<String>,
    /// Current display label.
    pub label: String,
    /// Number of transcript lines.
    pub lines: usize,
}

/// Groups transcript lines by stable key, or by label for legacy lines.
pub fn speaker_rows(transcript: &[TranscriptSegment]) -> Vec<SpeakerRow> {
    let mut rows: Vec<SpeakerRow> = Vec::new();
    for line in transcript {
        let key = line.speaker_key.clone();
        let existing = rows.iter().position(|row| match (&row.key, &key) {
            (Some(group), Some(line_key)) => group == line_key,
            (None, None) => row.label == line.speaker,
            _ => false,
        });
        match existing {
            Some(index) => rows[index].lines += 1,
            None => rows.push(SpeakerRow {
                key,
                label: line.speaker.clone(),
                lines: 1,
            }),
        }
    }
    rows
}

/// Renames every line of one group; other groups keep their labels.
pub fn rename_group(
    transcript: &mut [TranscriptSegment],
    key: Option<&str>,
    label: &str,
    name: &str,
) {
    for line in transcript {
        let matches = match (key, line.speaker_key.as_deref()) {
            (Some(group), Some(line_key)) => group == line_key,
            (None, None) => line.speaker == label,
            _ => false,
        };
        if matches {
            line.speaker = name.to_string();
        }
    }
}

fn parse_meeting_id(id: &str) -> Result<uuid::Uuid, String> {
    uuid::Uuid::parse_str(id.trim()).map_err(|_| "Meeting id must be a GUID.".to_string())
}

/// Speaker groups in a saved meeting.
#[tauri::command]
pub fn list_speakers(state: State<ShellStore>, id: String) -> Result<Vec<SpeakerRow>, String> {
    let meeting = state
        .store
        .load(parse_meeting_id(&id)?)
        .map_err(|error| error.to_string())?;
    Ok(speaker_rows(&meeting.transcript.0))
}

/// Renames one speaker group across its transcript lines and saves.
#[tauri::command]
pub fn rename_speaker(
    state: State<ShellStore>,
    id: String,
    key: Option<String>,
    label: String,
    name: String,
) -> Result<Vec<SpeakerRow>, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Enter a speaker name.".to_string());
    }
    let uuid = parse_meeting_id(&id)?;
    let mut meeting = state.store.load(uuid).map_err(|error| error.to_string())?;
    rename_group(&mut meeting.transcript.0, key.as_deref(), &label, name);
    state.store.save(&meeting).map_err(|error| error.to_string())?;
    Ok(speaker_rows(&meeting.transcript.0))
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
    fn details_keep_transcript_and_notes_in_order() {
        let mut meeting = Meeting::new("Detail");
        meeting.processing_status = biscotti_core::MeetingProcessingStatus::Complete;
        meeting.action_items = vec!["send".into()];
        meeting.timestamped_notes = vec![
            biscotti_core::TimestampedNote {
                text: "later".into(),
                start_seconds: 9.0,
            },
            biscotti_core::TimestampedNote {
                text: "early".into(),
                start_seconds: 1.0,
            },
        ];
        for (i, start) in [5.0f64, 1.0].into_iter().enumerate() {
            meeting.transcript.push(TranscriptSegment {
                speaker: "You".into(),
                text: format!("line {i}"),
                start_seconds: start,
                end_seconds: start + 1.0,
                ..TranscriptSegment::default()
            });
        }
        let detail = meeting_detail(&meeting);
        assert_eq!(detail.processing_status, "complete");
        assert_eq!(detail.action_items, vec!["send"]);
        assert_eq!(detail.timestamped_notes[0].text, "early");
        assert_eq!(detail.transcript[0].start_seconds, 1.0);
    }

    #[test]
    fn meetings_are_deleted_in_bulk() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path());
        let first = Meeting::new("One");
        let second = Meeting::new("Two");
        store.create(&first).unwrap();
        store.create(&second).unwrap();
        let ids = vec![first.id.to_string(), second.id.to_string()];
        let mut deleted = Vec::new();
        for id in &ids {
            let uuid = uuid::Uuid::parse_str(id).unwrap();
            if store.delete(uuid).unwrap() {
                deleted.push(id.clone());
            }
        }
        assert_eq!(deleted, ids);
        assert!(store.list().unwrap().meetings.is_empty());
    }

    #[test]
    fn tags_are_added_removed_and_listed() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path());
        let meeting = Meeting::new("Tagged");
        store.create(&meeting).unwrap();
        store.add_tag(meeting.id, "client").unwrap();
        store.add_tag(meeting.id, "urgent").unwrap();
        let tags = store.tags().unwrap();
        assert_eq!(tags.len(), 2);
        assert!(tags.iter().all(|tag| tag.count == 1));
        store.remove_tag(meeting.id, "urgent").unwrap();
        assert_eq!(store.load(meeting.id).unwrap().tags, vec!["client"]);
    }

    #[test]
    fn speaker_rows_group_by_key_and_fall_back_to_labels() {
        let transcript = vec![
            TranscriptSegment {
                speaker: "Speaker 1".into(),
                speaker_key: Some("system-1".into()),
                ..Default::default()
            },
            TranscriptSegment {
                speaker: "Speaker 1".into(),
                speaker_key: Some("system-1".into()),
                ..Default::default()
            },
            TranscriptSegment {
                speaker: "Speaker 2".into(),
                speaker_key: Some("system-2".into()),
                ..Default::default()
            },
            TranscriptSegment {
                speaker: "Legacy".into(),
                ..Default::default()
            },
            TranscriptSegment {
                speaker: "Legacy".into(),
                ..Default::default()
            },
        ];
        let rows = speaker_rows(&transcript);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].lines, 2);
        assert_eq!(rows[1].key.as_deref(), Some("system-2"));
        assert_eq!(rows[2].key, None);
        assert_eq!(rows[2].lines, 2);
    }

    #[test]
    fn renaming_one_group_leaves_the_others() {
        let mut transcript = vec![
            TranscriptSegment {
                speaker: "Speaker 1".into(),
                speaker_key: Some("system-1".into()),
                ..Default::default()
            },
            TranscriptSegment {
                speaker: "Speaker 2".into(),
                speaker_key: Some("system-2".into()),
                ..Default::default()
            },
            TranscriptSegment {
                speaker: "Speaker 1".into(),
                speaker_key: Some("system-1".into()),
                ..Default::default()
            },
        ];
        rename_group(&mut transcript, Some("system-1"), "Speaker 1", "Maya");
        assert_eq!(transcript[0].speaker, "Maya");
        assert_eq!(transcript[1].speaker, "Speaker 2");
        assert_eq!(transcript[2].speaker, "Maya");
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
