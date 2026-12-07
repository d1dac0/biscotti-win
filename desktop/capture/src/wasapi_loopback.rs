//! System-output capture through shared-mode WASAPI loopback.
//!
//! Loopback opens the *render* endpoint and receives everything Windows mixes
//! for it. Per-app loopback (`ActivateAudioInterfaceAsync` with a process tree)
//! and acoustic echo cancellation are deliberately out of scope for this slice;
//! see `desktop/docs/capture.md`.

use crate::devices::CaptureKind;
use crate::engine::ChannelRequest;
use crate::error::Result;
use crate::wasapi_common::{self, WasapiStream};

/// Opens loopback capture on the selected output (or the Windows default
/// console output when the request carries no endpoint ID).
pub fn open(request: &ChannelRequest) -> Result<WasapiStream> {
    wasapi_common::open_stream(
        CaptureKind::Loopback,
        request.device.endpoint_id(),
        request.buffer_duration,
    )
}
