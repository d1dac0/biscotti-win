//! Error type shared by capture, device and storage code.

use std::fmt;
use std::io;

/// Anything that can go wrong while listing devices, opening a stream or
/// writing captured audio.
#[derive(Debug)]
pub enum CaptureError {
    /// Device enumeration failed (COM/WASAPI).
    DeviceEnumeration(String),
    /// The selected device is gone or was never present.
    DeviceUnavailable(String),
    /// The device or the OS offered a sample format we cannot convert.
    UnsupportedFormat(String),
    /// WASAPI call failed.
    Windows(String),
    /// The capture thread ended while the consumer still expected audio.
    Disconnected(String),
    /// A caller-supplied setting is invalid.
    InvalidConfig(String),
    /// This platform has no capture backend in this crate.
    PlatformUnsupported(String),
    /// Writing captured audio failed.
    Io(io::Error),
}

impl fmt::Display for CaptureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DeviceEnumeration(message) => {
                write!(f, "Audio devices could not be listed: {message}")
            }
            Self::DeviceUnavailable(message) => {
                write!(f, "The selected audio device is unavailable: {message}")
            }
            Self::UnsupportedFormat(message) => {
                write!(f, "Unsupported audio format: {message}")
            }
            Self::Windows(message) => write!(f, "Windows audio error: {message}"),
            Self::Disconnected(message) => {
                write!(f, "Audio capture stopped unexpectedly: {message}")
            }
            Self::InvalidConfig(message) => write!(f, "Invalid capture configuration: {message}"),
            Self::PlatformUnsupported(message) => {
                write!(f, "Audio capture is unavailable on this platform: {message}")
            }
            Self::Io(error) => write!(f, "Audio could not be written: {error}"),
        }
    }
}

impl std::error::Error for CaptureError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for CaptureError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

#[cfg(windows)]
impl From<windows::core::Error> for CaptureError {
    fn from(error: windows::core::Error) -> Self {
        Self::Windows(error.message().to_string())
    }
}

/// Result alias used throughout the crate.
pub type Result<T> = std::result::Result<T, CaptureError>;
