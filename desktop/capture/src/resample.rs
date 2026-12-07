//! Anti-alias downmix and resampling to the 16 kHz mono speech stream.
//!
//! This is the Rust counterpart of `Biscotti.Core/Audio/AntiAliasDecimator.cs`
//! and keeps its two load-bearing properties:
//!
//! * every input frame goes through a cascaded biquad low-pass **before** the
//!   rate change, so content above the 8 kHz output Nyquist cannot fold back
//!   into the speech band (issue #2 in the .NET repo);
//! * output timing uses a Bresenham-style carry so packet boundaries never
//!   drift over an hour-long meeting.
//!
//! Channels are averaged in the float domain before filtering, so a stereo call
//! is not reduced to its left speaker only.

use crate::error::{CaptureError, Result};

/// Sample rate every channel is resampled to.
pub const TARGET_SAMPLE_RATE: u32 = 16_000;

const STAGE_COUNT: usize = 4;
const Q: f64 = std::f64::consts::FRAC_1_SQRT_2;

/// Second-order Butterworth section, RBJ cookbook form.
#[derive(Debug, Clone)]
struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    x1: f64,
    x2: f64,
    y1: f64,
    y2: f64,
}

impl Biquad {
    fn new(sample_rate: f64, cutoff_hz: f64) -> Self {
        let w0 = 2.0 * std::f64::consts::PI * cutoff_hz / sample_rate;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * Q);
        let a0 = 1.0 + alpha;
        let b0 = (1.0 - cos_w0) / 2.0 / a0;
        Self {
            b0,
            b1: (1.0 - cos_w0) / a0,
            b2: b0,
            a1: -2.0 * cos_w0 / a0,
            a2: (1.0 - alpha) / a0,
            x1: 0.0,
            x2: 0.0,
            y1: 0.0,
            y2: 0.0,
        }
    }

    fn process(&mut self, x: f64) -> f64 {
        let y = self.b0 * x + self.b1 * self.x1 + self.b2 * self.x2
            - self.a1 * self.y1
            - self.a2 * self.y2;
        self.x2 = self.x1;
        self.x1 = x;
        self.y2 = self.y1;
        self.y1 = y;
        y
    }
}

/// Converts interleaved device audio into mono 16-bit 16 kHz PCM.
#[derive(Debug, Clone)]
pub struct AntiAliasResampler {
    stages: [Biquad; STAGE_COUNT],
    in_rate: u32,
    emit_carry: f64,
}

impl AntiAliasResampler {
    /// Creates a resampler for device audio captured at `in_rate`.
    pub fn new(in_rate: u32) -> Result<Self> {
        if in_rate == 0 {
            return Err(CaptureError::InvalidConfig(
                "input sample rate must be greater than zero".to_string(),
            ));
        }
        let rate = f64::from(in_rate);
        // Stay below the 8 kHz output Nyquist with margin; for an input that is
        // already at or near 16 kHz, stay below its own Nyquist instead.
        let cutoff = (7000.0_f64).min(rate * 0.45);
        let stage = Biquad::new(rate, cutoff);
        Ok(Self {
            stages: [stage.clone(), stage.clone(), stage.clone(), stage],
            in_rate,
            emit_carry: 0.0,
        })
    }

    /// Input sample rate this resampler was built for.
    pub fn input_rate(&self) -> u32 {
        self.in_rate
    }

    /// True when no rate change is needed (16 kHz input).
    pub fn is_passthrough_rate(&self) -> bool {
        self.in_rate == TARGET_SAMPLE_RATE
    }

    /// Processes interleaved `f32` samples (the WASAPI mix format).
    pub fn process_f32(&mut self, interleaved: &[f32], channels: u16) -> Vec<i16> {
        if channels == 0 {
            return Vec::new();
        }
        let channels = usize::from(channels);
        let frames = interleaved.len() / channels;
        let mut out = Vec::with_capacity(self.expected_output_len(frames));
        for frame in interleaved.chunks_exact(channels) {
            let mono = frame.iter().sum::<f32>() / channels as f32;
            if let Some(sample) = self.process_frame(mono) {
                out.push(sample);
            }
        }
        out
    }

    /// Processes interleaved 16-bit PCM (the legacy microphone fallback path).
    pub fn process_i16(&mut self, interleaved: &[i16], channels: u16) -> Vec<i16> {
        if channels == 0 {
            return Vec::new();
        }
        let channels = usize::from(channels);
        let frames = interleaved.len() / channels;
        let mut out = Vec::with_capacity(self.expected_output_len(frames));
        for frame in interleaved.chunks_exact(channels) {
            let sum: i32 = frame.iter().map(|sample| i32::from(*sample)).sum();
            let mono = sum as f32 / channels as f32 / 32_768.0;
            if let Some(sample) = self.process_frame(mono) {
                out.push(sample);
            }
        }
        out
    }

    fn expected_output_len(&self, frames: usize) -> usize {
        (frames as u64 * u64::from(TARGET_SAMPLE_RATE) / u64::from(self.in_rate)) as usize + 2
    }

    fn process_frame(&mut self, mono: f32) -> Option<i16> {
        let mut sample = f64::from(mono);
        for stage in &mut self.stages {
            sample = stage.process(sample);
        }
        self.emit_carry += f64::from(TARGET_SAMPLE_RATE);
        if self.emit_carry < f64::from(self.in_rate) {
            return None;
        }
        self.emit_carry -= f64::from(self.in_rate);
        Some(clamp_to_i16(sample as f32))
    }
}

