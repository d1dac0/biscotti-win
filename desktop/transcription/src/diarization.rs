//! Speaker-labelling hook point.
//!
//! Acoustic diarization (embeddings + clustering) is a later slice. The live
//! pipeline already has stable placeholders - "You" for the microphone and
//! gap-based "Speaker N" for the system channel - and this trait is where the
//! real labeller will plug in without changing the worker.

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
}
