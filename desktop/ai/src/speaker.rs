//! Keeping only speaker-to-name matches the transcript actually supports.
//!
//! The model is asked to rename `Speaker N` labels only on clear evidence,
//! but models overshoot. This filter re-checks each claimed match against the
//! transcript text (a mention of the name) or an exact speaker label, and
//! drops everything justified only by the invite roster.

use crate::summary::TranscriptSegment;

/// Why a match was kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchEvidence {
    /// The attendee's name appears in what was said.
    MentionedInTranscript,
    /// The speaker label already is the attendee's name.
    ExactSpeakerLabel,
}

/// A supported speaker-label to attendee-name match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParticipantMatch {
    pub label: String,
    pub name: String,
    pub evidence: MatchEvidence,
}

/// Case-insensitive, word-boundary-aware contains check.
fn mentions(haystack: &str, needle: &str) -> bool {
    let hay = haystack.to_lowercase();
    let nee = needle.trim().to_lowercase();
    if nee.is_empty() {
        return false;
    }
    let mut from = 0;
    while let Some(index) = hay[from..].find(&nee) {
        let start = from + index;
        let end = start + nee.len();
        let before_ok = start == 0
            || !hay.as_bytes()[start - 1].is_ascii_alphanumeric()
                && hay.as_bytes()[start - 1] != b'_';
        let after_ok = end == hay.len()
            || !hay.as_bytes()[end].is_ascii_alphanumeric() && hay.as_bytes()[end] != b'_';
        if before_ok && after_ok {
            return true;
        }
        from = start + 1;
    }
    false
}

/// Filters the model's participant claims down to the supported ones.
///
/// `roster` only normalizes the casing of a kept name; it never creates a
/// match on its own.
pub fn supported_matches(
    participants: &std::collections::BTreeMap<String, String>,
    transcript: &[TranscriptSegment],
    roster: &[String],
) -> Vec<ParticipantMatch> {
    let spoken: String = transcript
        .iter()
        .map(|s| s.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let labels: Vec<&str> = transcript.iter().map(|s| s.speaker.as_str()).collect();

    let mut kept: Vec<ParticipantMatch> = Vec::new();
    for (label, name) in participants {
        let name = name.trim();
        if name.is_empty() || name.eq_ignore_ascii_case("none") {
            continue;
        }
        let canonical = roster
            .iter()
            .find(|r| r.eq_ignore_ascii_case(name))
            .cloned()
            .unwrap_or_else(|| name.to_string());

        let evidence = if labels.iter().any(|l| l.eq_ignore_ascii_case(name)) {
            Some(MatchEvidence::ExactSpeakerLabel)
        } else if mentions(&spoken, name) {
            Some(MatchEvidence::MentionedInTranscript)
        } else {
            None
        };
        if let Some(evidence) = evidence {
            kept.push(ParticipantMatch {
                label: label.clone(),
                name: canonical,
                evidence,
            });
        }
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn segment(speaker: &str, text: &str) -> TranscriptSegment {
        TranscriptSegment {
            speaker: speaker.into(),
            text: text.into(),
            start_seconds: 0.0,
            end_seconds: 1.0,
        }
    }

    #[test]
    fn invite_only_matches_are_dropped() {
        let transcript = vec![segment("Speaker 1", "Let's start with the roadmap.")];
        let mut participants = BTreeMap::new();
        participants.insert("Speaker 1".to_string(), "Maya Chen".to_string());
        let roster = vec!["Maya Chen".to_string()];
        assert!(supported_matches(&participants, &transcript, &roster).is_empty());
    }

    #[test]
    fn a_self_introduction_supports_the_match() {
        let transcript = vec![segment("Speaker 1", "Hi, I'm Maya Chen, product lead.")];
        let mut participants = BTreeMap::new();
        participants.insert("Speaker 1".to_string(), "maya chen".to_string());
        let roster = vec!["Maya Chen".to_string()];
        let matches = supported_matches(&participants, &transcript, &roster);
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].name, "Maya Chen", "roster fixes the casing");
        assert_eq!(matches[0].evidence, MatchEvidence::MentionedInTranscript);
    }

    #[test]
    fn a_label_that_already_is_a_name_is_supported() {
        let transcript = vec![segment("Jonas Weber", "Sounds good.")];
        let mut participants = BTreeMap::new();
        participants.insert("Speaker 2".to_string(), "Jonas Weber".to_string());
        let matches = supported_matches(&participants, &transcript, &[]);
        assert_eq!(matches[0].evidence, MatchEvidence::ExactSpeakerLabel);
    }

    #[test]
    fn the_none_placeholder_is_ignored() {
        let transcript = vec![segment("Speaker 1", "hello")];
        let mut participants = BTreeMap::new();
        participants.insert("Speaker 1".to_string(), "none".to_string());
        assert!(supported_matches(&participants, &transcript, &[]).is_empty());
    }

    #[test]
    fn mentions_need_word_boundaries() {
        assert!(mentions("I met Maya Chen today", "Maya Chen"));
        assert!(!mentions("Maya Chenoweth spoke", "Maya Chen"));
        assert!(!mentions("anything", ""));
    }
}
