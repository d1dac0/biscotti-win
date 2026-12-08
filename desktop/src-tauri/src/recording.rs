//! Recording commands: WASAPI capture into encrypted audio files.
//!
//! `start_recording` creates a meeting, opens both encrypted channel
//! containers and starts the dual-channel recorder; `stop_recording` stops it,
//! seals the files and marks the meeting ready for transcription.

use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;

use biscotti_capture::auto_stop::AutoStopState;
use biscotti_capture::echo::EchoCancellation;
use biscotti_capture::engine::WindowsCaptureEngine;
use biscotti_capture::session::{DualChannelRecorder, RecordingRequest};
use biscotti_capture::wav_writer::Sink;
use biscotti_core::models::{MeetingProcessingStatus, Transcript};
use biscotti_core::{new_channel_id, new_meeting_key, EncryptedAudioWriter, Meeting};
use biscotti_transcription::engine::{TranscribeOptions, Transcriber};
use biscotti_transcription::live::{AudioWindowSource, LiveChannel, LiveWorker};
use biscotti_transcription::models::{ModelStore, WhisperModel};
use biscotti_transcription::prompt::build_initial_prompt;
use biscotti_transcription::transcript::TranscriptLine;
use biscotti_transcription::whisper_engine::WhisperEngine;
use biscotti_transcription::WhisperRuntime;
use chrono::Utc;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};
use uuid::Uuid;

use crate::commands::ShellStore;
use crate::transcription::{merge_channel_lines, to_core_segments, EncryptedWindowSource};

/// Event carrying one live transcript line.
pub const LIVE_LINE_EVENT: &str = "transcription://line";
/// How often the live worker looks for new audio.
const LIVE_POLL: std::time::Duration = std::time::Duration::from_millis(700);

/// State of the one possible recording.
#[derive(Default)]
pub struct RecorderState {
    active: Mutex<Option<ActiveRecording>>,
    /// Incremented on every start so stale watcher threads exit.
    generation: AtomicU64,
}

struct ActiveRecording {
    recorder: DualChannelRecorder,
    meeting_id: Uuid,
    live: Option<LiveHandle>,
}

/// The background live-transcription thread.
struct LiveHandle {
    stop: Arc<AtomicBool>,
    lines: Arc<Mutex<Vec<TranscriptLine>>>,
    join: JoinHandle<()>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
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
    /// `waiting`, `monitoring`, `counting-down`, `kept` or `expired`.
    pub auto_stop_state: String,
    /// Seconds left in the auto-stop countdown, when counting down.
    pub auto_stop_remaining_seconds: Option<u64>,
    /// Windows echo-cancellation status, when the microphone asked for it.
    pub echo_cancellation: Option<String>,
    /// Lines produced by live transcription so far.
    pub live_lines: usize,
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

/// One live line sent to the UI (the transcript type has no serde derive).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct LiveLineDto {
    speaker: String,
    text: String,
    start_seconds: f64,
    end_seconds: f64,
}

impl From<&TranscriptLine> for LiveLineDto {
    fn from(line: &TranscriptLine) -> Self {
        Self {
            speaker: line.speaker.clone(),
            text: line.text.clone(),
            start_seconds: line.start_seconds,
            end_seconds: line.end_seconds,
        }
    }
}

fn spawn_live(
    app: AppHandle,
    dir: PathBuf,
    model_path: PathBuf,
    runtime: WhisperRuntime,
    options: TranscribeOptions,
) -> LiveHandle {
    let stop = Arc::new(AtomicBool::new(false));
    let lines: Arc<Mutex<Vec<TranscriptLine>>> = Arc::new(Mutex::new(Vec::new()));
    let thread_stop = stop.clone();
    let thread_lines = lines.clone();
    let join = std::thread::Builder::new()
        .name("biscotti-live".to_string())
        .spawn(move || {
            if let Err(error) = run_live(
                &app,
                &dir,
                &model_path,
                runtime,
                options,
                &thread_stop,
                &thread_lines,
            ) {
                eprintln!("Biscotti: live transcription stopped: {error}");
            }
        })
        .expect("could not start live transcription");
    LiveHandle { stop, lines, join }
}

