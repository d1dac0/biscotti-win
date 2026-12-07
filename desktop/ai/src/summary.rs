//! The LLM backend trait, the section-contract parser and the summarizer.
//!
//! Ported from `OllamaService.SummarizeMeetingAsync` and `SummaryParser`:
//! one pass for short meetings, map-reduce for long ones, and a fixed
//! `## Summary / ## Action Items / ## Title / ## Participants` contract.

use std::collections::{BTreeMap, VecDeque};

use crate::error::{AiError, Result};
use crate::preferences::SummaryPreferences;
use crate::prompt::{
    CHUNK_BUDGET_CHARS, build_chunk_prompt, build_merge_prompt, build_single_pass_prompt,
    chunk_segments, format_transcript,
};

/// One transcript line as the AI layer consumes it.
#[derive(Debug, Clone, PartialEq)]
pub struct TranscriptSegment {
    pub speaker: String,
    pub text: String,
    pub start_seconds: f64,
    pub end_seconds: f64,
}

/// Optional calendar metadata attached to a meeting.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CalendarContext {
    pub location: String,
    pub description: String,
}

/// Everything the prompts may know beyond the transcript itself.
#[derive(Debug, Clone, Default)]
pub struct MeetingContext {
    pub known_attendees: Vec<String>,
    pub calendar: Option<CalendarContext>,
}

/// Anything that can turn a prompt into text: Ollama in the app, a script in
/// tests.
pub trait LlmBackend {
    fn generate(&mut self, prompt: &str) -> Result<String>;
}

/// Scripted backend: records prompts and answers in order.
#[derive(Debug, Default)]
pub struct FakeBackend {
    responses: VecDeque<String>,
    prompts: Vec<String>,
    fail_on_call: Option<usize>,
}

impl FakeBackend {
    pub fn new(responses: impl IntoIterator<Item = String>) -> Self {
        Self {
            responses: responses.into_iter().collect(),
            prompts: Vec::new(),
            fail_on_call: None,
        }
    }

    /// Makes the given 1-based call fail with an HTTP error.
    pub fn failing_on(mut self, call: usize) -> Self {
        self.fail_on_call = Some(call);
        self
    }

    /// Every prompt the summarizer sent, in order.
    pub fn prompts(&self) -> &[String] {
        &self.prompts
    }
}

impl LlmBackend for FakeBackend {
    fn generate(&mut self, prompt: &str) -> Result<String> {
        self.prompts.push(prompt.to_string());
        if self.fail_on_call == Some(self.prompts.len()) {
            return Err(AiError::Http("scripted failure".to_string()));
        }
        Ok(self
            .responses
            .pop_front()
            .unwrap_or_else(|| "## Summary\nEmpty.\n".to_string()))
    }
}

/// Parsed section-contract output.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SummaryNotes {
    pub summary: Option<String>,
    pub action_items: Vec<String>,
    pub title: Option<String>,
    /// Speaker label -> attendee name, as the model claimed them.
    pub participants: BTreeMap<String, String>,
}

/// Case-insensitive ASCII substring search that keeps byte offsets.
fn find_ci(haystack: &str, needle: &str) -> Option<usize> {
    let hay = haystack.as_bytes();
    let nee = needle.as_bytes();
    if nee.is_empty() || hay.len() < nee.len() {
        return None;
    }
    hay.windows(nee.len())
        .position(|window| window.eq_ignore_ascii_case(nee))
}

fn section(source: &str, marker: &str) -> String {
    let Some(index) = find_ci(source, marker) else {
        return String::new();
    };
    let rest = &source[index + marker.len()..];
    let end = rest.find("##").unwrap_or(rest.len());
    rest[..end].trim().to_string()
}

/// Parses a `## Speaker N: name` participant line.
fn parse_participant(line: &str) -> Option<(String, String)> {
    let trimmed = line.trim();
    let lower = trimmed.to_ascii_lowercase();
    let after_word = lower.strip_prefix("speaker")?;
    let rest = &trimmed[trimmed.len() - after_word.len()..];
    let rest = rest.trim_start();
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    if digits.is_empty() {
        return None;
    }
    let after_digits = rest[digits.len()..].trim_start();
    let separator = after_digits.chars().next()?;
    if !matches!(separator, ':' | '=' | '–' | '-') {
        return None;
    }
    let name = after_digits[separator.len_utf8()..].trim();
    if name.is_empty() {
        return None;
    }
    Some((format!("Speaker {digits}"), name.to_string()))
}

