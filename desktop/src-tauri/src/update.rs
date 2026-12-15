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

/// Numeric components of a published desktop tag or local package version.
fn version_parts(version: &str) -> Option<Vec<u64>> {
    let version = version.trim();
    let version = version
        .strip_prefix("desktop-v")
        .or_else(|| version.strip_prefix('v'))
        .or_else(|| version.strip_prefix('V'))
        .unwrap_or(version);
    let core = version.split(['-', '+']).next()?;
    let parts: Vec<u64> = core
        .split('.')
        .map(|part| {
            if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            part.parse().ok()
        })
        .collect::<Option<_>>()?;
    (parts.len() >= 2 && parts.len() <= 3).then_some(parts)
}

/// Compare numeric versions, or return None for an unsupported version tag.
fn is_newer(current: &str, latest: &str) -> Option<bool> {
    let mut current = version_parts(current)?;
    let mut latest = version_parts(latest)?;
    current.resize(3, 0);
    latest.resize(3, 0);
    Some(latest > current)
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
    let available = is_newer(CURRENT_VERSION, &tag)
        .ok_or_else(|| "GitHub returned an unsupported desktop release version.".to_string())?;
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
    crate::process::hidden_command("cmd.exe")
        .args(["/C", "start", "", RELEASES_PAGE])
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("The releases page could not be opened: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_desktop_and_legacy_version_formats() {
        assert_eq!(version_parts("desktop-v0.1.2"), Some(vec![0, 1, 2]));
        assert_eq!(version_parts("v0.1.2"), Some(vec![0, 1, 2]));
        assert_eq!(version_parts("1.2.3-beta.4"), Some(vec![1, 2, 3]));
        assert_eq!(version_parts("1.2"), Some(vec![1, 2]));
    }

    #[test]
    fn compares_numeric_versions_in_real_desktop_tags() {
        assert_eq!(is_newer("0.1.0", "desktop-v0.1.1"), Some(true));
        assert_eq!(is_newer("0.1.0", "desktop-v0.1.0"), Some(false));
        assert_eq!(is_newer("0.1.1", "desktop-v0.1.0"), Some(false));
        assert_eq!(is_newer("0.9.0", "desktop-v0.10.0"), Some(true));
        assert_eq!(is_newer("0.1.0", "v0.2"), Some(true));
        assert_eq!(is_newer("0.2.0", "0.2"), Some(false));
    }

    #[test]
    fn unsupported_tags_are_not_reported_as_up_to_date() {
        for tag in [
            "",
            "desktop-v",
            "desktop-v0.x.1",
            "desktop-v0.1.2oops",
            "other-v1.0.0",
        ] {
            assert_eq!(is_newer("0.1.0", tag), None, "{tag}");
        }
    }
}
