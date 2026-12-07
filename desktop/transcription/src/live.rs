//! Serial, non-overlapping window transcription over growing audio sources.
//!
//! Ported from `LiveTranscriptionWorker.cs` and the
//! [live transcription spec]: read fixed 30-second PCM windows from each
//! channel in order, transcribe them serially, offset timestamps by the
//! window's position, and drain the final partial window after capture stops.

use crate::engine::{TranscribeOptions, Transcriber};
use crate::error::Result;
use crate::transcript::TranscriptLine;
use crate::wav::{BYTES_PER_SECOND, wav_bytes};

/// Default window length, matching the .NET worker.
pub const WINDOW_SECONDS: u64 = 30;

/// A growing audio source a live worker reads windows from.
///
/// The app implements this over the encrypted meeting files; tests use
/// [`PcmWindowSource`].
pub trait AudioWindowSource {
    /// Total complete PCM bytes currently readable.
    fn readable_len(&mut self) -> Result<u64>;
    /// Reads `len` PCM bytes at `offset` and returns them as a WAV window.
    fn read_window(&mut self, offset: u64, len: usize) -> Result<Vec<u8>>;
    /// Whether the source ends in a truncated, undecodable frame.
    fn has_truncated_tail(&mut self) -> bool {
        false
    }
}

/// In-memory PCM source for tests and previews.
#[derive(Debug, Default)]
pub struct PcmWindowSource {
    pcm: Vec<u8>,
    truncated_tail: bool,
}

impl PcmWindowSource {
    pub fn new(pcm: impl Into<Vec<u8>>) -> Self {
        Self {
            pcm: pcm.into(),
            truncated_tail: false,
        }
    }

    /// Marks the source as ending in a truncated frame.
    pub fn with_truncated_tail(mut self, truncated: bool) -> Self {
        self.truncated_tail = truncated;
        self
    }

    /// Appends more audio, as the recorder would while a meeting runs.
    pub fn append(&mut self, pcm: &[u8]) {
        self.pcm.extend_from_slice(pcm);
    }
}

impl AudioWindowSource for PcmWindowSource {
    fn readable_len(&mut self) -> Result<u64> {
        Ok(self.pcm.len() as u64)
    }

    fn read_window(&mut self, offset: u64, len: usize) -> Result<Vec<u8>> {
        let start = offset as usize;
        let end = (start + len).min(self.pcm.len());
        if start >= self.pcm.len() {
            return Ok(wav_bytes(&[]));
        }
        Ok(wav_bytes(&self.pcm[start..end]))
    }

    fn has_truncated_tail(&mut self) -> bool {
        self.truncated_tail
    }
}

/// One channel of a live recording.
pub struct LiveChannel<S: AudioWindowSource> {
    pub source: S,
    /// Label applied to produced lines before diarization.
    pub speaker: String,
    /// PCM bytes already transcribed.
    pub offset: u64,
    truncation_reported: bool,
}

impl<S: AudioWindowSource> LiveChannel<S> {
    pub fn new(source: S, speaker: impl Into<String>) -> Self {
        Self {
            source,
            speaker: speaker.into(),
            offset: 0,
            truncation_reported: false,
        }
    }
}

/// Lines and warnings produced by one worker step.
#[derive(Debug, Default)]
pub struct LiveOutcome {
    pub lines: Vec<TranscriptLine>,
    pub warnings: Vec<String>,
}

/// Transcribes both channels' growing sources in bounded windows.
pub struct LiveWorker<T: Transcriber, S: AudioWindowSource = PcmWindowSource> {
    transcriber: T,
    window_bytes: u64,
    completing: bool,
    pub mic: LiveChannel<S>,
    pub system: LiveChannel<S>,
    base_options: TranscribeOptions,
}

impl<T: Transcriber, S: AudioWindowSource> LiveWorker<T, S> {
    pub fn new(transcriber: T, mic: LiveChannel<S>, system: LiveChannel<S>) -> Self {
        Self {
            transcriber,
            window_bytes: BYTES_PER_SECOND * WINDOW_SECONDS,
            completing: false,
            mic,
            system,
            base_options: TranscribeOptions::default(),
        }
    }

    /// Changes the window length (clamped to at least one second).
    pub fn with_window_seconds(mut self, seconds: u64) -> Self {
        self.window_bytes = BYTES_PER_SECOND * seconds.max(1);
        self
    }

    /// Sets the options shared by both channels (language, prompt, ...).
    pub fn with_options(mut self, options: TranscribeOptions) -> Self {
        self.base_options = options;
        self
    }

    /// Switches to drain mode: partial windows are transcribed from now on.
    pub fn begin_completing(&mut self) {
        self.completing = true;
    }

    /// Transcribes at most one window from each channel.
    pub fn process_once(&mut self) -> Result<LiveOutcome> {
        let mut outcome = LiveOutcome::default();
        process_channel(
            &mut self.mic,
            &mut self.transcriber,
            self.window_bytes,
            self.completing,
            &self.base_options,
            &mut outcome,
        )?;
        process_channel(
            &mut self.system,
            &mut self.transcriber,
            self.window_bytes,
            self.completing,
            &self.base_options,
            &mut outcome,
        )?;
        Ok(outcome)
    }

    /// True once every readable byte has been transcribed in drain mode.
    pub fn is_drained(&mut self) -> Result<bool> {
        if !self.completing {
            return Ok(false);
        }
        let mic_len = self.mic.source.readable_len()?;
        let system_len = self.system.source.readable_len()?;
        Ok(self.mic.offset >= mic_len && self.system.offset >= system_len)
    }
}

/// Transcribes one channel's next window, if one is ready.
fn process_channel<T: Transcriber, S: AudioWindowSource>(
    channel: &mut LiveChannel<S>,
    transcriber: &mut T,
    window_bytes: u64,
    completing: bool,
    base_options: &TranscribeOptions,
    outcome: &mut LiveOutcome,
) -> Result<()> {
    let source_len = channel.source.readable_len()?;
    if completing && channel.source.has_truncated_tail() && !channel.truncation_reported {
        channel.truncation_reported = true;
        outcome.warnings.push(format!(
            "The final incomplete audio frame in {} audio was discarded. \
             Earlier audio remains available.",
            channel.speaker
        ));
    }

    let available = source_len.saturating_sub(channel.offset);
    if available == 0 || (!completing && available < window_bytes) {
        return Ok(());
    }

    let len = available.min(window_bytes) as usize;
    let wav = channel.source.read_window(channel.offset, len)?;
    let mut options = base_options.clone();
    options.speaker = channel.speaker.clone();
    options.offset_seconds = channel.offset as f64 / BYTES_PER_SECOND as f64;

    let lines = transcriber.transcribe(&wav, &options)?;
    outcome.lines.extend(lines);
    channel.offset += len as u64;
    Ok(())
}
