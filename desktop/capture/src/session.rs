//! Dual-channel recording session: microphone and system loopback in parallel.
//!
//! The session mirrors `DualChannelRecorder.cs`:
//!
//! * both devices are resolved and opened before any audio is accepted; a
//!   failed loopback stops the microphone stream again (transactional start);
//! * each channel has its own capture thread, resampler, sink and statistics;
//! * the loopback channel warns after a configurable silence interval;
//! * a watcher thread polls the device list and reports losses without ever
//!   switching devices mid-recording.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::auto_stop::{AutoStopController, AutoStopState};
use crate::devices::{
    self, CaptureKind, DeviceChangeTracker, DeviceSelection, DeviceSnapshot, DeviceWarning,
    ResolvedDevices,
};
use crate::echo::EchoCancellation;
use crate::engine::{CaptureEngine, CaptureStream, ChannelRequest, DEFAULT_BUFFER_DURATION};
use crate::error::{CaptureError, Result};
use crate::monitor::{ChannelMonitor, SilenceMonitor, SILENCE_TIMEOUT};
use crate::resample::AntiAliasResampler;
use crate::wav_writer::Sink;

/// Default blocking read timeout for a capture channel.
pub const DEFAULT_READ_TIMEOUT: Duration = Duration::from_millis(100);

/// Default device-change polling interval, matching the .NET recorder.
pub const DEFAULT_WATCH_INTERVAL: Duration = Duration::from_secs(1);

/// Longest gap filled with silence in one block before the rest is only
/// counted. Keeps a stalled consumer from writing minutes of silence.
const MAX_GAP_FILL_FRAMES: u64 = 16_000 * 5;

/// What to record and how patient to be about silence.
#[derive(Debug, Clone)]
pub struct RecordingRequest {
    /// Microphone selection.
    pub microphone: DeviceSelection,
    /// Output selection for loopback.
    pub output: DeviceSelection,
    /// Loopback silence warning interval.
    pub silence_timeout: Duration,
    /// How long a channel blocks waiting for samples.
    pub read_timeout: Duration,
    /// WASAPI shared-mode buffer duration.
    pub buffer_duration: Duration,
    /// How often the device list is polled while recording.
    pub watch_interval: Duration,
    /// Whether the silence auto-stop heuristic is on for this recording.
    pub auto_stop_enabled: bool,
    /// Quiet period before the auto-stop countdown starts.
    pub auto_stop_timeout: Duration,
    /// Length of the auto-stop countdown.
    pub auto_stop_countdown: Duration,
    /// Capture only this process's audio tree instead of the whole output.
    pub process_id: Option<u32>,
}

impl Default for RecordingRequest {
    fn default() -> Self {
        Self {
            microphone: DeviceSelection::Default,
            output: DeviceSelection::Default,
            silence_timeout: SILENCE_TIMEOUT,
            read_timeout: DEFAULT_READ_TIMEOUT,
            buffer_duration: DEFAULT_BUFFER_DURATION,
            watch_interval: DEFAULT_WATCH_INTERVAL,
            auto_stop_enabled: true,
            auto_stop_timeout: crate::auto_stop::AUTO_STOP_SILENCE,
            auto_stop_countdown: crate::auto_stop::AUTO_STOP_COUNTDOWN,
            process_id: None,
        }
    }
}

/// Live statistics for one channel.
#[derive(Debug, Clone, PartialEq)]
pub struct ChannelStatus {
    /// Bytes of 16-bit PCM written.
    pub bytes: u64,
    /// 16 kHz frames written.
    pub frames: u64,
    /// RMS of the most recent input block.
    pub rms: f32,
    /// Highest absolute sample seen.
    pub peak: f32,
    /// Input frames dropped because the consumer fell behind.
    pub gap_frames: u64,
    /// Offset of the first captured frame from the session start.
    pub first_frame_offset: Option<Duration>,
    /// True while the capture thread is alive.
    pub running: bool,
    /// Why the channel stopped, when it stopped early.
    pub error: Option<String>,
}

/// Live view of a recording.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordingStatus {
    /// Time since both streams were opened.
    pub elapsed: Duration,
    /// Microphone channel.
    pub microphone: ChannelStatus,
    /// System loopback channel.
    pub loopback: ChannelStatus,
    /// True while loopback has been quiet past the warning interval.
    pub silence_warning_active: bool,
    /// How many silence warnings this recording raised.
    pub silence_warnings: u32,
    /// Device changes seen since the recording started.
    pub device_warnings: Vec<DeviceWarning>,
    /// Devices the recording is actually using.
    pub devices: ResolvedDevices,
    /// Auto-stop countdown state for the system-audio channel.
    pub auto_stop: AutoStopState,
    /// What Windows did for echo cancellation on the microphone.
    pub echo_cancellation: EchoCancellation,
}

