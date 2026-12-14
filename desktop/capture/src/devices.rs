//! Endpoint enumeration, stable device IDs and change warnings.
//!
//! Devices are identified by their WASAPI endpoint ID
//! (`{0.0.0.00000000}.{guid}`), which survives index reshuffles and reconnect
//! order. The selection rules mirror `docs/specs/audio-device-selection.md` and
//! `docs/specs/default-microphone-recovery.md`:
//!
//! * a connected explicit microphone is kept, otherwise the current Windows
//!   console default microphone is used (recovery without overriding a
//!   connected choice);
//! * an explicit output must exist — there is no silent fallback to a different
//!   speaker;
//! * only whole-device loopback on the default output follows changes in-session.

use std::collections::HashSet;

use crate::error::{CaptureError, Result};

/// A capture endpoint (microphone).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MicrophoneDevice {
    /// WASAPI endpoint ID.
    pub endpoint_id: String,
    /// Friendly name shown in the UI.
    pub name: String,
}

/// A render endpoint (speaker / headphones).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputDevice {
    /// WASAPI endpoint ID.
    pub endpoint_id: String,
    /// Friendly name shown in the UI.
    pub name: String,
}

/// What Windows currently offers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeviceSnapshot {
    /// Active capture endpoints.
    pub microphones: Vec<MicrophoneDevice>,
    /// Active render endpoints.
    pub outputs: Vec<OutputDevice>,
    /// Console default capture endpoint ID, when one exists.
    pub default_microphone: Option<String>,
    /// Console default render endpoint ID, when one exists.
    pub default_output: Option<String>,
}

/// Which device the caller wants.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum DeviceSelection {
    /// Follow the Windows default for this role.
    #[default]
    Default,
    /// Pin one endpoint by its stable ID.
    Endpoint(String),
}

impl DeviceSelection {
    /// Pins an endpoint ID.
    pub fn endpoint(id: impl Into<String>) -> Self {
        Self::Endpoint(id.into())
    }

    /// The pinned ID, if any.
    pub fn endpoint_id(&self) -> Option<&str> {
        match self {
            Self::Default => None,
            Self::Endpoint(id) => Some(id),
        }
    }
}

/// Which side of the call a stream captures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureKind {
    /// Local microphone.
    Microphone,
    /// System output (loopback).
    Loopback,
}

impl CaptureKind {
    /// Short label used in thread names and diagnostics.
    pub fn label(self) -> &'static str {
        match self {
            Self::Microphone => "microphone",
            Self::Loopback => "loopback",
        }
    }
}

/// The microphone and output a recording will actually use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedDevices {
    /// Microphone to open.
    pub microphone: MicrophoneDevice,
    /// Output to capture for loopback.
    pub output: OutputDevice,
}

/// Resolves a microphone: the explicit endpoint when it is connected,
/// otherwise the current Windows default (recovery rule).
pub fn resolve_microphone<'a>(
    selection: &DeviceSelection,
    snapshot: &'a DeviceSnapshot,
) -> Option<&'a MicrophoneDevice> {
    if let DeviceSelection::Endpoint(id) = selection {
        if let Some(device) = snapshot
            .microphones
            .iter()
            .find(|device| device.endpoint_id == *id)
        {
            return Some(device);
        }
    }
    let default_id = snapshot.default_microphone.as_deref()?;
    snapshot
        .microphones
        .iter()
        .find(|device| device.endpoint_id == default_id)
}

/// Resolves an output. An explicit endpoint must exist; the default selection
/// follows the Windows console default output.
pub fn resolve_output<'a>(
    selection: &DeviceSelection,
    snapshot: &'a DeviceSnapshot,
) -> Option<&'a OutputDevice> {
    match selection {
        DeviceSelection::Endpoint(id) => snapshot
            .outputs
            .iter()
            .find(|device| device.endpoint_id == *id),
        DeviceSelection::Default => {
            let default_id = snapshot.default_output.as_deref()?;
            snapshot
                .outputs
                .iter()
                .find(|device| device.endpoint_id == default_id)
        }
    }
}

