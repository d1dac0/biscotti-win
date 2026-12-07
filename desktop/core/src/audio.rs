//! Authenticated encryption for meeting audio.
//!
//! This is the Rust port of the .NET `EncryptedAudioWriter`/`EncryptedAudioReader`
//! container, so old and new recordings share one format:
//!
//! ```text
//! "BISCWAV1" | version u8 | sample rate i32 | channels u16 | bits u16
//!            | channel id u32 | frame size i32 | wrapped key len u16 | DPAPI-wrapped key
//! then per frame: plaintext len i32 | AES-256-GCM ciphertext | 16-byte tag
//! ```
//!
//! The 256-bit meeting key is random per meeting and only ever persisted
//! wrapped by DPAPI (current user). The nonce is the channel id plus the frame
//! index, and the header, frame index and plaintext length are authenticated.

use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;

use aes_gcm::aead::{AeadInPlace, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce, Tag};
use zeroize::Zeroize;

use crate::crypto;
use crate::{Error, Result};

/// Container magic; also what tells encrypted audio from a legacy WAV.
pub const AUDIO_MAGIC: &[u8; 8] = b"BISCWAV1";
/// Container format version.
pub const AUDIO_VERSION: u8 = 1;
/// PCM format written by the recorder.
pub const SAMPLE_RATE: u32 = 16_000;
/// Channel count of each audio stream.
pub const CHANNELS: u16 = 1;
/// Bits per sample of each audio stream.
pub const BITS_PER_SAMPLE: u16 = 16;
/// Plaintext bytes per encrypted frame (128 ms at 16 kHz mono).
pub const FRAME_SIZE: usize = 4_096;
/// AES-GCM tag length.
pub const TAG_SIZE: usize = 16;
/// Fixed header bytes before the wrapped key.
pub const HEADER_PREFIX_SIZE: usize = 8 + 1 + 4 + 2 + 2 + 4 + 4 + 2;
/// Meeting key length.
pub const KEY_SIZE: usize = 32;

fn invalid(message: impl Into<String>) -> Error {
    Error::InvalidInput(message.into())
}

fn file_error(source: std::io::Error) -> Error {
    Error::InvalidInput(format!("audio file error: {source}"))
}

/// Generates a fresh 256-bit meeting key.
pub fn new_meeting_key() -> [u8; KEY_SIZE] {
    let mut key = [0u8; KEY_SIZE];
    getrandom::fill(&mut key).expect("the OS random generator is available on Windows");
    key
}

/// Generates a random 32-bit channel id.
pub fn new_channel_id() -> u32 {
    let mut bytes = [0u8; 4];
    getrandom::fill(&mut bytes).expect("the OS random generator is available on Windows");
    u32::from_be_bytes(bytes)
}

/// Whether the file starts with the encrypted-audio magic.
pub fn is_encrypted(path: &Path) -> bool {
    let mut magic = [0u8; 8];
    match File::open(path) {
        Ok(mut file) => file.read_exact(&mut magic).is_ok() && &magic == AUDIO_MAGIC,
        Err(_) => false,
    }
}

fn make_nonce(channel_id: u32, index: u64) -> [u8; 12] {
    let mut nonce = [0u8; 12];
    nonce[..4].copy_from_slice(&channel_id.to_be_bytes());
    nonce[4..].copy_from_slice(&index.to_be_bytes());
    nonce
}

fn make_aad(header: &[u8], index: u64, length: usize) -> Vec<u8> {
    let mut aad = Vec::with_capacity(header.len() + 12);
    aad.extend_from_slice(header);
    aad.extend_from_slice(&index.to_be_bytes());
    aad.extend_from_slice(&(length as i32).to_le_bytes());
    aad
}

fn cipher(key: &[u8; KEY_SIZE]) -> Result<Aes256Gcm> {
    Aes256Gcm::new_from_slice(key).map_err(|_| invalid("invalid meeting key"))
}

/// Streaming encrypted writer for one channel.
pub struct EncryptedAudioWriter {
    file: File,
    key: [u8; KEY_SIZE],
    header: Vec<u8>,
    channel_id: u32,
    pending: Vec<u8>,
    frame_index: u64,
    pcm_bytes: u64,
    closed: bool,
}

