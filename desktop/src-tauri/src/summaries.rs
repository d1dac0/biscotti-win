//! Summary commands: a saved meeting through the local Ollama summarizer.
//!
//! Everything stays on this PC: the prompt goes to `127.0.0.1:11434` and the
//! parsed notes are written back into the meeting record.

use biscotti_ai::ollama::{OllamaClient, DEFAULT_MODEL};
use biscotti_ai::preferences::SummaryPreferences;
use biscotti_ai::speaker::supported_matches;
use biscotti_ai::summary::{
    LlmBackend, MeetingContext, Summarizer, SummaryNotes, TranscriptSegment as AiSegment,
};
use biscotti_core::models::{Meeting, Transcript};
use biscotti_core::MeetingProcessingStatus;
use serde::Serialize;
use tauri::State;
use uuid::Uuid;

use crate::commands::ShellStore;

/// What a finished summary reports.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summarized {
    pub meeting_id: String,
    pub title: Option<String>,
    pub action_item_count: usize,
    pub participant_matches: Vec<String>,
}

/// Maps saved transcript lines to the AI layer's segment type.
pub fn ai_segments(transcript: &Transcript) -> Vec<AiSegment> {
    transcript
        .0
        .iter()
        .map(|line| AiSegment {
            speaker: line.speaker.clone(),
            text: line.text.clone(),
            start_seconds: line.start_seconds,
            end_seconds: line.end_seconds,
        })
        .collect()
}

/// Writes parsed notes back into the meeting (summary, actions, title, names).
///
/// The model's participant claims are filtered: only matches the transcript
/// supports are kept, and the title is only filled when it is still generic.
pub fn apply_summary(
    meeting: &mut Meeting,
    notes: &SummaryNotes,
    segments: &[AiSegment],
) -> Vec<String> {
    if let Some(summary) = &notes.summary {
        meeting.summary = Some(summary.clone());
    }
    meeting.action_items = notes.action_items.clone();
    if let Some(title) = &notes.title {
        let generic = meeting.title.trim().is_empty()
            || meeting.title.eq_ignore_ascii_case("New meeting")
            || meeting.title.eq_ignore_ascii_case("Untitled meeting");
        if generic {
            meeting.title = title.clone();
        }
    }

    let matches = supported_matches(&notes.participants, segments, &meeting.calendar_attendees);
    for matched in &matches {
        if !meeting
            .calendar_attendees
            .iter()
            .any(|name| name.eq_ignore_ascii_case(&matched.name))
        {
            meeting.calendar_attendees.push(matched.name.clone());
        }
    }
    matches
        .into_iter()
        .map(|matched| format!("{}: {}", matched.label, matched.name))
        .collect()
}

/// Runs one summary pass over `segments`.
pub fn summarize_with<B: LlmBackend>(
    backend: B,
    preferences: SummaryPreferences,
    segments: &[AiSegment],
    context: &MeetingContext,
) -> biscotti_ai::Result<Option<SummaryNotes>> {
    let mut summarizer = Summarizer::new(backend, preferences)?;
    summarizer.summarize(segments, context, |_, _| {})
}

