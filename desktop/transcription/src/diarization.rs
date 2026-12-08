//! Speaker-labelling hook point and the first local diarization pass.
//!
//! Acoustic diarization starts here with a model-free, pure-Rust embedding
//! extractor behind [`SpeakerEmbedder`]; the WeSpeaker/sherpa-onnx model from
//! `docs/specs/speaker-diarization.md` replaces it behind the same trait. The
//! live pipeline keeps its stable placeholders - "You" for the microphone and
//! gap-based "Speaker N" for the system channel - until this pass runs over the
//! saved audio.

use crate::transcript::TranscriptLine;

/// Replaces or refines the speaker labels of transcript lines.
pub trait SpeakerLabeller {
    fn label(&mut self, lines: &mut [TranscriptLine]);
}

/// Leaves the labels exactly as the assembler produced them.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopLabeller;

impl SpeakerLabeller for NoopLabeller {
    fn label(&mut self, _lines: &mut [TranscriptLine]) {}
}

/// Renumbers system-channel speakers by gaps, the fallback used before
/// acoustic diarization runs.
#[derive(Debug, Default, Clone, Copy)]
pub struct GapBasedLabeller {
    pub gap_seconds: f64,
}

impl SpeakerLabeller for GapBasedLabeller {
    fn label(&mut self, lines: &mut [TranscriptLine]) {
        let gap = if self.gap_seconds > 0.0 {
            self.gap_seconds
        } else {
            crate::transcript::SPEAKER_GAP_SECONDS
        };
        let mut ordered: Vec<&mut TranscriptLine> = lines
            .iter_mut()
            .filter(|l| l.speaker.starts_with("Speaker"))
            .collect();
        ordered.sort_by(|a, b| a.start_seconds.total_cmp(&b.start_seconds));
        let mut speaker = 1;
        let mut previous_end: Option<f64> = None;
        for line in ordered {
            if let Some(end) = previous_end {
                if line.start_seconds - end > gap {
                    speaker += 1;
                }
            }
            line.speaker = format!("Speaker {speaker}");
            previous_end = Some(line.end_seconds);
        }
    }
}

/// A fixed-length acoustic feature vector for one speech segment.
pub type Embedding = Vec<f32>;

/// Extracts a speaker embedding from 16 kHz mono PCM.
pub trait SpeakerEmbedder {
    /// Returns `None` when the audio has no usable speech.
    fn embed(&self, pcm: &[i16]) -> Option<Embedding>;
}

/// Shortest segment the provisional embedder will analyze.
pub const MIN_SEGMENT_SECONDS: f64 = 0.5;
/// Weighted feature distance at or below this joins an existing cluster.
///
/// Tuned only on synthetic separation for the provisional extractor; the
/// evaluated embedding thresholds return with the WeSpeaker model.
pub const CLUSTER_DISTANCE: f32 = 0.9;
/// Upper bound on clusters per meeting.
pub const MAX_SPEAKERS: usize = 8;

const ANALYSIS_RATE: f32 = 16_000.0;
const FRAME: usize = 512;
const HOP: usize = 256;
const MIN_LAG: usize = 40; // 400 Hz
const MAX_LAG: usize = 200; // 80 Hz
const ENERGY_GATE: f32 = 0.01;
const MIN_PITCH_CORRELATION: f32 = 0.3;
/// Bound on frames analyzed per segment, so a long line stays cheap.
const MAX_ANALYZED_FRAMES: usize = 120;
/// A 60 Hz pitch difference is one distance unit.
const PITCH_SCALE: f32 = 60.0;
/// A 40 Hz spread difference is one distance unit.
const SPREAD_SCALE: f32 = 40.0;
/// Zero-crossing rate and spectral balance are small fractions; scale them up.
const CROSSING_SCALE: f32 = 20.0;
const BALANCE_SCALE: f32 = 10.0;

/// Model-free provisional embedder: pitch, voicing and spectral balance.
///
/// This is a placeholder for the WeSpeaker model, not a replacement for it:
/// it separates clean voices deterministically but makes no accuracy claim.
#[derive(Debug, Default, Clone, Copy)]
pub struct AcousticEmbedder;