impl EncryptedAudioWriter {
    /// Creates the container at `path`, writing and flushing the header first.
    pub fn create(path: &Path, meeting_key: &[u8; KEY_SIZE], channel_id: u32) -> Result<Self> {
        let wrapped = crypto::protect(meeting_key)?;
        let mut header = Vec::with_capacity(HEADER_PREFIX_SIZE + wrapped.len());
        header.extend_from_slice(AUDIO_MAGIC);
        header.push(AUDIO_VERSION);
        header.extend_from_slice(&(SAMPLE_RATE as i32).to_le_bytes());
        header.extend_from_slice(&CHANNELS.to_le_bytes());
        header.extend_from_slice(&BITS_PER_SAMPLE.to_le_bytes());
        header.extend_from_slice(&channel_id.to_le_bytes());
        header.extend_from_slice(&(FRAME_SIZE as i32).to_le_bytes());
        header.extend_from_slice(&(wrapped.len() as u16).to_le_bytes());
        header.extend_from_slice(&wrapped);

        let mut file = File::create(path).map_err(file_error)?;
        file.write_all(&header).map_err(file_error)?;
        file.flush().map_err(file_error)?;
        file.sync_all().map_err(file_error)?;
        Ok(Self {
            file,
            key: *meeting_key,
            header,
            channel_id,
            pending: Vec::with_capacity(FRAME_SIZE),
            frame_index: 0,
            pcm_bytes: 0,
            closed: false,
        })
    }

    /// Plaintext PCM bytes accepted so far.
    pub fn pcm_bytes(&self) -> u64 {
        self.pcm_bytes
    }

    /// The channel id stored in the header.
    pub fn channel_id(&self) -> u32 {
        self.channel_id
    }

    /// Appends PCM, encrypting every complete frame.
    pub fn append(&mut self, pcm: &[u8]) -> Result<()> {
        if self.closed {
            return Err(invalid("the audio writer is closed"));
        }
        self.pcm_bytes += pcm.len() as u64;
        let mut input = pcm;
        while !input.is_empty() {
            let copy = (FRAME_SIZE - self.pending.len()).min(input.len());
            self.pending.extend_from_slice(&input[..copy]);
            input = &input[copy..];
            if self.pending.len() == FRAME_SIZE {
                self.write_frame()?;
            }
        }
        Ok(())
    }

    fn write_frame(&mut self) -> Result<()> {
        let length = self.pending.len();
        let mut buffer = self.pending.clone();
        let nonce = make_nonce(self.channel_id, self.frame_index);
        let aad = make_aad(&self.header, self.frame_index, length);
        let cipher = cipher(&self.key)?;
        let tag: Tag = cipher
            .encrypt_in_place_detached(Nonce::from_slice(&nonce), &aad, &mut buffer)
            .map_err(|_| invalid("audio encryption failed"))?;

        self.file.write_all(&(length as i32).to_le_bytes()).map_err(file_error)?;
        self.file.write_all(&buffer).map_err(file_error)?;
        self.file.write_all(tag.as_slice()).map_err(file_error)?;
        self.file.flush().map_err(file_error)?;

        buffer.zeroize();
        self.pending.clear();
        self.frame_index += 1;
        Ok(())
    }

    /// Flushes the final partial frame and closes the container.
    pub fn close(mut self) -> Result<()> {
        self.finish()
    }

    /// Flushes the final partial frame and seals the container.
    pub fn finish(&mut self) -> Result<()> {
        if self.closed {
            return Ok(());
        }
        if !self.pending.is_empty() {
            self.write_frame()?;
        }
        self.file.flush().map_err(file_error)?;
        self.file.sync_all().map_err(file_error)?;
        self.key.zeroize();
        self.pending.zeroize();
        self.closed = true;
        Ok(())
    }
}