/// Transcribes growing encrypted windows until `stop` is set and drained.
fn run_live(
    app: &AppHandle,
    dir: &std::path::Path,
    model_path: &std::path::Path,
    runtime: WhisperRuntime,
    options: TranscribeOptions,
    stop: &AtomicBool,
    lines: &Mutex<Vec<TranscriptLine>>,
) -> Result<(), String> {
    let engine =
        WhisperEngine::load_with_runtime(model_path, runtime).map_err(|error| error.to_string())?;
    let mic = EncryptedWindowSource::open(&dir.join("mic.wav"))?;
    let system = EncryptedWindowSource::open(&dir.join("sys.wav"))?;
    let worker = LiveWorker::new(
        engine,
        LiveChannel::new(mic, "You"),
        LiveChannel::new(system, "Speaker"),
    )
    .with_options(options);

    drain_live(worker, stop, lines, |line| {
        let _ = app.emit(LIVE_LINE_EVENT, LiveLineDto::from(line));
    })
}

/// The live loop: process windows, collect and report lines, then drain.
fn drain_live<T, S>(
    mut worker: LiveWorker<T, S>,
    stop: &AtomicBool,
    lines: &Mutex<Vec<TranscriptLine>>,
    mut on_line: impl FnMut(&TranscriptLine),
) -> Result<(), String>
where
    T: Transcriber,
    S: AudioWindowSource,
{
    let mut completing = false;
    loop {
        if stop.load(Ordering::Relaxed) && !completing {
            worker.begin_completing();
            completing = true;
        }
        let outcome = worker.process_once().map_err(|error| error.to_string())?;
        for line in &outcome.lines {
            on_line(line);
        }
        for warning in outcome.warnings {
            eprintln!("Biscotti: live transcription: {warning}");
        }
        if !outcome.lines.is_empty() {
            lock(lines).extend(outcome.lines);
        }
        if completing && worker.is_drained().map_err(|error| error.to_string())? {
            return Ok(());
        }
        std::thread::sleep(LIVE_POLL);
    }
}
/// Starts capturing both channels into a new meeting.
#[tauri::command(async)]
pub fn start_recording(
    app: AppHandle,
    recorder: State<RecorderState>,
    shell: State<ShellStore>,
    title: Option<String>,
    process_id: Option<u32>,
) -> Result<RecordingStarted, String> {
    let mut guard = lock(&recorder.active);
    if guard.is_some() {
        return Err("A recording is already running.".to_string());
    }
    let watch_app = app.clone();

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

    // The auto-stop preference applies from the first second of the recording.
    let settings = shell.store.load_settings();
    let request = RecordingRequest {
        auto_stop_enabled: settings.auto_stop_enabled,
        process_id,
        ..RecordingRequest::default()
    };

    let recorder_handle = DualChannelRecorder::start(
        Arc::new(WindowsCaptureEngine::new()),
        request,
        Box::new(EncryptedSink(mic)),
        Box::new(EncryptedSink(system)),
    )
    .map_err(|error| {
        // Do not leave a half-created meeting behind.
        let _ = shell.store.delete(meeting.id);
        format!("Could not start recording: {error}")
    })?;

    // Live transcription is best effort: without a downloaded model the
    // recording still runs and can be transcribed afterwards.
    let model = settings
        .whisper_model_id
        .as_deref()
        .and_then(WhisperModel::by_id)
        .unwrap_or(WhisperModel::LARGE_V3_TURBO);
    let models = ModelStore::app_data_default();
    let live = models.is_downloaded(model).then(|| {
        spawn_live(
            app,
            dir,
            models.model_path(model),
            WhisperRuntime::from_setting(settings.whisper_runtime.as_deref()),
            TranscribeOptions {
                language: None,
                initial_prompt: build_initial_prompt(settings.local_vocabulary.as_deref()),
                ..TranscribeOptions::default()
            },
        )
    });

    *guard = Some(ActiveRecording {
        recorder: recorder_handle,
        meeting_id: meeting.id,
        live,
    });
    let generation = recorder.generation.fetch_add(1, Ordering::SeqCst) + 1;
    drop(guard);
    spawn_auto_stop_watch(watch_app, generation);
    Ok(RecordingStarted {
        meeting_id: meeting.id.to_string(),
        started_utc: meeting.started_utc.to_rfc3339(),
    })
}

