//! WAV window writing and parsing to 16 kHz mono `f32` samples.
//!
//! The recorder stores 16 kHz mono 16-bit PCM, so live windows are written in
//! exactly that shape. The parser is deliberately strict about the sample
//! rate: Whisper needs 16 kHz, and silently resampling here would alias
//! without the anti-alias filter the capture crate owns.

use std::io::Cursor;

use crate::error::{Result, TranscriptionError};

/// Sample rate the whole app records and transcribes at.
pub const SAMPLE_RATE: u32 = 16_000;
/// Channel count of the recorded speech stream.
pub const CHANNELS: u16 = 1;
/// Bits per sample of the recorded speech stream.
pub const BITS_PER_SAMPLE: u16 = 16;
/// PCM bytes produced per second: 16 000 Hz * 1 channel * 2 bytes.
pub const BYTES_PER_SECOND: u64 =
    SAMPLE_RATE as u64 * CHANNELS as u64 * (BITS_PER_SAMPLE as u64 / 8);

/// Wraps raw 16 kHz mono 16-bit PCM in a 44-byte RIFF/WAVE header.
pub fn wav_bytes(pcm: &[u8]) -> Vec<u8> {
    let data_len = pcm.len() as u32;
    let byte_rate = SAMPLE_RATE * CHANNELS as u32 * (BITS_PER_SAMPLE as u32 / 8);
    let block_align = CHANNELS * (BITS_PER_SAMPLE / 8);

    let mut out = Vec::with_capacity(44 + pcm.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&CHANNELS.to_le_bytes());
    out.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&BITS_PER_SAMPLE.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    out.extend_from_slice(pcm);
    out
}

/// Parses a PCM (16-bit) or IEEE float (32-bit) WAV into mono `f32` samples.
///
/// Channels are averaged. Only 16 kHz input is accepted; callers that import
/// other rates must convert them with the capture crate's anti-alias
/// resampler first.
pub fn read_pcm16_mono(wav: &[u8]) -> Result<Vec<f32>> {
    if wav.len() < 12 || &wav[0..4] != b"RIFF" || &wav[8..12] != b"WAVE" {
        return Err(TranscriptionError::Audio(
            "not a RIFF/WAVE file".to_string(),
        ));
    }

    let mut cursor = 12usize;
    let mut format = None;
    let mut data = None;
    while cursor + 8 <= wav.len() {
        let id = &wav[cursor..cursor + 4];
        let size = u32::from_le_bytes(wav[cursor + 4..cursor + 8].try_into().expect("four bytes"))
            as usize;
        let body_start = cursor + 8;
        let body_end = body_start.saturating_add(size).min(wav.len());
        let body = &wav[body_start..body_end];
        if id == b"fmt " {
            if body.len() < 16 {
                return Err(TranscriptionError::Audio("short fmt chunk".to_string()));
            }
            format = Some(Fmt {
                audio_format: u16::from_le_bytes(body[0..2].try_into().expect("two bytes")),
                channels: u16::from_le_bytes(body[2..4].try_into().expect("two bytes")),
                sample_rate: u32::from_le_bytes(body[4..8].try_into().expect("four bytes")),
                bits_per_sample: u16::from_le_bytes(body[14..16].try_into().expect("two bytes")),
            });
        } else if id == b"data" {
            data = Some(body);
        }
        // Chunks are word aligned.
        cursor = body_start + size + (size & 1);
    }

    let format = format.ok_or_else(|| TranscriptionError::Audio("missing fmt chunk".into()))?;
    let data = data.ok_or_else(|| TranscriptionError::Audio("missing data chunk".into()))?;
    if format.sample_rate != SAMPLE_RATE {
        return Err(TranscriptionError::Audio(format!(
            "expected {} Hz audio, got {} Hz; resample before transcribing",
            SAMPLE_RATE, format.sample_rate
        )));
    }
    if format.channels == 0 {
        return Err(TranscriptionError::Audio("zero channels".into()));
    }

    let channels = format.channels as usize;
    let mut mono = Vec::new();
    match (format.audio_format, format.bits_per_sample) {
        (1, 16) => {
            let frames = data.len() / (2 * channels);
            mono.reserve(frames);
            for frame in data.chunks_exact(2 * channels) {
                let sum: i32 = frame
                    .chunks_exact(2)
                    .map(|s| i32::from(i16::from_le_bytes([s[0], s[1]])))
                    .sum();
                mono.push(sum as f32 / channels as f32 / 32_768.0);
            }
        }
        (3, 32) => {
            let frames = data.len() / (4 * channels);
            mono.reserve(frames);
            for frame in data.chunks_exact(4 * channels) {
                let sum: f32 = frame
                    .chunks_exact(4)
                    .map(|s| f32::from_le_bytes([s[0], s[1], s[2], s[3]]))
                    .sum();
                mono.push(sum / channels as f32);
            }
        }
        (audio_format, bits) => {
            return Err(TranscriptionError::Audio(format!(
                "unsupported WAV format {audio_format} with {bits} bits per sample"
            )));
        }
    }
    Ok(mono)
}