/// Clamps a normalized float to the 16-bit PCM range.
fn clamp_to_i16(value: f32) -> i16 {
    let clamped = value.clamp(-1.0, 1.0);
    (clamped * f32::from(i16::MAX)).round() as i16
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A constant signal has no energy near the cutoff, so it must pass
    /// through the four stages at (almost) unity gain once settled.
    #[test]
    fn dc_passes_at_unity_gain() {
        let mut resampler = AntiAliasResampler::new(48_000).unwrap();
        let input = vec![0.5_f32; 48_000];
        let output = resampler.process_f32(&input, 1);
        assert_eq!(output.len(), 16_000);
        let settled = &output[8_000..];
        let mean = settled.iter().map(|s| f64::from(*s)).sum::<f64>() / settled.len() as f64;
        let expected = 0.5 * f64::from(i16::MAX);
        assert!(
            (mean - expected).abs() < 200.0,
            "mean {mean} should be near {expected}"
        );
    }

    #[test]
    fn emits_exactly_one_output_per_three_input_frames_at_48k() {
        let mut resampler = AntiAliasResampler::new(48_000).unwrap();
        // 4 800 interleaved stereo samples = 2 400 frames at 48 kHz.
        let output = resampler.process_f32(&vec![0.0; 4_800], 2);
        assert_eq!(output.len(), 800);
    }

    #[test]
    fn emit_schedule_carries_across_packet_boundaries() {
        let mut resampler = AntiAliasResampler::new(48_000).unwrap();
        let mut total = 0;
        for _ in 0..10 {
            total += resampler.process_f32(&vec![0.0; 481], 1).len();
        }
        // 4810 frames at 48 kHz -> 1603 output samples (floor), no drift.
        assert_eq!(total, 1_603);
    }

    #[test]
    fn sixteen_khz_input_is_not_resampled() {
        let mut resampler = AntiAliasResampler::new(16_000).unwrap();
        assert!(resampler.is_passthrough_rate());
        // One output per input frame, and a settled constant signal passes
        // through at its original level (no rate change).
        let output = resampler.process_f32(&vec![0.25; 400], 1);
        assert_eq!(output.len(), 400);
        let settled = f64::from(output[399]) / f64::from(i16::MAX);
        assert!(
            (settled - 0.25).abs() < 0.01,
            "settled {settled} should be near 0.25"
        );
    }

    #[test]
    fn stereo_is_averaged_not_left_only() {
        let mut resampler = AntiAliasResampler::new(16_000).unwrap();
        // Left +0.5, right -0.5 -> mono 0 -> silence.
        let input = [0.5_f32, -0.5, 0.5, -0.5];
        let output = resampler.process_f32(&input, 2);
        assert_eq!(output.len(), 2);
        assert!(output.iter().all(|sample| sample.abs() < 2));
    }

    #[test]
    fn sixteen_bit_input_is_scaled_to_float_range() {
        let mut resampler = AntiAliasResampler::new(16_000).unwrap();
        // Half scale for long enough that the four-stage filter settles.
        let input = vec![16_384_i16; 400];
        let output = resampler.process_i16(&input, 1);
        assert_eq!(output.len(), 400);
        let settled = output[399];
        assert!(
            (i32::from(settled) - 16_384).abs() < 300,
            "settled sample {settled} should be near half scale"
        );
    }

    #[test]
    fn anti_alias_filter_attenuates_content_above_eight_khz() {
        let sample_rate = 48_000.0_f64;
        let make_tone = |hz: f64| -> Vec<f32> {
            (0..48_000)
                .map(|i| {
                    let t = i as f64 / sample_rate;
                    (0.5 * (2.0 * std::f64::consts::PI * hz * t).sin()) as f32
                })
                .collect()
        };
        let rms = |samples: &[i16]| -> f64 {
            let skip = 2_000.min(samples.len());
            let tail = &samples[skip..];
            let sum: f64 = tail
                .iter()
                .map(|s| {
                    let v = f64::from(*s) / f64::from(i16::MAX);
                    v * v
                })
                .sum();
            (sum / tail.len() as f64).sqrt()
        };

        let mut low = AntiAliasResampler::new(48_000).unwrap();
        let mut high = AntiAliasResampler::new(48_000).unwrap();
        let low_rms = rms(&low.process_f32(&make_tone(1_000.0), 1));
        let high_rms = rms(&high.process_f32(&make_tone(12_000.0), 1));
        assert!(
            high_rms < low_rms * 0.1,
            "12 kHz ({high_rms}) should be far below 1 kHz ({low_rms})"
        );
    }

    #[test]
    fn zero_rate_is_rejected() {
        assert!(matches!(
            AntiAliasResampler::new(0),
            Err(CaptureError::InvalidConfig(_))
        ));
    }

    #[test]
    fn zero_channels_produces_nothing() {
        let mut resampler = AntiAliasResampler::new(48_000).unwrap();
        assert!(resampler.process_f32(&[0.1, 0.2], 0).is_empty());
        assert!(resampler.process_i16(&[1, 2], 0).is_empty());
    }
}
