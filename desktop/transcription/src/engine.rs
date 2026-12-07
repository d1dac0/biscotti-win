//! The transcription engine trait and a fake engine for tests.

use crate::error::Result;
use crate::transcript::TranscriptLine;

/// Options for one transcription pass.
#[derive(Debug, Clone, PartialEq)]
pub struct TranscribeOptions {
    /// Language code, or `None` for auto-detection.
    pub language: Option<String>,
    /// Initial prompt (custom vocabulary).
    pub initial_prompt: Option<String>,
    /// Speaker label applied to every produced line.
    pub speaker: String,
    /// Offset added to every timestamp, for windowed transcription.
    pub offset_seconds: f64,
    /// Ask the engine for word-level timestamps too.
    pub word_timestamps: bool,
    /// Translate to English instead of transcribing in the source language.
    pub translate: bool,
}

impl Default for TranscribeOptions {
    fn default() -> Self {
        Self {
            language: None,
            initial_prompt: None,
            speaker: "Speaker".to_string(),
            offset_seconds: 0.0,
            word_timestamps: false,
            translate: false,
        }
    }
}

/// Turns a WAV byte window into transcript lines.
pub trait Transcriber {
    fn transcribe(
        &mut self,
        wav: &[u8],
        options: &TranscribeOptions,
    ) -> Result<Vec<TranscriptLine>>;
}

/// A deterministic in-memory engine for tests and UI previews.
///
/// Records every call (WAV length and options) and answers with either a fixed
/// set of lines or one generated line per call.
#[derive(Debug, Default)]
pub struct FakeTranscriber {
    calls: Vec<(usize, TranscribeOptions)>,
    responses: Vec<Vec<TranscriptLine>>,
    fail: bool,
}

impl FakeTranscriber {
    pub fn new() -> Self {
        Self::default()
    }

    /// Queues a response for the next call; calls past the queue get one
    /// generated line each.
    pub fn push_response(&mut self, lines: Vec<TranscriptLine>) {
        self.responses.push(lines);
    }

    pub fn fail_next_calls(&mut self) {
        self.fail = true;
    }

    /// Every call so far: the WAV length and the options it received.
    pub fn calls(&self) -> &[(usize, TranscribeOptions)] {
        &self.calls
    }
}

impl Transcriber for FakeTranscriber {
    fn transcribe(
        &mut self,
        wav: &[u8],
        options: &TranscribeOptions,
    ) -> Result<Vec<TranscriptLine>> {
        self.calls.push((wav.len(), options.clone()));
        if self.fail {
            return Err(crate::error::TranscriptionError::Inference(
                "fake failure".to_string(),
            ));
        }
        if !self.responses.is_empty() {
            return Ok(self.responses.remove(0));
        }
        let index = self.calls.len();
        Ok(vec![TranscriptLine::new(
            options.speaker.clone(),
            format!("segment {index}"),
            options.offset_seconds,
            options.offset_seconds + 1.0,
        )])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_options_are_neutral() {
        let options = TranscribeOptions::default();
        assert_eq!(options.language, None);
        assert_eq!(options.offset_seconds, 0.0);
        assert!(!options.word_timestamps);
        assert!(!options.translate);
    }

    #[test]
    fn fake_records_calls_and_returns_lines() {
        let mut fake = FakeTranscriber::new();
        let options = TranscribeOptions {
            offset_seconds: 30.0,
            ..TranscribeOptions::default()
        };
        let lines = fake.transcribe(&[0u8; 44], &options).unwrap();
        assert_eq!(lines[0].start_seconds, 30.0);
        assert_eq!(fake.calls().len(), 1);
        assert_eq!(fake.calls()[0].0, 44);
    }
}
