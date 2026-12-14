//! Audio file import: a dropped WAV/MP3/M4A becomes a meeting ready to
//! transcribe.
//!
//! Decoding uses Symphonia (pure Rust), the audio is resampled to the app's
//! 16 kHz mono with the capture crate's anti-alias resampler, and the result is
//! stored as an encrypted microphone channel. Nothing is uploaded.

use std::path::Path;

use biscotti_capture::resample::AntiAliasResampler;
use biscotti_core::models::MeetingProcessingStatus;
use biscotti_core::{new_channel_id, new_meeting_key, EncryptedAudioWriter, Meeting};
use serde::Serialize;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use tauri::State;

use crate::commands::{meeting_row, MeetingRow, ShellStore};

/// Extensions accepted by the import.
pub const AUDIO_EXTENSIONS: [&str; 5] = ["wav", "mp3", "m4a", "aac", "mp4"];
/// Longest import accepted, in seconds (the resampler is bounded by memory).
pub const MAX_IMPORT_SECONDS: f64 = 4.0 * 3600.0;

/// What an import reports.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Imported {
    pub meeting: MeetingRow,
    pub source_seconds: f64,
}

/// Decodes any supported file to interleaved f32 plus its rate/channels.
pub fn decode_audio(path: &Path) -> Result<(Vec<f32>, u32, u16), String> {
    let file = std::fs::File::open(path).map_err(|error| error.to_string())?;
    let stream = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(extension) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(extension);
    }
    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            stream,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|error| format!("Unsupported audio file: {error}"))?;
    let mut format = probed.format;
    let track = format
        .default_track()
        .ok_or_else(|| "The file has no audio track.".to_string())?;
    let track_id = track.id;
    let rate = track
        .codec_params
        .sample_rate
        .ok_or_else(|| "The file's sample rate is unknown.".to_string())?;
    let channels = track.codec_params.channels.map(|c| c.count()).unwrap_or(1) as u16;

    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|error| format!("Unsupported audio codec: {error}"))?;

    let mut samples: Vec<f32> = Vec::new();
    let mut sample_buffer: Option<SampleBuffer<f32>> = None;
    loop {
        let packet = match format.next_packet() {
            Ok(packet) => packet,
            Err(SymphoniaError::IoError(error))
                if error.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(SymphoniaError::ResetRequired) => break,
            Err(error) => return Err(error.to_string()),
        };
        if packet.track_id() != track_id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(decoded) => {
                let buffer = sample_buffer.get_or_insert_with(|| {
                    SampleBuffer::new(decoded.capacity() as u64, *decoded.spec())
                });
                buffer.copy_interleaved_ref(decoded);
                samples.extend_from_slice(buffer.samples());
                let seconds = samples.len() as f64 / (rate as f64 * channels as f64);
                if seconds > MAX_IMPORT_SECONDS {
                    return Err("The audio file is longer than the 4 hour import limit.".into());
                }
            }
            Err(SymphoniaError::DecodeError(_)) => continue, // skip a bad packet
            Err(error) => return Err(error.to_string()),
        }
    }
    if samples.is_empty() {
        return Err("No audio could be decoded from the file.".to_string());
    }
    Ok((samples, rate, channels))
}

/// Converts decoded audio to the app's 16 kHz mono 16-bit PCM.
pub fn to_speech_pcm(samples: &[f32], rate: u32, channels: u16) -> Result<Vec<u8>, String> {
    let mut resampler = AntiAliasResampler::new(rate).map_err(|error| error.to_string())?;
    let pcm = resampler.process_f32(samples, channels);
    Ok(pcm.iter().flat_map(|sample| sample.to_le_bytes()).collect())
}

/// Imports an audio file as a new meeting with an encrypted microphone track.
#[tauri::command(async)]
pub fn import_audio(shell: State<ShellStore>, path: String) -> Result<Imported, String> {
    let path = Path::new(path.trim());
    if !path.is_file() {
        return Err("No audio file was found at that path.".to_string());
    }
    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if !AUDIO_EXTENSIONS.contains(&extension.as_str()) {
        return Err(format!(
            "Unsupported file type. Use one of: {}.",
            AUDIO_EXTENSIONS.join(", ")
        ));
    }

    let spoken_language = shell.store.load_settings().spoken_language;
    let (samples, rate, channels) = decode_audio(path)?;
    let source_seconds = samples.len() as f64 / (rate as f64 * channels as f64);
    let pcm = to_speech_pcm(&samples, rate, channels)?;

    let title = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .map(str::to_string)
        .unwrap_or_else(|| "Imported audio".to_string());
    let mut meeting = Meeting::new(title);
    meeting.spoken_language = Some(spoken_language);
    meeting.processing_status = MeetingProcessingStatus::TranscriptionPending;
    meeting.summary = Some(format!(
        "Imported audio ({:.0} s). Transcription has not run yet.",
        source_seconds
    ));
    shell
        .store
        .create(&meeting)
        .map_err(|error| error.to_string())?;

    let dir = shell.store.meeting_dir(meeting.id);
    let key = new_meeting_key();
    let mut writer = EncryptedAudioWriter::create(&dir.join("mic.wav"), &key, new_channel_id())
        .map_err(|error| error.to_string())?;
    writer.append(&pcm).map_err(|error| error.to_string())?;
    writer.finish().map_err(|error| error.to_string())?;

    shell
        .store
        .save(&meeting)
        .map_err(|error| error.to_string())?;
    Ok(Imported {
        meeting: meeting_row(&meeting),
        source_seconds,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Minimal 16-bit PCM WAV header plus samples.
    fn wav(sample_rate: u32, channels: u16, frames: usize) -> Vec<u8> {
        let data: Vec<u8> = (0..frames * channels as usize)
            .flat_map(|i| (((i % 200) as i16 - 100) * 100).to_le_bytes())
            .collect();
        let mut out = Vec::new();
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&((36 + data.len()) as u32).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&channels.to_le_bytes());
        out.extend_from_slice(&sample_rate.to_le_bytes());
        out.extend_from_slice(&(sample_rate * channels as u32 * 2).to_le_bytes());
        out.extend_from_slice(&(channels * 2).to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&data);
        out
    }

    #[test]
    fn a_wav_is_decoded_and_resampled() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.wav");
        std::fs::write(&path, wav(48_000, 2, 48_000)).unwrap();
        let (samples, rate, channels) = decode_audio(&path).unwrap();
        assert_eq!(rate, 48_000);
        assert_eq!(channels, 2);
        assert!((samples.len() as f64 / (rate as f64 * channels as f64) - 1.0).abs() < 0.05);

        let pcm = to_speech_pcm(&samples, rate, channels).unwrap();
        // One second at 16 kHz mono 16-bit.
        assert!((pcm.len() as i64 - 32_000).abs() < 2_000);
    }

    #[test]
    fn a_garbage_file_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("noise.wav");
        std::fs::write(&path, b"definitely not audio").unwrap();
        assert!(decode_audio(&path).is_err());
    }

    #[test]
    fn a_missing_file_fails_cleanly() {
        let dir = tempfile::tempdir().unwrap();
        assert!(decode_audio(&dir.path().join("missing.wav")).is_err());
    }
}
