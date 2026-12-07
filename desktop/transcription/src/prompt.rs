//! Initial prompt built from the user's custom vocabulary.

/// Builds the Whisper initial prompt for a comma/semicolon/newline separated
/// vocabulary list, or `None` when the list is empty.
///
/// Ported from `WhisperTranscriber.BuildInitialPrompt` in the .NET app:
/// terms are trimmed, empty entries dropped and duplicates removed
/// case-insensitively while keeping the first spelling.
pub fn build_initial_prompt(vocabulary: Option<&str>) -> Option<String> {
    let vocabulary = vocabulary?;
    if vocabulary.trim().is_empty() {
        return None;
    }

    let mut terms: Vec<&str> = Vec::new();
    for term in vocabulary.split([',', ';', '\r', '\n']) {
        let term = term.trim();
        if term.is_empty() {
            continue;
        }
        if !terms
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(term))
        {
            terms.push(term);
        }
    }

    if terms.is_empty() {
        None
    } else {
        Some(format!(
            "Names and terms that may appear in the audio: {}.",
            terms.join(", ")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_vocabulary_has_no_prompt() {
        assert_eq!(build_initial_prompt(None), None);
        assert_eq!(build_initial_prompt(Some("   ")), None);
        assert_eq!(build_initial_prompt(Some(",;\n")), None);
    }

    #[test]
    fn terms_are_trimmed_deduped_and_joined() {
        let prompt = build_initial_prompt(Some(" Whisper , OLLAMA;whisper\r\nTauri "));
        assert_eq!(
            prompt.as_deref(),
            Some("Names and terms that may appear in the audio: Whisper, OLLAMA, Tauri.")
        );
    }
}
