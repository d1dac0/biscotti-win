//! System-output capture through shared-mode WASAPI loopback.
//!
//! Loopback opens the *render* endpoint and receives everything Windows mixes
//! for it, or - with a process id - only one app's process tree through
//! `ActivateAudioInterfaceAsync`. Acoustic echo cancellation is handled on the
//! microphone stream. See `docs/specs/rust-capture-parity-options.md`.

use crate::devices::CaptureKind;
use crate::engine::ChannelRequest;
use crate::error::Result;
use crate::wasapi_common::{self, WasapiStream};

/// Opens loopback capture on the selected output (or the Windows default
/// console output when the request carries no endpoint ID), or on one process
/// tree when the request names a process.
pub fn open(request: &ChannelRequest) -> Result<WasapiStream> {
    if let Some(process_id) = request.process_id {
        return process_loopback::open(process_id, request.buffer_duration);
    }
    wasapi_common::open_stream(
        CaptureKind::Loopback,
        request.device.endpoint_id(),
        None,
        request.buffer_duration,
    )
}

mod process_loopback {
    use std::time::Duration;

    use crate::error::Result;
    use crate::wasapi_common::{self, WasapiStream};

    /// Captures one process tree through the process-loopback virtual device.
    pub(super) fn open(process_id: u32, buffer_duration: Duration) -> Result<WasapiStream> {
        wasapi_common::open_stream_with(
            "process-loopback",
            format!("process-{process_id}"),
            move || {
                // SAFETY: the capture thread initialised COM before calling this.
                unsafe { wasapi_common::setup_process_loopback(process_id, buffer_duration) }
            },
        )
    }
}
