//! The capture engine boundary.
//!
//! [`CaptureEngine`] is the seam the recorder talks to: the Windows
//! implementation opens WASAPI streams, while tests and other platforms use
//! [`FakeEngine`]. This mirrors the Swift `CaptureEngine` split so the
//! dual-channel wiring can be tested without audio hardware.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::devices::{CaptureKind, DeviceSelection, DeviceSnapshot};
use crate::error::{CaptureError, Result};
use crate::ring::{AudioRing, PopResult, SharedRing};

/// Default WASAPI shared-mode buffer duration.
pub const DEFAULT_BUFFER_DURATION: Duration = Duration::from_millis(200);

/// Device-native format a stream delivers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CaptureFormat {
    /// Device mix-format sample rate.
    pub sample_rate: u32,
    /// Interleaved channel count.
    pub channels: u16,
}

impl CaptureFormat {
    /// Creates a format description.
    pub fn new(sample_rate: u32, channels: u16) -> Self {
        Self {
            sample_rate,
            channels,
        }
    }

    /// A format the resampler understands.
    pub fn is_supported(&self) -> bool {
        self.sample_rate > 0 && self.channels > 0
    }
}

/// One capture channel to open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelRequest {
    /// Microphone or system loopback.
    pub kind: CaptureKind,
    /// Which endpoint to open.
    pub device: DeviceSelection,
    /// WASAPI shared-mode buffer duration.
    pub buffer_duration: Duration,
    /// Render endpoint used as the AEC reference for a microphone.
    pub reference: Option<String>,
    /// Process whose audio tree to capture instead of the whole output device.
    pub process_id: Option<u32>,
}

impl ChannelRequest {
    /// A request with the default 200 ms shared-mode buffer.
    pub fn new(kind: CaptureKind, device: DeviceSelection) -> Self {
        Self {
            kind,
            device,
            buffer_duration: DEFAULT_BUFFER_DURATION,
            reference: None,
            process_id: None,
        }
    }

    /// Uses `endpoint` as the microphone's AEC reference.
    pub fn with_reference(mut self, endpoint: impl Into<String>) -> Self {
        self.reference = Some(endpoint.into());
        self
    }

    /// Captures only `process_id`'s audio tree.
    pub fn with_process(mut self, process_id: u32) -> Self {
        self.process_id = Some(process_id);
        self
    }
}

/// An open, running capture channel.
pub trait CaptureStream: Send {
    /// Device-native format of the samples returned by [`read`](Self::read).
    fn format(&self) -> CaptureFormat;

    /// Endpoint ID the stream is bound to.
    fn device_id(&self) -> &str;

    /// Reads interleaved `f32` samples, blocking at most `timeout`.
    ///
    /// Returns the number of samples written to `out`; zero means the timeout
    /// expired and the caller should poll again. An error means the stream is
    /// gone.
    fn read(&mut self, out: &mut [f32], timeout: Duration) -> Result<usize>;

    /// Number of input frames dropped since the previous call (ring overflow).
    fn take_gap_frames(&mut self) -> u64;

    /// Echo-cancellation status of this channel, when it is a microphone.
    fn echo_cancellation(&self) -> crate::echo::EchoCancellation {
        crate::echo::EchoCancellation::NotRequested
    }

    /// Stops the stream and joins its capture thread. Idempotent.
    fn stop(&mut self);
}

/// Opens capture streams and lists devices.
pub trait CaptureEngine: Send + Sync {
    /// Current device snapshot.
    fn enumerate(&self) -> Result<DeviceSnapshot>;

    /// Opens a channel. The caller resolves default devices first.
    fn open(&self, request: &ChannelRequest) -> Result<Box<dyn CaptureStream>>;}

/// Windows engine backed by shared-mode WASAPI.
#[cfg(windows)]
#[derive(Debug, Default)]
pub struct WindowsCaptureEngine;

#[cfg(windows)]
impl WindowsCaptureEngine {
    /// Creates the engine.
    pub fn new() -> Self {
        Self
    }
}

