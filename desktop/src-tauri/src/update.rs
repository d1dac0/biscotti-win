//! Manual update check against the project's GitHub releases.
//!
//! This only reads the public release list: no meeting data, settings or
//! device information is sent. The app never downloads or installs anything
//! here; it reports and opens the releases page.

use serde::Serialize;

/// Latest-release API endpoint.
pub const RELEASES_API: &str = "https://api.github.com/repos/d1dac0/biscotti-win/releases/latest";
/// Releases page shown to the user.
pub const RELEASES_PAGE: &str = "https://github.com/d1dac0/biscotti-win/releases";
/// Version compiled into this build.
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Result of one manual check.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCheckDto {
    pub current: String,
    pub latest: Option<String>,
    pub available: bool,
    pub url: String,
    pub message: String,
}

/// Numeric version parts, ignoring a leading `v` and any pre-release suffix.
pub fn version_parts(version: &str) -> Vec<u64> {
    let core = version
        .trim()
        .trim_start_matches(['v', 'V'])
        .split(['-', '+'])
        .next()
        .unwrap_or("");
    core.split('.')
        .map(|part| {
            part.chars()
                .take_while(char::is_ascii_digit)
                .collect::<String>()
                .parse()
                .unwrap_or(0)
        })
        .collect()
}

/// True when `latest` is a newer release than `current`.
pub fn is_newer(current: &str, latest: &str) -> bool {
    let current = version_parts(current);
    let latest = version_parts(latest);
    for index in 0..current.len().max(latest.len()) {
        let old = current.get(index).copied().unwrap_or(0);
        let new = latest.get(index).copied().unwrap_or(0);
        if old != new {
            return new > old;
        }
    }
    false
}

fn fetch_latest() -> Result<UpdateCheckDto, String> {
    let response = ureq::get(RELEASES_API)
        .set("User-Agent", "Biscotti-Windows")
        .set("Accept", "application/vnd.github+json")
        .call();
    let body: serde_json::Value = match response {
        Ok(response) => {
            let text = response
                .into_string()
                .map_err(|error| format!("GitHub returned an unreadable release: {error}"))?;
            serde_json::from_str(&text)
                .map_err(|error| format!("GitHub returned an unreadable release: {error}"))?
        }
        Err(ureq::Error::Status(404, _)) => {
            return Ok(UpdateCheckDto {
                current: CURRENT_VERSION.to_string(),
                latest: None,
                available: false,
                url: RELEASES_PAGE.to_string(),
                message: "No releases have been published yet.".to_string(),
            });
        }
        Err(error) => return Err(format!("The release list could not be reached: {error}")),
    };
    let tag = body
        .get("tag_name")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .to_string();
    if tag.is_empty() {
        return Err("GitHub returned a release without a version tag.".to_string());
    }
    let url = body
        .get("html_url")
        .and_then(|value| value.as_str())
        .unwrap_or(RELEASES_PAGE)
        .to_string();
    let available = is_newer(CURRENT_VERSION, &tag);
    Ok(UpdateCheckDto {
        current: CURRENT_VERSION.to_string(),
        latest: Some(tag.clone()),
        available,
        url,
        message: if available {
            format!("Version {tag} is available.")
        } else {
            format!("Biscotti {CURRENT_VERSION} is up to date.")
        },
    })
}

/// Asks GitHub for the latest release and compares it with this build.
#[tauri::command]
pub async fn check_for_updates() -> Result<UpdateCheckDto, String> {
    tauri::async_runtime::spawn_blocking(fetch_latest)
        .await
        .map_err(|error| error.to_string())?
}

/// Opens the releases page in the default browser.
#[tauri::command]
pub fn open_releases_page() -> Result<(), String> {
    std::process::Command::new("cmd.exe")
        .args(["/C", "start", "", RELEASES_PAGE])
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("The releases page could not be opened: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_parts_ignore_prefix_and_suffix() {
        assert_eq!(version_parts("v0.1.2"), vec![0, 1, 2]);
        assert_eq!(version_parts("1.2.3-beta.4"), vec![1, 2, 3]);
        assert_eq!(version_parts("1.2"), vec![1, 2]);
    }

    #[test]
    fn newer_versions_are_detected() {
        assert!(is_newer("0.1.0", "v0.1.1"));
        assert!(is_newer("0.1.0", "0.2"));
        assert!(is_newer("1.2.3", "1.3.0"));
        assert!(!is_newer("0.1.1", "0.1.0"));
        assert!(!is_newer("1.0.0", "v1.0.0"));
        assert!(!is_newer("1.0.0", "1.0.0-beta.1"));
    }
}
