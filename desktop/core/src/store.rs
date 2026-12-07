//! The on-disk meeting store.
//!
//! Meetings live under `%LOCALAPPDATA%\BiscottiWin\Meetings\<id>\meeting.json`,
//! the same folder the .NET app uses, so existing meetings load as they are.
//! Every write is encrypted and atomic; a broken file is reported, never
//! rewritten or deleted.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use uuid::Uuid;
use zeroize::Zeroize;

use crate::crypto;
use crate::models::{AppSettings, Meeting, Tag, TagSummary};
use crate::search::SearchHit;
use crate::{io_error, Error, Result};

/// Folder under the user's local app data that holds everything Biscotti owns.
pub const APP_DIR_NAME: &str = "BiscottiWin";

/// Folder under [`APP_DIR_NAME`] that holds one directory per meeting.
pub const MEETINGS_DIR_NAME: &str = "Meetings";

/// The structured meeting record inside each meeting directory.
pub const MEETING_JSON: &str = "meeting.json";

/// The preferences file, beside the meetings folder.
pub const SETTINGS_JSON: &str = "settings.json";

/// The user's Biscotti folder: `%LOCALAPPDATA%\BiscottiWin`.
///
/// The `LOCALAPPDATA` environment variable is read on every call, which keeps
/// tests and the packaged app on the same code path.
pub fn default_data_root() -> Result<PathBuf> {
    let base = match std::env::var_os("LOCALAPPDATA") {
        Some(path) => PathBuf::from(path),
        None if cfg!(windows) => {
            return Err(Error::InvalidInput(
                "LOCALAPPDATA is not set; the Biscotti data folder cannot be located".to_owned(),
            ))
        }
        None => non_windows_data_dir()?,
    };
    Ok(base.join(APP_DIR_NAME))
}

/// The meetings folder: `%LOCALAPPDATA%\BiscottiWin\Meetings`.
pub fn default_meetings_root() -> Result<PathBuf> {
    Ok(default_data_root()?.join(MEETINGS_DIR_NAME))
}

/// Development fallback for non-Windows builds; the app itself targets Windows.
fn non_windows_data_dir() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("XDG_DATA_HOME") {
        return Ok(PathBuf::from(path));
    }
    match std::env::var_os("HOME") {
        Some(home) => Ok(PathBuf::from(home).join(".local").join("share")),
        None => Err(Error::InvalidInput(
            "neither LOCALAPPDATA nor HOME is set; the data folder cannot be located".to_owned(),
        )),
    }
}

/// A meeting folder that could not be read, left untouched for the user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadProblem {
    /// The file that failed, so the UI can name it.
    pub path: PathBuf,
    /// The meeting the folder belongs to, when the folder name is an id.
    pub meeting_id: Option<Uuid>,
    /// What went wrong, in user-facing words.
    pub message: String,
}

/// Everything [`Store::list`] found: readable meetings and broken folders.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MeetingList {
    /// Meetings that loaded, newest first.
    pub meetings: Vec<Meeting>,
    /// Meeting folders that could not be read.
    pub problems: Vec<LoadProblem>,
}

impl MeetingList {
    /// True when at least one folder needs the user's attention.
    pub fn has_problems(&self) -> bool {
        !self.problems.is_empty()
    }
}

/// The meeting store rooted at one meetings folder.
///
/// Use [`Store::open_default`] in the app and [`Store::open`] with a temp
/// directory in tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Store {
    root: PathBuf,
}

