//! Local Whisper transcription for Biscotti's Rust re-platform.
//!
//! Everything here runs on-device: model files are downloaded once into
//! `%LOCALAPPDATA%\BiscottiWin\Models`, then audio goes from PCM to text with
//! no network call.
//!
//! # Layers
//!
//! * [`models`] - the supported GGML model catalog, the on-disk model store,
//!   resumable downloads and completeness checks.
//! * [`engine`] - the [`Transcriber`] trait, its options and a fake engine for
//!   hardware-free tests.
//! * [`whisper_engine`] - the whisper.cpp-backed engine (feature `whisper`).
//! * [`wav`] - WAV window writing and parsing to 16 kHz mono `f32` samples.
//! * [`transcript`] - transcript lines, channel merging and timestamp offsets.
//! * [`live`] - serial, non-overlapping 30-second window transcription over
//!   growing audio sources.
//! * [`diarization`] - the speaker-labelling hook point.
//!
//! # Example
//!
//! ```
//! use biscotti_transcription::engine::{FakeTranscriber, TranscribeOptions, Transcriber};
//! use biscotti_transcription::wav::wav_bytes;
//!
//! let mut engine = FakeTranscriber::new();
//! let wav = wav_bytes(&vec![0u8; 32_000]);
//! let lines = engine
//!     .transcribe(&wav, &TranscribeOptions::default())
//!     .unwrap();
//! assert_eq!(lines.len(), 1);
//! ```
//!
//! With the `whisper` feature, [`WhisperEngine::load`](whisper_engine::WhisperEngine::load)
//! runs the same trait over a real GGML model.

pub mod diarization;
pub mod engine;
pub mod error;
pub mod live;
pub mod models;
pub mod prompt;
pub mod runtime;
pub mod transcript;
pub mod wav;
#[cfg(feature = "whisper")]
pub mod whisper_engine;

pub use engine::{FakeTranscriber, TranscribeOptions, Transcriber};
pub use error::{Result, TranscriptionError};
pub use live::{AudioWindowSource, LiveChannel, LiveOutcome, LiveWorker, PcmWindowSource};
#[cfg(feature = "download")]
pub use models::HttpDownloadSource;
pub use models::{DownloadResponse, DownloadSource, ModelStore, WhisperModel};
pub use prompt::build_initial_prompt;
pub use runtime::WhisperRuntime;
pub use transcript::{TranscriptLine, TranscriptWord, merge_channels, offset_lines};
pub use wav::{BYTES_PER_SECOND, SAMPLE_RATE, read_pcm16_mono, wav_bytes};
#[cfg(feature = "whisper")]
pub use whisper_engine::WhisperEngine;