impl SpeakerEmbedder for AcousticEmbedder {
    fn embed(&self, pcm: &[i16]) -> Option<Embedding> {
        if pcm.len() < (MIN_SEGMENT_SECONDS * f64::from(ANALYSIS_RATE)) as usize {
            return None;
        }
        let samples: Vec<f32> = pcm
            .iter()
            .map(|sample| f32::from(*sample) / 32_768.0)
            .collect();
        let mut pitches = Vec::new();
        let mut crossings = Vec::new();
        let mut balances = Vec::new();
        let mut analyzed = 0usize;
        for start in (0..samples.len().saturating_sub(FRAME)).step_by(HOP) {
            let frame = &samples[start..start + FRAME];
            if mean_square(frame).sqrt() < ENERGY_GATE {
                continue;
            }
            crossings.push(zero_crossing_rate(frame));
            balances.push(high_frequency_ratio(frame));
            if let Some(pitch) = estimate_pitch(frame) {
                pitches.push(pitch);
            }
            analyzed += 1;
            if analyzed >= MAX_ANALYZED_FRAMES {
                break;
            }
        }
        if analyzed == 0 || pitches.len() < 3 {
            return None;
        }
        let pitch_mean = mean(&pitches);
        Some(vec![
            pitch_mean,
            std_dev(&pitches, pitch_mean),
            mean(&crossings),
            mean(&balances),
        ])
    }
}

/// Weighted distance between two acoustic feature vectors.
///
/// Pitch dominates because it is the strongest speaker cue available without a
/// trained model; the other terms break ties between voices of similar range.
pub fn feature_distance(a: &[f32], b: &[f32]) -> f32 {
    let weights = [
        1.0 / PITCH_SCALE,
        1.0 / SPREAD_SCALE,
        CROSSING_SCALE,
        BALANCE_SCALE,
    ];
    a.iter()
        .zip(b)
        .zip(weights)
        .map(|((left, right), weight)| {
            let delta = (left - right) * weight;
            delta * delta
        })
        .sum::<f32>()
        .sqrt()
}

/// One discovered speaker cluster.
#[derive(Debug, Clone, PartialEq)]
pub struct SpeakerCluster {
    /// Stable key, numbered by first appearance (`system-1`, ...).
    pub key: String,
    /// Running mean of the cluster's embeddings.
    pub centroid: Embedding,
    /// How many segments were assigned.
    pub turns: usize,
}

/// Online clustering that numbers speakers by first appearance.
#[derive(Debug, Clone)]
pub struct SpeakerClusterer {
    threshold: f32,
    max_speakers: usize,
    clusters: Vec<SpeakerCluster>,
}

impl Default for SpeakerClusterer {
    fn default() -> Self {
        Self::new(CLUSTER_DISTANCE, MAX_SPEAKERS)
    }
}

impl SpeakerClusterer {
    /// Creates a clusterer with an explicit distance threshold and cap.
    pub fn new(threshold: f32, max_speakers: usize) -> Self {
        Self {
            threshold,
            max_speakers,
            clusters: Vec::new(),
        }
    }

    /// Assigns an embedding to a cluster, creating one when it is new enough.
    pub fn assign(&mut self, embedding: &[f32]) -> usize {
        let best = self
            .clusters
            .iter()
            .enumerate()
            .map(|(index, cluster)| (index, feature_distance(&cluster.centroid, embedding)))
            .min_by(|a, b| a.1.total_cmp(&b.1));
        let index = match best {
            Some((index, distance)) if distance <= self.threshold => index,
            Some((index, _)) if self.clusters.len() >= self.max_speakers.max(1) => index,
            _ => {
                self.clusters.push(SpeakerCluster {
                    key: format!("system-{}", self.clusters.len() + 1),
                    centroid: embedding.to_vec(),
                    turns: 0,
                });
                self.clusters.len() - 1
            }
        };
        let cluster = &mut self.clusters[index];
        let count = cluster.turns as f32;
        for (value, other) in cluster.centroid.iter_mut().zip(embedding) {
            *value = (*value * count + *other) / (count + 1.0);
        }
        cluster.turns += 1;
        index
    }

    /// Clusters discovered so far, in first-appearance order.
    pub fn clusters(&self) -> &[SpeakerCluster] {
        &self.clusters
    }
}

/// Result of labelling one meeting's transcript.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DiarizationOutcome {
    /// System lines that got an acoustic cluster.
    pub clustered_lines: usize,
    /// Lines that kept their fallback label.
    pub fallback_lines: usize,
    /// Distinct system speakers found.
    pub speakers: usize,
}

