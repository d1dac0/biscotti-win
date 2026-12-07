//! Summary length and guidance preferences.
//!
//! Ported from `SummaryPreferences.cs`: the length is one of three values and
//! the guidance is bounded so a pasted document cannot blow up the prompt.

use crate::error::{AiError, Result};

/// Maximum length of the free-form guidance.
pub const MAX_GUIDANCE_LENGTH: usize = 4_000;

/// How long the summary should be.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SummaryLength {
    Brief,
    #[default]
    Standard,
    Detailed,
}

impl SummaryLength {
    pub const ALL: [Self; 3] = [Self::Brief, Self::Standard, Self::Detailed];

    /// Stable id used in settings (`brief`, `standard`, `detailed`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Brief => "brief",
            Self::Standard => "standard",
            Self::Detailed => "detailed",
        }
    }

    /// Parses a settings value; unknown values fall back to `standard`.
    pub fn from_str_lossy(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "brief" => Self::Brief,
            "detailed" => Self::Detailed,
            _ => Self::Standard,
        }
    }

    fn instruction(self) -> &'static str {
        match self {
            Self::Brief => "Keep the summary concise (1-2 sentences).",
            Self::Detailed => "Provide a detailed summary of the key decisions and discussion.",
            Self::Standard => "Use a standard summary length (2-3 sentences).",
        }
    }
}

/// Length plus optional extra guidance.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SummaryPreferences {
    pub length: SummaryLength,
    pub guidance: Option<String>,
}

impl SummaryPreferences {
    pub fn new(length: SummaryLength, guidance: Option<String>) -> Self {
        Self { length, guidance }
    }

    /// Builds preferences from the persisted settings fields.
    pub fn from_settings(length: &str, guidance: Option<&str>) -> Self {
        Self {
            length: SummaryLength::from_str_lossy(length),
            guidance: guidance
                .filter(|g| !g.trim().is_empty())
                .map(str::to_string),
        }
    }

    /// Checks the preferences, returning the first user-facing problem.
    pub fn validate(&self) -> Result<()> {
        if let Some(guidance) = &self.guidance {
            if guidance.chars().count() > MAX_GUIDANCE_LENGTH {
                return Err(AiError::InvalidPreferences(format!(
                    "Summary guidance must be {MAX_GUIDANCE_LENGTH} characters or fewer."
                )));
            }
            if guidance
                .chars()
                .any(|c| c.is_control() && c != '\n' && c != '\r' && c != '\t')
            {
                return Err(AiError::InvalidPreferences(
                    "Remove control characters from summary guidance.".to_string(),
                ));
            }
        }
        Ok(())
    }

    /// Appends the preference block to a prompt.
    pub fn apply(&self, prompt: &str) -> String {
        let mut out = format!(
            "{prompt}\n\nSummary preferences: {}\n\
             Preserve all required section headings, action items and supported speaker matches.\n",
            self.length.instruction()
        );
        if let Some(guidance) = &self.guidance {
            if !guidance.trim().is_empty() {
                out.push_str(&format!(
                    "Additional user guidance (apply within the required output format):\n{}\n",
                    guidance.trim()
                ));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_round_trip_through_settings_values() {
        for length in SummaryLength::ALL {
            assert_eq!(SummaryLength::from_str_lossy(length.as_str()), length);
        }
        assert_eq!(
            SummaryLength::from_str_lossy("nonsense"),
            SummaryLength::Standard
        );
    }

    #[test]
    fn guidance_is_bounded_and_control_characters_are_rejected() {
        let too_long = SummaryPreferences::new(
            SummaryLength::Standard,
            Some("x".repeat(MAX_GUIDANCE_LENGTH + 1)),
        );
        assert!(too_long.validate().is_err());

        let control = SummaryPreferences::new(SummaryLength::Standard, Some("bad\u{7}bell".into()));
        assert!(control.validate().is_err());

        let fine = SummaryPreferences::new(
            SummaryLength::Brief,
            Some("Use British spelling.\nKeep names exact.".into()),
        );
        assert!(fine.validate().is_ok());
    }

    #[test]
    fn apply_keeps_the_section_contract_note() {
        let prefs = SummaryPreferences::new(SummaryLength::Detailed, Some("Focus on Alex.".into()));
        let prompt = prefs.apply("Base prompt");
        assert!(prompt.starts_with("Base prompt"));
        assert!(prompt.contains("detailed summary"));
        assert!(prompt.contains("Preserve all required section headings"));
        assert!(prompt.contains("Focus on Alex."));
    }

    #[test]
    fn from_settings_trims_blank_guidance() {
        let prefs = SummaryPreferences::from_settings("brief", Some("   "));
        assert_eq!(prefs.length, SummaryLength::Brief);
        assert_eq!(prefs.guidance, None);
    }
}