/// Current recording counters, or `None` when idle.
#[tauri::command]
pub fn recording_status(recorder: State<RecorderState>) -> Option<RecordingStatusDto> {
    let guard = lock(&recorder.active);
    let active = guard.as_ref()?;
    let status = active.recorder.status();
    let (auto_stop_state, auto_stop_remaining_seconds) = match status.auto_stop {
        AutoStopState::Waiting => ("waiting", None),
        AutoStopState::Monitoring => ("monitoring", None),
        AutoStopState::CountingDown { remaining } => {
            ("counting-down", Some(remaining.as_secs().max(1)))
        }
        AutoStopState::Kept => ("kept", None),
        AutoStopState::Expired => ("expired", None),
    };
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
        auto_stop_state: auto_stop_state.to_string(),
        auto_stop_remaining_seconds,
        echo_cancellation: match status.echo_cancellation {
            EchoCancellation::NotRequested => None,
            other => Some(other.message().to_string()),
        },
        live_lines: active
            .live
            .as_ref()
            .map(|live| lock(&live.lines).len())
            .unwrap_or(0),
    })
}

/// Stops the recording, seals the audio and saves the meeting.
#[tauri::command(async)]
pub fn stop_recording(
    recorder: State<RecorderState>,
    shell: State<ShellStore>,
) -> Result<RecordingStopped, String> {
    stop_active(&recorder, &shell)
}

/// Stops and saves whatever recording is active.
fn stop_active(recorder: &RecorderState, shell: &ShellStore) -> Result<RecordingStopped, String> {
    let active = lock(&recorder.active)
        .take()
        .ok_or_else(|| "No recording is running.".to_string())?;
    let ActiveRecording {
        recorder: recorder_handle,
        meeting_id,
        live,
    } = active;

    // Let the live worker drain the final windows, then seal the files.
    let live_lines = match live {
        Some(live) => {
            live.stop.store(true, Ordering::Relaxed);
            let _ = live.join.join();
            let lines = lock(&live.lines).clone();
            lines
        }
        None => Vec::new(),
    };
    let summary = recorder_handle.stop();

    let mut meeting = shell
        .store
        .load(meeting_id)
        .map_err(|error| error.to_string())?;
    meeting.ended_utc = Some(Utc::now());
    meeting.processing_status = MeetingProcessingStatus::TranscriptionPending;
    if meeting.transcript.is_empty() && !live_lines.is_empty() {
        meeting.transcript = Transcript(to_core_segments(merge_channel_lines(live_lines)));
    }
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

    Ok(RecordingStopped {
        meeting_id: meeting_id.to_string(),
        elapsed_seconds: summary.elapsed.as_secs_f64(),
        mic_bytes: summary.microphone.bytes,
        system_bytes: summary.loopback.bytes,
        silence_warnings: summary.silence_warnings,
    })
}

/// Watches the auto-stop countdown and finishes the recording when it expires.
fn spawn_auto_stop_watch(app: AppHandle, generation: u64) {
    let spawned = std::thread::Builder::new()
        .name("biscotti-auto-stop".to_string())
        .spawn(move || {
            let mut revealed = false;
            loop {
                std::thread::sleep(std::time::Duration::from_millis(500));
                let recorder = app.state::<RecorderState>();
                if recorder.generation.load(Ordering::SeqCst) != generation {
                    break;
                }
                let state = {
                    let guard = lock(&recorder.active);
                    let Some(active) = guard.as_ref() else {
                        break;
                    };
                    active.recorder.status().auto_stop
                };
                match state {
                    AutoStopState::CountingDown { remaining } => {
                        if !revealed {
                            revealed = true;
                            crate::integration::show_main(&app);
                        }
                        crate::integration::set_auto_stop_notice(
                            &app,
                            Some(remaining.as_secs().max(1)),
                        );
                    }
                    AutoStopState::Expired => {
                        crate::integration::set_auto_stop_notice(&app, None);
                        if let Err(error) = finish_expired(&app) {
                            eprintln!("Biscotti: auto-stop could not finish: {error}");
                        }
                        break;
                    }
                    _ => {
                        revealed = false;
                        crate::integration::set_auto_stop_notice(&app, None);
                    }
                }
            }
        });
    if let Err(error) = spawned {
        eprintln!("Biscotti: auto-stop watcher could not start: {error}");
    }
}