/// Resolves both devices or explains which selection is unusable.
pub fn resolve_for_recording(
    microphone: &DeviceSelection,
    output: &DeviceSelection,
    snapshot: &DeviceSnapshot,
) -> Result<ResolvedDevices> {
    let microphone = resolve_microphone(microphone, snapshot).ok_or_else(|| {
        CaptureError::DeviceUnavailable(
            "choose an available microphone in Audio devices before recording".to_string(),
        )
    })?;
    let output = resolve_output(output, snapshot).ok_or_else(|| {
        CaptureError::DeviceUnavailable(
            "the selected output is unavailable; choose an available output in Audio devices"
                .to_string(),
        )
    })?;
    Ok(ResolvedDevices {
        microphone: microphone.clone(),
        output: output.clone(),
    })
}

/// Warnings raised while a recording is running.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DeviceWarning {
    /// The selected microphone disappeared.
    MicrophoneLost,
    /// The selected output disappeared.
    OutputLost,
    /// The Windows default output changed while following the default.
    DefaultOutputChanged,
    /// A default output change can leave a gap in the recording.
    DefaultOutputInterrupted,
    /// System audio arrived after switching to the new default output.
    DefaultOutputResumed,
    /// Enumeration itself failed.
    EnumerationFailed,
    /// Per-app capture failed and whole-device loopback took over.
    ProcessLoopbackFallback,
}

impl DeviceWarning {
    /// User-facing text, matching the .NET recorder wording.
    pub fn message(self) -> &'static str {
        match self {
            Self::MicrophoneLost => {
                "The selected microphone changed or disconnected. Stop and choose devices before starting a new recording."
            }
            Self::OutputLost => {
                "The recording output disconnected. Stop and choose devices before starting a new recording."
            }
            Self::DefaultOutputChanged => {
                "Windows default output changed. This recording stays on the original output. Stop and choose devices to capture the new output."
            }
            Self::DefaultOutputInterrupted => {
                "Windows default output changed. System audio may have a gap."
            }
            Self::DefaultOutputResumed => {
                "System audio resumed on the Windows default output."
            }
            Self::EnumerationFailed => {
                "Audio device availability could not be checked. Check Windows sound settings before continuing."
            }
            Self::ProcessLoopbackFallback => {
                "App audio could not be captured. This recording captures all system audio instead."
            }
        }
    }
}

/// Compares device snapshots without needing audio hardware.
///
/// Mirrors `AudioDeviceChangeTracker`: each warning is reported once per
/// recording, and the initial default output is remembered so switching the
/// Windows default later is visible even if both endpoints stay active.
#[derive(Debug)]
pub struct DeviceChangeTracker {
    microphone_endpoint: String,
    output_endpoint: Option<String>,
    uses_default_output: bool,
    initial_default_output: Option<String>,
    reported: HashSet<DeviceWarning>,
}

impl DeviceChangeTracker {
    /// Builds a tracker from the devices a recording actually opened.
    pub fn new(
        resolved: &ResolvedDevices,
        output_selection: &DeviceSelection,
        snapshot: &DeviceSnapshot,
    ) -> Self {
        Self {
            microphone_endpoint: resolved.microphone.endpoint_id.clone(),
            output_endpoint: Some(resolved.output.endpoint_id.clone()),
            uses_default_output: matches!(output_selection, DeviceSelection::Default),
            initial_default_output: snapshot.default_output.clone(),
            reported: HashSet::new(),
        }
    }

