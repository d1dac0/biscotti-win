//! Recording commands: WASAPI capture into encrypted audio files.
//!
//! `start_recording` creates a meeting, opens both encrypted channel
//! containers and starts the dual-channel recorder; `stop_recording` stops it,
//! seals the files and marks the meeting ready for transcription.

use std::io;
use std::sync::{Arc, Mutex, MutexGuard};

use biscotti_capture::engine::WindowsCaptureEngine;
use biscotti_capture::session::{DualChannelRecorder, RecordingRequest};
use biscotti_capture::wav_writer::Sink;
use biscotti_core::models::MeetingProcessingStatus;
use biscotti_core::{EncryptedAudioWriter, Meeting, Store, new_channel_id, new_meeting_key};
use chrono::{DateTime, Utc};
use serde::Serialize;
use tauri::{AppHandle, Manager, State};
use uuid::Uuid;

use crate::commands::ShellStore;

/// State of the one possible recording.
#[derive(Default)]
pub struct RecorderState {
    active: Mutex<Option<ActiveRecording>>,
}

struct ActiveRecording {
    recorder: DualChannelRecorder,
    meeting_id: Uuid,
    started: DateTime<Utc>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A `Sink` over the encrypted container.
struct EncryptedSink(EncryptedAudioWriter);

impl Sink for EncryptedSink {
    fn write(&mut self, pcm: &[i16]) -> io::Result<()> {
        let bytes: Vec<u8> = pcm.iter().flat_map(|sample| sample.to_le_bytes()).collect();
        self.0
            .append(&bytes)
            .map_err(|error| io::Error::other(error.to_string()))
    }

    fn finish(&mut self) -> io::Result<()> {
        self.0
            .finish()
            .map_err(|error| io::Error::other(error.to_string()))
    }
}

/// What `start_recording` returns.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingStarted {
    pub meeting_id: String,
    pub started_utc: String,
}

/// A snapshot of the running recording.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingStatusDto {
    pub elapsed_seconds: f64,
    pub mic_bytes: u64,
    pub system_bytes: u64,
    pub mic_rms: f32,
    pub system_rms: f32,
    pub silence_warning_active: bool,
    pub silence_warnings: u32,
    pub device_warnings: Vec<String>,
}

/// What `stop_recording` returns.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingStopped {
    pub meeting_id: String,
    pub elapsed_seconds: f64,
    pub mic_bytes: u64,
    pub system_bytes: u64,
    pub silence_warnings: u32,
}

/// Starts capturing both channels into a new meeting.
#[tauri::command]
pub fn start_recording(
    _app: AppHandle,
    recorder: State<RecorderState>,
    shell: State<ShellStore>,
    title: Option<String>,
) -> Result<RecordingStarted, String> {
    let mut guard = lock(&recorder.active);
    if guard.is_some() {
        return Err("A recording is already running.".to_string());
    }

    let mut meeting = Meeting::new(title.unwrap_or_else(|| "New meeting".to_string()));
    meeting.processing_status = MeetingProcessingStatus::Recording;
    shell
        .store
        .create(&meeting)
        .map_err(|error| error.to_string())?;

    let dir = shell.store.meeting_dir(meeting.id);
    let meeting_key = new_meeting_key();
    let mic_channel = new_channel_id();
    let mut system_channel = new_channel_id();
    while system_channel == mic_channel {
        system_channel = new_channel_id();
    }

    let mic = EncryptedAudioWriter::create(&dir.join("mic.wav"), &meeting_key, mic_channel)
        .map_err(|error| format!("Could not open the microphone audio file: {error}"))?;
    let system = EncryptedAudioWriter::create(&dir.join("sys.wav"), &meeting_key, system_channel)
        .map_err(|error| format!("Could not open the system audio file: {error}"))?;

    let recorder_handle = DualChannelRecorder::start(
        Arc::new(WindowsCaptureEngine::new()),
        RecordingRequest::default(),
        Box::new(EncryptedSink(mic)),
        Box::new(EncryptedSink(system)),
    )
    .map_err(|error| {
        // Do not leave a half-created meeting behind.
        let _ = shell.store.delete(meeting.id);
        format!("Could not start recording: {error}")
    })?;

    let started = meeting.started_utc;
    *guard = Some(ActiveRecording {
        recorder: recorder_handle,
        meeting_id: meeting.id,
        started,
    });
    Ok(RecordingStarted {
        meeting_id: meeting.id.to_string(),
        started_utc: started.to_rfc3339(),
    })
}

/// Current recording counters, or `None` when idle.
#[tauri::command]
pub fn recording_status(recorder: State<RecorderState>) -> Option<RecordingStatusDto> {
    let guard = lock(&recorder.active);
    let active = guard.as_ref()?;
    let status = active.recorder.status();
    Some(RecordingStatusDto {
        elapsed_seconds: status.elapsed.as_secs_f64(),
        mic_bytes: status.microphone.bytes,
        system_bytes: status.loopback.bytes,
        mic_rms: status.microphone.rms,
        system_rms: status.loopback.rms,
        silence_warning_active: status.silence_warning_active,
        silence_warnings: status.silence_warnings,
        device_warnings: status
            .device_warnings
            .iter()
            .map(|warning| warning.message().to_string())
            .collect(),
    })
}

/// Stops the recording, seals the audio and saves the meeting.
#[tauri::command]
pub fn stop_recording(
    recorder: State<RecorderState>,
    shell: State<ShellStore>,
) -> Result<RecordingStopped, String> {
    let active = lock(&recorder.active)
        .take()
        .ok_or_else(|| "No recording is running.".to_string())?;
    let summary = active.recorder.stop();

    let mut meeting = shell
        .store
        .load(active.meeting_id)
        .map_err(|error| error.to_string())?;
    meeting.ended_utc = Some(Utc::now());
    meeting.processing_status = MeetingProcessingStatus::TranscriptionPending;
    meeting.summary = meeting.summary.or_else(|| {
        Some(format!(
            "Recording finished ({:.0} s). Transcription has not run yet.",
            summary.elapsed.as_secs_f64()
        ))
    });
    shell
        .store
        .save(&meeting)
        .map_err(|error| error.to_string())?;

    let _ = active.started;
    Ok(RecordingStopped {
        meeting_id: active.meeting_id.to_string(),
        elapsed_seconds: summary.elapsed.as_secs_f64(),
        mic_bytes: summary.microphone.bytes,
        system_bytes: summary.loopback.bytes,
        silence_warnings: summary.silence_warnings,
    })
}

/// Registers the recorder state.
pub fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    app.manage(RecorderState::default());
    Ok(())
}

/// Convenience for tests and callers holding a raw store.
pub fn meeting_dir(store: &Store, id: Uuid) -> std::path::PathBuf {
    store.meeting_dir(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use biscotti_core::EncryptedAudioReader;

    #[test]
    fn the_encrypted_sink_writes_a_readable_container() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mic.wav");
        let key = new_meeting_key();
        let mut sink = EncryptedSink(EncryptedAudioWriter::create(&path, &key, 9).unwrap());
        sink.write(&[1i16, -2, 3, -4]).unwrap();
        sink.finish().unwrap();
        let reader = EncryptedAudioReader::open(&path).unwrap();
        assert_eq!(reader.pcm_len(), 8);
        assert_eq!(&reader.pcm()[..2], &1i16.to_le_bytes());
    }
}