impl Drop for EncryptedAudioWriter {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

/// Reads an encrypted channel back.
///
/// Frames are authenticated and decrypted on open; a truncated tail keeps the
/// preceding frames and sets [`EncryptedAudioReader::truncated`], while a bad
/// tag is an error.
pub struct EncryptedAudioReader {
    header: Vec<u8>,
    key: [u8; KEY_SIZE],
    channel_id: u32,
    pcm: Vec<u8>,
    truncated: bool,
}

impl EncryptedAudioReader {
    /// Opens and authenticates every complete frame.
    pub fn open(path: &Path) -> Result<Self> {
        let mut file = File::open(path).map_err(file_error)?;
        let mut prefix = [0u8; HEADER_PREFIX_SIZE];
        file.read_exact(&mut prefix)
            .map_err(|_| invalid("the audio file is not an encrypted container"))?;
        if &prefix[..8] != AUDIO_MAGIC {
            return Err(invalid("the audio file is not an encrypted container"));
        }
        if prefix[8] != AUDIO_VERSION {
            return Err(invalid(format!(
                "unsupported audio container version {}",
                prefix[8]
            )));
        }
        let sample_rate = i32::from_le_bytes(prefix[9..13].try_into().expect("four bytes"));
        let channels = u16::from_le_bytes(prefix[13..15].try_into().expect("two bytes"));
        let bits = u16::from_le_bytes(prefix[15..17].try_into().expect("two bytes"));
        if sample_rate != SAMPLE_RATE as i32 || channels != CHANNELS || bits != BITS_PER_SAMPLE {
            return Err(invalid("unsupported audio format in the container"));
        }
        let channel_id = u32::from_le_bytes(prefix[17..21].try_into().expect("four bytes"));
        let frame_size = i32::from_le_bytes(prefix[21..25].try_into().expect("four bytes"));
        let wrapped_len =
            u16::from_le_bytes(prefix[25..27].try_into().expect("two bytes")) as usize;

        let mut wrapped = vec![0u8; wrapped_len];
        file.read_exact(&mut wrapped).map_err(file_error)?;
        let mut header = prefix.to_vec();
        header.extend_from_slice(&wrapped);

        let key_bytes = crypto::unprotect(&wrapped)?;
        if key_bytes.len() != KEY_SIZE {
            return Err(invalid("the wrapped meeting key has the wrong size"));
        }
        let mut key = [0u8; KEY_SIZE];
        key.copy_from_slice(&key_bytes);

        let cipher = cipher(&key)?;
        let mut pcm = Vec::new();
        let mut truncated = false;
        let mut index = 0u64;
        loop {
            let mut length_bytes = [0u8; 4];
            match file.read_exact(&mut length_bytes) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => break,
                Err(error) => return Err(file_error(error)),
            }
            let length =
                i32::from_le_bytes(length_bytes).max(0) as usize;
            if length == 0 || length > frame_size as usize {
                return Err(invalid("invalid audio frame length"));
            }
            let mut buffer = vec![0u8; length];
            let mut tag = [0u8; TAG_SIZE];
            if file.read_exact(&mut buffer).is_err() || file.read_exact(&mut tag).is_err() {
                truncated = true;
                break;
            }
            let nonce = make_nonce(channel_id, index);
            let aad = make_aad(&header, index, length);
            cipher
                .decrypt_in_place_detached(
                    Nonce::from_slice(&nonce),
                    &aad,
                    &mut buffer,
                    Tag::from_slice(&tag),
                )
                .map_err(|_| {
                    invalid("audio authentication failed: the file is corrupted or was changed")
                })?;
            pcm.extend_from_slice(&buffer);
            index += 1;
        }

        Ok(Self {
            header,
            key,
            channel_id,
            pcm,
            truncated,
        })
    }

    /// Decrypted PCM bytes.
    pub fn pcm(&self) -> &[u8] {
        &self.pcm
    }

    /// Authenticated PCM length.
    pub fn pcm_len(&self) -> u64 {
        self.pcm.len() as u64
    }

    /// Whether the file ended in an incomplete frame (that tail was dropped).
    pub fn truncated(&self) -> bool {
        self.truncated
    }

    /// The channel id from the header.
    pub fn channel_id(&self) -> u32 {
        self.channel_id
    }

    /// The raw header (the authenticated context).
    pub fn header(&self) -> &[u8] {
        &self.header
    }

    /// A bounded window of PCM, as the live worker needs.
    pub fn read_window(&self, offset: u64, len: usize) -> Vec<u8> {
        let start = (offset as usize).min(self.pcm.len());
        let end = (start + len).min(self.pcm.len());
        self.pcm[start..end].to_vec()
    }

    /// Re-reads the file from scratch (the file may have grown).
    pub fn refresh(&mut self, path: &Path) -> Result<()> {
        *self = Self::open(path)?;
        Ok(())
    }
}

impl Drop for EncryptedAudioReader {
    fn drop(&mut self) {
        self.key.zeroize();
        self.pcm.zeroize();
    }
}

/// Writes a plaintext WAV-compatible window with the standard 44-byte header.
pub fn wav_window(pcm: &[u8]) -> Vec<u8> {
    audio_wav::wav_bytes(pcm)
}