    /// Compares a fresh snapshot and returns warnings not yet reported.
    pub fn observe(&mut self, snapshot: &DeviceSnapshot) -> Vec<DeviceWarning> {
        let mut warnings = Vec::new();
        let microphone_present = snapshot
            .microphones
            .iter()
            .any(|device| device.endpoint_id == self.microphone_endpoint);
        if !microphone_present {
            self.push_once(DeviceWarning::MicrophoneLost, &mut warnings);
        }

        let output_present = self.output_endpoint.as_deref().is_some_and(|id| {
            snapshot
                .outputs
                .iter()
                .any(|device| device.endpoint_id == id)
        });
        if !output_present {
            self.push_once(DeviceWarning::OutputLost, &mut warnings);
        }

        if self.uses_default_output && snapshot.default_output != self.initial_default_output {
            self.push_once(DeviceWarning::DefaultOutputChanged, &mut warnings);
        }
        warnings
    }

    /// Reports that enumeration failed. Deduplicated like the other warnings.
    pub fn observe_failure(&mut self, warnings: &mut Vec<DeviceWarning>) {
        self.push_once(DeviceWarning::EnumerationFailed, warnings);
    }

    fn push_once(&mut self, warning: DeviceWarning, warnings: &mut Vec<DeviceWarning>) {
        if self.reported.insert(warning) {
            warnings.push(warning);
        }
    }
}

/// Enumerates active capture and render endpoints.
#[cfg(windows)]
pub fn enumerate() -> Result<DeviceSnapshot> {
    windows_impl::enumerate()
}

/// Device enumeration is only implemented on Windows.
#[cfg(not(windows))]
pub fn enumerate() -> Result<DeviceSnapshot> {
    Err(CaptureError::PlatformUnsupported(
        "device enumeration is only implemented on Windows".to_string(),
    ))
}

#[cfg(windows)]
mod windows_impl {
    use std::ffi::c_void;

    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::Media::Audio::{
        DEVICE_STATE_ACTIVE, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, eCapture, eConsole,
        eRender,
    };
    use windows::Win32::System::Com::StructuredStorage::{
        PropVariantClear, PropVariantToStringAlloc,
    };
    use windows::Win32::System::Com::{
        CLSCTX_ALL, CoCreateInstance, CoTaskMemFree, STGM_READ,
    };

    use super::{DeviceSnapshot, MicrophoneDevice, OutputDevice};
    use crate::error::{CaptureError, Result};
    use crate::wasapi_common::ComApartment;