/// Parses the section contract out of a raw model response.
pub fn parse_summary(raw: Option<&str>) -> SummaryNotes {
    let Some(raw) = raw.filter(|r| !r.trim().is_empty()) else {
        return SummaryNotes::default();
    };

    let summary = section(raw, "Summary");
    let title = section(raw, "Title")
        .split('\n')
        .next()
        .unwrap_or_default()
        .trim()
        .to_string();
    let action_items: Vec<String> = section(raw, "Action Items")
        .lines()
        .map(|line| {
            line.trim()
                .trim_start_matches(['-', '*', '[', ']', ' '])
                .to_string()
        })
        .filter(|line| line.chars().count() > 2)
        .collect();

    let mut participants: BTreeMap<String, String> = BTreeMap::new();
    for line in section(raw, "Participants").lines() {
        if let Some((label, name)) = parse_participant(line) {
            // Later duplicates win, like the .NET GroupBy(...).Last().
            participants.insert(label, name);
        }
    }

    SummaryNotes {
        summary: (!summary.is_empty()).then_some(summary),
        action_items,
        title: (!title.is_empty()).then_some(title),
        participants,
    }
}

/// Runs single-pass or map-reduce summarization.
pub struct Summarizer<B: LlmBackend> {
    backend: B,
    preferences: SummaryPreferences,
    chunk_budget: usize,
}

impl<B: LlmBackend> Summarizer<B> {
    pub fn new(backend: B, preferences: SummaryPreferences) -> Result<Self> {
        preferences.validate()?;
        Ok(Self {
            backend,
            preferences,
            chunk_budget: CHUNK_BUDGET_CHARS,
        })
    }

    /// Changes the per-pass character budget (tests, small models).
    pub fn with_chunk_budget(mut self, chars: usize) -> Self {
        self.chunk_budget = chars.max(1);
        self
    }

    pub fn backend(&self) -> &B {
        &self.backend
    }

    pub fn backend_mut(&mut self) -> &mut B {
        &mut self.backend
    }