#[cfg(windows)]
impl CaptureEngine for WindowsCaptureEngine {
    fn enumerate(&self) -> Result<DeviceSnapshot> {
        crate::devices::enumerate()
    }

    fn open(&self, request: &ChannelRequest) -> Result<Box<dyn CaptureStream>> {
        match request.kind {
            CaptureKind::Microphone => Ok(Box::new(crate::wasapi_mic::open(request)?)),
            CaptureKind::Loopback => Ok(Box::new(crate::wasapi_loopback::open(request)?)),
        }
    }
}

const FAKE_RING_CAPACITY: usize = 1 << 20;

/// Scripted engine for tests and non-Windows hosts.
///
/// Samples pushed with [`feed_microphone`](Self::feed_microphone) and
/// [`feed_loopback`](Self::feed_loopback) are delivered through the same
/// blocking [`CaptureStream`] interface as real WASAPI streams.
pub struct FakeEngine {
    snapshot: Mutex<DeviceSnapshot>,
    microphone_ring: SharedRing,
    loopback_ring: SharedRing,
    microphone_format: CaptureFormat,
    loopback_format: CaptureFormat,
    fail_loopback: AtomicBool,
    opened: Mutex<Vec<ChannelRequest>>,
}

impl FakeEngine {
    /// Creates an engine with 48 kHz stereo streams and `snapshot` devices.
    pub fn new(snapshot: DeviceSnapshot) -> Arc<Self> {
        Self::with_formats(
            snapshot,
            CaptureFormat::new(48_000, 2),
            CaptureFormat::new(48_000, 2),
        )
    }

    /// Creates an engine with explicit stream formats.
    pub fn with_formats(
        snapshot: DeviceSnapshot,
        microphone_format: CaptureFormat,
        loopback_format: CaptureFormat,
    ) -> Arc<Self> {
        Arc::new(Self {
            snapshot: Mutex::new(snapshot),
            microphone_ring: Arc::new(AudioRing::new(FAKE_RING_CAPACITY)),
            loopback_ring: Arc::new(AudioRing::new(FAKE_RING_CAPACITY)),
            microphone_format,
            loopback_format,
            fail_loopback: AtomicBool::new(false),
            opened: Mutex::new(Vec::new()),
        })
    }

    /// Pushes interleaved microphone samples into the fake stream.
    pub fn feed_microphone(&self, samples: &[f32]) {
        self.microphone_ring.push(samples);
    }

    /// Pushes interleaved loopback samples into the fake stream.
    pub fn feed_loopback(&self, samples: &[f32]) {
        self.loopback_ring.push(samples);
    }

    /// Makes the next loopback open fail.
    pub fn fail_loopback(&self, fail: bool) {
        self.fail_loopback.store(fail, Ordering::SeqCst);
    }

    /// Replaces the device snapshot returned by [`CaptureEngine::enumerate`].
    pub fn set_snapshot(&self, snapshot: DeviceSnapshot) {
        *self.snapshot.lock().expect("fake snapshot poisoned") = snapshot;
    }

    /// Requests opened so far, in order.
    pub fn opened_requests(&self) -> Vec<ChannelRequest> {
        self.opened
            .lock()
            .expect("fake opened list poisoned")
            .clone()
    }

    /// Closes both fake streams, as if the devices had been unplugged.
    pub fn close_streams(&self) {
        self.microphone_ring.close();
        self.loopback_ring.close();
    }
}

impl CaptureEngine for FakeEngine {
    fn enumerate(&self) -> Result<DeviceSnapshot> {
        Ok(self
            .snapshot
            .lock()
            .expect("fake snapshot poisoned")
            .clone())
    }

