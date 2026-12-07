//! Whisper model catalog, the on-disk model store and resumable downloads.
//!
//! Ported from `Biscotti.Core/Transcription/ModelStore.cs`: models live under
//! `%LOCALAPPDATA%\BiscottiWin\Models`, downloads stream into `.part` files and
//! are renamed only after a completeness check, and a present-but-truncated
//! model is moved aside so downloading is also the repair path.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::error::{Result, TranscriptionError};

/// Bytes reserved beyond the model itself before a download starts.
const DISK_MARGIN_BYTES: u64 = 100_000_000;
/// Minimum plausible model size; anything smaller is a broken file.
const MIN_MODEL_BYTES: u64 = 1_000_000;
/// A model may be up to 10% smaller than its approximate size and still count.
const SIZE_TOLERANCE: f64 = 0.9;

/// Base URL of the whisper.cpp GGML models.
pub const DEFAULT_BASE_URL: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/";

/// One supported Whisper GGML model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WhisperModel {
    pub id: &'static str,
    pub display_name: &'static str,
    /// File name under the Hugging Face whisper.cpp repository.
    pub file_name: &'static str,
    pub approx_bytes: u64,
}

impl WhisperModel {
    /// Best accuracy, ~1.6 GB.
    pub const LARGE_V3_TURBO: Self = Self {
        id: "large-v3-turbo",
        display_name: "Whisper Large v3 Turbo (best, ~1.6 GB)",
        file_name: "ggml-large-v3-turbo.bin",
        approx_bytes: 1_620_000_000,
    };

    /// Fast, ~466 MB.
    pub const SMALL: Self = Self {
        id: "small",
        display_name: "Whisper Small (fast, ~466 MB)",
        file_name: "ggml-small.bin",
        approx_bytes: 466_000_000,
    };

    pub fn all() -> &'static [WhisperModel] {
        &[Self::LARGE_V3_TURBO, Self::SMALL]
    }

    /// Looks a model up by id (`large-v3-turbo`, `small`).
    pub fn by_id(id: &str) -> Option<Self> {
        Self::all().iter().copied().find(|m| m.id == id)
    }

    /// Smallest size a complete file can have.
    fn size_floor(&self) -> u64 {
        ((self.approx_bytes as f64) * SIZE_TOLERANCE) as u64
    }
}

/// Progress of one download: fraction in `0..=1` plus a human phase line.
#[derive(Debug, Clone, PartialEq)]
pub struct DownloadProgress {
    pub fraction: f64,
    pub phase: String,
}

/// One HTTP response for the downloader.
pub struct DownloadResponse {
    /// HTTP status code.
    pub status: u16,
    /// `Content-Length` of this response body.
    pub content_length: Option<u64>,
    /// First byte of `Content-Range`, when the server resumed.
    pub content_range_from: Option<u64>,
    /// Response body.
    pub body: Box<dyn Read>,
}

/// Fetches model bytes. Tests substitute a memory-backed source; the app uses
/// [`HttpDownloadSource`].
pub trait DownloadSource {
    /// GETs `url`, optionally asking for bytes starting at `range_from`.
    fn get(&self, url: &str, range_from: Option<u64>) -> Result<DownloadResponse>;
}

/// HTTP download source backed by `ureq`.
#[cfg(feature = "download")]
pub struct HttpDownloadSource {
    timeout: Duration,
}

#[cfg(feature = "download")]
impl Default for HttpDownloadSource {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(feature = "download")]
impl HttpDownloadSource {
    pub fn new() -> Self {
        Self {
            timeout: Duration::from_secs(30 * 60),
        }
    }

    /// Sets the whole-request timeout (30 minutes by default).
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }
}

#[cfg(feature = "download")]
impl DownloadSource for HttpDownloadSource {
    fn get(&self, url: &str, range_from: Option<u64>) -> Result<DownloadResponse> {
        let agent = ureq::AgentBuilder::new().timeout(self.timeout).build();
        let mut request = agent.get(url);
        if let Some(from) = range_from {
            request = request.set("Range", &format!("bytes={from}-"));
        }

        let to_response = |response: ureq::Response| -> Result<DownloadResponse> {
            let status = response.status();
            let content_length = response
                .header("Content-Length")
                .and_then(|v| v.parse::<u64>().ok());
            let content_range_from = response
                .header("Content-Range")
                .and_then(|v| v.split_once("bytes ").map(|(_, rest)| rest))
                .and_then(|v| v.split_once('-'))
                .and_then(|(from, _)| from.parse::<u64>().ok());
            Ok(DownloadResponse {
                status,
                content_length,
                content_range_from,
                body: Box::new(response.into_reader()),
            })
        };

        match request.call() {
            Ok(response) => to_response(response),
            // ureq reports HTTP errors as Err(Status) but still hands back
            // the response so callers can inspect 416 and friends.
            Err(ureq::Error::Status(_, response)) => to_response(response),
            Err(ureq::Error::Transport(transport)) => {
                Err(TranscriptionError::Download(transport.to_string()))
            }
        }
    }
}

/// The model directory on disk.
pub struct ModelStore {
    dir: PathBuf,
    base_url: String,
}

