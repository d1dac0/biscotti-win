//! First-run capture readiness and the Windows settings shortcuts.
//!
//! The onboarding screen asks whether the microphone and the system output can
//! actually be opened before the first meeting. On Windows that is a real
//! stream open: a disabled microphone permission fails WASAPI with
//! `E_ACCESSDENIED`, while enumeration alone would still list the device.

use biscotti_capture::access::{self, CaptureAccess, ChannelAccess};
use biscotti_capture::engine::WindowsCaptureEngine;
use serde::Serialize;

/// One channel row in the onboarding card.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ChannelAccessDto {
    pub ready: bool,
    pub device: Option<String>,
    pub reason: Option<String>,
}

impl From<ChannelAccess> for ChannelAccessDto {
    fn from(access: ChannelAccess) -> Self {
        match access {
            ChannelAccess::Ready { device } => Self {
                ready: true,
                device: Some(device),
                reason: None,
            },
            ChannelAccess::Unavailable { reason } => Self {
                ready: false,
                device: None,
                reason: Some(reason),
            },
        }
    }
}

/// Both channels plus an overall verdict for the continue button.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CaptureAccessDto {
    pub microphone: ChannelAccessDto,
    pub system_audio: ChannelAccessDto,
    pub all_ready: bool,
}

impl From<CaptureAccess> for CaptureAccessDto {
    fn from(access: CaptureAccess) -> Self {
        let all_ready = access.all_ready();
        Self {
            microphone: access.microphone.into(),
            system_audio: access.system_audio.into(),
            all_ready,
        }
    }
}

impl CaptureAccessDto {
    /// The same failure reported on both rows.
    fn unavailable(reason: &str) -> Self {
        let row = ChannelAccessDto {
            ready: false,
            device: None,
            reason: Some(reason.to_string()),
        };
        Self {
            microphone: row.clone(),
            system_audio: row,
            all_ready: false,
        }
    }
}

fn probe() -> CaptureAccessDto {
    CaptureAccessDto::from(access::probe(&WindowsCaptureEngine::new()))
}

/// Opens both default capture channels briefly to prove they work.
#[tauri::command]
pub async fn check_capture_access() -> CaptureAccessDto {
    match tauri::async_runtime::spawn_blocking(probe).await {
        Ok(access) => access,
        Err(error) => {
            CaptureAccessDto::unavailable(&format!("Audio devices could not be checked: {error}"))
        }
    }
}

/// The Windows settings page that fixes a capture problem.
pub fn settings_uri(kind: &str) -> Option<&'static str> {
    match kind {
        "microphone" => Some("ms-settings:privacy-microphone"),
        "sound" => Some("ms-settings:sound"),
        _ => None,
    }
}

/// Opens the Windows settings page for a capture problem.
#[tauri::command]
pub fn open_capture_settings(kind: String) -> Result<(), String> {
    let uri = settings_uri(&kind).ok_or_else(|| format!("Unknown settings target: {kind}"))?;
    crate::process::hidden_command("cmd.exe")
        .args(["/C", "start", "", uri])
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("Windows settings could not be opened: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ready_channels_keep_the_device_name() {
        let dto = CaptureAccessDto::from(CaptureAccess {
            microphone: ChannelAccess::Ready {
                device: "USB Mic".into(),
            },
            system_audio: ChannelAccess::Ready {
                device: "Speakers".into(),
            },
        });
        assert!(dto.all_ready);
        assert!(dto.microphone.ready);
        assert_eq!(dto.microphone.device.as_deref(), Some("USB Mic"));
        assert!(dto.system_audio.ready);
    }

    #[test]
    fn unavailable_channels_keep_the_reason() {
        let dto = CaptureAccessDto::from(CaptureAccess {
            microphone: ChannelAccess::Unavailable {
                reason: "microphone could not be opened: Access is denied.".into(),
            },
            system_audio: ChannelAccess::Ready {
                device: "Speakers".into(),
            },
        });
        assert!(!dto.all_ready);
        assert!(!dto.microphone.ready);
        assert!(dto.microphone.reason.as_deref().unwrap().contains("denied"));
    }

    #[test]
    fn settings_targets_are_known() {
        assert_eq!(
            settings_uri("microphone"),
            Some("ms-settings:privacy-microphone")
        );
        assert_eq!(settings_uri("sound"), Some("ms-settings:sound"));
        assert_eq!(settings_uri("elsewhere"), None);
    }
}
