//! Whether each recording channel can actually be opened right now.
//!
//! On Windows a permission check is a real stream open: when microphone
//! access is disabled in Privacy settings, WASAPI fails the audio client with
//! `E_ACCESSDENIED`. Device enumeration alone would happily report a
//! microphone that no app is allowed to use, so [`probe`] resolves the same
//! default devices a recording would use and opens each one briefly.

use crate::devices::{self, CaptureKind, DeviceSelection, DeviceSnapshot};
use crate::engine::{CaptureEngine, ChannelRequest};

/// The result of probing one capture channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChannelAccess {
    /// The channel opened; recording can use this device.
    Ready {
        /// Friendly name of the device that answered.
        device: String,
    },
    /// The channel could not be opened; the reason is user-facing.
    Unavailable {
        /// What went wrong, in the capture layer's words.
        reason: String,
    },
}

impl ChannelAccess {
    /// True when the channel opened.
    pub fn is_ready(&self) -> bool {
        matches!(self, Self::Ready { .. })
    }
}

/// Microphone and system-audio readiness for first-run setup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureAccess {
    /// Microphone channel.
    pub microphone: ChannelAccess,
    /// System-output loopback channel.
    pub system_audio: ChannelAccess,
}

impl CaptureAccess {
    /// True when both channels opened.
    pub fn all_ready(&self) -> bool {
        self.microphone.is_ready() && self.system_audio.is_ready()
    }

    /// The same failure reported on both channels.
    fn unavailable_both(reason: &str) -> Self {
        Self {
            microphone: ChannelAccess::Unavailable {
                reason: reason.to_string(),
            },
            system_audio: ChannelAccess::Unavailable {
                reason: reason.to_string(),
            },
        }
    }
}

/// Opens both default capture channels briefly and reports whether they work.
///
/// This is the check the onboarding screen runs. It touches no meeting data
/// and stops the streams before returning.
pub fn probe(engine: &dyn CaptureEngine) -> CaptureAccess {
    let snapshot = match engine.enumerate() {
        Ok(snapshot) => snapshot,
        Err(error) => {
            return CaptureAccess::unavailable_both(&format!(
                "Audio devices could not be checked: {error}"
            ));
        }
    };
    CaptureAccess {
        microphone: probe_channel(engine, &snapshot, CaptureKind::Microphone),
        system_audio: probe_channel(engine, &snapshot, CaptureKind::Loopback),
    }
}

fn probe_channel(
    engine: &dyn CaptureEngine,
    snapshot: &DeviceSnapshot,
    kind: CaptureKind,
) -> ChannelAccess {
    let (device, selection) = match kind {
        CaptureKind::Microphone => {
            let Some(device) = devices::resolve_microphone(&DeviceSelection::Default, snapshot)
            else {
                return ChannelAccess::Unavailable {
                    reason: "No microphone is connected. Connect one, then check again."
                        .to_string(),
                };
            };
            (
                device.name.clone(),
                DeviceSelection::endpoint(device.endpoint_id.clone()),
            )
        }
        CaptureKind::Loopback => {
            let Some(device) = devices::resolve_output(&DeviceSelection::Default, snapshot) else {
                return ChannelAccess::Unavailable {
                    reason: "No speaker or headphone output is available to capture system audio."
                        .to_string(),
                };
            };
            (
                device.name.clone(),
                DeviceSelection::endpoint(device.endpoint_id.clone()),
            )
        }
    };

    match engine.open(&ChannelRequest::new(kind, selection)) {
        Ok(mut stream) => {
            stream.stop();
            ChannelAccess::Ready { device }
        }
        Err(error) => ChannelAccess::Unavailable {
            reason: format!("{} could not be opened: {error}", kind.label()),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::{MicrophoneDevice, OutputDevice};
    use crate::engine::FakeEngine;
    use std::sync::Arc;

    fn snapshot() -> DeviceSnapshot {
        DeviceSnapshot {
            microphones: vec![MicrophoneDevice {
                endpoint_id: "mic-a".to_string(),
                name: "USB Mic".to_string(),
            }],
            outputs: vec![OutputDevice {
                endpoint_id: "out-a".to_string(),
                name: "Speakers".to_string(),
            }],
            default_microphone: Some("mic-a".to_string()),
            default_output: Some("out-a".to_string()),
        }
    }

    fn engine() -> Arc<FakeEngine> {
        FakeEngine::new(snapshot())
    }

    #[test]
    fn both_default_channels_report_ready_with_device_names() {
        let access = probe(engine().as_ref());
        assert_eq!(
            access.microphone,
            ChannelAccess::Ready {
                device: "USB Mic".to_string()
            }
        );
        assert_eq!(
            access.system_audio,
            ChannelAccess::Ready {
                device: "Speakers".to_string()
            }
        );
        assert!(access.all_ready());
    }

    #[test]
    fn probe_opens_the_resolved_default_endpoints() {
        let engine = engine();
        probe(engine.as_ref());
        let opened = engine.opened_requests();
        assert_eq!(opened.len(), 2);
        assert_eq!(opened[0].kind, CaptureKind::Microphone);
        assert_eq!(opened[0].device, DeviceSelection::endpoint("mic-a"));
        assert_eq!(opened[1].kind, CaptureKind::Loopback);
        assert_eq!(opened[1].device, DeviceSelection::endpoint("out-a"));
    }

    #[test]
    fn no_devices_is_explained_per_channel() {
        let access = probe(FakeEngine::new(DeviceSnapshot::default()).as_ref());
        assert!(!access.all_ready());
        assert!(matches!(
            access.microphone,
            ChannelAccess::Unavailable { ref reason } if reason.contains("No microphone")
        ));
        assert!(matches!(
            access.system_audio,
            ChannelAccess::Unavailable { ref reason } if reason.contains("No speaker")
        ));
    }

    #[test]
    fn a_denied_loopback_does_not_hide_a_working_microphone() {
        let engine = engine();
        engine.fail_loopback(true);
        let access = probe(engine.as_ref());
        assert!(access.microphone.is_ready());
        assert!(matches!(
            access.system_audio,
            ChannelAccess::Unavailable { ref reason } if reason.contains("fake loopback failure")
        ));
        assert!(!access.all_ready());
    }

    #[test]
    fn a_missing_default_microphone_does_not_fall_back_to_another_device() {
        let mut snapshot = snapshot();
        snapshot.default_microphone = None;
        let access = probe(FakeEngine::new(snapshot).as_ref());
        assert!(matches!(
            access.microphone,
            ChannelAccess::Unavailable { ref reason } if reason.contains("No microphone")
        ));
    }
}
