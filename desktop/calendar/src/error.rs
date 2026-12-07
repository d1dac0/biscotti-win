use std::io;

/// Errors raised by the calendar crate.
#[derive(Debug, thiserror::Error)]
pub enum CalendarError {
    /// The iCalendar data could not be read.
    #[error("calendar error: {0}")]
    Ics(String),
    /// The connection details are invalid or unsupported.
    #[error("calendar connection error: {0}")]
    Connection(String),
    /// A provider could not be reached.
    #[error("calendar provider error: {0}")]
    Provider(String),
    /// A protected file could not be read or written.
    #[error("protected storage error: {0}")]
    Storage(String),
    /// The data is larger or has more events than the app accepts.
    #[error("calendar data is too large")]
    TooLarge,
    /// A file operation failed.
    #[error("io error: {0}")]
    Io(#[from] io::Error),
}

impl From<biscotti_core::Error> for CalendarError {
    fn from(error: biscotti_core::Error) -> Self {
        CalendarError::Storage(error.to_string())
    }
}

/// The crate's result type.
pub type Result<T> = std::result::Result<T, CalendarError>;
