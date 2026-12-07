//! Audio playback windows: bounded decrypted PCM for the meeting player.
//!
//! The audio container is read through `biscotti-core`'s authenticated
//! reader, so playback never touches plaintext on disk. The UI fetches short
//! windows and plays them with the Web Audio API.

use std::path::Path;

use base64::Engine;
use biscotti_core::EncryptedAudioReader;
use biscotti_transcription::wav::{BYTES_PER_SECOND, SAMPLE_RATE};
use serde::Serialize;
use tauri::State;
use uuid::Uuid;

use crate::commands::ShellStore;

/// Longest window one request may return.
pub const MAX_WINDOW_SECONDS: f64 = 60.0;
/// Default window length.
pub const DEFAULT_WINDOW_SECONDS: f64 = 30.0;

/// One decrypted audio window.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AudioWindowDto {
    /// Base64 of 16 kHz mono 16-bit PCM.
    pub pcm_base64: String,
    /// Where the window starts, in seconds.
    pub offset_seconds: f64,
    /// Length of the whole channel, in seconds.
    pub total_seconds: f64,
    pub sample_rate: u32,
}

/// Reads a bounded window from an encrypted channel file.
pub fn audio_window(
    path: &Path,
    offset_seconds: f64,
    seconds: f64,
) -> Result<AudioWindowDto, String> {
    if !path.exists() {
        return Err("No saved audio for this meeting.".to_string());
    }
    let reader = EncryptedAudioReader::open(path).map_err(|error| error.to_string())?;
    let total_bytes = reader.pcm_len();
    let total_seconds = total_bytes as f64 / BYTES_PER_SECOND as f64;
    let seconds = if seconds.is_finite() {
        seconds.clamp(1.0, MAX_WINDOW_SECONDS)
    } else {
        DEFAULT_WINDOW_SECONDS
    };
    let offset_seconds = if offset_seconds.is_finite() {
        offset_seconds.clamp(0.0, total_seconds)
    } else {
        0.0
    };
    // Whole 16-bit samples only.
    let offset_bytes = ((offset_seconds * BYTES_PER_SECOND as f64) as u64) & !1;
    let wanted = (seconds * BYTES_PER_SECOND as f64) as usize;
    let available = total_bytes.saturating_sub(offset_bytes) as usize;
    let pcm = reader.read_window(offset_bytes, wanted.min(available));

    Ok(AudioWindowDto {
        pcm_base64: base64::engine::general_purpose::STANDARD.encode(&pcm),
        offset_seconds: offset_bytes as f64 / BYTES_PER_SECOND as f64,
        total_seconds,
        sample_rate: SAMPLE_RATE,
    })
}

/// A bounded, decrypted window of one channel for playback.
#[tauri::command]
pub fn read_audio_window(
    shell: State<ShellStore>,
    id: String,
    channel: Option<String>,
    offset_seconds: Option<f64>,
    seconds: Option<f64>,
) -> Result<AudioWindowDto, String> {
    let uuid = Uuid::parse_str(id.trim()).map_err(|_| "Meeting id must be a GUID.".to_string())?;
    let file = if channel
        .as_deref()
        .is_some_and(|value| value.eq_ignore_ascii_case("system"))
    {
        "sys.wav"
    } else {
        "mic.wav"
    };
    audio_window(
        &shell.store.meeting_dir(uuid).join(file),
        offset_seconds.unwrap_or(0.0),
        seconds.unwrap_or(DEFAULT_WINDOW_SECONDS),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use biscotti_core::{new_channel_id, new_meeting_key, EncryptedAudioWriter};

    fn write(path: &Path, pcm: &[u8]) {
        let mut writer =
            EncryptedAudioWriter::create(path, &new_meeting_key(), new_channel_id()).unwrap();
        writer.append(pcm).unwrap();
        writer.finish().unwrap();
    }

    #[test]
    fn windows_are_bounded_and_decoded() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mic.wav");
        let pcm: Vec<u8> = (0..(BYTES_PER_SECOND * 3) as usize)
            .map(|i| (i % 251) as u8)
            .collect();
        write(&path, &pcm);

        let window = audio_window(&path, 1.0, 1.0).unwrap();
        assert_eq!(window.sample_rate, 16_000);
        assert!((window.total_seconds - 3.0).abs() < 1e-9);
        assert!((window.offset_seconds - 1.0).abs() < 1e-9);
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(window.pcm_base64)
            .unwrap();
        assert_eq!(
            decoded,
            pcm[BYTES_PER_SECOND as usize..(BYTES_PER_SECOND * 2) as usize]
        );
    }

    #[test]
    fn offsets_and_lengths_are_clamped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sys.wav");
        write(&path, &vec![0u8; (BYTES_PER_SECOND * 2) as usize]);

        let window = audio_window(&path, -5.0, 9_999.0).unwrap();
        assert_eq!(window.offset_seconds, 0.0);
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(window.pcm_base64)
            .unwrap();
        assert_eq!(decoded.len(), (BYTES_PER_SECOND * 2) as usize);

        let past_end = audio_window(&path, 99.0, 30.0).unwrap();
        assert!((past_end.offset_seconds - 2.0).abs() < 1e-9);
        assert!(past_end.pcm_base64.is_empty());
    }

    #[test]
    fn a_missing_file_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        assert!(audio_window(&dir.path().join("mic.wav"), 0.0, 30.0).is_err());
    }
}