impl ModelStore {
    /// Store rooted at the app data directory (`...\BiscottiWin\Models`).
    pub fn app_data_default() -> Self {
        let root = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join("BiscottiWin");
        Self::new(root.join("Models"))
    }

    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            base_url: DEFAULT_BASE_URL.to_string(),
        }
    }

    /// Overrides the model base URL (mirrors, tests).
    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into();
        self
    }

    pub fn directory(&self) -> &Path {
        &self.dir
    }

    pub fn model_path(&self, model: WhisperModel) -> PathBuf {
        self.dir.join(model.file_name)
    }

    /// Whether a plausibly complete model file is present.
    ///
    /// Presence alone is not enough: a truncated mid-write file must not pass
    /// as downloaded. The 10% tolerance keeps the approximate size constants
    /// from false-flagging a legitimate file.
    pub fn is_downloaded(&self, model: WhisperModel) -> bool {
        let path = self.model_path(model);
        match fs::metadata(&path) {
            Ok(meta) => meta.len() >= model.size_floor().max(MIN_MODEL_BYTES),
            Err(_) => false,
        }
    }

    /// Free bytes on the volume holding the model directory.
    pub fn available_disk_bytes(&self) -> u64 {
        let probe = self
            .dir
            .ancestors()
            .find(|p| p.exists())
            .unwrap_or(Path::new("."));
        fs2::available_space(probe).unwrap_or(0)
    }

    /// Moves an incomplete model file aside (timestamped) so it can be
    /// replaced. Returns the new path when something was moved.
    pub fn move_corrupt_aside(&self, model: WhisperModel) -> Option<PathBuf> {
        let target = self.model_path(model);
        if !target.exists() {
            return None;
        }
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let aside = target.with_file_name(format!("{}.corrupt-{stamp}", model.file_name));
        match fs::rename(&target, &aside) {
            Ok(()) => Some(aside),
            Err(_) => None,
        }
    }

    /// Makes sure the model is on disk, downloading (or resuming) it if needed.
    ///
    /// Returns the model path. `progress` receives phase updates.
    pub fn ensure_downloaded(
        &self,
        model: WhisperModel,
        source: &dyn DownloadSource,
        mut progress: impl FnMut(DownloadProgress),
    ) -> Result<PathBuf> {
        let target = self.model_path(model);
        if self.is_downloaded(model) {
            return Ok(target);
        }

        fs::create_dir_all(&self.dir)?;
        let tmp = target.with_file_name(format!("{}.part", model.file_name));
        let existing = fs::metadata(&tmp).map(|m| m.len()).unwrap_or(0);

        let needed = model.approx_bytes + DISK_MARGIN_BYTES;
        let available = self.available_disk_bytes();
        if available < needed {
            return Err(TranscriptionError::InsufficientDisk { needed, available });
        }
        self.move_corrupt_aside(model);

        let url = format!("{}{}", self.base_url, model.file_name);
        let response = source.get(&url, (existing > 0).then_some(existing))?;

        if response.status == 416 {
            let _ = fs::remove_file(&tmp);
            return Err(TranscriptionError::Download(
                "the partial model could not be resumed; retry to start a fresh download"
                    .to_string(),
            ));
        }
        if !(200..300).contains(&response.status) {
            return Err(TranscriptionError::Download(format!(
                "model server answered HTTP {}",
                response.status
            )));
        }

        let resume = response.status == 206;
        let existing = if resume { existing } else { 0 };
        if resume {
            let from = response.content_range_from;
            if from != Some(existing) {
                return Err(TranscriptionError::Download(
                    "the model server returned an invalid download range; retry".to_string(),
                ));
            }
        }
        let total = response.content_length.unwrap_or(0) + existing;

        progress(DownloadProgress {
            fraction: 0.0,
            phase: format!("Downloading {}…", model.display_name),
        });

        let mut body = response.body;
        let mut out = if resume {
            fs::OpenOptions::new().append(true).open(&tmp)?
        } else {
            fs::File::create(&tmp)?
        };
        let mut buffer = vec![0u8; 1 << 20];
        let mut done = existing;
        loop {
            let read = body.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            out.write_all(&buffer[..read])?;
            done += read as u64;
            if total > 0 {
                progress(DownloadProgress {
                    fraction: done as f64 / total as f64,
                    phase: format!("Downloading {}…", model.display_name),
                });
            }
        }
        out.flush()?;
        drop(out);

        let written = fs::metadata(&tmp).map(|m| m.len()).unwrap_or(0);
        let floor = model.size_floor().max(MIN_MODEL_BYTES);
        if written < floor || (total > 0 && written != total) {
            let _ = fs::remove_file(&tmp);
            return Err(TranscriptionError::Download(
                "the model download was incomplete; retry to download a fresh copy".to_string(),
            ));
        }
        fs::rename(&tmp, &target)?;
        Ok(target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_looks_up_by_id() {
        assert_eq!(WhisperModel::by_id("small"), Some(WhisperModel::SMALL));
        assert_eq!(WhisperModel::by_id("nope"), None);
        assert_eq!(WhisperModel::all().len(), 2);
    }
}