    /// Summarizes a transcript.
    ///
    /// Returns `Ok(None)` when there is nothing to summarize. `progress`
    /// receives `(completed_chunks, total_chunks)` before each chunk pass.
    pub fn summarize(
        &mut self,
        transcript: &[TranscriptSegment],
        context: &MeetingContext,
        mut progress: impl FnMut(usize, usize),
    ) -> Result<Option<SummaryNotes>> {
        let chunks = chunk_segments(transcript, self.chunk_budget);
        if chunks.is_empty() {
            return Ok(None);
        }

        let raw = if chunks.len() == 1 {
            let prompt = self.preferences.apply(&build_single_pass_prompt(
                &format_transcript(&chunks[0], self.chunk_budget),
                context,
            ));
            self.backend.generate(&prompt)?
        } else {
            let total = chunks.len();
            let mut part_notes = Vec::with_capacity(total);
            for (index, chunk) in chunks.iter().enumerate() {
                progress(index + 1, total);
                let prompt = self.preferences.apply(&build_chunk_prompt(
                    index + 1,
                    total,
                    &format_transcript(chunk, self.chunk_budget),
                    context,
                ));
                part_notes.push(self.backend.generate(&prompt)?);
            }
            let merged = part_notes.join("\n\n");
            let prompt = self
                .preferences
                .apply(&build_merge_prompt(total, &merged, context));
            self.backend.generate(&prompt)?
        };

        Ok(Some(parse_summary(Some(&raw))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RAW: &str = "## Summary\nWe discussed the port.\n\n## Action Items\n- [ ] Diego: finish the crate\n* send the PR\n\n## Title\nRust port sync\nsecond line ignored\n\n## Participants\nSpeaker 1: Maya Chen\nspeaker 2 = Jonas Weber\nSpeaker 1: Maya Chen (final)\nSpeaker 3: none";

    #[test]
    fn parser_extracts_every_section() {
        let notes = parse_summary(Some(RAW));
        assert_eq!(notes.summary.as_deref(), Some("We discussed the port."));
        assert_eq!(notes.title.as_deref(), Some("Rust port sync"));
        assert_eq!(
            notes.action_items,
            vec![
                "Diego: finish the crate".to_string(),
                "send the PR".to_string()
            ]
        );
        assert_eq!(
            notes.participants.get("Speaker 1").unwrap(),
            "Maya Chen (final)"
        );
        assert_eq!(notes.participants.get("Speaker 2").unwrap(), "Jonas Weber");
    }

    #[test]
    fn empty_or_missing_sections_stay_empty() {
        let notes = parse_summary(None);
        assert_eq!(notes, SummaryNotes::default());
        let notes = parse_summary(Some("## Summary\nonly a summary"));
        assert_eq!(notes.summary.as_deref(), Some("only a summary"));
        assert!(notes.title.is_none());
        assert!(notes.action_items.is_empty());
        assert!(notes.participants.is_empty());
    }

    #[test]
    fn sections_stop_at_the_next_heading() {
        let notes = parse_summary(Some("## Summary\nfirst\n## Title\nT\n## Summary\nsecond"));
        assert_eq!(notes.summary.as_deref(), Some("first"));
    }

    #[test]
    fn participant_lines_need_a_label_and_a_name() {
        assert_eq!(
            parse_participant("Speaker 1: A"),
            Some(("Speaker 1".into(), "A".into()))
        );
        assert_eq!(
            parse_participant("Speaker 2 - B"),
            Some(("Speaker 2".into(), "B".into()))
        );
        assert_eq!(parse_participant("Speaker 3: "), None);
        assert_eq!(parse_participant("Maya: hi"), None);
    }

    fn segment(start: f64, text: &str) -> TranscriptSegment {
        TranscriptSegment {
            speaker: "Speaker 1".into(),
            text: text.into(),
            start_seconds: start,
            end_seconds: start + 1.0,
        }
    }

    #[test]
    fn a_short_meeting_is_one_pass() {
        let backend = FakeBackend::new([RAW.to_string()]);
        let mut summarizer = Summarizer::new(backend, SummaryPreferences::default()).unwrap();
        let mut progress = Vec::new();
        let notes = summarizer
            .summarize(
                &[segment(0.0, "hello")],
                &MeetingContext::default(),
                |done, total| progress.push((done, total)),
            )
            .unwrap()
            .unwrap();
        assert_eq!(notes.title.as_deref(), Some("Rust port sync"));
        assert_eq!(summarizer.backend().prompts().len(), 1);
        assert!(progress.is_empty(), "no chunk progress in single pass");
        assert!(summarizer.backend().prompts()[0].contains("## Summary"));
    }

    #[test]
    fn an_empty_transcript_does_not_call_the_model() {
        let backend = FakeBackend::new(Vec::<String>::new());
        let mut summarizer = Summarizer::new(backend, SummaryPreferences::default()).unwrap();
        let result = summarizer
            .summarize(&[], &MeetingContext::default(), |_, _| {})
            .unwrap();
        assert!(result.is_none());
        assert!(summarizer.backend().prompts().is_empty());
    }

    #[test]
    fn a_long_meeting_is_chunked_then_merged_without_losing_the_tail() {
        let segments: Vec<_> = (0..120)
            .map(|i| segment(i as f64, &format!("content number {i}")))
            .collect();
        let chunks = chunk_segments(&segments, 300);
        let total = chunks.len();
        assert!(total > 1);
        let mut responses: Vec<String> = (1..=total).map(|i| format!("part {i} notes")).collect();
        responses.push(RAW.to_string());
        let backend = FakeBackend::new(responses);
        let mut summarizer = Summarizer::new(backend, SummaryPreferences::default())
            .unwrap()
            .with_chunk_budget(300);
        let mut progress = Vec::new();
        let notes = summarizer
            .summarize(&segments, &MeetingContext::default(), |done, total| {
                progress.push((done, total))
            })
            .unwrap()
            .unwrap();
        assert_eq!(notes.title.as_deref(), Some("Rust port sync"));

        let prompts = summarizer.backend().prompts();
        assert_eq!(prompts.len(), total + 1, "every chunk plus the merge");
        assert_eq!(
            progress,
            (1..=total).map(|i| (i, total)).collect::<Vec<_>>()
        );
        // Every part made it into the merge prompt and the last line was seen.
        for i in 1..=total {
            assert!(prompts[total].contains(&format!("part {i} notes")));
        }
        let all_chunks = prompts[..total].join("\n");
        assert!(all_chunks.contains("content number 0"));
        assert!(all_chunks.contains("content number 119"));
    }

    #[test]
    fn preferences_are_appended_to_every_prompt() {
        let backend = FakeBackend::new(Vec::<String>::new());
        let preferences = SummaryPreferences::new(
            crate::preferences::SummaryLength::Detailed,
            Some("Focus on the release date.".into()),
        );
        let mut summarizer = Summarizer::new(backend, preferences).unwrap();
        summarizer
            .summarize(&[segment(0.0, "hi")], &MeetingContext::default(), |_, _| {})
            .unwrap();
        let prompt = &summarizer.backend().prompts()[0];
        assert!(prompt.contains("Focus on the release date."));
        assert!(prompt.contains("detailed summary"));
    }

    #[test]
    fn a_backend_failure_stops_the_run() {
        let segments: Vec<_> = (0..20)
            .map(|i| segment(i as f64, &format!("line {i}")))
            .collect();
        let backend = FakeBackend::new(Vec::<String>::new()).failing_on(2);
        let mut summarizer = Summarizer::new(backend, SummaryPreferences::default())
            .unwrap()
            .with_chunk_budget(80);
        let err = summarizer
            .summarize(&segments, &MeetingContext::default(), |_, _| {})
            .unwrap_err();
        assert!(matches!(err, AiError::Http(_)));
    }
}