/// A small WAV helper kept here so the audio container owns its PCM format.
pub(crate) mod audio_wav {
    use super::{BITS_PER_SAMPLE, CHANNELS, SAMPLE_RATE};

    /// Wraps 16 kHz mono 16-bit PCM in a RIFF/WAVE header.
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
        out.extend_from_slice(&1u16.to_le_bytes());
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
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pcm(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i % 251) as u8).collect()
    }

    #[test]
    fn multi_frame_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mic.wav");
        let key = new_meeting_key();
        let channel = new_channel_id();
        let data = pcm(FRAME_SIZE * 2 + 123);

        let mut writer = EncryptedAudioWriter::create(&path, &key, channel).unwrap();
        writer.append(&data[..1_000]).unwrap();
        writer.append(&data[1_000..]).unwrap();
        assert_eq!(writer.pcm_bytes(), data.len() as u64);
        writer.close().unwrap();

        let mut reader = EncryptedAudioReader::open(&path).unwrap();
        assert_eq!(reader.pcm(), &data[..]);
        assert_eq!(reader.channel_id(), channel);
        assert!(!reader.truncated());
        assert_eq!(reader.read_window(FRAME_SIZE as u64, 10), data[FRAME_SIZE..FRAME_SIZE + 10]);
        reader.refresh(&path).unwrap();
        assert_eq!(reader.pcm_len(), data.len() as u64);
    }

    #[test]
    fn an_empty_recording_is_a_header_only_container() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sys.wav");
        let writer = EncryptedAudioWriter::create(&path, &new_meeting_key(), 7).unwrap();
        writer.close().unwrap();
        let reader = EncryptedAudioReader::open(&path).unwrap();
        assert_eq!(reader.pcm_len(), 0);
    }

    #[test]
    fn the_file_does_not_contain_the_plaintext() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mic.wav");
        let data = vec![0x42u8; FRAME_SIZE];
        let mut writer =
            EncryptedAudioWriter::create(&path, &new_meeting_key(), 1).unwrap();
        writer.append(&data).unwrap();
        writer.close().unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[..8], AUDIO_MAGIC);
        assert!(!bytes.windows(64).any(|window| window == &data[..64]));
    }

    #[test]
    fn a_tampered_frame_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mic.wav");
        let mut writer =
            EncryptedAudioWriter::create(&path, &new_meeting_key(), 1).unwrap();
        writer.append(&pcm(FRAME_SIZE)).unwrap();
        writer.close().unwrap();

        let mut bytes = std::fs::read(&path).unwrap();
        let last = bytes.len() - TAG_SIZE - 1;
        bytes[last] ^= 0xff;
        std::fs::write(&path, &bytes).unwrap();
        let error = match EncryptedAudioReader::open(&path) {
            Ok(_) => panic!("tampered audio must not open"),
            Err(error) => error,
        };
        assert!(error.to_string().contains("authentication"));
    }

    #[test]
    fn a_truncated_tail_keeps_earlier_frames() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mic.wav");
        let data = pcm(FRAME_SIZE * 2);
        let mut writer =
            EncryptedAudioWriter::create(&path, &new_meeting_key(), 1).unwrap();
        writer.append(&data).unwrap();
        writer.close().unwrap();

        let bytes = std::fs::read(&path).unwrap();
        std::fs::write(&path, &bytes[..bytes.len() - 10]).unwrap();
        let reader = EncryptedAudioReader::open(&path).unwrap();
        assert!(reader.truncated());
        assert_eq!(reader.pcm(), &data[..FRAME_SIZE]);
    }

    #[test]
    fn a_wrong_magic_or_plain_wav_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("plain.wav");
        std::fs::write(&path, audio_wav::wav_bytes(&pcm(100))).unwrap();
        assert!(!is_encrypted(&path));
        assert!(EncryptedAudioReader::open(&path).is_err());

        let encrypted = dir.path().join("enc.wav");
        let writer = EncryptedAudioWriter::create(&encrypted, &new_meeting_key(), 1).unwrap();
        writer.close().unwrap();
        assert!(is_encrypted(&encrypted));
    }

    #[test]
    fn wav_windows_have_the_standard_header() {
        let wav = wav_window(&pcm(320));
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(wav[40..44].try_into().unwrap()), 320);
    }
}