/// Final statistics for one channel.
#[derive(Debug, Clone, PartialEq)]
pub struct ChannelSummary {
    /// Bytes of 16-bit PCM written.
    pub bytes: u64,
    /// 16 kHz frames written.
    pub frames: u64,
    /// RMS of the last input block.
    pub rms: f32,
    /// Highest absolute sample seen.
    pub peak: f32,
    /// Input frames dropped because the consumer fell behind.
    pub gap_frames: u64,
    /// Offset of the first captured frame from the session start.
    pub first_frame_offset: Option<Duration>,
    /// Why the channel stopped, when it stopped early.
    pub error: Option<String>,
}

/// Result of [`DualChannelRecorder::stop`].
#[derive(Debug, Clone, PartialEq)]
pub struct RecordingSummary {
    /// Total session duration.
    pub elapsed: Duration,
    /// Microphone channel.
    pub microphone: ChannelSummary,
    /// System loopback channel.
    pub loopback: ChannelSummary,
    /// How many silence warnings this recording raised.
    pub silence_warnings: u32,
    /// Device changes seen since the recording started.
    pub device_warnings: Vec<DeviceWarning>,
    /// Devices the recording used.
    pub devices: ResolvedDevices,
}

impl RecordingSummary {
    /// Difference between the first frame of each channel, when both arrived.
    ///
    /// Useful for measuring start alignment; the recorder does not shift audio
    /// to compensate.
    pub fn start_skew(&self) -> Option<Duration> {
        match (
            self.microphone.first_frame_offset,
            self.loopback.first_frame_offset,
        ) {
            (Some(mic), Some(sys)) => Some(mic.abs_diff(sys)),
            _ => None,
        }
    }
}

struct ChannelShared {
    monitor: ChannelMonitor,
    gap_frames: u64,
    first_frame_at: Option<Instant>,
    running: bool,
    error: Option<String>,
    silence: Option<SilenceMonitor>,
    silence_warning_active: bool,
    silence_warnings: u32,
    recovering_output: bool,
    auto_stop: Option<AutoStopController>,
    echo: EchoCancellation,
}

impl ChannelShared {
    fn new(
        session_start: Instant,
        silence: Option<SilenceMonitor>,
        auto_stop: Option<AutoStopController>,
        echo: EchoCancellation,
    ) -> Self {
        Self {
            monitor: ChannelMonitor::new(session_start),
            gap_frames: 0,
            first_frame_at: None,
            running: true,
            error: None,
            silence,
            silence_warning_active: false,
            silence_warnings: 0,
            recovering_output: false,
            auto_stop,
            echo,
        }
    }

    fn status(&self, session_start: Instant, now: Instant) -> ChannelStatus {
        let snapshot = self.monitor.snapshot(now);
        ChannelStatus {
            bytes: snapshot.bytes,
            frames: snapshot.frames,
            rms: snapshot.rms,
            peak: snapshot.peak,
            gap_frames: self.gap_frames,
            first_frame_offset: self
                .first_frame_at
                .map(|first| first.saturating_duration_since(session_start)),
            running: self.running,
            error: self.error.clone(),
        }
    }

    fn summary(&self, session_start: Instant) -> ChannelSummary {
        let snapshot = self.monitor.snapshot(Instant::now());
        ChannelSummary {
            bytes: snapshot.bytes,
            frames: snapshot.frames,
            rms: snapshot.rms,
            peak: snapshot.peak,
            gap_frames: self.gap_frames,
            first_frame_offset: self
                .first_frame_at
                .map(|first| first.saturating_duration_since(session_start)),
            error: self.error.clone(),
        }
    }
}

struct Worker {
    handle: Option<JoinHandle<()>>,
    shared: Arc<Mutex<ChannelShared>>,
}

impl Worker {
    fn join(&mut self) {
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }

    fn lock(&self) -> MutexGuard<'_, ChannelShared> {
        lock(&self.shared)
    }
}

struct WorkerContext {
    stream: Box<dyn CaptureStream>,
    sink: Box<dyn Sink>,
    resampler: AntiAliasResampler,
    channels: u16,
    kind: CaptureKind,
    shared: Arc<Mutex<ChannelShared>>,
    stop: Arc<AtomicBool>,
    read_timeout: Duration,
    follow_output: Option<FollowOutput>,
}

struct FollowOutput {
    engine: Arc<dyn CaptureEngine>,
    interval: Duration,
    next_check: Instant,
    buffer_duration: Duration,
    warnings: Arc<Mutex<Vec<DeviceWarning>>>,
    pending_gap: Option<Instant>,
    failed_at: Option<Instant>,
}

/// Runs a microphone and a loopback channel for one recording.
pub struct DualChannelRecorder {
    session_start: Instant,
    stop: Arc<AtomicBool>,
    microphone: Worker,
    loopback: Worker,
    watcher: Option<JoinHandle<()>>,
    device_warnings: Arc<Mutex<Vec<DeviceWarning>>>,
    devices: ResolvedDevices,
    shut_down: bool,
}