impl Store {
    /// Opens the store at `root`, without creating or touching anything.
    pub fn open(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// Opens the store at `%LOCALAPPDATA%\BiscottiWin\Meetings`.
    pub fn open_default() -> Result<Self> {
        Ok(Self::open(default_meetings_root()?))
    }

    /// The meetings folder this store reads and writes.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The folder holding one meeting's files.
    pub fn meeting_dir(&self, id: Uuid) -> PathBuf {
        self.root.join(id.to_string())
    }

    /// The encrypted record for one meeting.
    pub fn meeting_path(&self, id: Uuid) -> PathBuf {
        self.meeting_dir(id).join(MEETING_JSON)
    }

    /// True when a meeting folder exists for `id`.
    pub fn exists(&self, id: Uuid) -> bool {
        self.meeting_path(id).is_file()
    }

    /// Stores a new meeting. Fails with [`Error::AlreadyExists`] rather than
    /// overwriting an existing folder.
    pub fn create(&self, meeting: &Meeting) -> Result<()> {
        if self.meeting_path(meeting.id).exists() {
            return Err(Error::AlreadyExists(meeting.id));
        }
        self.save(meeting)
    }

    /// Creates and stores a fresh meeting titled `title`.
    pub fn create_new(&self, title: &str) -> Result<Meeting> {
        let meeting = Meeting::new(title);
        self.create(&meeting)?;
        Ok(meeting)
    }

    /// Writes `meeting` to its folder, replacing any previous record atomically.
    pub fn save(&self, meeting: &Meeting) -> Result<()> {
        let dir = self.meeting_dir(meeting.id);
        fs::create_dir_all(&dir).map_err(|source| io_error("create", &dir, source))?;
        let path = dir.join(MEETING_JSON);
        let mut json = serde_json::to_vec_pretty(meeting).map_err(|source| Error::Json {
            path: path.clone(),
            source,
        })?;
        let outcome = crypto::write_protected_atomic(&path, &json);
        json.zeroize();
        outcome
    }

    /// Loads one meeting, decrypting and parsing its record.
    pub fn load(&self, id: Uuid) -> Result<Meeting> {
        let path = self.meeting_path(id);
        match fs::read(&path) {
            Err(source) if source.kind() == io::ErrorKind::NotFound => Err(Error::NotFound(id)),
            Err(source) => Err(io_error("read", &path, source)),
            Ok(envelope) => parse_meeting(&path, &envelope),
        }
    }

    /// Loads every readable meeting, newest first.
    ///
    /// A folder whose `meeting.json` is truncated, tampered with or otherwise
    /// unreadable is reported in [`MeetingList::problems`] and left exactly as
    /// it is; the remaining meetings still load.
    pub fn list(&self) -> Result<MeetingList> {
        let mut result = MeetingList::default();
        let entries = match fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(source) if source.kind() == io::ErrorKind::NotFound => return Ok(result),
            Err(source) => return Err(io_error("list", &self.root, source)),
        };

        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(source) => {
                    result.problems.push(LoadProblem {
                        path: self.root.clone(),
                        meeting_id: None,
                        message: io_error("list", &self.root, source).to_string(),
                    });
                    continue;
                }
            };
            let dir = entry.path();
            if !dir.is_dir() {
                continue;
            }
            let folder = entry.file_name().to_string_lossy().into_owned();
            if folder.starts_with('.') {
                // Import staging folders and other transient directories.
                continue;
            }
            let folder_id = Uuid::parse_str(&folder).ok();
            let path = dir.join(MEETING_JSON);
            if !path.exists() {
                // A folder with audio but no record yet; nothing to show.
                continue;
            }

            let envelope = match fs::read(&path) {
                Ok(envelope) => envelope,
                Err(source) => {
                    result.problems.push(LoadProblem {
                        path: path.clone(),
                        meeting_id: folder_id,
                        message: io_error("read", &path, source).to_string(),
                    });
                    continue;
                }
            };

