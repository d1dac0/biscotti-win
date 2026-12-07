//! Literal, case-insensitive history search over in-memory meetings.
//!
//! There is no search index on disk: the app loads meeting metadata, searches
//! it, and throws the result away. The ranking follows the .NET app — title and
//! tags first, then summary, notes, action items, and finally transcript and
//! speaker text.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::models::Meeting;

/// Characters of context kept before the match in a snippet.
const SNIPPET_LEAD: usize = 45;

/// Longest snippet, in characters, including the leading context.
const SNIPPET_LENGTH: usize = 180;

/// Which part of a meeting a query matched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SearchField {
    /// The meeting title.
    Title,
    /// One of the meeting's tags.
    Tag,
    /// The summary prose.
    Summary,
    /// The free-form notes.
    Notes,
    /// A note anchored to the timeline.
    Note,
    /// One action item.
    ActionItem,
    /// A transcript line.
    Transcript,
    /// A speaker label.
    Speaker,
}

impl SearchField {
    /// Human label used at the start of a snippet.
    pub fn label(self) -> &'static str {
        match self {
            Self::Title => "Title",
            Self::Tag => "Tag",
            Self::Summary => "Summary",
            Self::Notes => "Notes",
            Self::Note => "Note",
            Self::ActionItem => "Action",
            Self::Transcript => "Transcript",
            Self::Speaker => "Speaker",
        }
    }

    /// Lower is a better match; ties break on the newest meeting.
    pub fn rank(self) -> u8 {
        match self {
            Self::Title | Self::Tag => 0,
            Self::Summary => 1,
            Self::Notes | Self::Note => 2,
            Self::ActionItem => 3,
            Self::Transcript | Self::Speaker => 4,
        }
    }
}

/// One meeting that matched a query, with the excerpt that matched.
///
/// The full meeting is not carried here; the UI loads it by [`Self::meeting_id`]
/// when the user opens the row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    /// Id of the matching meeting.
    pub meeting_id: Uuid,
    /// Title at search time, so a result list needs no extra load.
    pub title: String,
    /// When the meeting started, for date grouping.
    pub started_utc: DateTime<Utc>,
    /// Which part matched; `None` for an empty query.
    pub field: Option<SearchField>,
    /// Excerpt around the match, labelled with the field.
    pub snippet: String,
    /// [`SearchField::rank`] of `field`; `0` for an empty query.
    pub rank: u8,
}

/// Searches `meetings` for the literal substring `query`.
///
/// The comparison is case-insensitive and literal — no wildcards, no fuzzy
/// matching. An empty query matches every meeting with an empty snippet,
/// newest first.
pub fn search(meetings: &[Meeting], query: &str) -> Vec<SearchHit> {
    let needle = query.trim().to_lowercase();
    let mut hits: Vec<SearchHit> = meetings
        .iter()
        .filter_map(|meeting| {
            if needle.is_empty() {
                Some(SearchHit {
                    meeting_id: meeting.id,
                    title: meeting.title.clone(),
                    started_utc: meeting.started_utc,
                    field: None,
                    snippet: String::new(),
                    rank: 0,
                })
            } else {
                match_meeting(meeting, &needle)
            }
        })
        .collect();
    hits.sort_by(|a, b| {
        a.rank
            .cmp(&b.rank)
            .then_with(|| b.started_utc.cmp(&a.started_utc))
            .then_with(|| a.meeting_id.cmp(&b.meeting_id))
    });
    hits
}

/// True when `meeting` contains `query` in any searchable field.
pub fn matches(meeting: &Meeting, query: &str) -> bool {
    let needle = query.trim().to_lowercase();
    needle.is_empty() || match_meeting(meeting, &needle).is_some()
}

