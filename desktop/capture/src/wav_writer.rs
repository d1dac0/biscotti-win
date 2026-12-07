//! Streaming 16-bit PCM WAV output behind a [`Sink`] trait.
//!
//! The recorder writes through [`Sink`] so the storage layer can wrap it in an
//! encrypted sink without the capture crate knowing anything about keys. The
//! bundled [`WavWriter`] keeps the RIFF and `data` sizes up to date after every
//! append, so a crash mid-meeting still leaves a readable file up to the last
//! written frame (the .NET recorder learned this in issue #12).

use std::fs::File;
use std::io::{self, Seek, SeekFrom, Write};
use std::path::Path;

/// Destination for resampled 16-bit mono PCM.
pub trait Sink: Send {
    /// Appends PCM samples. Called from the channel's capture thread.
    fn write(&mut self, pcm: &[i16]) -> io::Result<()>;

    /// Finalises the destination (header fix-ups, flush, close).
    fn finish(&mut self) -> io::Result<()>;
}

/// Layout of the WAV file the writer produces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WavSpec {
    /// Sample rate in Hz.
    pub sample_rate: u32,
    /// Channel count. Capture always uses one.
    pub channels: u16,
}

impl WavSpec {
    /// The capture output format: 16 kHz mono.
    pub const MONO_16K: Self = Self {
        sample_rate: 16_000,
        channels: 1,
    };

    /// Bytes per second.
    pub fn byte_rate(&self) -> u32 {
        self.sample_rate * u32::from(self.channels) * 2
    }

    /// Bytes per frame.
    pub fn block_align(&self) -> u16 {
        self.channels * 2
    }
}

impl Default for WavSpec {
    fn default() -> Self {
        Self::MONO_16K
    }
}

const HEADER_BYTES: u64 = 44;

/// Writes a streaming 16-bit PCM WAV file to any seekable writer.
pub struct WavWriter<W: Write + Seek> {
    writer: W,
    spec: WavSpec,
    data_bytes: u64,
}

impl WavWriter<File> {
    /// Creates (or truncates) a WAV file at `path`.
    pub fn create(path: impl AsRef<Path>, spec: WavSpec) -> io::Result<Self> {
        Self::new(File::create(path)?, spec)
    }
}

impl<W: Write + Seek> WavWriter<W> {
    /// Writes a placeholder header and prepares to stream PCM.
    pub fn new(mut writer: W, spec: WavSpec) -> io::Result<Self> {
        writer.write_all(&header(spec, 0))?;
        Ok(Self {
            writer,
            spec,
            data_bytes: 0,
        })
    }

    /// Appends PCM samples and refreshes the sizes in the header.
    pub fn append(&mut self, pcm: &[i16]) -> io::Result<()> {
        if pcm.is_empty() {
            return Ok(());
        }
        let mut buffer = [0_u8; 1024];
        for chunk in pcm.chunks(512) {
            for (index, sample) in chunk.iter().enumerate() {
                buffer[index * 2..index * 2 + 2].copy_from_slice(&sample.to_le_bytes());
            }
            self.writer.write_all(&buffer[..chunk.len() * 2])?;
        }
        self.data_bytes += (pcm.len() * 2) as u64;
        self.rewrite_sizes()
    }

    /// Flushes and rewrites the header one last time.
    pub fn finalize(&mut self) -> io::Result<()> {
        self.rewrite_sizes()?;
        self.writer.flush()
    }

    /// Number of PCM bytes written so far.
    pub fn data_bytes(&self) -> u64 {
        self.data_bytes
    }

    /// The format this writer emits.
    pub fn spec(&self) -> WavSpec {
        self.spec
    }

    /// Returns the underlying writer. Call [`finalize`](Self::finalize) first.
    pub fn into_inner(self) -> W {
        self.writer
    }

    fn rewrite_sizes(&mut self) -> io::Result<()> {
        // WAV sizes are 32-bit; a longer meeting is already beyond the format.
        let data_bytes = u32::try_from(self.data_bytes).unwrap_or(u32::MAX - 36);
        let riff_bytes = 36_u32.saturating_add(data_bytes);
        let end = HEADER_BYTES + u64::from(data_bytes);
        self.writer.seek(SeekFrom::Start(4))?;
        self.writer.write_all(&riff_bytes.to_le_bytes())?;
        self.writer.seek(SeekFrom::Start(40))?;
        self.writer.write_all(&data_bytes.to_le_bytes())?;
        self.writer.seek(SeekFrom::Start(end))?;
        Ok(())
    }
}

impl<W: Write + Seek + Send> Sink for WavWriter<W> {
    fn write(&mut self, pcm: &[i16]) -> io::Result<()> {
        self.append(pcm)
    }

    fn finish(&mut self) -> io::Result<()> {
        self.finalize()
    }
}