impl DualChannelRecorder {
    /// Resolves devices, opens both streams and starts recording.
    ///
    /// Nothing is accepted from the microphone until the loopback stream has
    /// also opened, so a failed start never leaves half a meeting on disk.
    pub fn start(
        engine: Arc<dyn CaptureEngine>,
        request: RecordingRequest,
        microphone_sink: Box<dyn Sink>,
        loopback_sink: Box<dyn Sink>,
    ) -> Result<Self> {
        let snapshot = engine.enumerate()?;
        let devices = devices::resolve_for_recording(
            &request.microphone,
            &request.output,
            &snapshot,
        )?;

        let session_start = Instant::now();
        let microphone_request = ChannelRequest {
            buffer_duration: request.buffer_duration,
            ..ChannelRequest::new(
                CaptureKind::Microphone,
                DeviceSelection::endpoint(devices.microphone.endpoint_id.clone()),
            )
            .with_reference(devices.output.endpoint_id.clone())
        };
        let loopback_request = ChannelRequest {
            process_id: request.process_id,
            buffer_duration: request.buffer_duration,
            ..ChannelRequest::new(
                CaptureKind::Loopback,
                DeviceSelection::endpoint(devices.output.endpoint_id.clone()),
            )
        };

        let mut microphone_stream = engine.open(&microphone_request)?;
        let mut startup_warnings = Vec::new();
        let loopback_stream = match engine.open(&loopback_request) {
            Ok(stream) => stream,
            Err(_error) if request.process_id.is_some() => {
                // Per-app capture failed: keep recording the whole output and
                // say so in the status.
                startup_warnings.push(DeviceWarning::ProcessLoopbackFallback);
                let fallback = ChannelRequest {
                    process_id: None,
                    ..loopback_request
                };
                match engine.open(&fallback) {
                    Ok(stream) => stream,
                    Err(fallback_error) => {
                        microphone_stream.stop();
                        return Err(fallback_error);
                    }
                }
            }
            Err(error) => {
                microphone_stream.stop();
                return Err(error);
            }
        };

        let microphone_format = microphone_stream.format();
        let loopback_format = loopback_stream.format();
        if !microphone_format.is_supported() || !loopback_format.is_supported() {
            microphone_stream.stop();
            return Err(CaptureError::UnsupportedFormat(format!(
                "microphone {microphone_format:?}, loopback {loopback_format:?}"
            )));
        }
        let microphone_resampler = AntiAliasResampler::new(microphone_format.sample_rate)?;
        let loopback_resampler = AntiAliasResampler::new(loopback_format.sample_rate)?;

        let stop = Arc::new(AtomicBool::new(false));
        let microphone_shared = Arc::new(Mutex::new(ChannelShared::new(
            session_start,
            None,
            None,
            microphone_stream.echo_cancellation(),
        )));
        let mut auto_stop = AutoStopController::new(
            request.auto_stop_timeout,
            request.auto_stop_countdown,
        );
        auto_stop.set_enabled(request.auto_stop_enabled);
        let loopback_shared = Arc::new(Mutex::new(ChannelShared::new(
            session_start,
            Some(SilenceMonitor::new(request.silence_timeout)),
            Some(auto_stop),
            EchoCancellation::NotRequested,
        )));

        let follows_output = request.output == DeviceSelection::Default && request.process_id.is_none();
        let device_warnings = Arc::new(Mutex::new(startup_warnings));
        let microphone = spawn_worker(
            WorkerContext {
                stream: microphone_stream,
                sink: microphone_sink,
                resampler: microphone_resampler,
                channels: microphone_format.channels,
                kind: CaptureKind::Microphone,
                shared: Arc::clone(&microphone_shared),
                stop: Arc::clone(&stop),
                read_timeout: request.read_timeout,
                follow_output: None,
            },
            Arc::clone(&microphone_shared),
        )?;
        let loopback = spawn_worker(
            WorkerContext {
                stream: loopback_stream,
                sink: loopback_sink,
                resampler: loopback_resampler,
                channels: loopback_format.channels,
                kind: CaptureKind::Loopback,
                shared: Arc::clone(&loopback_shared),
                stop: Arc::clone(&stop),
                read_timeout: request.read_timeout,
                follow_output: follows_output.then(|| FollowOutput {
                    engine: Arc::clone(&engine),
                    warnings: Arc::clone(&device_warnings),
                    interval: request.watch_interval.max(Duration::from_millis(10)),
                    next_check: Instant::now(),
                    buffer_duration: request.buffer_duration,
                    pending_gap: None,
                    failed_at: None,
                }),
            },
            Arc::clone(&loopback_shared),
        )?;

        let tracker = DeviceChangeTracker::new(&devices, &request.output, &snapshot);
        let watcher = spawn_watcher(
            engine,
            tracker,
            Arc::clone(&device_warnings),
            Arc::clone(&stop),
            request.watch_interval,
            follows_output,
        )?;

        Ok(Self {
            session_start,
            stop,
            microphone,
            loopback,
            watcher: Some(watcher),
            device_warnings,
            devices,
            shut_down: false,
        })
    }

    /// Devices this recording is using.
    pub fn devices(&self) -> &ResolvedDevices {
        &self.devices
    }