fn match_meeting(meeting: &Meeting, needle: &str) -> Option<SearchHit> {
    let title = meeting.title.as_str();
    let tags = meeting
        .tags
        .iter()
        .map(|tag| (SearchField::Tag, tag.as_str()));
    let summary = meeting
        .summary
        .as_deref()
        .map(|text| (SearchField::Summary, text));
    let notes = meeting
        .notes
        .as_deref()
        .map(|text| (SearchField::Notes, text));
    let timeline_notes = meeting
        .timestamped_notes
        .iter()
        .map(|note| (SearchField::Note, note.text.as_str()));
    let actions = meeting
        .action_items
        .iter()
        .map(|item| (SearchField::ActionItem, item.as_str()));
    let transcript = meeting.transcript.iter().flat_map(|segment| {
        [
            (SearchField::Transcript, segment.text.as_str()),
            (SearchField::Speaker, segment.speaker.as_str()),
        ]
    });

    let fields = std::iter::once((SearchField::Title, title))
        .chain(tags)
        .chain(summary)
        .chain(notes)
        .chain(timeline_notes)
        .chain(actions)
        .chain(transcript);

    for (field, text) in fields {
        if text.trim().is_empty() {
            continue;
        }
        if let Some(snippet) = excerpt(field, text, needle) {
            return Some(SearchHit {
                meeting_id: meeting.id,
                title: meeting.title.clone(),
                started_utc: meeting.started_utc,
                field: Some(field),
                snippet,
                rank: field.rank(),
            });
        }
    }
    None
}

/// Builds `Label: …context…` around the first case-insensitive match.
fn excerpt(field: SearchField, text: &str, needle: &str) -> Option<String> {
    let lowered = text.to_lowercase();
    let byte_index = lowered.find(needle)?;
    let char_index = lowered[..byte_index].chars().count();

    let chars: Vec<char> = text.chars().collect();
    let start = char_index.saturating_sub(SNIPPET_LEAD);
    let end = (start + SNIPPET_LENGTH).min(chars.len());
    let body: String = chars[start..end]
        .iter()
        .map(|c| if *c == '\r' || *c == '\n' { ' ' } else { *c })
        .collect();

    let mut snippet = String::with_capacity(body.len() + 16);
    snippet.push_str(field.label());
    snippet.push_str(": ");
    if start > 0 {
        snippet.push('…');
    }
    snippet.push_str(body.trim());
    if end < chars.len() {
        snippet.push('…');
    }
    Some(snippet)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::TranscriptSegment;

    fn meeting(title: &str, lines: &[&str]) -> Meeting {
        let mut meeting = Meeting::new(title);
        meeting.transcript = lines
            .iter()
            .map(|line| TranscriptSegment {
                speaker: "You".to_owned(),
                text: (*line).to_owned(),
                ..TranscriptSegment::default()
            })
            .collect();
        meeting
    }

    #[test]
    fn title_matches_rank_above_transcript() {
        let titled = meeting("Budget review", &["unrelated words"]);
        let spoken = meeting("Weekly sync", &["we should review the budget"]);
        let titled_id = titled.id;
        let hits = search(&[spoken, titled], "budget");
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].meeting_id, titled_id);
        assert_eq!(hits[0].field, Some(SearchField::Title));
        assert_eq!(hits[1].field, Some(SearchField::Transcript));
    }

    #[test]
    fn search_is_case_insensitive_and_literal() {
        let m = meeting("Roadmap", &["The Roadster mass calculation"]);
        assert!(matches(&m, "roadster"));
        assert!(matches(&m, "MASS"));
        assert!(!matches(&m, "road*er"));
    }

    #[test]
    fn snippet_keeps_context_and_marks_truncation() {
        let long = format!("{}needle{}", "a".repeat(200), "b".repeat(200));
        let m = meeting("Notes", &[&long]);
        let hits = search(&[m], "needle");
        let snippet = &hits[0].snippet;
        assert!(snippet.starts_with("Transcript: …"));
        assert!(snippet.ends_with('…'));
        assert!(snippet.contains("needle"));
        assert!(snippet.chars().count() <= SNIPPET_LENGTH + "Transcript: …".len() + 1);
    }

    #[test]
    fn empty_query_lists_newest_first() {
        let mut older = meeting("Older", &[]);
        older.started_utc = DateTime::UNIX_EPOCH;
        let newer = meeting("Newer", &[]);
        let hits = search(&[older, newer], "   ");
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].title, "Newer");
        assert!(hits[0].snippet.is_empty());
        assert_eq!(hits[0].field, None);
    }
}
