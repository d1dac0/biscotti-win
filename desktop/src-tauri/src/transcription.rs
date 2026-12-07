//! Transcription commands: encrypted meeting audio into a saved transcript.
//!
//! The saved `mic.wav`/`sys.wav` containers are decrypted window by window and
//! fed through the same live worker the capture path will use, so a stopped
//! meeting can be transcribed without ever writing plaintext audio to disk.

use std::path::Path;

use biscotti_core::models::{Transcript, TranscriptSegment};
use biscotti_core::EncryptedAudioReader;
use biscotti_transcription::engine::{TranscribeOptions, Transcriber};
use biscotti_transcription::live::{AudioWindowSource, LiveChannel, LiveWorker};
use biscotti_transcription::models::{ModelStore, WhisperModel};
use biscotti_transcription::prompt::build_initial_prompt;
use biscotti_transcription::transcript::{merge_channels, TranscriptLine};
use biscotti_transcription::wav::wav_bytes;
use biscotti_transcription::whisper_engine::WhisperEngine;
use serde::Serialize;
use tauri::State;
use uuid::Uuid;

use crate::commands::ShellStore;

/// What a finished transcription reports.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Transcribed {
    pub meeting_id: String,
    pub line_count: usize,
    pub duration_seconds: f64,
}

/// Reads bounded windows from one encrypted channel file.
///
/// The file may still be growing while a recording runs: [`Self::refresh`]
/// re-reads it when its size changed, so the live worker sees complete frames
/// only (a partial frame is reported as a truncated tail and dropped).
pub struct EncryptedWindowSource {
    reader: Option<EncryptedAudioReader>,
    path: Option<std::path::PathBuf>,
    seen_len: u64,
}

impl EncryptedWindowSource {
    pub fn open(path: &Path) -> Result<Self, String> {
        if !path.exists() {
            return Ok(Self {
                reader: None,
                path: None,
                seen_len: 0,
            });
        }
        let reader = EncryptedAudioReader::open(path)
            .map_err(|error| format!("Could not read {}: {error}", path.display()))?;
        let seen_len = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        Ok(Self {
            reader: Some(reader),
            path: Some(path.to_path_buf()),
            seen_len,
        })
    }

    /// Re-reads the file when it grew; cheap when it did not.
    pub fn refresh(&mut self) -> Result<(), String> {
        let (Some(reader), Some(path)) = (&mut self.reader, &self.path) else {
            return Ok(());
        };
        let len = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        if len == self.seen_len {
            return Ok(());
        }
        reader
            .refresh(path)
            .map_err(|error| format!("Could not read {}: {error}", path.display()))?;
        self.seen_len = len;
        Ok(())
    }
}

impl AudioWindowSource for EncryptedWindowSource {
    fn readable_len(&mut self) -> biscotti_transcription::Result<u64> {
        // A refresh failure must not kill the worker; the last good view stays.
        let _ = self.refresh();
        Ok(self.reader.as_ref().map(|r| r.pcm_len()).unwrap_or(0))
    }

    fn read_window(&mut self, offset: u64, len: usize) -> biscotti_transcription::Result<Vec<u8>> {
        let pcm = self
            .reader
            .as_ref()
            .map(|r| r.read_window(offset, len))
            .unwrap_or_default();
        Ok(wav_bytes(&pcm))
    }
}

/// Runs both channels through a worker and returns the merged lines.
fn drain<T: Transcriber>(
    engine: T,
    mic: EncryptedWindowSource,
    system: EncryptedWindowSource,
    options: TranscribeOptions,
) -> biscotti_transcription::Result<Vec<biscotti_transcription::transcript::TranscriptLine>> {
    let mut worker = LiveWorker::new(
        engine,
        LiveChannel::new(mic, "You"),
        LiveChannel::new(system, "Speaker"),
    )
    .with_options(options);
    worker.begin_completing();
    let mut collected = Vec::new();
    while !worker.is_drained()? {
        let outcome = worker.process_once()?;
        collected.extend(outcome.lines);
    }
    Ok(merge_channel_lines(collected))
}

/// Merges the worker's per-channel lines into one ordered transcript.
pub fn merge_channel_lines(lines: Vec<TranscriptLine>) -> Vec<TranscriptLine> {
    let mut mic = Vec::new();
    let mut system = Vec::new();
    for line in lines {
        if line.speaker == "You" {
            mic.push(line);
        } else {
            system.push(line);
        }
    }
    merge_channels(mic, system, "You")
}

/// Converts worker lines into the stored transcript segments.
pub fn to_core_segments(lines: Vec<TranscriptLine>) -> Vec<TranscriptSegment> {
    lines
        .into_iter()
        .map(|line| TranscriptSegment {
            speaker: line.speaker,
            text: line.text,
            start_seconds: line.start_seconds,
            end_seconds: line.end_seconds,
            ..TranscriptSegment::default()
        })
        .collect()
}

