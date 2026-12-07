//! Per-channel statistics and the loopback silence monitor.
//!
//! Mirrors `LoopbackSilenceMonitor.cs`: the monitor arms on the first
//! meaningful audio block (RMS at or above -40 dBFS) and reports a timeout once
//! that long has passed without further meaningful audio. A channel that is
//! silent from the very start is never "armed", so a meeting that has not
//! started playing anything does not produce a warning.

use std::time::{Duration, Instant};

/// Default silence warning threshold, matching the .NET recorder.
pub const SILENCE_TIMEOUT: Duration = Duration::from_secs(30);

/// RMS at or above this value counts as meaningful audio (-40 dBFS).
pub const SILENCE_RMS_THRESHOLD: f32 = 0.01;

/// RMS of interleaved float frames, averaging channels first.
///
/// Non-finite samples are skipped per channel; returns `None` when no frame has
/// at least one finite channel.
pub fn rms_f32(interleaved: &[f32], channels: u16) -> Option<f32> {
    if channels == 0 {
        return None;
    }
    let channels = usize::from(channels);
    let mut sum_squares = 0.0_f64;
    let mut frames = 0_u64;
    for frame in interleaved.chunks_exact(channels) {
        let mut mono = 0.0_f32;
        let mut finite = 0_u32;
        for sample in frame {
            if sample.is_finite() {
                mono += *sample;
                finite += 1;
            }
        }
        if finite == 0 {
            continue;
        }
        mono /= finite as f32;
        sum_squares += f64::from(mono * mono);
        frames += 1;
    }
    if frames == 0 {
        return None;
    }
    Some((sum_squares / frames as f64).sqrt() as f32)
}

/// RMS of interleaved 16-bit PCM frames, averaging channels first.
pub fn rms_i16(interleaved: &[i16], channels: u16) -> Option<f32> {
    if channels == 0 {
        return None;
    }
    let channels = usize::from(channels);
    let mut sum_squares = 0.0_f64;
    let mut frames = 0_u64;
    for frame in interleaved.chunks_exact(channels) {
        let sum: i64 = frame.iter().map(|sample| i64::from(*sample)).sum();
        let mono = sum as f64 / channels as f64 / 32_768.0;
        sum_squares += mono * mono;
        frames += 1;
    }
    if frames == 0 {
        return None;
    }
    Some((sum_squares / frames as f64).sqrt() as f32)
}

/// Tracks whether a channel has gone quiet for longer than `timeout`.
#[derive(Debug, Clone)]
pub struct SilenceMonitor {
    timeout: Duration,
    last_activity: Option<Instant>,
}

impl Default for SilenceMonitor {
    fn default() -> Self {
        Self::new(SILENCE_TIMEOUT)
    }
}

impl SilenceMonitor {
    /// Creates a monitor with a custom threshold (used by tests and callers
    /// that want a shorter warning interval).
    pub fn new(timeout: Duration) -> Self {
        Self {
            timeout,
            last_activity: None,
        }
    }

    /// The configured silence interval.
    pub fn timeout(&self) -> Duration {
        self.timeout
    }

    /// True once meaningful audio has been seen.
    pub fn is_armed(&self) -> bool {
        self.last_activity.is_some()
    }

    /// When the last meaningful audio block arrived.
    pub fn last_activity(&self) -> Option<Instant> {
        self.last_activity
    }

    /// Observes a float block. Returns true when the block was meaningful.
    pub fn observe_f32(&mut self, interleaved: &[f32], channels: u16, now: Instant) -> bool {
        let meaningful = rms_f32(interleaved, channels)
            .is_some_and(|rms| rms >= SILENCE_RMS_THRESHOLD);
        if meaningful {
            self.last_activity = Some(now);
        }
        meaningful
    }

    /// Observes a 16-bit PCM block. Returns true when the block was meaningful.
    pub fn observe_i16(&mut self, interleaved: &[i16], channels: u16, now: Instant) -> bool {
        let meaningful = rms_i16(interleaved, channels)
            .is_some_and(|rms| rms >= SILENCE_RMS_THRESHOLD);
        if meaningful {
            self.last_activity = Some(now);
        }
        meaningful
    }

    /// True when armed and no meaningful audio arrived for `timeout`.
    pub fn has_timed_out(&self, now: Instant) -> bool {
        self.last_activity
            .is_some_and(|last| now.saturating_duration_since(last) >= self.timeout)
    }

    /// Disarms the monitor, e.g. when a new recording starts.
    pub fn reset(&mut self) {
        self.last_activity = None;
    }
}

/// Running statistics for one channel.
#[derive(Debug, Clone)]
pub struct ChannelMonitor {
    started: Instant,
    bytes: u64,
    frames: u64,
    last_rms: f32,
    peak: f32,
}

/// Point-in-time view of a channel's statistics.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChannelMonitorSnapshot {
    /// Time since the channel started.
    pub elapsed: Duration,
    /// Bytes of 16-bit PCM written.
    pub bytes: u64,
    /// Frames (samples) of 16 kHz PCM written.
    pub frames: u64,
    /// RMS of the most recent input block, normalized to 0..=1.
    pub rms: f32,
    /// Highest absolute sample seen on the channel, normalized to 0..=1.
    pub peak: f32,
}