/// Stops the recording the countdown expired on and tells the frontend.
fn finish_expired(app: &AppHandle) -> Result<(), String> {
    let recorder = app.state::<RecorderState>();
    let shell = app.state::<ShellStore>();
    let stopped = stop_active(&recorder, &shell)?;
    let _ = app.emit(crate::integration::STOPPED_EVENT, stopped);
    crate::integration::set_recording_state(
        app.clone(),
        app.state::<crate::integration::IntegrationState>(),
        false,
        false,
    )
}

/// Disables the auto-stop countdown for the rest of this recording.
#[tauri::command]
pub fn keep_recording(recorder: State<RecorderState>) -> bool {
    let guard = lock(&recorder.active);
    match guard.as_ref() {
        Some(active) => {
            active.recorder.keep_recording();
            true
        }
        None => false,
    }
}

/// Applies the auto-stop preference to a running recording.
#[tauri::command]
pub fn set_auto_stop_enabled(recorder: State<RecorderState>, enabled: bool) {
    if let Some(active) = lock(&recorder.active).as_ref() {
        active.recorder.set_auto_stop_enabled(enabled);
    }
}

/// Tray action: keep the active recording going past the countdown.
pub fn keep_recording_from_tray(app: &AppHandle) {
    let recorder = app.state::<RecorderState>();
    let kept = {
        let guard = lock(&recorder.active);
        match guard.as_ref() {
            Some(active) => {
                active.recorder.keep_recording();
                true
            }
            None => false,
        }
    };
    if kept {
        crate::integration::set_auto_stop_notice(app, None);
    }
}

/// Registers the recorder state.
pub fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    app.manage(RecorderState::default());
    Ok(())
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

    #[test]
    fn a_growing_encrypted_channel_is_windowed_for_live_transcription() {
        use biscotti_transcription::engine::FakeTranscriber;
        use biscotti_transcription::live::PcmWindowSource;
        use biscotti_transcription::wav::BYTES_PER_SECOND;

        let stop = AtomicBool::new(true); // drain immediately
        let lines = Mutex::new(Vec::new());
        let worker = LiveWorker::new(
            FakeTranscriber::new(),
            LiveChannel::new(
                PcmWindowSource::new(vec![0u8; BYTES_PER_SECOND as usize]),
                "You",
            ),
            LiveChannel::new(PcmWindowSource::new(Vec::new()), "Speaker"),
        )
        .with_window_seconds(1);
        let mut emitted = 0;
        drain_live(worker, &stop, &lines, |_| emitted += 1).unwrap();
        assert_eq!(lines.lock().unwrap().len(), 1);
        assert_eq!(emitted, 1);
    }

    #[test]
    fn stopping_with_no_audio_collects_nothing() {
        let stop = AtomicBool::new(true);
        let lines = Mutex::new(Vec::new());
        let worker = LiveWorker::new(
            biscotti_transcription::engine::FakeTranscriber::new(),
            LiveChannel::new(
                biscotti_transcription::live::PcmWindowSource::new(Vec::new()),
                "You",
            ),
            LiveChannel::new(
                biscotti_transcription::live::PcmWindowSource::new(Vec::new()),
                "Speaker",
            ),
        );
        drain_live(worker, &stop, &lines, |_| {}).unwrap();
        assert!(lines.lock().unwrap().is_empty());
    }
}