    fn open(&self, request: &ChannelRequest) -> Result<Box<dyn CaptureStream>> {
        self.opened
            .lock()
            .expect("fake opened list poisoned")
            .push(request.clone());
        if request.kind == CaptureKind::Loopback && self.fail_loopback.load(Ordering::SeqCst) {
            return Err(CaptureError::DeviceUnavailable(
                "fake loopback failure".to_string(),
            ));
        }
        let (ring, format) = match request.kind {
            CaptureKind::Microphone => (Arc::clone(&self.microphone_ring), self.microphone_format),
            CaptureKind::Loopback => (Arc::clone(&self.loopback_ring), self.loopback_format),
        };
        Ok(Box::new(FakeStream {
            ring,
            format,
            device_id: request.device.endpoint_id().unwrap_or("default").to_string(),
            last_dropped: 0,
        }))
    }
}

struct FakeStream {
    ring: SharedRing,
    format: CaptureFormat,
    device_id: String,
    last_dropped: u64,
}

impl CaptureStream for FakeStream {
    fn format(&self) -> CaptureFormat {
        self.format
    }

    fn device_id(&self) -> &str {
        &self.device_id
    }

    fn read(&mut self, out: &mut [f32], timeout: Duration) -> Result<usize> {
        match self.ring.pop(out, timeout) {
            PopResult::Samples(count) => Ok(count),
            PopResult::Timeout => Ok(0),
            PopResult::Closed => Err(CaptureError::Disconnected(
                self.ring
                    .error()
                    .unwrap_or_else(|| "fake stream closed".to_string()),
            )),
        }
    }

    fn take_gap_frames(&mut self) -> u64 {
        let channels = u64::from(self.format.channels.max(1));
        let total = self.ring.dropped_samples();
        let delta = total.saturating_sub(self.last_dropped);
        self.last_dropped = total;
        delta / channels
    }

    fn stop(&mut self) {
        self.ring.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::{MicrophoneDevice, OutputDevice};

    fn snapshot() -> DeviceSnapshot {
        DeviceSnapshot {
            microphones: vec![MicrophoneDevice {
                endpoint_id: "mic".to_string(),
                name: "Mic".to_string(),
            }],
            outputs: vec![OutputDevice {
                endpoint_id: "out".to_string(),
                name: "Speakers".to_string(),
            }],
            default_microphone: Some("mic".to_string()),
            default_output: Some("out".to_string()),
        }
    }

    #[test]
    fn fake_stream_delivers_pushed_samples_and_then_times_out() {
        let engine = FakeEngine::new(snapshot());
        engine.feed_microphone(&[1.0, 2.0, 3.0, 4.0]);
        let mut stream = engine
            .open(&ChannelRequest::new(
                CaptureKind::Microphone,
                DeviceSelection::endpoint("mic"),
            ))
            .unwrap();
        let mut out = [0.0; 8];
        assert_eq!(stream.read(&mut out, Duration::from_millis(10)).unwrap(), 4);
        assert_eq!(&out[..4], &[1.0, 2.0, 3.0, 4.0]);
        assert_eq!(stream.read(&mut out, Duration::from_millis(5)).unwrap(), 0);
        assert_eq!(stream.format(), CaptureFormat::new(48_000, 2));
        assert_eq!(stream.device_id(), "mic");
    }

    #[test]
    fn fake_loopback_can_fail_to_open() {
        let engine = FakeEngine::new(snapshot());
        engine.fail_loopback(true);
        assert!(
            engine
                .open(&ChannelRequest::new(
                    CaptureKind::Loopback,
                    DeviceSelection::endpoint("out"),
                ))
                .is_err()
        );
        assert_eq!(engine.opened_requests().len(), 1);
    }

    #[test]
    fn closing_a_fake_stream_is_reported_as_disconnected() {
        let engine = FakeEngine::new(snapshot());
        let mut stream = engine
            .open(&ChannelRequest::new(
                CaptureKind::Microphone,
                DeviceSelection::endpoint("mic"),
            ))
            .unwrap();
        engine.close_streams();
        let mut out = [0.0; 4];
        assert!(matches!(
            stream.read(&mut out, Duration::from_millis(5)),
            Err(CaptureError::Disconnected(_))
        ));
    }
}
