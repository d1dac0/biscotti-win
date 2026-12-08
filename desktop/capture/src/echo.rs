//! Microphone echo-cancellation status.
//!
//! Windows performs AEC in the capture endpoint's audio processing objects.
//! The app can only ask for the communications pipeline and, on Windows 11
//! 22H2+, point it at the render endpoint used as the echo reference. This enum
//! records what actually happened so the UI never claims more than that.

/// What Windows did for echo cancellation on the microphone stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EchoCancellation {
    /// The microphone was opened without asking for processing.
    NotRequested,
    /// Communications mode was applied, but there is no reference control.
    CommunicationsOnly,
    /// Communications mode and the selected output reference were applied.
    ReferenceApplied,
    /// Communications mode or the reference control was refused.
    Unavailable,
}

impl EchoCancellation {
    /// Whether Windows is processing the microphone for echo at all.
    pub fn is_processed(self) -> bool {
        matches!(self, Self::CommunicationsOnly | Self::ReferenceApplied)
    }

    /// User-facing text, mirroring the .NET recorder's status wording.
    pub fn message(self) -> &'static str {
        match self {
            Self::NotRequested => "",
            Self::CommunicationsOnly => {
                "Windows is processing the microphone in communications mode; the echo reference is chosen by Windows."
            }
            Self::ReferenceApplied => {
                "Windows echo cancellation is active for the selected microphone and output."
            }
            Self::Unavailable => {
                "Windows echo cancellation is unavailable for this microphone or output. Microphone audio is recorded without echo cancellation."
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_real_processing_counts_as_processed() {
        assert!(!EchoCancellation::NotRequested.is_processed());
        assert!(!EchoCancellation::Unavailable.is_processed());
        assert!(EchoCancellation::CommunicationsOnly.is_processed());
        assert!(EchoCancellation::ReferenceApplied.is_processed());
    }

    #[test]
    fn the_unavailable_message_never_promises_cancellation() {
        assert!(EchoCancellation::Unavailable
            .message()
            .contains("without echo cancellation"));
    }
}