            match parse_meeting(&path, &envelope) {
                Ok(meeting) if folder_id.is_some_and(|id| id != meeting.id) => {
                    result.problems.push(LoadProblem {
                        path: path.clone(),
                        meeting_id: folder_id,
                        message: format!(
                            "the meeting record names {} but the folder is {}; \
                             the file was left untouched",
                            meeting.id, folder
                        ),
                    });
                }
                Ok(meeting) => result.meetings.push(meeting),
                Err(error) => result.problems.push(LoadProblem {
                    path: path.clone(),
                    meeting_id: folder_id,
                    message: error.to_string(),
                }),
            }
        }

        result.meetings.sort_by(|a, b| {
            b.started_utc
                .cmp(&a.started_utc)
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(result)
    }

    /// Removes a meeting folder, including its audio. Returns `false` when the
    /// meeting did not exist.
    pub fn delete(&self, id: Uuid) -> Result<bool> {
        let dir = self.meeting_dir(id);
        if !dir.exists() {
            return Ok(false);
        }
        fs::remove_dir_all(&dir).map_err(|source| io_error("delete", &dir, source))?;
        Ok(true)
    }

    /// Adds a tag to one meeting. Returns `true` when it was stored.
    pub fn add_tag(&self, id: Uuid, tag: &str) -> Result<bool> {
        let mut meeting = self.load(id)?;
        if !meeting.add_tag(tag) {
            return Ok(false);
        }
        self.save(&meeting)?;
        Ok(true)
    }

    /// Removes a tag from one meeting. Returns `true` when it was present.
    pub fn remove_tag(&self, id: Uuid, tag: &str) -> Result<bool> {
        let mut meeting = self.load(id)?;
        if !meeting.remove_tag(tag) {
            return Ok(false);
        }
        self.save(&meeting)?;
        Ok(true)
    }

    /// Distinct tags across the store, most used first.
    pub fn tags(&self) -> Result<Vec<TagSummary>> {
        let list = self.list()?;
        Ok(TagSummary::summarize(&list.meetings))
    }

    /// Renames a tag on every meeting that carries it. A rename onto an
    /// existing tag merges the two. Returns the meetings that changed.
    pub fn rename_tag(&self, from: &str, to: &str) -> Result<Vec<Uuid>> {
        if Tag::parse(to).is_none() {
            return Ok(Vec::new());
        }
        let mut changed = Vec::new();
        for mut meeting in self.list()?.meetings {
            if meeting.rename_tag(from, to) {
                self.save(&meeting)?;
                changed.push(meeting.id);
            }
        }
        Ok(changed)
    }

    /// Removes a tag from every meeting that carries it. Returns the meetings
    /// that changed.
    pub fn delete_tag(&self, tag: &str) -> Result<Vec<Uuid>> {
        let mut changed = Vec::new();
        for mut meeting in self.list()?.meetings {
            if meeting.remove_tag(tag) {
                self.save(&meeting)?;
                changed.push(meeting.id);
            }
        }
        Ok(changed)
    }

    /// Literal, case-insensitive search over title, tags, summary, notes,
    /// action items and transcript, best match first.
    pub fn search(&self, query: &str) -> Result<Vec<SearchHit>> {
        let list = self.list()?;
        Ok(crate::search::search(&list.meetings, query))
    }

    /// The preferences file that sits beside the meetings folder.
    pub fn settings_path(&self) -> PathBuf {
        match self.root.parent() {
            Some(parent) => parent.join(SETTINGS_JSON),
            None => self.root.join(SETTINGS_JSON),
        }
    }

    /// Reads preferences, falling back to defaults when the file is missing or
    /// unreadable (matching the .NET app, which never blocks startup on this).
    pub fn load_settings(&self) -> AppSettings {
        fs::read(self.settings_path())
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    /// Writes preferences atomically.
    pub fn save_settings(&self, settings: &AppSettings) -> Result<()> {
        let path = self.settings_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|source| io_error("create", parent, source))?;
        }
        let json = serde_json::to_vec_pretty(settings).map_err(|source| Error::Json {
            path: path.clone(),
            source,
        })?;
        crypto::write_plain_atomic(&path, &json)
    }
}

/// Decrypts and parses one protected meeting record.
fn parse_meeting(path: &Path, envelope: &[u8]) -> Result<Meeting> {
    let mut plaintext = crypto::unprotect(envelope)?;
    let parsed = serde_json::from_slice::<Meeting>(&plaintext);
    plaintext.zeroize();
    parsed.map_err(|source| Error::Json {
        path: path.to_path_buf(),
        source,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_root_ends_with_the_dotnet_layout() {
        let root = default_meetings_root().expect("a data folder is resolvable in tests");
        assert!(root.ends_with(Path::new(APP_DIR_NAME).join(MEETINGS_DIR_NAME)));
    }

    #[test]
    fn settings_sit_beside_the_meetings_folder() {
        let store = Store::open(Path::new("C:/data/BiscottiWin/Meetings"));
        assert_eq!(
            store.settings_path(),
            Path::new("C:/data/BiscottiWin/settings.json")
        );
    }
}