    /// `PKEY_Device_FriendlyName`, not exported by the `windows` crate.
    const PKEY_DEVICE_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
        fmtid: windows::core::GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
        pid: 14,
    };

    pub(super) fn enumerate() -> Result<DeviceSnapshot> {
        let _com = ComApartment::init()?;
        // SAFETY: the COM apartment is initialised for this thread and every
        // interface is released before the apartment is uninitialised.
        unsafe {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(|error| {
                    CaptureError::DeviceEnumeration(error.message().to_string())
                })?;

            let microphones = collect_endpoints(&enumerator, eCapture, "microphone")?
                .into_iter()
                .map(MicrophoneDevice::from)
                .collect();
            let outputs = collect_endpoints(&enumerator, eRender, "output")?
                .into_iter()
                .map(OutputDevice::from)
                .collect();
            let default_microphone = default_endpoint_id(&enumerator, eCapture);
            let default_output = default_endpoint_id(&enumerator, eRender);

            Ok(DeviceSnapshot {
                microphones,
                outputs,
                default_microphone,
                default_output,
            })
        }
    }

    unsafe fn collect_endpoints(
        enumerator: &IMMDeviceEnumerator,
        flow: windows::Win32::Media::Audio::EDataFlow,
        label: &str,
    ) -> Result<Vec<Endpoint>> {
        // SAFETY: enumerator is a live interface obtained in `enumerate`.
        let collection = unsafe {
            enumerator
                .EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)
                .map_err(|error| {
                    CaptureError::DeviceEnumeration(format!(
                        "could not list {label} endpoints: {}",
                        error.message()
                    ))
                })?
        };
        // SAFETY: collection is live and the index is bounded by GetCount.
        let count = unsafe { collection.GetCount() }.map_err(|error| {
            CaptureError::DeviceEnumeration(format!(
                "could not count {label} endpoints: {}",
                error.message()
            ))
        })?;
        let mut endpoints = Vec::with_capacity(count as usize);
        for index in 0..count {
            // SAFETY: index < count from the same collection.
            let Ok(device) = (unsafe { collection.Item(index) }) else {
                continue;
            };
            if let Some(endpoint) = unsafe { describe_device(&device) } {
                endpoints.push(endpoint);
            }
        }
        Ok(endpoints)
    }

    unsafe fn describe_device(device: &IMMDevice) -> Option<Endpoint> {
        // SAFETY: device is a live interface; both strings are freed below.
        let endpoint_id = unsafe { device.GetId() }.ok()?;
        let id = unsafe { endpoint_id.to_string() }.ok()?;
        unsafe { CoTaskMemFree(Some(endpoint_id.0 as *const c_void)) };
        let name = unsafe { friendly_name(device) }.unwrap_or_else(|| id.clone());
        Some(Endpoint {
            endpoint_id: id,
            name,
        })
    }

    unsafe fn friendly_name(device: &IMMDevice) -> Option<String> {
        // SAFETY: the property store and PROPVARIANT are released before return.
        unsafe {
            let store = device.OpenPropertyStore(STGM_READ).ok()?;
            let mut value = store.GetValue(&PKEY_DEVICE_FRIENDLY_NAME).ok()?;
            let result = match PropVariantToStringAlloc(&value) {
                Ok(wide) => {
                    let text = wide.to_string().ok();
                    CoTaskMemFree(Some(wide.0 as *const c_void));
                    text
                }
                Err(_) => None,
            };
            let _ = PropVariantClear(&mut value);
            result.filter(|text| !text.is_empty())
        }
    }

    unsafe fn default_endpoint_id(
        enumerator: &IMMDeviceEnumerator,
        flow: windows::Win32::Media::Audio::EDataFlow,
    ) -> Option<String> {
        // SAFETY: enumerator is live; the returned ID string is freed here.
        unsafe {
            let device = enumerator.GetDefaultAudioEndpoint(flow, eConsole).ok()?;
            let endpoint_id = device.GetId().ok()?;
            let id = endpoint_id.to_string().ok();
            CoTaskMemFree(Some(endpoint_id.0 as *const c_void));
            id
        }
    }

    struct Endpoint {
        endpoint_id: String,
        name: String,
    }

    impl From<Endpoint> for MicrophoneDevice {
        fn from(endpoint: Endpoint) -> Self {
            Self {
                endpoint_id: endpoint.endpoint_id,
                name: endpoint.name,
            }
        }
    }

    impl From<Endpoint> for OutputDevice {
        fn from(endpoint: Endpoint) -> Self {
            Self {
                endpoint_id: endpoint.endpoint_id,
                name: endpoint.name,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot() -> DeviceSnapshot {
        DeviceSnapshot {
            microphones: vec![
                MicrophoneDevice {
                    endpoint_id: "mic-a".to_string(),
                    name: "USB Mic".to_string(),
                },
                MicrophoneDevice {
                    endpoint_id: "mic-b".to_string(),
                    name: "Headset".to_string(),
                },
            ],
            outputs: vec![
                OutputDevice {
                    endpoint_id: "out-a".to_string(),
                    name: "Speakers".to_string(),
                },
                OutputDevice {
                    endpoint_id: "out-b".to_string(),
                    name: "Headphones".to_string(),
                },
            ],
            default_microphone: Some("mic-a".to_string()),
            default_output: Some("out-a".to_string()),
        }
    }

    fn resolved() -> ResolvedDevices {
        ResolvedDevices {
            microphone: snapshot().microphones[0].clone(),
            output: snapshot().outputs[0].clone(),
        }
    }

    #[test]
    fn default_selection_follows_windows_defaults() {
        let snapshot = snapshot();
        let resolved =
            resolve_for_recording(&DeviceSelection::Default, &DeviceSelection::Default, &snapshot)
                .unwrap();
        assert_eq!(resolved.microphone.endpoint_id, "mic-a");
        assert_eq!(resolved.output.endpoint_id, "out-a");
    }

    #[test]
    fn explicit_endpoints_are_pinned_by_id() {
        let snapshot = snapshot();
        let resolved = resolve_for_recording(
            &DeviceSelection::endpoint("mic-b"),
            &DeviceSelection::endpoint("out-b"),
            &snapshot,
        )
        .unwrap();
        assert_eq!(resolved.microphone.name, "Headset");
        assert_eq!(resolved.output.name, "Headphones");
    }

    #[test]
    fn disconnected_explicit_microphone_recovers_to_default() {
        let snapshot = snapshot();
        let resolved =
            resolve_for_recording(&DeviceSelection::endpoint("gone"), &DeviceSelection::Default, &snapshot)
                .unwrap();
        assert_eq!(resolved.microphone.endpoint_id, "mic-a");
    }

    #[test]
    fn missing_explicit_output_is_an_error_not_a_fallback() {
        let snapshot = snapshot();
        let error = resolve_for_recording(
            &DeviceSelection::Default,
            &DeviceSelection::endpoint("gone"),
            &snapshot,
        )
        .unwrap_err();
        assert!(matches!(error, CaptureError::DeviceUnavailable(_)));
    }

    #[test]
    fn missing_default_output_is_an_error() {
        let mut snapshot = snapshot();
        snapshot.default_output = None;
        assert!(
            resolve_for_recording(&DeviceSelection::Default, &DeviceSelection::Default, &snapshot)
                .is_err()
        );
    }

    #[test]
    fn tracker_reports_each_loss_once() {
        let snapshot = snapshot();
        let resolved = resolved();
        let mut tracker =
            DeviceChangeTracker::new(&resolved, &DeviceSelection::Default, &snapshot);
        let empty = DeviceSnapshot::default();
        assert_eq!(
            tracker.observe(&empty),
            vec![
                DeviceWarning::MicrophoneLost,
                DeviceWarning::OutputLost,
                DeviceWarning::DefaultOutputChanged
            ]
        );
        assert!(tracker.observe(&empty).is_empty());
    }

    #[test]
    fn explicit_output_survives_a_default_output_change() {
        let snapshot = snapshot();
        let resolved = ResolvedDevices {
            microphone: snapshot.microphones[0].clone(),
            output: snapshot.outputs[0].clone(),
        };
        let mut tracker =
            DeviceChangeTracker::new(&resolved, &DeviceSelection::endpoint("out-a"), &snapshot);
        let mut changed = snapshot.clone();
        changed.default_output = Some("out-b".to_string());
        assert!(tracker.observe(&changed).is_empty());
    }

    #[test]
    fn following_default_reports_a_default_change() {
        let snapshot = snapshot();
        let resolved = resolved();
        let mut tracker =
            DeviceChangeTracker::new(&resolved, &DeviceSelection::Default, &snapshot);
        let mut changed = snapshot.clone();
        changed.default_output = Some("out-b".to_string());
        assert_eq!(
            tracker.observe(&changed),
            vec![DeviceWarning::DefaultOutputChanged]
        );
    }

    #[test]
    fn enumeration_failure_is_reported_once() {
        let snapshot = snapshot();
        let resolved = resolved();
        let mut tracker =
            DeviceChangeTracker::new(&resolved, &DeviceSelection::Default, &snapshot);
        let mut warnings = Vec::new();
        tracker.observe_failure(&mut warnings);
        tracker.observe_failure(&mut warnings);
        assert_eq!(warnings, vec![DeviceWarning::EnumerationFailed]);
    }

    #[test]
    fn warning_text_matches_the_net_recorder() {
        assert!(DeviceWarning::MicrophoneLost.message().contains("changed or disconnected"));
        assert!(DeviceWarning::OutputLost.message().contains("output disconnected"));
        assert!(DeviceWarning::DefaultOutputChanged.message().contains("stays on the original"));
    }
}
