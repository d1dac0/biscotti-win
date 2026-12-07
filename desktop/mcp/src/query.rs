//! The read-only query service behind the MCP tools.
//!
//! Ported from `Biscotti.Mcp/MeetingQueryService.cs`: bounded, paginated,
//! read-only access to the meetings in the local store. It never touches
//! audio files, never migrates anything and never writes.

use biscotti_core::models::Meeting;
use biscotti_core::{Store, search};
use chrono::{DateTime, Utc};
use rmcp::schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Default number of meetings in a search response.
pub const DEFAULT_SEARCH_LIMIT: usize = 20;
/// Maximum meetings one search may return.
pub const MAX_SEARCH_LIMIT: usize = 100;
/// Default transcript lines per page.
pub const DEFAULT_TRANSCRIPT_LIMIT: usize = 200;
/// Maximum transcript lines per page.
pub const MAX_TRANSCRIPT_LIMIT: usize = 500;

/// Query failures that are not the caller's fault.
#[derive(Debug, thiserror::Error)]
pub enum QueryError {
    /// The local meeting store could not be read.
    #[error("meeting storage error: {0}")]
    Storage(#[from] biscotti_core::Error),
}

/// Query result type.
pub type Result<T> = std::result::Result<T, QueryError>;

/// One row of a meeting search.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MeetingSearchResult {
    pub id: String,
    pub title: String,
    pub started_utc: DateTime<Utc>,
    pub ended_utc: Option<DateTime<Utc>>,
    pub summary: Option<String>,
    pub transcript_line_count: usize,
    pub timestamped_note_count: usize,
}

/// The `search-meetings` payload.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SearchMeetingsResponse {
    pub total_matches: usize,
    pub returned: usize,
    pub limit: usize,
    pub meetings: Vec<MeetingSearchResult>,
}

/// A note anchored to the recording timeline.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TimestampedNoteDetails {
    pub text: String,
    pub start_seconds: f64,
}

/// Everything the detail tool exposes about one meeting.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MeetingDetails {
    pub id: String,
    pub title: String,
    pub started_utc: DateTime<Utc>,
    pub ended_utc: Option<DateTime<Utc>>,
    pub summary: Option<String>,
    pub notes: Option<String>,
    pub action_items: Vec<String>,
    pub calendar_attendees: Vec<String>,
    pub timestamped_notes: Vec<TimestampedNoteDetails>,
    pub transcript_line_count: usize,
}

/// The `get-meeting` payload.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MeetingDetailsResponse {
    pub found: bool,
    pub meeting: Option<MeetingDetails>,
    pub message: Option<String>,
}

/// One transcript line in a page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptLine {
    pub speaker: String,
    pub text: String,
    pub start_seconds: f64,
    pub end_seconds: f64,
}

/// The `get-transcript` payload.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptResponse {
    pub found: bool,
    pub meeting_id: Option<String>,
    pub total_lines: usize,
    pub offset: usize,
    pub limit: usize,
    pub has_more: bool,
    pub message: Option<String>,
    pub lines: Vec<TranscriptLine>,
}

/// Clamps a caller-supplied limit into `1..=max`.
fn bounded_limit(limit: Option<i64>, default: usize, max: usize) -> usize {
    match limit {
        Some(value) => value.clamp(1, max as i64) as usize,
        None => default,
    }
}

/// Read-only meeting queries over one store.
pub struct MeetingQueryService {
    store: Store,
}

impl MeetingQueryService {
    pub fn new(store: Store) -> Self {
        Self { store }
    }

    /// Opens the app's default data folder.
    pub fn open_default() -> Result<Self> {
        Ok(Self::new(Store::open_default()?))
    }

    /// The underlying store.
    pub fn store(&self) -> &Store {
        &self.store
    }

    /// All readable meetings, newest first. Unreadable folders are skipped:
    /// an MCP reader must not fail because one record is corrupt.
    fn load_meetings(&self) -> Result<Vec<Meeting>> {
        Ok(self.store.list()?.meetings)
    }

    /// Searches title, summary, notes, action items, transcript text and
    /// speakers. An empty query lists recent meetings.
    pub fn search_meetings(
        &self,
        query: &str,
        limit: Option<i64>,
    ) -> Result<SearchMeetingsResponse> {
        let normalized = query.trim();
        let bounded = bounded_limit(limit, DEFAULT_SEARCH_LIMIT, MAX_SEARCH_LIMIT);
        let matches: Vec<Meeting> = self
            .load_meetings()?
            .into_iter()
            .filter(|meeting| search::matches(meeting, normalized))
            .collect();

        Ok(SearchMeetingsResponse {
            total_matches: matches.len(),
            returned: matches.len().min(bounded),
            limit: bounded,
            meetings: matches
                .into_iter()
                .take(bounded)
                .map(|meeting| MeetingSearchResult {
                    id: meeting.id.to_string(),
                    title: meeting.title,
                    started_utc: meeting.started_utc,
                    ended_utc: meeting.ended_utc,
                    summary: meeting.summary,
                    transcript_line_count: meeting.transcript.len(),
                    timestamped_note_count: meeting.timestamped_notes.len(),
                })
                .collect(),
        })
    }

