//! Dual-channel audio capture for Biscotti's Rust re-platform.
//!
//! The crate captures the local microphone and the system output (WASAPI
//! loopback) as two independent channels, downmixes and resamples both to
//! 16 kHz mono, and streams 16-bit PCM into a caller-supplied [`Sink`]. Storage
//! and encryption stay outside this crate.
//!
//! # Layers
//!
//! * [`devices`] — endpoint enumeration, stable endpoint IDs, selection
//!   recovery and mid-recording change warnings.
//! * [`access`] — first-run check that both default channels can be opened.
//! * [`engine`] — the [`CaptureEngine`] trait, the Windows WASAPI
//!   implementation, and [`FakeEngine`] for hardware-free tests.
//! * [`resample`] — the anti-alias downmixer that mirrors the .NET recorder.
//! * [`ring`] — the bounded ring buffer between capture threads and consumers.
//! * [`monitor`] — elapsed/bytes/RMS statistics and the 30 s silence monitor.
//! * [`wav_writer`] — streaming 16-bit PCM WAV output behind [`Sink`].
//! * [`session`] — the dual-channel recorder that wires it all together.
//!
//! # Example
//!
//! ```no_run
//! use std::sync::Arc;
//! use std::time::Duration;
//!
//! use biscotti_capture::engine::{CaptureEngine, WindowsCaptureEngine};
//! use biscotti_capture::session::{DualChannelRecorder, RecordingRequest};
//! use biscotti_capture::wav_writer::{WavSpec, WavWriter};
//!
//! let engine: Arc<dyn CaptureEngine> = Arc::new(WindowsCaptureEngine::new());
//! let recorder = DualChannelRecorder::start(
//!     engine,
//!     RecordingRequest::default(),
//!     Box::new(WavWriter::create("mic.wav", WavSpec::MONO_16K)?),
//!     Box::new(WavWriter::create("sys.wav", WavSpec::MONO_16K)?),
//! )?;
//! std::thread::sleep(Duration::from_secs(10));
//! let summary = recorder.stop();
//! println!("{} bytes of system audio", summary.loopback.bytes);
//! # Ok::<(), biscotti_capture::CaptureError>(())
//! ```

pub mod access;
pub mod auto_stop;
pub mod devices;
pub mod echo;
pub mod engine;
pub mod error;
pub mod monitor;
pub mod resample;
pub mod ring;
pub mod session;
pub mod wav_writer;

#[cfg(windows)]
pub mod wasapi_common;
#[cfg(windows)]
pub mod wasapi_loopback;
#[cfg(windows)]
pub mod wasapi_mic;

pub use access::{CaptureAccess, ChannelAccess};
pub use auto_stop::{
    AUTO_STOP_COUNTDOWN, AUTO_STOP_SILENCE, AutoStopController, AutoStopState,
};
pub use echo::EchoCancellation;
pub use devices::{
    CaptureKind, DeviceSelection, DeviceSnapshot, DeviceWarning, MicrophoneDevice, OutputDevice,
    ResolvedDevices,
};
pub use engine::{CaptureEngine, CaptureFormat, CaptureStream, ChannelRequest, FakeEngine};
#[cfg(windows)]
pub use engine::WindowsCaptureEngine;
pub use error::{CaptureError, Result};
pub use monitor::{ChannelMonitor, SilenceMonitor, SILENCE_TIMEOUT};
pub use resample::{AntiAliasResampler, TARGET_SAMPLE_RATE};
pub use ring::{AudioRing, PopResult};
pub use session::{
    ChannelStatus, ChannelSummary, DualChannelRecorder, RecordingRequest, RecordingStatus,
    RecordingSummary,
};
pub use wav_writer::{Sink, WavSpec, WavWriter};