/// Summarizes a saved meeting with the local Ollama model.
#[tauri::command(async)]
pub fn summarize_meeting(shell: State<ShellStore>, id: String) -> Result<Summarized, String> {
    let uuid = Uuid::parse_str(id.trim()).map_err(|_| "Meeting id must be a GUID.".to_string())?;
    let mut meeting = shell.store.load(uuid).map_err(|e| e.to_string())?;
    let settings = shell.store.load_settings();
    let model = settings
        .ollama_model
        .clone()
        .unwrap_or_else(|| DEFAULT_MODEL.to_string());

    let client = OllamaClient::new(&model);
    let readiness = client.check_readiness();
    if !readiness.has_model(Some(&model)) {
        return Err(readiness.describe(Some(&model)));
    }

    let segments = ai_segments(&meeting.transcript);
    let context = MeetingContext {
        known_attendees: meeting.calendar_attendees.clone(),
        calendar: None,
    };
    let preferences = SummaryPreferences::from_settings(
        &settings.summary_length,
        settings.summary_guidance.as_deref(),
    );
    let notes = summarize_with(client, preferences, &segments, &context)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "The meeting has no transcript to summarize yet.".to_string())?;

    let participant_matches = apply_summary(&mut meeting, &notes, &segments);
    meeting.processing_status = MeetingProcessingStatus::Complete;
    shell.store.save(&meeting).map_err(|e| e.to_string())?;

    Ok(Summarized {
        meeting_id: uuid.to_string(),
        title: notes.title,
        action_item_count: notes.action_items.len(),
        participant_matches,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use biscotti_ai::summary::FakeBackend;
    use biscotti_core::models::TranscriptSegment;
    use biscotti_core::Meeting;

    fn meeting() -> Meeting {
        let mut meeting = Meeting::new("New meeting");
        meeting.transcript.push(TranscriptSegment {
            speaker: "Speaker 1".into(),
            text: "Hi, I am Maya Chen.".into(),
            start_seconds: 1.0,
            end_seconds: 2.0,
            ..TranscriptSegment::default()
        });
        meeting.calendar_attendees = vec!["Maya Chen".into(), "Jonas Weber".into()];
        meeting
    }

    #[test]
    fn segments_keep_speaker_text_and_time() {
        let segments = ai_segments(&meeting().transcript);
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].speaker, "Speaker 1");
        assert_eq!(segments[0].start_seconds, 1.0);
    }

    #[test]
    fn summary_notes_update_the_meeting_and_filter_matches() {
        let mut meeting = meeting();
        let segments = ai_segments(&meeting.transcript);
        let notes = SummaryNotes {
            summary: Some("We met.".into()),
            action_items: vec!["Diego: ship".into()],
            title: Some("Rust port sync".into()),
            participants: std::collections::BTreeMap::from([
                ("Speaker 1".to_string(), "maya chen".to_string()),
                ("Speaker 2".to_string(), "Jonas Weber".to_string()),
            ]),
        };
        let matches = apply_summary(&mut meeting, &notes, &segments);
        assert_eq!(meeting.summary.as_deref(), Some("We met."));
        assert_eq!(meeting.action_items, vec!["Diego: ship"]);
        assert_eq!(meeting.title, "Rust port sync");
        assert_eq!(matches, vec!["Speaker 1: Maya Chen"]);
        assert!(!meeting
            .calendar_attendees
            .iter()
            .any(|name| name == "maya chen"));
    }

    #[test]
    fn an_existing_title_is_kept() {
        let mut meeting = meeting();
        meeting.title = "Quarterly planning".into();
        let segments = ai_segments(&meeting.transcript);
        let notes = SummaryNotes {
            title: Some("Model title".into()),
            ..SummaryNotes::default()
        };
        apply_summary(&mut meeting, &notes, &segments);
        assert_eq!(meeting.title, "Quarterly planning");
    }

    #[test]
    fn an_empty_transcript_yields_no_notes() {
        let backend = FakeBackend::new(Vec::<String>::new());
        let result = summarize_with(
            backend,
            SummaryPreferences::default(),
            &[],
            &MeetingContext::default(),
        )
        .unwrap();
        assert!(result.is_none());
    }

    #[test]
    fn a_short_transcript_is_summarized() {
        let backend = FakeBackend::new(["## Summary\nShort meeting.\n## Title\nSync".to_string()]);
        let segments = ai_segments(&meeting().transcript);
        let notes = summarize_with(
            backend,
            SummaryPreferences::default(),
            &segments,
            &MeetingContext::default(),
        )
        .unwrap()
        .unwrap();
        assert_eq!(notes.summary.as_deref(), Some("Short meeting."));
        assert_eq!(notes.title.as_deref(), Some("Sync"));
    }
}
