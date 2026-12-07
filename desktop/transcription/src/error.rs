use std::io;

/// Errors raised by the transcription crate.
#[derive(Debug, thiserror::Error)]
pub enum TranscriptionError {
    /// The audio could not be read or has an unsupported shape.
    #[error("audio error: {0}")]
    Audio(String),
    /// The model file is missing, incomplete or unusable.
    #[error("model error: {0}")]
    Model(String),
    /// The model download failed or was invalid.
    #[error("download error: {0}")]
    Download(String),
    /// There is not enough free disk space for the model.
    #[error("not enough disk space: need {needed} bytes, have {available}")]
    InsufficientDisk { needed: u64, available: u64 },
    /// Whisper inference failed.
    #[error("inference error: {0}")]
    Inference(String),
    /// A file operation failed.
    #[error("io error: {0}")]
    Io(#[from] io::Error),
}

/// The crate's result type.
pub type Result<T> = std::result::Result<T, TranscriptionError>;
