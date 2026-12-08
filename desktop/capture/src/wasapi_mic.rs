//! Microphone capture through shared-mode WASAPI.

use crate::devices::CaptureKind;
use crate::engine::ChannelRequest;
use crate::error::Result;
use crate::wasapi_common::{self, WasapiStream};

/// Opens the selected microphone (or the Windows default when the request
/// carries no endpoint ID), asking Windows for communications processing and
/// the selected output as the echo-cancellation reference.
pub fn open(request: &ChannelRequest) -> Result<WasapiStream> {
    wasapi_common::open_stream(
        CaptureKind::Microphone,
        request.device.endpoint_id(),
        request.reference.as_deref(),
        request.buffer_duration,
    )
}
