//! Custom summary prompts and follow-up questions (#119).
//!
//! One question over one meeting, answered by the local Ollama model with the
//! same privacy rules as summaries: the transcript never leaves the PC.

use biscotti_ai::ollama::OllamaClient;
use biscotti_ai::prompt::{build_custom_prompt, format_transcript, CHUNK_BUDGET_CHARS};
use biscotti_ai::summary::{MeetingContext, TranscriptSegment as AiSegment};
use serde::Serialize;
use tauri::State;
use uuid::Uuid;

use crate::commands::ShellStore;
use crate::summaries::ai_segments;

/// One follow-up answer.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AnswerDto {
    pub question: String,
    pub answer: String,
}

/// Builds the question prompt from already-mapped segments.
pub fn question_prompt(segments: &[AiSegment], question: &str, attendees: &[String]) -> String {
    let text = format_transcript(segments, CHUNK_BUDGET_CHARS);
    let context = MeetingContext {
        known_attendees: attendees.to_vec(),
        calendar: None,
    };
    build_custom_prompt(question, &text, &context)
}

/// Asks the local model a question about one saved meeting.
#[tauri::command]
pub fn ask_meeting(
    shell: State<ShellStore>,
    id: String,
    question: String,
) -> Result<AnswerDto, String> {
    let uuid = Uuid::parse_str(id.trim()).map_err(|_| "Meeting id must be a GUID.".to_string())?;
    let question = question.trim();
    if question.is_empty() {
        return Err("Type a question first.".to_string());
    }
    let meeting = shell.store.load(uuid).map_err(|e| e.to_string())?;
    let settings = shell.store.load_settings();
    let model = settings
        .ollama_model
        .clone()
        .unwrap_or_else(|| biscotti_ai::ollama::DEFAULT_MODEL.to_string());
    let client = OllamaClient::new(&model);
    let readiness = client.check_readiness();
    if !readiness.has_model(Some(&model)) {
        return Err(readiness.describe(Some(&model)));
    }

    let segments = ai_segments(&meeting.transcript);
    let prompt = question_prompt(&segments, question, &meeting.calendar_attendees);
    let answer = client.generate(&prompt).map_err(|e| e.to_string())?;
    Ok(AnswerDto {
        question: question.to_string(),
        answer,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn segment(start: f64, speaker: &str, text: &str) -> AiSegment {
        AiSegment {
            speaker: speaker.into(),
            text: text.into(),
            start_seconds: start,
            end_seconds: start + 1.0,
        }
    }

    #[test]
    fn the_prompt_carries_the_question_transcript_and_roster() {
        let prompt = question_prompt(
            &[
                segment(65.0, "You", "What is the release date?"),
                segment(70.0, "Speaker 1", "Next Friday."),
            ],
            "When is the release?",
            &["Maya Chen".to_string()],
        );
        assert!(prompt.contains("When is the release?"));
        assert!(prompt.contains("[00:01:05] You: What is the release date?"));
        assert!(prompt.contains("Next Friday."));
        assert!(prompt.contains("Maya Chen"));
        assert!(prompt.contains("ONLY the transcript"));
    }

    #[test]
    fn a_long_transcript_is_bounded_by_the_formatting_budget() {
        let segments: Vec<AiSegment> = (0..5_000)
            .map(|i| segment(i as f64, "You", &"word ".repeat(20)))
            .collect();
        let prompt = question_prompt(&segments, "Any question?", &[]);
        assert!(prompt.len() < CHUNK_BUDGET_CHARS + 2_000);
    }

    #[test]
    fn an_unknown_speaker_is_still_a_label() {
        let prompt = question_prompt(&[segment(0.0, "Speaker 9", "hi")], "q", &[]);
        assert!(prompt.contains("Speaker 9: hi"));
    }
}