struct Fmt {
    audio_format: u16,
    channels: u16,
    sample_rate: u32,
    bits_per_sample: u16,
}

/// Reads a complete WAV file from disk into mono `f32` samples.
pub fn read_wav_file(path: &std::path::Path) -> Result<Vec<f32>> {
    let bytes = std::fs::read(path)?;
    read_pcm16_mono(&bytes)
}

/// Builds a `Cursor` over a WAV byte window (handy for tests and sinks).
pub fn wav_cursor(pcm: &[u8]) -> Cursor<Vec<u8>> {
    Cursor::new(wav_bytes(pcm))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_round_trips_pcm() {
        let pcm: Vec<u8> = (0..3200i16).flat_map(|v| v.to_le_bytes()).collect();
        let wav = wav_bytes(&pcm);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(
            u32::from_le_bytes(wav[4..8].try_into().unwrap()) as usize,
            36 + pcm.len()
        );
        let samples = read_pcm16_mono(&wav).unwrap();
        assert_eq!(samples.len(), 3200);
        assert!((samples[0]).abs() < f32::EPSILON);
    }

    #[test]
    fn stereo_is_averaged() {
        let mut pcm = Vec::new();
        for (l, r) in [(16_384i16, -16_384i16), (8_192, 8_192)] {
            pcm.extend_from_slice(&l.to_le_bytes());
            pcm.extend_from_slice(&r.to_le_bytes());
        }
        // Patch the header to stereo.
        let mut wav = wav_bytes(&pcm);
        wav[22..24].copy_from_slice(&2u16.to_le_bytes());
        let samples = read_pcm16_mono(&wav).unwrap();
        assert_eq!(samples.len(), 2);
        assert!(samples[0].abs() < 1e-6);
        assert!((samples[1] - 0.25).abs() < 0.01);
    }

    #[test]
    fn float_samples_are_read() {
        let samples = [0.5f32, -0.5];
        let pcm: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        let mut wav = wav_bytes(&pcm);
        wav[20..22].copy_from_slice(&3u16.to_le_bytes()); // IEEE float
        wav[34..36].copy_from_slice(&32u16.to_le_bytes()); // 32-bit
        let parsed = read_pcm16_mono(&wav).unwrap();
        assert_eq!(parsed, samples.to_vec());
    }

    #[test]
    fn wrong_sample_rate_is_rejected() {
        let mut wav = wav_bytes(&[0, 0]);
        wav[24..28].copy_from_slice(&44_100u32.to_le_bytes());
        let err = read_pcm16_mono(&wav).unwrap_err();
        assert!(err.to_string().contains("44100"));
    }

    #[test]
    fn garbage_is_rejected() {
        assert!(read_pcm16_mono(b"nope").is_err());
        assert!(read_pcm16_mono(b"RIFF\0\0\0\0WAVE").is_err());
    }
}
