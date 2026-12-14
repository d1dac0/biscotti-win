//! Local-first meeting storage for Biscotti.
//!
//! This crate is the data layer of the Rust + Tauri app. It replaces the
//! storage half of the .NET `Biscotti.Core` project: meeting models, the
//! `%LOCALAPPDATA%\BiscottiWin` folder layout, crash-safe encrypted writes,
//! tags and in-memory history search.
//!
//! Everything stays on the machine. Audio, transcripts and summaries are
//! never uploaded, and there is no network access in this crate.
//!
//! # Layout
//!
//! ```text
//! %LOCALAPPDATA%\BiscottiWin\
//!   settings.json                  preferences (plaintext, as before)
//!   Meetings\
//!     <meeting-id>\
//!       meeting.json               protected meeting record (v1: envelope)
//!       meeting.md                 legacy human-readable copy (read-only here)
//!       mic.wav, sys.wav           audio, handled by the audio layer
//! ```
//!
//! # Example
//!
//! ```no_run
//! use biscotti_core::{Meeting, Store};
//!
//! # fn main() -> biscotti_core::Result<()> {
//! let store = Store::open_default()?;
//! let mut meeting = Meeting::new("Weekly sync");
//! meeting.add_tag("client");
//! store.create(&meeting)?;
//!
//! for hit in store.search("sync")? {
//!     println!("{} — {}", hit.title, hit.snippet);
//! }
//! # Ok(())
//! # }
//! ```

#![warn(missing_docs)]
#![warn(rust_2018_idioms)]

use std::path::PathBuf;

use uuid::Uuid;

pub mod audio;
pub mod crypto;
pub mod models;
pub mod search;
pub mod store;

pub use crate::audio::{EncryptedAudioReader, EncryptedAudioWriter, is_encrypted, new_channel_id, new_meeting_key};
pub use crate::crypto::{
    protect, protect_text, unprotect, unprotect_text, write_protected_atomic, ENVELOPE_PREFIX,
    LEGACY_PREFIX,
};
pub use crate::models::{
    AppSettings, CaptureStatus, Meeting, MeetingProcessingStatus, MeetingSummary, SpokenLanguage, Tag,
    TagSummary,
    TimestampedNote, Transcript, TranscriptSegment, MAX_TAGS_PER_MEETING, MAX_TAG_LENGTH,
};
pub use crate::search::{search, SearchField, SearchHit};
pub use crate::store::{
    default_data_root, default_meetings_root, LoadProblem, MeetingList, Store, MEETING_JSON,
    SETTINGS_JSON,
};

/// Every failure this crate can report.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// A file or folder could not be accessed.
    #[error("could not {action} {path}: {source}")]
    Io {
        /// What was being attempted, such as `read` or `replace`.
        action: &'static str,
        /// The path involved.
        path: PathBuf,
        /// The underlying operating-system error.
        #[source]
        source: std::io::Error,
    },
    /// A meeting record was not valid JSON, or did not fit the model.
    #[error("could not parse {path}: {source}")]
    Json {
        /// The file that failed to parse.
        path: PathBuf,
        /// The parser's explanation.
        #[source]
        source: serde_json::Error,
    },
    /// No meeting with that id exists under the store's root.
    #[error("meeting {0} was not found")]
    NotFound(Uuid),
    /// A meeting with that id is already stored.
    #[error("meeting {0} already exists")]
    AlreadyExists(Uuid),
    /// Windows could not protect the data with the current user's key.
    #[error("Windows could not protect this data with the current user's key")]
    Protect,
    /// The protected data could not be decrypted.
    ///
    /// DPAPI also verifies integrity, so this covers a different Windows user
    /// or machine, and a modified file.
    #[error(
        "this data could not be decrypted: it belongs to a different Windows user or machine, \
         or the file was modified. Sign in to the Windows profile that created it."
    )]
    Decrypt,
    /// The bytes are not a protected envelope this crate recognises.
    #[error("the file is not protected meeting data")]
    BadEnvelope,
    /// The envelope is one of ours, but from a newer or unknown version.
    #[error("unsupported protected-data version {0}; this build cannot read it")]
    UnsupportedEnvelope(String),
    /// The decrypted bytes were not UTF-8 text.
    #[error("the decrypted data is not UTF-8 text")]
    NotText,
    /// Windows data protection is only available on Windows.
    #[error("Windows data protection is only available on Windows")]
    UnsupportedPlatform,
    /// The caller supplied something the store cannot use.
    #[error("{0}")]
    InvalidInput(String),
}

/// A crate-local result.
pub type Result<T> = std::result::Result<T, Error>;

/// Builds an [`Error::Io`] with the operation and path already attached.
pub(crate) fn io_error(
    action: &'static str,
    path: impl Into<PathBuf>,
    source: std::io::Error,
) -> Error {
    Error::Io {
        action,
        path: path.into(),
        source,
    }
}
