use std::io;

/// Errors raised by the AI crate.
#[derive(Debug, thiserror::Error)]
pub enum AiError {
    /// The local Ollama server could not be reached.
    #[error(
        "Ollama is unavailable. Start Ollama on this PC, then retry. Transcription still works."
    )]
    OllamaUnavailable,
    /// The selected model is not installed locally.
    #[error("The selected summary model is not available locally. Open Settings and check Ollama.")]
    ModelMissing(String),
    /// The server answered with an HTTP error.
    #[error("Ollama request failed: {0}")]
    Http(String),
    /// The server answered with something that is not the expected JSON.
    #[error("Ollama returned an invalid response: {0}")]
    Json(String),
    /// Summary preferences are invalid.
    #[error("{0}")]
    InvalidPreferences(String),
    /// There was nothing to summarize.
    #[error("the transcript is empty")]
    EmptyTranscript,
    /// A file operation failed.
    #[error("io error: {0}")]
    Io(#[from] io::Error),
}

/// The crate's result type.
pub type Result<T> = std::result::Result<T, AiError>;