    /// Current statistics; cheap enough to poll once a second.
    pub fn status(&self) -> RecordingStatus {
        let now = Instant::now();
        let microphone = self.microphone.lock();
        let loopback = self.loopback.lock();
        RecordingStatus {
            elapsed: now.saturating_duration_since(self.session_start),
            microphone: microphone.status(self.session_start, now),
            loopback: loopback.status(self.session_start, now),
            silence_warning_active: loopback.silence_warning_active,
            silence_warnings: loopback.silence_warnings,
            device_warnings: self
                .device_warnings
                .lock()
                .expect("device warnings poisoned")
                .clone(),
            devices: self.devices.clone(),
            auto_stop: if loopback.recovering_output {
                AutoStopState::Waiting
            } else {
                loopback
                    .auto_stop
                    .as_ref()
                    .map(|auto_stop| auto_stop.state(now))
                    .unwrap_or(AutoStopState::Waiting)
            },
            echo_cancellation: microphone.echo,
        }
    }

    /// Disables the auto-stop countdown for the rest of this recording.
    pub fn keep_recording(&self) {
        if let Some(auto_stop) = self.loopback.lock().auto_stop.as_mut() {
            auto_stop.keep_recording();
        }
    }

    /// Applies the auto-stop preference to the running recording.
    pub fn set_auto_stop_enabled(&self, enabled: bool) {
        if let Some(auto_stop) = self.loopback.lock().auto_stop.as_mut() {
            auto_stop.set_enabled(enabled);
        }
    }

    /// Stops both channels, finalises the sinks and returns the summary.
    pub fn stop(mut self) -> RecordingSummary {
        self.shutdown();
        let elapsed = self.session_start.elapsed();
        let microphone = self.microphone.lock().summary(self.session_start);
        let loopback = self.loopback.lock().summary(self.session_start);
        let silence_warnings = self.loopback.lock().silence_warnings;
        RecordingSummary {
            elapsed,
            microphone,
            loopback,
            silence_warnings,
            device_warnings: self
                .device_warnings
                .lock()
                .expect("device warnings poisoned")
                .clone(),
            devices: self.devices.clone(),
        }
    }

    fn shutdown(&mut self) {
        if self.shut_down {
            return;
        }
        self.shut_down = true;
        self.stop.store(true, Ordering::SeqCst);
        self.microphone.join();
        self.loopback.join();
        if let Some(watcher) = self.watcher.take() {
            let _ = watcher.join();
        }
    }
}