/// Transcribes a saved meeting from its encrypted audio and saves the result.
#[tauri::command]
pub fn transcribe_meeting(shell: State<ShellStore>, id: String) -> Result<Transcribed, String> {
    let uuid = Uuid::parse_str(id.trim()).map_err(|_| "Meeting id must be a GUID.".to_string())?;
    let mut meeting = shell.store.load(uuid).map_err(|e| e.to_string())?;
    let settings = shell.store.load_settings();
    let model = settings
        .whisper_model_id
        .as_deref()
        .and_then(WhisperModel::by_id)
        .unwrap_or(WhisperModel::LARGE_V3_TURBO);

    let models = ModelStore::app_data_default();
    if !models.is_downloaded(model) {
        return Err(
            "The Whisper model is not downloaded yet. Open Settings to download it.".to_string(),
        );
    }
    let engine = WhisperEngine::load(&models.model_path(model)).map_err(|e| e.to_string())?;

    let dir = shell.store.meeting_dir(uuid);
    let mic = EncryptedWindowSource::open(&dir.join("mic.wav"))?;
    let system = EncryptedWindowSource::open(&dir.join("sys.wav"))?;

    let options = TranscribeOptions {
        language: None,
        initial_prompt: build_initial_prompt(settings.local_vocabulary.as_deref()),
        ..TranscribeOptions::default()
    };
    let lines = drain(engine, mic, system, options).map_err(|e| e.to_string())?;
    let duration = lines
        .iter()
        .map(|line| line.end_seconds)
        .fold(0.0, f64::max);

    meeting.transcript = Transcript(to_core_segments(lines));
    meeting.processing_status = biscotti_core::MeetingProcessingStatus::Complete;
    if meeting.summary.is_none() {
        meeting.summary = Some(format!(
            "Transcribed locally ({} lines). No summary was generated yet.",
            meeting.transcript.len()
        ));
    }
    shell.store.save(&meeting).map_err(|e| e.to_string())?;

    Ok(Transcribed {
        meeting_id: uuid.to_string(),
        line_count: meeting.transcript.len(),
        duration_seconds: duration,
    })
}

/// Registers nothing extra; transcription uses the shared store state.
pub fn setup(_app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use biscotti_core::{new_channel_id, new_meeting_key, EncryptedAudioWriter, Store};
    use biscotti_transcription::engine::FakeTranscriber;

    fn write_channel(path: &Path, pcm: &[u8]) {
        let mut writer =
            EncryptedAudioWriter::create(path, &new_meeting_key(), new_channel_id()).unwrap();
        writer.append(pcm).unwrap();
        writer.finish().unwrap();
    }

    #[test]
    fn encrypted_audio_runs_through_the_worker() {
        let dir = tempfile::tempdir().unwrap();
        let mic_path = dir.path().join("mic.wav");
        write_channel(&mic_path, &vec![7u8; 64_000]);

        let mic = EncryptedWindowSource::open(&mic_path).unwrap();
        let system = EncryptedWindowSource::open(&dir.path().join("sys.wav")).unwrap();
        let lines = drain(
            FakeTranscriber::new(),
            mic,
            system,
            TranscribeOptions::default(),
        )
        .unwrap();
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].speaker, "You");
    }

    #[test]
    fn a_missing_channel_is_empty_not_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let mic = EncryptedWindowSource::open(&dir.path().join("mic.wav")).unwrap();
        let system = EncryptedWindowSource::open(&dir.path().join("sys.wav")).unwrap();
        let lines = drain(
            FakeTranscriber::new(),
            mic,
            system,
            TranscribeOptions::default(),
        )
        .unwrap();
        assert!(lines.is_empty());
    }

    #[test]
    fn worker_windows_preserve_the_whole_recording() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mic.wav");
        let pcm: Vec<u8> = (0..(biscotti_transcription::wav::BYTES_PER_SECOND * 2) as usize)
            .map(|i| (i % 251) as u8)
            .collect();
        write_channel(&path, &pcm);
        let reader = EncryptedAudioReader::open(&path).unwrap();
        assert_eq!(reader.pcm(), &pcm[..]);
        drop(reader);
        let mic = EncryptedWindowSource::open(&path).unwrap();
        let system = EncryptedWindowSource::open(&dir.path().join("sys.wav")).unwrap();
        let lines = drain(
            FakeTranscriber::new(),
            mic,
            system,
            TranscribeOptions::default(),
        )
        .unwrap();
        // Two seconds fit in one 30-second window; the fake answers once.
        assert_eq!(lines.len(), 1);
    }

    #[test]
    fn the_default_store_settings_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path());
        let mut settings = store.load_settings();
        settings.whisper_model_id = Some("small".into());
        store.save_settings(&settings).unwrap();
        assert_eq!(
            store.load_settings().whisper_model_id.as_deref(),
            Some("small")
        );
    }
}