/// Assigns stable speaker keys to a merged transcript.
///
/// `system_pcm` is mono 16-bit audio of the system channel at `sample_rate`;
/// line timestamps index into it. Microphone lines keep their label and get
/// the `mic` key. Short or silent system lines keep the gap-based label.
pub fn assign_speaker_keys(
    lines: &mut [TranscriptLine],
    system_pcm: &[i16],
    sample_rate: u32,
    embedder: &dyn SpeakerEmbedder,
) -> DiarizationOutcome {
    let mut clusterer = SpeakerClusterer::default();
    let mut outcome = DiarizationOutcome::default();
    let scale = f64::from(sample_rate);
    for line in lines {
        if line.speaker == "You" {
            line.speaker_key = Some("mic".to_string());
            continue;
        }
        let start = (line.start_seconds * scale).max(0.0) as usize;
        let end = ((line.end_seconds * scale) as usize).min(system_pcm.len());
        if end <= start {
            outcome.fallback_lines += 1;
            continue;
        }
        match embedder.embed(&system_pcm[start..end]) {
            Some(embedding) => {
                let index = clusterer.assign(&embedding);
                line.speaker = format!("Speaker {}", index + 1);
                line.speaker_key = Some(clusterer.clusters()[index].key.clone());
                outcome.clustered_lines += 1;
            }
            None => outcome.fallback_lines += 1,
        }
    }
    outcome.speakers = clusterer.clusters().len();
    outcome
}

fn mean(values: &[f32]) -> f32 {
    if values.is_empty() {
        return 0.0;
    }
    values.iter().sum::<f32>() / values.len() as f32
}

fn std_dev(values: &[f32], average: f32) -> f32 {
    if values.is_empty() {
        return 0.0;
    }
    let variance = values
        .iter()
        .map(|value| (value - average) * (value - average))
        .sum::<f32>()
        / values.len() as f32;
    variance.sqrt()
}

fn mean_square(values: &[f32]) -> f32 {
    values
        .iter()
        .map(|value| value * value)
        .sum::<f32>()
        / values.len().max(1) as f32
}

fn zero_crossing_rate(frame: &[f32]) -> f32 {
    let crossings = frame
        .windows(2)
        .filter(|pair| (pair[0] >= 0.0) != (pair[1] >= 0.0))
        .count();
    crossings as f32 / frame.len() as f32
}

/// Ratio of first-difference energy to frame energy: grows with brightness.
fn high_frequency_ratio(frame: &[f32]) -> f32 {
    let energy = frame.iter().map(|value| value * value).sum::<f32>();
    if energy <= f32::EPSILON {
        return 0.0;
    }
    let difference = frame
        .windows(2)
        .map(|pair| (pair[1] - pair[0]) * (pair[1] - pair[0]))
        .sum::<f32>();
    (difference / energy).min(1.0)
}