fn header(spec: WavSpec, data_bytes: u32) -> [u8; 44] {
    let mut bytes = [0_u8; 44];
    bytes[0..4].copy_from_slice(b"RIFF");
    bytes[4..8].copy_from_slice(&(36_u32.saturating_add(data_bytes)).to_le_bytes());
    bytes[8..12].copy_from_slice(b"WAVE");
    bytes[12..16].copy_from_slice(b"fmt ");
    bytes[16..20].copy_from_slice(&16_u32.to_le_bytes());
    bytes[20..22].copy_from_slice(&1_u16.to_le_bytes()); // PCM
    bytes[22..24].copy_from_slice(&spec.channels.to_le_bytes());
    bytes[24..28].copy_from_slice(&spec.sample_rate.to_le_bytes());
    bytes[28..32].copy_from_slice(&spec.byte_rate().to_le_bytes());
    bytes[32..34].copy_from_slice(&spec.block_align().to_le_bytes());
    bytes[34..36].copy_from_slice(&16_u16.to_le_bytes()); // bits per sample
    bytes[36..40].copy_from_slice(b"data");
    bytes[40..44].copy_from_slice(&data_bytes.to_le_bytes());
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn u32_at(bytes: &[u8], offset: usize) -> u32 {
        u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
    }

    fn u16_at(bytes: &[u8], offset: usize) -> u16 {
        u16::from_le_bytes(bytes[offset..offset + 2].try_into().unwrap())
    }

    #[test]
    fn empty_file_has_a_valid_header() {
        let mut writer = WavWriter::new(Cursor::new(Vec::new()), WavSpec::MONO_16K).unwrap();
        writer.finalize().unwrap();
        let bytes = writer.into_inner().into_inner();
        assert_eq!(bytes.len(), 44);
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(u32_at(&bytes, 4), 36);
        assert_eq!(&bytes[8..12], b"WAVE");
        assert_eq!(&bytes[12..16], b"fmt ");
        assert_eq!(u32_at(&bytes, 16), 16);
        assert_eq!(u16_at(&bytes, 20), 1);
        assert_eq!(u16_at(&bytes, 22), 1);
        assert_eq!(u32_at(&bytes, 24), 16_000);
        assert_eq!(u32_at(&bytes, 28), 32_000);
        assert_eq!(u16_at(&bytes, 32), 2);
        assert_eq!(u16_at(&bytes, 34), 16);
        assert_eq!(&bytes[36..40], b"data");
        assert_eq!(u32_at(&bytes, 40), 0);
    }

    #[test]
    fn append_updates_sizes_after_every_block() {
        let mut writer = WavWriter::new(Cursor::new(Vec::new()), WavSpec::MONO_16K).unwrap();
        writer.append(&[0, 1, 2, 3]).unwrap();
        let cursor = writer.into_inner();
        let bytes = cursor.get_ref();
        assert_eq!(u32_at(bytes, 40), 8);
        assert_eq!(u32_at(bytes, 4), 36 + 8);
    }

    #[test]
    fn samples_are_little_endian_pcm() {
        let mut writer = WavWriter::new(Cursor::new(Vec::new()), WavSpec::MONO_16K).unwrap();
        writer.append(&[-2, 256]).unwrap();
        writer.finalize().unwrap();
        let bytes = writer.into_inner().into_inner();
        assert_eq!(&bytes[44..46], &(-2_i16).to_le_bytes());
        assert_eq!(&bytes[46..48], &256_i16.to_le_bytes());
    }

    #[test]
    fn sink_trait_writes_and_finishes() {
        let mut writer = WavWriter::new(Cursor::new(Vec::new()), WavSpec::MONO_16K).unwrap();
        Sink::write(&mut writer, &[1, 2, 3]).unwrap();
        Sink::finish(&mut writer).unwrap();
        let bytes = writer.into_inner().into_inner();
        assert_eq!(bytes.len(), 44 + 6);
        assert_eq!(u32_at(&bytes, 40), 6);
    }

    #[test]
    fn many_appends_keep_the_header_coherent() {
        let mut writer = WavWriter::new(Cursor::new(Vec::new()), WavSpec::MONO_16K).unwrap();
        for _ in 0..1_000 {
            writer.append(&[7; 160]).unwrap();
        }
        writer.finalize().unwrap();
        let bytes = writer.into_inner().into_inner();
        assert_eq!(bytes.len(), 44 + 1_000 * 320);
        assert_eq!(u32_at(&bytes, 40), 320_000);
        assert_eq!(u32_at(&bytes, 4), 36 + 320_000);
    }

    #[test]
    fn file_writer_round_trips() {
        let dir = std::env::temp_dir().join(format!(
            "biscotti-capture-wav-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("test.wav");
        let mut writer = WavWriter::create(&path, WavSpec::MONO_16K).unwrap();
        writer.append(&[10, -10, 20, -20]).unwrap();
        writer.finalize().unwrap();
        drop(writer);
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(bytes.len(), 44 + 8);
        assert_eq!(u32_at(&bytes, 40), 8);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
