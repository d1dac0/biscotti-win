//! Inference device choice for Whisper.

/// Which inference device to request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WhisperRuntime {
    /// Let whisper.cpp use the GPU when the build supports it.
    #[default]
    Auto,
    /// Force CPU inference.
    Cpu,
    /// Prefer GPU inference, falling back to CPU when it cannot start.
    Gpu,
}

impl WhisperRuntime {
    /// Parses the saved `WhisperRuntime` setting; anything else is auto.
    pub fn from_setting(value: Option<&str>) -> Self {
        match value.map(str::trim) {
            Some(value) if value.eq_ignore_ascii_case("cpu") => Self::Cpu,
            Some(value) if value.eq_ignore_ascii_case("gpu") => Self::Gpu,
            _ => Self::Auto,
        }
    }

    /// The `use_gpu` override, or `None` to keep whisper.cpp's choice.
    pub fn use_gpu(self) -> Option<bool> {
        match self {
            Self::Auto => None,
            Self::Cpu => Some(false),
            Self::Gpu => Some(true),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_saved_runtime_setting_maps_to_a_runtime() {
        assert_eq!(WhisperRuntime::from_setting(None), WhisperRuntime::Auto);
        assert_eq!(WhisperRuntime::from_setting(Some("")), WhisperRuntime::Auto);
        assert_eq!(WhisperRuntime::from_setting(Some("CPU")), WhisperRuntime::Cpu);
        assert_eq!(
            WhisperRuntime::from_setting(Some(" gpu ")),
            WhisperRuntime::Gpu
        );
        assert_eq!(
            WhisperRuntime::from_setting(Some("vulkan")),
            WhisperRuntime::Auto
        );
    }

    #[test]
    fn only_explicit_choices_override_whisper() {
        assert_eq!(WhisperRuntime::Auto.use_gpu(), None);
        assert_eq!(WhisperRuntime::Cpu.use_gpu(), Some(false));
        assert_eq!(WhisperRuntime::Gpu.use_gpu(), Some(true));
    }
}