/// Fundamental frequency by normalized autocorrelation.
fn estimate_pitch(frame: &[f32]) -> Option<f32> {
    let energy = frame.iter().map(|value| value * value).sum::<f32>();
    if energy <= f32::EPSILON {
        return None;
    }
    let max_lag = MAX_LAG.min(frame.len() / 2);
    let mut best_lag = 0;
    let mut best_score = 0.0_f32;
    for lag in MIN_LAG..=max_lag {
        let overlap = frame.len() - lag;
        if overlap == 0 {
            continue;
        }
        let correlation: f32 = (0..overlap)
            .map(|index| frame[index] * frame[index + lag])
            .sum();
        let expected = energy * overlap as f32 / frame.len() as f32;
        if expected <= f32::EPSILON {
            continue;
        }
        let score = correlation / expected;
        if score > best_score {
            best_score = score;
            best_lag = lag;
        }
    }
    if best_lag == 0 || best_score < MIN_PITCH_CORRELATION {
        return None;
    }
    Some(ANALYSIS_RATE / best_lag as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gap_labeller_renumbers_system_lines_only() {
        let mut lines = vec![
            TranscriptLine::new("You", "mic", 0.0, 1.0),
            TranscriptLine::new("Speaker", "a", 1.0, 2.0),
            TranscriptLine::new("Speaker", "b", 2.5, 3.0),
            TranscriptLine::new("Speaker", "c", 9.0, 10.0),
        ];
        GapBasedLabeller::default().label(&mut lines);
        assert_eq!(lines[0].speaker, "You");
        assert_eq!(lines[1].speaker, "Speaker 1");
        assert_eq!(lines[2].speaker, "Speaker 1");
        assert_eq!(lines[3].speaker, "Speaker 2");
    }

    #[test]
    fn noop_keeps_labels() {
        let mut lines = vec![TranscriptLine::new("Speaker", "a", 0.0, 1.0)];
        NoopLabeller.label(&mut lines);
        assert_eq!(lines[0].speaker, "Speaker");
    }

    fn tone(frequency: f32, seconds: f32) -> Vec<i16> {
        let samples = (seconds * ANALYSIS_RATE) as usize;
        (0..samples)
            .map(|index| {
                let phase =
                    std::f32::consts::TAU * frequency * index as f32 / ANALYSIS_RATE;
                (phase.sin() * 0.5 * 32_767.0) as i16
            })
            .collect()
    }

    #[test]
    fn a_clear_tone_embeds_but_silence_and_short_clips_do_not() {
        let embedder = AcousticEmbedder;
        assert!(embedder.embed(&tone(140.0, 1.5)).is_some());
        assert!(embedder.embed(&vec![0i16; 24_000]).is_none());
        assert!(embedder.embed(&tone(140.0, 0.2)).is_none());
    }

    #[test]
    fn different_voices_cluster_apart_and_a_repeat_joins() {
        let embedder = AcousticEmbedder;
        let low = embedder.embed(&tone(120.0, 1.5)).unwrap();
        let high = embedder.embed(&tone(260.0, 1.5)).unwrap();
        let low_again = embedder.embed(&tone(125.0, 1.5)).unwrap();
        let mut clusterer = SpeakerClusterer::default();
        let first = clusterer.assign(&low);
        let second = clusterer.assign(&high);
        assert_ne!(first, second, "different pitch ranges must not merge");
        assert_eq!(clusterer.assign(&low_again), first);
        assert_eq!(clusterer.clusters().len(), 2);
        assert_eq!(clusterer.clusters()[0].key, "system-1");
        assert_eq!(clusterer.clusters()[1].key, "system-2");
    }

    #[test]
    fn close_embeddings_join_and_distant_ones_do_not() {
        let mut clusterer = SpeakerClusterer::new(0.5, 4);
        let a = vec![120.0, 10.0, 0.05, 0.01];
        let b = vec![260.0, 10.0, 0.05, 0.01];
        assert_eq!(clusterer.assign(&a), 0);
        assert_eq!(clusterer.assign(&a), 0);
        assert_eq!(clusterer.assign(&b), 1);
    }

    #[test]
    fn the_speaker_cap_forces_assignment_to_the_nearest_cluster() {
        let mut clusterer = SpeakerClusterer::new(0.1, 1);
        clusterer.assign(&[120.0, 0.0, 0.0, 0.0]);
        assert_eq!(clusterer.assign(&[400.0, 0.0, 0.0, 0.0]), 0);
        assert_eq!(clusterer.clusters().len(), 1);
    }

    #[test]
    fn keys_are_stable_across_a_meeting_and_mic_keeps_its_own() {
        // A low voice, then a high voice, then the low voice again.
        let mut pcm = tone(120.0, 3.0);
        pcm.extend(tone(260.0, 3.0));
        pcm.extend(tone(123.0, 3.0));
        let mut lines = vec![
            TranscriptLine::new("You", "mic", 0.0, 1.0),
            TranscriptLine::new("Speaker", "one", 0.2, 2.8),
            TranscriptLine::new("Speaker", "two", 3.2, 5.8),
            TranscriptLine::new("Speaker", "three", 6.2, 8.8),
        ];
        let outcome = assign_speaker_keys(&mut lines, &pcm, 16_000, &AcousticEmbedder);
        assert_eq!(outcome.clustered_lines, 3);
        assert_eq!(outcome.fallback_lines, 0);
        assert_eq!(outcome.speakers, 2);
        assert_eq!(lines[0].speaker, "You");
        assert_eq!(lines[0].speaker_key.as_deref(), Some("mic"));
        assert_eq!(lines[1].speaker_key.as_deref(), Some("system-1"));
        assert_eq!(lines[2].speaker_key.as_deref(), Some("system-2"));
        assert_eq!(lines[3].speaker_key.as_deref(), Some("system-1"));
        assert_eq!(lines[3].speaker, "Speaker 1");
    }

    #[test]
    fn short_or_missing_audio_keeps_the_fallback_label() {
        let pcm = tone(120.0, 1.0);
        let mut lines = vec![
            TranscriptLine::new("Speaker 2", "short", 0.0, 0.2),
            TranscriptLine::new("Speaker 3", "outside", 30.0, 31.0),
        ];
        let outcome = assign_speaker_keys(&mut lines, &pcm, 16_000, &AcousticEmbedder);
        assert_eq!(outcome.clustered_lines, 0);
        assert_eq!(outcome.fallback_lines, 2);
        assert_eq!(lines[0].speaker, "Speaker 2");
        assert_eq!(lines[0].speaker_key, None);
    }
}
