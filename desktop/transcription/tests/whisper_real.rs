//! Real-model smoke test: ignored unless a model and a 16 kHz WAV are given.

#![cfg(feature = "whisper")]

use biscotti_transcription::engine::{TranscribeOptions, Transcriber};
use biscotti_transcription::whisper_engine::WhisperEngine;

#[test]
#[ignore = "needs BISCOTTI_WHISPER_MODEL and BISCOTTI_WHISPER_WAV; run with --ignored"]
fn transcribes_a_real_wav() {
    let model = std::env::var("BISCOTTI_WHISPER_MODEL")
        .expect("set BISCOTTI_WHISPER_MODEL to a GGML model file");
    let wav_path = std::env::var("BISCOTTI_WHISPER_WAV")
        .expect("set BISCOTTI_WHISPER_WAV to a 16 kHz mono WAV file");

    let mut engine = WhisperEngine::load(std::path::Path::new(&model)).unwrap();
    let wav = std::fs::read(&wav_path).unwrap();
    let lines = engine
        .transcribe(
            &wav,
            &TranscribeOptions {
                language: Some("en".into()),
                speaker: "You".into(),
                ..TranscribeOptions::default()
            },
        )
        .unwrap();
    assert!(!lines.is_empty(), "expected at least one segment");
    for line in lines {
        assert!(line.end_seconds >= line.start_seconds);
    }
}