    /// One meeting's metadata by GUID.
    pub fn get_meeting(&self, meeting_id: &str) -> Result<MeetingDetailsResponse> {
        let Ok(id) = Uuid::parse_str(meeting_id.trim()) else {
            return Ok(MeetingDetailsResponse {
                found: false,
                meeting: None,
                message: Some("Meeting id must be a GUID.".to_string()),
            });
        };
        let meeting = self
            .load_meetings()?
            .into_iter()
            .find(|candidate| candidate.id == id);
        Ok(match meeting {
            None => MeetingDetailsResponse {
                found: false,
                meeting: None,
                message: Some("Meeting was not found.".to_string()),
            },
            Some(meeting) => {
                let mut notes: Vec<_> = meeting.timestamped_notes.into_iter().collect();
                notes.sort_by(|a, b| a.start_seconds.total_cmp(&b.start_seconds));
                MeetingDetailsResponse {
                    found: true,
                    meeting: Some(MeetingDetails {
                        id: meeting.id.to_string(),
                        title: meeting.title,
                        started_utc: meeting.started_utc,
                        ended_utc: meeting.ended_utc,
                        summary: meeting.summary,
                        notes: meeting.notes,
                        action_items: meeting.action_items,
                        calendar_attendees: meeting.calendar_attendees,
                        timestamped_notes: notes
                            .into_iter()
                            .map(|note| TimestampedNoteDetails {
                                text: note.text,
                                start_seconds: note.start_seconds,
                            })
                            .collect(),
                        transcript_line_count: meeting.transcript.len(),
                    }),
                    message: None,
                }
            }
        })
    }