impl Drop for DualChannelRecorder {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn spawn_worker(
    context: WorkerContext,
    shared: Arc<Mutex<ChannelShared>>,
) -> Result<Worker> {
    let name = format!("biscotti-{}", context.kind.label());
    let handle = thread::Builder::new()
        .name(name)
        .spawn(move || run_worker(context))?;
    Ok(Worker {
        handle: Some(handle),
        shared,
    })
}

fn run_worker(mut context: WorkerContext) {
    let mut raw = vec![0.0_f32; 16_384];
    loop {
        if context.stop.load(Ordering::Relaxed) {
            break;
        }
        follow_default_output(&mut context);
        if context.follow_output.as_ref().is_some_and(|follow| follow.failed_at.is_some()) {
            thread::sleep(Duration::from_millis(10));
            continue;
        }
        match context.stream.read(&mut raw, context.read_timeout) {
            Ok(0) => continue,
            Ok(count) => {
                if let Err(error) = process_block(&mut context, &raw[..count]) {
                    record_error(&context.shared, error.to_string());
                    break;
                }
            }
            Err(error) => {
                if let Some(follow) = context.follow_output.as_mut() {
                    let now = Instant::now();
                    follow.failed_at = Some(now);
                    follow.next_check = now;
                    lock(&context.shared).recovering_output = true;
                    remember_warning(&follow.warnings, DeviceWarning::DefaultOutputInterrupted);
                } else {
                    record_error(&context.shared, error.to_string());
                    break;
                }
            }
        }
    }
    context.stream.stop();
    if let Err(error) = context.sink.finish() {
        record_error(&context.shared, error.to_string());
    }
    lock(&context.shared).running = false;
}

fn follow_default_output(context: &mut WorkerContext) {
    let Some(follow) = context.follow_output.as_mut() else {
        return;
    };
    let now = Instant::now();
    if now < follow.next_check {
        return;
    }
    follow.next_check = now + follow.interval;
    let Ok(snapshot) = follow.engine.enumerate() else {
        return;
    };
    let Some(output) = devices::resolve_output(&DeviceSelection::Default, &snapshot) else {
        return;
    };
    if output.endpoint_id == context.stream.device_id() && follow.failed_at.is_none() {
        return;
    }
    let request = ChannelRequest {
        buffer_duration: follow.buffer_duration,
        ..ChannelRequest::new(
            CaptureKind::Loopback,
            DeviceSelection::endpoint(output.endpoint_id.clone()),
        )
    };
    // Keep the original stream and the encrypted sink until a replacement opens.
    remember_warning(&follow.warnings, DeviceWarning::DefaultOutputInterrupted);
    let Ok(mut next) = follow.engine.open(&request) else {
        return;
    };
    let format = next.format();
    let Ok(resampler) = AntiAliasResampler::new(format.sample_rate) else {
        next.stop();
        return;
    };
    if !format.is_supported() || context.stop.load(Ordering::Relaxed) {
        next.stop();
        return;
    }
    context.stream.stop();
    context.stream = next;
    context.channels = format.channels;
    context.resampler = resampler;
    follow.pending_gap.get_or_insert(follow.failed_at.take().unwrap_or(now));
    lock(&context.shared).recovering_output = true;
}

fn remember_warning(warnings: &Mutex<Vec<DeviceWarning>>, warning: DeviceWarning) {
    let mut warnings = lock(warnings);
    if !warnings.contains(&warning) {
        warnings.push(warning);
    }
}

fn process_block(context: &mut WorkerContext, samples: &[f32]) -> Result<()> {
    let channels = context.channels;
    let frame_count = samples.len() / usize::from(channels);
    if frame_count == 0 {
        return Ok(());
    }
    let now = Instant::now();
    if let Some(start) = context
        .follow_output
        .as_mut()
        .and_then(|follow| follow.pending_gap.take())
    {
        let gap = (now.saturating_duration_since(start).as_secs_f64() * 16_000.0) as u64;
        if gap > 0 {
            write_gap_fill(context, gap)?;
        }
        {
            let mut shared = lock(&context.shared);
            if let Some(auto_stop) = shared.auto_stop.as_mut() {
                if auto_stop.is_enabled() {
                    auto_stop.set_enabled(false);
                    auto_stop.set_enabled(true);
                }
            }
            shared.recovering_output = false;
        }
        if let Some(follow) = context.follow_output.as_ref() {
            remember_warning(&follow.warnings, DeviceWarning::DefaultOutputResumed);
        }
    }
    let gap = context.stream.take_gap_frames();
    if gap > 0 {
        write_gap_fill(context, gap)?;
    }

    let pcm = {
        let mut shared = lock(&context.shared);
        shared.monitor.observe_input(samples, channels);
        let mut meaningful = false;
        if let Some(silence) = shared.silence.as_mut() {
            meaningful = silence.observe_f32(samples, channels, now);
            if silence.has_timed_out(now) {
                if !shared.silence_warning_active {
                    shared.silence_warning_active = true;
                    shared.silence_warnings += 1;
                }
            } else {
                shared.silence_warning_active = false;
            }
        }
        if let Some(auto_stop) = shared.auto_stop.as_mut() {
            auto_stop.observe(meaningful, now);
        }
        if shared.first_frame_at.is_none() {
            shared.first_frame_at = Some(now);
        }
        context.resampler.process_f32(samples, channels)
    };

    if !pcm.is_empty() {
        context.sink.write(&pcm)?;
        lock(&context.shared).monitor.add_output(pcm.len() as u64);
    }
    Ok(())
}

fn write_gap_fill(context: &mut WorkerContext, gap_frames: u64) -> Result<()> {
    let filled = gap_frames.min(MAX_GAP_FILL_FRAMES);
    let silence = [0_i16; 1_600];
    let mut remaining = filled;
    while remaining > 0 {
        let take = remaining.min(silence.len() as u64) as usize;
        context.sink.write(&silence[..take])?;
        remaining -= take as u64;
    }
    let mut shared = lock(&context.shared);
    shared.gap_frames = shared.gap_frames.saturating_add(gap_frames);
    shared.monitor.add_gap(filled);
    Ok(())
}

fn spawn_watcher(
    engine: Arc<dyn CaptureEngine>,
    mut tracker: DeviceChangeTracker,
    warnings: Arc<Mutex<Vec<DeviceWarning>>>,
    stop: Arc<AtomicBool>,
    interval: Duration,
    follows_output: bool,
) -> Result<JoinHandle<()>> {
    let interval = interval.max(Duration::from_millis(1));
    let handle = thread::Builder::new()
        .name("biscotti-device-watch".to_string())
        .spawn(move || {
            let slice = Duration::from_millis(100).min(interval);
            loop {
                let mut waited = Duration::ZERO;
                while waited < interval {
                    if stop.load(Ordering::Relaxed) {
                        return;
                    }
                    let step = slice.min(interval - waited);
                    thread::sleep(step);
                    waited += step;
                }
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                let mut found = Vec::new();
                match engine.enumerate() {
                    Ok(snapshot) => found.extend(tracker.observe(&snapshot)),
                    Err(_) => tracker.observe_failure(&mut found),
                }
                if follows_output {
                    found.retain(|warning| *warning != DeviceWarning::DefaultOutputChanged);
                }
                if !found.is_empty() {
                    warnings
                        .lock()
                        .expect("device warnings poisoned")
                        .extend(found);
                }
            }
        })?;
    Ok(handle)
}

fn record_error(shared: &Arc<Mutex<ChannelShared>>, message: String) {
    let mut shared = lock(shared);
    if shared.error.is_none() {
        shared.error = Some(message);
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().expect("capture state poisoned")
}

/// Snapshot of the devices a session would use, without opening anything.
pub fn resolve_devices(
    request: &RecordingRequest,
    snapshot: &DeviceSnapshot,
) -> Result<ResolvedDevices> {
    devices::resolve_for_recording(&request.microphone, &request.output, snapshot)
}

#[cfg(test)]
mod tests {
    use std::io;

    use super::*;
    use crate::devices::{MicrophoneDevice, OutputDevice};
    use crate::engine::FakeEngine;

    fn snapshot() -> DeviceSnapshot {
        DeviceSnapshot {
            microphones: vec![MicrophoneDevice {
                endpoint_id: "mic".to_string(),
                name: "Mic".to_string(),
            }],
            outputs: vec![OutputDevice {
                endpoint_id: "out".to_string(),
                name: "Speakers".to_string(),
            }],
            default_microphone: Some("mic".to_string()),
            default_output: Some("out".to_string()),
        }
    }

    struct CollectSink {
        samples: Arc<Mutex<Vec<i16>>>,
        finished: Arc<AtomicBool>,
    }

    impl CollectSink {
        fn new() -> (Self, Arc<Mutex<Vec<i16>>>, Arc<AtomicBool>) {
            let samples = Arc::new(Mutex::new(Vec::new()));
            let finished = Arc::new(AtomicBool::new(false));
            (
                Self {
                    samples: Arc::clone(&samples),
                    finished: Arc::clone(&finished),
                },
                samples,
                finished,
            )
        }
    }

    impl Sink for CollectSink {
        fn write(&mut self, pcm: &[i16]) -> io::Result<()> {
            self.samples
                .lock()
                .expect("sink poisoned")
                .extend_from_slice(pcm);
            Ok(())
        }

        fn finish(&mut self) -> io::Result<()> {
            self.finished.store(true, Ordering::SeqCst);
            Ok(())
        }
    }

    fn stereo(frames: usize, amplitude: f32) -> Vec<f32> {
        vec![amplitude; frames * 2]
    }

    fn wait_for(mut condition: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if condition() {
                return;
            }
            thread::sleep(Duration::from_millis(5));
        }
        panic!("condition not met within two seconds");
    }

    fn fast_request() -> RecordingRequest {
        RecordingRequest {
            read_timeout: Duration::from_millis(5),
            watch_interval: Duration::from_secs(60),
            ..RecordingRequest::default()
        }
    }

    #[test]
    fn records_both_channels_and_resamples_to_sixteen_khz() {
        let engine = FakeEngine::new(snapshot());
        engine.feed_microphone(&stereo(4_800, 0.5));
        engine.feed_loopback(&stereo(4_800, 0.25));
        let (mic_sink, mic_samples, mic_finished) = CollectSink::new();
        let (sys_sink, sys_samples, sys_finished) = CollectSink::new();

        let recorder = DualChannelRecorder::start(
            engine.clone(),
            fast_request(),
            Box::new(mic_sink),
            Box::new(sys_sink),
        )
        .unwrap();
        wait_for(|| {
            let status = recorder.status();
            status.microphone.frames == 1_600 && status.loopback.frames == 1_600
        });
        let summary = recorder.stop();

        assert_eq!(summary.microphone.frames, 1_600);
        assert_eq!(summary.microphone.bytes, 3_200);
        assert_eq!(summary.loopback.frames, 1_600);
        assert_eq!(summary.microphone.error, None);
        assert_eq!(summary.loopback.error, None);
        assert!(summary.microphone.first_frame_offset.is_some());
        assert!(summary.loopback.first_frame_offset.is_some());
        assert!(summary.start_skew().is_some());
        assert_eq!(mic_samples.lock().unwrap().len(), 1_600);
        assert_eq!(sys_samples.lock().unwrap().len(), 1_600);
        assert!(mic_finished.load(Ordering::SeqCst));
        assert!(sys_finished.load(Ordering::SeqCst));
        assert_eq!(summary.devices.microphone.endpoint_id, "mic");
        assert_eq!(summary.devices.output.endpoint_id, "out");
        assert_eq!(engine.opened_requests().len(), 2);
    }

    #[test]
    fn auto_stop_counts_down_after_loopback_silence_and_keep_recording_disables_it() {
        let engine = FakeEngine::new(snapshot());
        engine.feed_loopback(&stereo(4_800, 0.5));
        let (mic_sink, _, _) = CollectSink::new();
        let (sys_sink, _, _) = CollectSink::new();
        let request = RecordingRequest {
            auto_stop_timeout: Duration::from_millis(80),
            auto_stop_countdown: Duration::from_millis(80),
            ..fast_request()
        };
        let recorder = DualChannelRecorder::start(
            engine,
            request,
            Box::new(mic_sink),
            Box::new(sys_sink),
        )
        .unwrap();
        wait_for(|| {
            matches!(
                recorder.status().auto_stop,
                AutoStopState::CountingDown { .. } | AutoStopState::Expired
            )
        });
        recorder.keep_recording();
        assert_eq!(recorder.status().auto_stop, AutoStopState::Kept);
        recorder.stop();
    }

    /// Fails the first process-loopback open, then delegates to the fake.
    struct ProcessFailEngine {
        inner: Arc<FakeEngine>,
        failed: AtomicBool,
    }

    impl CaptureEngine for ProcessFailEngine {
        fn enumerate(&self) -> Result<DeviceSnapshot> {
            self.inner.enumerate()
        }

        fn open(&self, request: &ChannelRequest) -> Result<Box<dyn CaptureStream>> {
            if request.process_id.is_some() && !self.failed.swap(true, Ordering::SeqCst) {
                return Err(CaptureError::DeviceUnavailable("no app audio".into()));
            }
            self.inner.open(request)
        }
    }

    #[test]
    fn a_failed_process_loopback_falls_back_to_device_capture_with_a_warning() {
        let engine = FakeEngine::new(snapshot());
        engine.feed_microphone(&stereo(4_800, 0.5));
        engine.feed_loopback(&stereo(4_800, 0.25));
        let wrapped = Arc::new(ProcessFailEngine {
            inner: engine.clone(),
            failed: AtomicBool::new(false),
        });
        let (mic_sink, _, _) = CollectSink::new();
        let (sys_sink, _, _) = CollectSink::new();
        let request = RecordingRequest {
            process_id: Some(42),
            ..fast_request()
        };
        let recorder = DualChannelRecorder::start(
            wrapped,
            request,
            Box::new(mic_sink),
            Box::new(sys_sink),
        )
        .unwrap();
        wait_for(|| recorder.status().loopback.frames > 0);
        assert!(recorder
            .status()
            .device_warnings
            .contains(&DeviceWarning::ProcessLoopbackFallback));
        assert!(engine
            .opened_requests()
            .iter()
            .all(|opened| opened.process_id.is_none()));
        recorder.stop();
    }

    #[test]
    fn missing_output_fails_before_any_stream_opens() {
        let engine = FakeEngine::new(snapshot());
        let (mic_sink, _, _) = CollectSink::new();
        let (sys_sink, _, _) = CollectSink::new();
        let request = RecordingRequest {
            output: DeviceSelection::endpoint("gone"),
            ..fast_request()
        };
        let result = DualChannelRecorder::start(
            engine.clone(),
            request,
            Box::new(mic_sink),
            Box::new(sys_sink),
        );
        assert!(matches!(
            result,
            Err(CaptureError::DeviceUnavailable(_))
        ));
        assert!(engine.opened_requests().is_empty());
    }

    #[test]
    fn failed_loopback_stops_the_microphone_stream() {
        let engine = FakeEngine::new(snapshot());
        engine.fail_loopback(true);
        let (mic_sink, _, _) = CollectSink::new();
        let (sys_sink, _, _) = CollectSink::new();
        let result = DualChannelRecorder::start(
            engine.clone(),
            fast_request(),
            Box::new(mic_sink),
            Box::new(sys_sink),
        );
        assert!(result.is_err());
        assert_eq!(engine.opened_requests().len(), 2);
    }

    #[test]
    fn loopback_silence_raises_one_warning_per_quiet_stretch() {
        let engine = FakeEngine::new(snapshot());
        engine.feed_loopback(&stereo(480, 0.5));
        let (mic_sink, _, _) = CollectSink::new();
        let (sys_sink, _, _) = CollectSink::new();
        let request = RecordingRequest {
            silence_timeout: Duration::from_millis(20),
            ..fast_request()
        };
        let recorder = DualChannelRecorder::start(
            engine.clone(),
            request,
            Box::new(mic_sink),
            Box::new(sys_sink),
        )
        .unwrap();
        wait_for(|| recorder.status().loopback.frames == 160);
        thread::sleep(Duration::from_millis(40));
        engine.feed_loopback(&stereo(480, 0.0));
        wait_for(|| recorder.status().loopback.frames == 320);
        let status = recorder.status();
        assert!(status.silence_warning_active);
        assert_eq!(status.silence_warnings, 1);

        engine.feed_loopback(&stereo(480, 0.5));
        wait_for(|| recorder.status().loopback.frames == 480);
        let status = recorder.status();
        assert!(!status.silence_warning_active);

        let summary = recorder.stop();
        assert_eq!(summary.silence_warnings, 1);
    }

    #[test]
    fn default_output_switch_keeps_recording_and_the_same_sink() {
        struct SwitchingEngine {
            old: Arc<FakeEngine>,
            new: Arc<FakeEngine>,
        }

        impl CaptureEngine for SwitchingEngine {
            fn enumerate(&self) -> Result<DeviceSnapshot> {
                self.old.enumerate()
            }

            fn open(&self, request: &ChannelRequest) -> Result<Box<dyn CaptureStream>> {
                if request.device.endpoint_id() == Some("new-out") {
                    self.new.open(request)
                } else {
                    self.old.open(request)
                }
            }
        }

        let engine = Arc::new(SwitchingEngine {
            old: FakeEngine::new(snapshot()),
            new: FakeEngine::new(snapshot()),
        });
        let (mic_sink, _, _) = CollectSink::new();
        let (sys_sink, _, finished) = CollectSink::new();
        let recorder = DualChannelRecorder::start(
            engine.clone(),
            RecordingRequest {
                watch_interval: Duration::from_millis(10),
                ..fast_request()
            },
            Box::new(mic_sink),
            Box::new(sys_sink),
        )
        .unwrap();
        engine.old.feed_loopback(&stereo(480, 0.25));
        wait_for(|| recorder.status().loopback.frames == 160);
        let mut changed = snapshot();
        changed.default_output = Some("new-out".into());
        changed.outputs.push(OutputDevice {
            endpoint_id: "new-out".into(),
            name: "New output".into(),
        });
        engine.old.set_snapshot(changed);
        wait_for(|| engine.new.opened_requests().iter().any(|request| {
            request.kind == CaptureKind::Loopback && request.device.endpoint_id() == Some("new-out")
        }));
        assert!(!finished.load(Ordering::Relaxed));
        engine.new.feed_loopback(&stereo(480, 0.5));
        wait_for(|| {
            recorder
                .status()
                .device_warnings
                .contains(&DeviceWarning::DefaultOutputResumed)
        });
        assert!(recorder.stop().loopback.frames >= 320);
        assert!(finished.load(Ordering::Relaxed));
    }

    #[test]
    fn disconnected_default_retries_same_endpoint_without_finalizing_or_auto_stopping() {
        use std::sync::atomic::AtomicUsize;

        struct RetryEngine {
            original: Arc<FakeEngine>,
            replacement: Arc<FakeEngine>,
            attempts: AtomicUsize,
            reopen: AtomicBool,
        }

        impl CaptureEngine for RetryEngine {
            fn enumerate(&self) -> Result<DeviceSnapshot> {
                self.original.enumerate()
            }

            fn open(&self, request: &ChannelRequest) -> Result<Box<dyn CaptureStream>> {
                if request.kind != CaptureKind::Loopback
                    || self.attempts.fetch_add(1, Ordering::SeqCst) == 0
                {
                    return self.original.open(request);
                }
                if !self.reopen.load(Ordering::SeqCst) {
                    return Err(CaptureError::DeviceUnavailable("test: not ready".into()));
                }
                self.replacement.open(request)
            }
        }

        let engine = Arc::new(RetryEngine {
            original: FakeEngine::new(snapshot()),
            replacement: FakeEngine::new(snapshot()),
            attempts: AtomicUsize::new(0),
            reopen: AtomicBool::new(false),
        });
        let (mic_sink, _, _) = CollectSink::new();
        let (sys_sink, samples, finished) = CollectSink::new();
        let recorder = DualChannelRecorder::start(
            engine.clone(),
            RecordingRequest {
                watch_interval: Duration::from_millis(10),
                auto_stop_timeout: Duration::from_millis(50),
                auto_stop_countdown: Duration::from_millis(50),
                ..fast_request()
            },
            Box::new(mic_sink),
            Box::new(sys_sink),
        )
        .unwrap();

        engine.original.feed_loopback(&stereo(480, 0.25));
        wait_for(|| recorder.status().loopback.frames == 160);
        let original = lock(&samples).clone();
        engine.original.close_streams();
        wait_for(|| engine.attempts.load(Ordering::SeqCst) >= 2);
        thread::sleep(Duration::from_millis(110));
        assert_eq!(recorder.status().auto_stop, AutoStopState::Waiting);
        assert_eq!(*lock(&samples), original);
        assert!(!finished.load(Ordering::Relaxed));

        engine.reopen.store(true, Ordering::SeqCst);
        wait_for(|| {
            engine
                .replacement
                .opened_requests()
                .iter()
                .any(|req| req.device.endpoint_id() == Some("out"))
        });
        engine.replacement.feed_loopback(&stereo(480, 0.5));
        wait_for(|| recorder.status().loopback.frames >= 320);
        assert!(lock(&samples).starts_with(&original));

        engine.reopen.store(false, Ordering::SeqCst);
        let attempts = engine.attempts.load(Ordering::SeqCst);
        engine.replacement.close_streams();
        wait_for(|| engine.attempts.load(Ordering::SeqCst) > attempts);
        let stopping = Instant::now();
        let summary = recorder.stop();
        assert!(stopping.elapsed() < Duration::from_secs(1));
        assert!(finished.load(Ordering::Relaxed));
        assert!(summary.loopback.frames >= 320);
    }

    #[test]
    fn device_loss_is_reported_without_stopping_capture() {
        let engine = FakeEngine::new(snapshot());
        let (mic_sink, _, _) = CollectSink::new();
        let (sys_sink, _, _) = CollectSink::new();
        let request = RecordingRequest {
            watch_interval: Duration::from_millis(10),
            ..fast_request()
        };
        let recorder = DualChannelRecorder::start(
            engine.clone(),
            request,
            Box::new(mic_sink),
            Box::new(sys_sink),
        )
        .unwrap();
        engine.set_snapshot(DeviceSnapshot::default());
        wait_for(|| {
            recorder
                .status()
                .device_warnings
                .contains(&DeviceWarning::OutputLost)
        });
        let summary = recorder.stop();
        assert!(summary.device_warnings.contains(&DeviceWarning::OutputLost));
        assert!(summary.device_warnings.contains(&DeviceWarning::MicrophoneLost));
    }
}