impl ChannelMonitor {
    /// Starts a monitor whose clock begins at `started`.
    pub fn new(started: Instant) -> Self {
        Self {
            started,
            bytes: 0,
            frames: 0,
            last_rms: 0.0,
            peak: 0.0,
        }
    }

    /// Records a raw device block before downmix/resampling.
    pub fn observe_input(&mut self, interleaved: &[f32], channels: u16) {
        if let Some(rms) = rms_f32(interleaved, channels) {
            self.last_rms = rms;
        }
        for sample in interleaved {
            if sample.is_finite() {
                self.peak = self.peak.max(sample.abs());
            }
        }
    }

    /// Records resampled output samples (16 kHz mono).
    pub fn add_output(&mut self, samples: u64) {
        self.frames += samples;
        self.bytes += samples.saturating_mul(2);
    }

    /// Adds silence frames used for gap fill.
    pub fn add_gap(&mut self, frames: u64) {
        self.add_output(frames);
    }

    /// Bytes of PCM written.
    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    /// 16 kHz frames written.
    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// RMS of the most recent input block.
    pub fn last_rms(&self) -> f32 {
        self.last_rms
    }

    /// Highest absolute sample seen.
    pub fn peak(&self) -> f32 {
        self.peak
    }

    /// Time since the channel started.
    pub fn elapsed(&self, now: Instant) -> Duration {
        now.saturating_duration_since(self.started)
    }

    /// Snapshot for UI/status reporting.
    pub fn snapshot(&self, now: Instant) -> ChannelMonitorSnapshot {
        ChannelMonitorSnapshot {
            elapsed: self.elapsed(now),
            bytes: self.bytes,
            frames: self.frames,
            rms: self.last_rms,
            peak: self.peak,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(base: Instant, millis: u64) -> Instant {
        base + Duration::from_millis(millis)
    }

    #[test]
    fn silent_start_never_arms_the_monitor() {
        let base = Instant::now();
        let mut monitor = SilenceMonitor::new(Duration::from_secs(30));
        assert!(!monitor.observe_f32(&[0.0; 480], 1, base));
        assert!(!monitor.is_armed());
        assert!(!monitor.has_timed_out(at(base, 60_000)));
    }

    #[test]
    fn warns_after_thirty_seconds_of_silence() {
        let base = Instant::now();
        let mut monitor = SilenceMonitor::default();
        assert!(monitor.observe_f32(&[0.5; 480], 1, base));
        assert!(monitor.is_armed());
        assert!(!monitor.has_timed_out(at(base, 29_999)));
        assert!(monitor.has_timed_out(at(base, 30_000)));
    }

    #[test]
    fn new_audio_resets_the_window() {
        let base = Instant::now();
        let mut monitor = SilenceMonitor::new(Duration::from_secs(30));
        monitor.observe_f32(&[0.5; 480], 1, base);
        assert!(monitor.observe_f32(&[0.5; 480], 1, at(base, 20_000)));
        assert!(!monitor.has_timed_out(at(base, 45_000)));
        assert!(monitor.has_timed_out(at(base, 50_000)));
    }

    #[test]
    fn stereo_channels_cancel_below_the_threshold() {
        let base = Instant::now();
        let mut monitor = SilenceMonitor::default();
        // Left +0.02, right -0.02: mono is zero, so this is not meaningful.
        assert!(!monitor.observe_f32(&[0.02, -0.02, 0.02, -0.02], 2, base));
        assert!(!monitor.is_armed());
    }

    #[test]
    fn non_finite_samples_are_ignored() {
        let base = Instant::now();
        let mut monitor = SilenceMonitor::default();
        assert!(!monitor.observe_f32(&[f32::NAN, f32::INFINITY], 2, base));
        assert!(monitor.observe_f32(&[0.5, f32::NAN], 2, base));
        assert!(monitor.is_armed());
    }

    #[test]
    fn pcm16_threshold_matches_minus_forty_dbfs() {
        let base = Instant::now();
        let mut monitor = SilenceMonitor::default();
        // 0.01 * 32768 = 327.68, so 328 is meaningful and 327 is not.
        assert!(!monitor.observe_i16(&[327, 327], 1, base));
        assert!(monitor.observe_i16(&[328, 328], 1, base));
    }

    #[test]
    fn reset_disarms() {
        let base = Instant::now();
        let mut monitor = SilenceMonitor::default();
        monitor.observe_f32(&[0.5; 16], 1, base);
        monitor.reset();
        assert!(!monitor.is_armed());
    }

    #[test]
    fn channel_monitor_accumulates_bytes_and_tracks_levels() {
        let base = Instant::now();
        let mut monitor = ChannelMonitor::new(base);
        monitor.observe_input(&[0.5, -0.5], 1);
        monitor.add_output(1_600);
        monitor.add_gap(160);
        let snapshot = monitor.snapshot(at(base, 1_000));
        assert_eq!(snapshot.frames, 1_760);
        assert_eq!(snapshot.bytes, 3_520);
        assert_eq!(snapshot.elapsed, Duration::from_millis(1_000));
        assert!((snapshot.rms - 0.5).abs() < 0.001);
        assert!((snapshot.peak - 0.5).abs() < 0.001);
    }

    #[test]
    fn rms_helpers_reject_empty_input() {
        assert_eq!(rms_f32(&[], 1), None);
        assert_eq!(rms_i16(&[], 1), None);
        assert_eq!(rms_f32(&[0.1], 0), None);
    }
}