    /// A page of transcript lines in timeline order.
    pub fn get_transcript(
        &self,
        meeting_id: &str,
        offset: Option<i64>,
        limit: Option<i64>,
    ) -> Result<TranscriptResponse> {
        let Ok(id) = Uuid::parse_str(meeting_id.trim()) else {
            return Ok(TranscriptResponse {
                found: false,
                meeting_id: None,
                total_lines: 0,
                offset: 0,
                limit: 0,
                has_more: false,
                message: Some("Meeting id must be a GUID.".to_string()),
                lines: Vec::new(),
            });
        };
        let Some(meeting) = self
            .load_meetings()?
            .into_iter()
            .find(|candidate| candidate.id == id)
        else {
            return Ok(TranscriptResponse {
                found: false,
                meeting_id: Some(id.to_string()),
                total_lines: 0,
                offset: 0,
                limit: 0,
                has_more: false,
                message: Some("Meeting was not found.".to_string()),
                lines: Vec::new(),
            });
        };

        let bounded_offset = offset.unwrap_or(0).max(0) as usize;
        let bounded_limit = bounded_limit(limit, DEFAULT_TRANSCRIPT_LIMIT, MAX_TRANSCRIPT_LIMIT);
        let mut lines = meeting.transcript.0;
        lines.sort_by(|a, b| a.start_seconds.total_cmp(&b.start_seconds));
        let total = lines.len();
        let page: Vec<TranscriptLine> = lines
            .into_iter()
            .skip(bounded_offset)
            .take(bounded_limit)
            .map(|line| TranscriptLine {
                speaker: line.speaker,
                text: line.text,
                start_seconds: line.start_seconds,
                end_seconds: line.end_seconds,
            })
            .collect();
        let next_offset = bounded_offset + page.len();

        Ok(TranscriptResponse {
            found: true,
            meeting_id: Some(id.to_string()),
            total_lines: total,
            offset: bounded_offset,
            limit: bounded_limit,
            has_more: next_offset < total,
            message: None,
            lines: page,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use biscotti_core::models::{TimestampedNote, TranscriptSegment};

    fn service() -> (tempfile::TempDir, MeetingQueryService) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path());
        let mut meeting = Meeting::new("Quarterly planning");
        meeting.summary = Some("We planned the quarter.".into());
        meeting.notes = Some("Budget approved.".into());
        meeting.action_items = vec!["Diego: ship the port".into()];
        meeting.calendar_attendees = vec!["Maya Chen".into()];
        meeting.timestamped_notes = vec![
            TimestampedNote {
                text: "later note".into(),
                start_seconds: 90.0,
            },
            TimestampedNote {
                text: "early note".into(),
                start_seconds: 10.0,
            },
        ];
        for i in 0..250 {
            meeting.transcript.push(TranscriptSegment {
                speaker: if i % 2 == 0 {
                    "You".into()
                } else {
                    "Speaker 1".into()
                },
                text: format!("line {i}"),
                start_seconds: i as f64,
                end_seconds: i as f64 + 0.5,
                ..TranscriptSegment::default()
            });
        }
        store.create(&meeting).unwrap();
        (dir, MeetingQueryService::new(store))
    }

    #[test]
    fn empty_query_lists_recent_meetings() {
        let (_dir, service) = service();
        let response = service.search_meetings("", None).unwrap();
        assert_eq!(response.total_matches, 1);
        assert_eq!(response.meetings[0].title, "Quarterly planning");
        assert_eq!(response.meetings[0].transcript_line_count, 250);
        assert_eq!(response.limit, DEFAULT_SEARCH_LIMIT);
    }

    #[test]
    fn search_matches_transcript_and_speaker_text() {
        let (_dir, service) = service();
        assert_eq!(
            service
                .search_meetings("line 249", None)
                .unwrap()
                .total_matches,
            1
        );
        assert_eq!(
            service
                .search_meetings("Speaker 1", None)
                .unwrap()
                .total_matches,
            1
        );
        assert_eq!(
            service
                .search_meetings("absent", None)
                .unwrap()
                .total_matches,
            0
        );
    }

    #[test]
    fn limits_are_clamped() {
        let (_dir, service) = service();
        assert_eq!(service.search_meetings("", Some(0)).unwrap().limit, 1);
        assert_eq!(
            service.search_meetings("", Some(10_000)).unwrap().limit,
            MAX_SEARCH_LIMIT
        );
    }

    #[test]
    fn get_meeting_reports_bad_ids_and_missing_meetings() {
        let (_dir, service) = service();
        let bad = service.get_meeting("not-a-guid").unwrap();
        assert!(!bad.found);
        assert!(bad.message.unwrap().contains("GUID"));

        let missing = service.get_meeting(&Uuid::new_v4().to_string()).unwrap();
        assert!(!missing.found);
        assert!(missing.message.unwrap().contains("not found"));
    }

    #[test]
    fn get_meeting_returns_details_with_sorted_notes() {
        let (_dir, service) = service();
        let id = service.search_meetings("", None).unwrap().meetings[0]
            .id
            .clone();
        let details = service.get_meeting(&id).unwrap();
        assert!(details.found);
        let meeting = details.meeting.unwrap();
        assert_eq!(meeting.action_items, vec!["Diego: ship the port"]);
        assert_eq!(meeting.calendar_attendees, vec!["Maya Chen"]);
        assert_eq!(meeting.timestamped_notes[0].text, "early note");
        assert_eq!(meeting.transcript_line_count, 250);
    }

    #[test]
    fn transcript_pages_are_bounded_and_ordered() {
        let (_dir, service) = service();
        let id = service.search_meetings("", None).unwrap().meetings[0]
            .id
            .clone();

        let first = service.get_transcript(&id, None, None).unwrap();
        assert!(first.found);
        assert_eq!(first.total_lines, 250);
        assert_eq!(first.lines.len(), DEFAULT_TRANSCRIPT_LIMIT);
        assert!(first.has_more);
        assert_eq!(first.lines[0].text, "line 0");

        let second = service
            .get_transcript(&id, Some(DEFAULT_TRANSCRIPT_LIMIT as i64), None)
            .unwrap();
        assert_eq!(second.lines.len(), 50);
        assert!(!second.has_more);
        assert_eq!(second.lines.last().unwrap().text, "line 249");

        let clamped = service.get_transcript(&id, Some(-5), Some(9_999)).unwrap();
        assert_eq!(clamped.offset, 0);
        assert_eq!(clamped.limit, MAX_TRANSCRIPT_LIMIT);
    }

    #[test]
    fn transcript_errors_mirror_details() {
        let (_dir, service) = service();
        let bad = service.get_transcript("nope", None, None).unwrap();
        assert!(!bad.found);
        assert!(bad.message.unwrap().contains("GUID"));
        let missing = service
            .get_transcript(&Uuid::new_v4().to_string(), None, None)
            .unwrap();
        assert!(!missing.found);
        assert!(missing.message.unwrap().contains("not found"));
    }
}
