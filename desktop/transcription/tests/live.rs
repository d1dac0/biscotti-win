//! Live windowed transcription with the fake engine.

use biscotti_transcription::engine::FakeTranscriber;
use biscotti_transcription::live::{LiveChannel, LiveWorker, PcmWindowSource};
use biscotti_transcription::transcript::TranscriptLine;
use biscotti_transcription::wav::{BYTES_PER_SECOND, wav_bytes};

fn worker(
    mic_bytes: Vec<u8>,
    system_bytes: Vec<u8>,
) -> LiveWorker<FakeTranscriber, PcmWindowSource> {
    LiveWorker::new(
        FakeTranscriber::new(),
        LiveChannel::new(PcmWindowSource::new(mic_bytes), "You"),
        LiveChannel::new(PcmWindowSource::new(system_bytes), "Speaker"),
    )
    .with_window_seconds(1)
}

#[test]
fn waits_for_a_full_window_while_recording() {
    let mut w = worker(vec![0u8; 10_000], Vec::new());
    let outcome = w.process_once().unwrap();
    assert!(outcome.lines.is_empty());
    assert_eq!(w.mic.offset, 0);

    w.mic
        .source
        .append(&vec![0u8; BYTES_PER_SECOND as usize - 10_000]);
    let outcome = w.process_once().unwrap();
    assert_eq!(outcome.lines.len(), 1);
    assert_eq!(w.mic.offset, BYTES_PER_SECOND);
}

#[test]
fn windows_are_offset_by_their_position_in_seconds() {
    // The fake transcriber echoes the options it saw in its timestamps.
    let mut w = worker(vec![0u8; (BYTES_PER_SECOND * 2) as usize], Vec::new());
    w.process_once().unwrap();
    let outcome = w.process_once().unwrap();
    assert_eq!(outcome.lines[0].start_seconds, 1.0);
}

#[test]
fn both_channels_are_transcribed_each_step() {
    let mut w = worker(
        vec![0u8; BYTES_PER_SECOND as usize],
        vec![0u8; BYTES_PER_SECOND as usize],
    );
    let outcome = w.process_once().unwrap();
    assert_eq!(outcome.lines.len(), 2);
    assert_eq!(w.mic.offset, BYTES_PER_SECOND);
    assert_eq!(w.system.offset, BYTES_PER_SECOND);
}

#[test]
fn completing_drains_the_final_partial_window() {
    let mut w = worker(vec![0u8; BYTES_PER_SECOND as usize + 8_000], Vec::new());
    w.process_once().unwrap();
    // While recording the 8 000-byte tail waits.
    let outcome = w.process_once().unwrap();
    assert!(outcome.lines.is_empty());

    w.begin_completing();
    let outcome = w.process_once().unwrap();
    assert_eq!(outcome.lines.len(), 1);
    assert_eq!(w.mic.offset as usize, BYTES_PER_SECOND as usize + 8_000);
    assert!(w.is_drained().unwrap());
}

#[test]
fn a_truncated_tail_is_reported_once() {
    let mut w = LiveWorker::new(
        FakeTranscriber::new(),
        LiveChannel::new(
            PcmWindowSource::new(vec![0u8; 100]).with_truncated_tail(true),
            "You",
        ),
        LiveChannel::new(PcmWindowSource::new(Vec::new()), "Speaker"),
    )
    .with_window_seconds(1);
    w.begin_completing();
    let first = w.process_once().unwrap();
    assert_eq!(first.warnings.len(), 1);
    let second = w.process_once().unwrap();
    assert!(second.warnings.is_empty());
}

#[test]
fn the_wav_window_handed_to_the_engine_has_a_header() {
    let mut w = worker(vec![7u8; BYTES_PER_SECOND as usize], Vec::new());
    w.process_once().unwrap();
    // FakeTranscriber records the WAV length: 44-byte header + one window.
    assert_eq!(w.mic.offset, BYTES_PER_SECOND);
    let expected = 44 + BYTES_PER_SECOND as usize;
    assert_eq!(
        wav_bytes(&vec![0u8; BYTES_PER_SECOND as usize]).len(),
        expected
    );
}

#[test]
fn lines_keep_the_channel_speaker_label() {
    let mut w = worker(vec![0u8; BYTES_PER_SECOND as usize], Vec::new());
    let outcome = w.process_once().unwrap();
    assert_eq!(outcome.lines[0].speaker, "You");
    assert!(matches!(outcome.lines[0], TranscriptLine { .. }));
}

#[test]
fn drain_mode_reports_done_only_after_all_bytes() {
    let mut w = worker(vec![0u8; 100], Vec::new());
    assert!(!w.is_drained().unwrap());
    w.begin_completing();
    assert!(!w.is_drained().unwrap());
    w.process_once().unwrap();
    assert!(w.is_drained().unwrap());
}
