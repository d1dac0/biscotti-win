//! Transcript lines, channel merging and timestamp offsets.

/// A word with its own timing, when the engine produced token timestamps.
#[derive(Debug, Clone, PartialEq)]
pub struct TranscriptWord {
    pub text: String,
    pub start_seconds: f64,
    pub end_seconds: f64,
}

/// One transcript segment: who said it, what, and when.
#[derive(Debug, Clone, PartialEq)]
pub struct TranscriptLine {
    pub speaker: String,
    pub text: String,
    pub start_seconds: f64,
    pub end_seconds: f64,
    /// Word-level timings when available; empty otherwise.
    pub words: Vec<TranscriptWord>,
    /// Stable speaker key (`mic`, `system-1`, ...) once diarization ran.
    pub speaker_key: Option<String>,
}

impl TranscriptLine {
    pub fn new(
        speaker: impl Into<String>,
        text: impl Into<String>,
        start_seconds: f64,
        end_seconds: f64,
    ) -> Self {
        Self {
            speaker: speaker.into(),
            text: text.into(),
            start_seconds,
            end_seconds,
            words: Vec::new(),
            speaker_key: None,
        }
    }

    pub fn duration_seconds(&self) -> f64 {
        (self.end_seconds - self.start_seconds).max(0.0)
    }
}

/// Shifts every timestamp in `lines` by `offset` seconds.
pub fn offset_lines(lines: &mut [TranscriptLine], offset: f64) {
    for line in lines {
        line.start_seconds += offset;
        line.end_seconds += offset;
        for word in &mut line.words {
            word.start_seconds += offset;
            word.end_seconds += offset;
        }
    }
}

/// Gap in seconds after which the system channel starts a new fallback speaker.
pub const SPEAKER_GAP_SECONDS: f64 = 1.5;

/// Merges the two channels into one start-ordered transcript.
///
/// Ported from `TranscriptAssembler.Merge`: microphone lines are labelled with
/// the user's name, system lines get gap-based fallback labels until
/// diarization replaces them, and the result is sorted by start time.
pub fn merge_channels(
    mic: Vec<TranscriptLine>,
    system: Vec<TranscriptLine>,
    your_name_guess: &str,
) -> Vec<TranscriptLine> {
    let mut mic = mic;
    for line in &mut mic {
        line.speaker = your_name_guess.to_string();
    }

    let mut system = system;
    system.sort_by(|a, b| a.start_seconds.total_cmp(&b.start_seconds));
    let mut speaker = 1;
    let mut previous_end: Option<f64> = None;
    for line in &mut system {
        if let Some(end) = previous_end {
            if line.start_seconds - end > SPEAKER_GAP_SECONDS {
                speaker += 1;
            }
        }
        line.speaker = format!("Speaker {speaker}");
        previous_end = Some(line.end_seconds);
    }

    let mut merged = mic;
    merged.extend(system);
    merged.sort_by(|a, b| a.start_seconds.total_cmp(&b.start_seconds));
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(speaker: &str, start: f64, end: f64) -> TranscriptLine {
        TranscriptLine::new(speaker, "text", start, end)
    }

    #[test]
    fn mic_lines_become_the_user_and_channels_sort_by_start() {
        let mic = vec![line("You", 5.0, 6.0)];
        let system = vec![line("Speaker", 1.0, 2.0)];
        let merged = merge_channels(mic, system, "Diego");
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].speaker, "Speaker 1");
        assert_eq!(merged[0].start_seconds, 1.0);
        assert_eq!(merged[1].speaker, "Diego");
    }

    #[test]
    fn system_speaker_increments_after_a_long_gap() {
        let system = vec![
            line("Speaker", 0.0, 2.0),
            line("Speaker", 3.0, 4.0),
            line("Speaker", 10.0, 11.0),
        ];
        let merged = merge_channels(Vec::new(), system, "You");
        assert_eq!(merged[0].speaker, "Speaker 1");
        assert_eq!(merged[1].speaker, "Speaker 1");
        assert_eq!(merged[2].speaker, "Speaker 2");
    }

    #[test]
    fn offsets_shift_line_and_word_timestamps() {
        let mut lines = vec![TranscriptLine {
            words: vec![TranscriptWord {
                text: "hi".into(),
                start_seconds: 1.0,
                end_seconds: 1.5,
            }],
            ..line("You", 1.0, 2.0)
        }];
        offset_lines(&mut lines, 30.0);
        assert_eq!(lines[0].start_seconds, 31.0);
        assert_eq!(lines[0].end_seconds, 32.0);
        assert_eq!(lines[0].words[0].start_seconds, 31.0);
    }
}
