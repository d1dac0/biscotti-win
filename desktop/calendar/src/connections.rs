//! The protected store for calendar connections.
//!
//! Subscription URLs and Apple app-specific passwords are secrets: they are
//! written through `biscotti-core`'s DPAPI-equivalent envelope and never
//! logged or shown by `Debug`.

use std::path::{Path, PathBuf};

use biscotti_core::crypto;

use crate::error::Result;
use crate::providers::CalendarConnection;

/// File name used by the .NET app; reused so the location is familiar.
pub const CONNECTIONS_FILE: &str = "connections.dpapi";

/// Reads and writes the connection list.
pub struct CalendarConnectionStore {
    path: PathBuf,
}

impl CalendarConnectionStore {
    /// `%LOCALAPPDATA%\BiscottiWin\Calendar\connections.dpapi`.
    pub fn app_data_default() -> Self {
        let root = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join("BiscottiWin");
        Self::new(root.join("Calendar").join(CONNECTIONS_FILE))
    }

    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Loads the connections; a missing file means none are configured.
    pub fn load(&self) -> Result<Vec<CalendarConnection>> {
        if !self.path.exists() {
            return Ok(Vec::new());
        }
        let envelope = std::fs::read(&self.path)?;
        let plaintext = crypto::unprotect(&envelope)?;
        let connections: Vec<CalendarConnection> =
            serde_json::from_slice(&plaintext).map_err(|error| {
                crate::error::CalendarError::Storage(format!(
                    "the saved calendar connections could not be read: {error}"
                ))
            })?;
        Ok(connections)
    }

    /// Atomically replaces the protected connection list.
    pub fn save(&self, connections: &[CalendarConnection]) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let plaintext = serde_json::to_vec(connections).map_err(|error| {
            crate::error::CalendarError::Storage(format!(
                "the calendar connections could not be encoded: {error}"
            ))
        })?;
        crypto::write_protected_atomic(&self.path, &plaintext)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::CalendarProvider;

    fn connection() -> CalendarConnection {
        CalendarConnection {
            id: "one".into(),
            provider: CalendarProvider::Google,
            label: "Work".into(),
            feed_url: Some("https://calendar.google.com/calendar/ical/secret/basic.ics".into()),
            apple_account: None,
            apple_password: None,
        }
    }

    #[test]
    fn connections_round_trip_protected() {
        let dir = tempfile::tempdir().unwrap();
        let store = CalendarConnectionStore::new(dir.path().join("connections.dpapi"));
        assert!(store.load().unwrap().is_empty());
        store.save(&[connection()]).unwrap();
        assert_eq!(store.load().unwrap(), vec![connection()]);

        // The file on disk does not contain the secret URL in plaintext.
        let bytes = std::fs::read(store.path()).unwrap();
        let text = String::from_utf8_lossy(&bytes);
        assert!(!text.contains("calendar.google.com"));
    }

    #[test]
    fn debug_output_is_redacted() {
        let text = format!("{:?}", connection());
        assert!(!text.contains("secret"));
        assert!(text.contains("Google"));
    }

    #[test]
    fn a_garbage_file_is_an_error_not_a_panic() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("connections.dpapi");
        std::fs::write(&path, b"not an envelope").unwrap();
        let store = CalendarConnectionStore::new(&path);
        assert!(store.load().is_err());
    }
}
