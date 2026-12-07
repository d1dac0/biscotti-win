//! Local summarization for Biscotti's Rust re-platform.
//!
//! Everything runs against a local Ollama server: no prompt, transcript or
//! summary leaves the machine.
//!
//! # Layers
//!
//! * [`ollama`] - the Ollama client, local model listing and readiness checks.
//! * [`preferences`] - summary length and extra guidance, validated.
//! * [`prompt`] - transcript formatting, chunking and the single-pass,
//!   chunk and merge prompts.
//! * [`summary`] - the `LlmBackend` trait, the section-contract parser and the
//!   single-pass / map-reduce summarizer.
//! * [`speaker`] - keeping only speaker-to-name matches the transcript
//!   actually supports.
//!
//! # Example
//!
//! ```
//! use biscotti_ai::preferences::SummaryPreferences;
//! use biscotti_ai::summary::{FakeBackend, MeetingContext, Summarizer, TranscriptSegment};
//!
//! let backend = FakeBackend::new(["## Summary\nWe shipped it.".to_string()]);
//! let mut summarizer = Summarizer::new(backend, SummaryPreferences::default()).unwrap();
//! let segments = [TranscriptSegment {
//!     speaker: "You".into(),
//!     text: "hi".into(),
//!     start_seconds: 0.0,
//!     end_seconds: 1.0,
//! }];
//! let notes = summarizer
//!     .summarize(&segments, &MeetingContext::default(), |_, _| {})
//!     .unwrap()
//!     .unwrap();
//! assert_eq!(notes.summary.as_deref(), Some("We shipped it."));
//! ```
//!
//! In the app the backend is [`ollama::OllamaClient`] talking to a local server;
//! in tests it is [`summary::FakeBackend`].

pub mod error;
pub mod ollama;
pub mod preferences;
pub mod prompt;
pub mod speaker;
pub mod summary;

pub use error::{AiError, Result};
pub use ollama::{LocalSummaryModel, OllamaClient, OllamaReadiness};
pub use preferences::{MAX_GUIDANCE_LENGTH, SummaryLength, SummaryPreferences};
pub use speaker::{MatchEvidence, ParticipantMatch, supported_matches};
pub use summary::{
    CalendarContext, FakeBackend, LlmBackend, MeetingContext, Summarizer, SummaryNotes,
    TranscriptSegment, parse_summary,
};
