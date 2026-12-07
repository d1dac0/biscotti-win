//! Plain-text export of one meeting.
//!
//! Markdown only - no audio, no encryption - so the user can paste a meeting
//! into notes, a ticket or a chat. The text is produced from the saved record.

use biscotti_core::models::Meeting;
use tauri::State;
use uuid::Uuid;

use crate::commands::ShellStore;

fn timestamp(seconds: f64) -> String {
    let total = seconds.max(0.0) as u64;
    format!(
        "{}:{:02}:{:02}",
        total / 3600,
        (total % 3600) / 60,
        total % 60
    )
}

/// Renders a meeting as portable Markdown.
///
/// Sections appear only when they have content, in reading order: header,
/// summary, action items, timeline notes, written notes, transcript.
pub fn meeting_markdown(meeting: &Meeting) -> String {
    let title = if meeting.title.trim().is_empty() {
        "Untitled meeting"
    } else {
        meeting.title.trim()
    };
    let mut out = String::new();
    out.push_str(&format!("# {title}\n\n"));
    out.push_str(&format!("- **When:** {}", meeting.started_utc.to_rfc3339()));
    if let Some(end) = meeting.ended_utc {
        out.push_str(&format!(" → {}", end.to_rfc3339()));
    }
    out.push('\n');
    if !meeting.calendar_attendees.is_empty() {
        out.push_str(&format!(
            "- **Attendees:** {}\n",
            meeting.calendar_attendees.join(", ")
        ));
    }
    if !meeting.tags.is_empty() {
        out.push_str(&format!("- **Tags:** {}\n", meeting.tags.join(", ")));
    }
    out.push('\n');

    if let Some(summary) = meeting.summary.as_deref().filter(|s| !s.trim().is_empty()) {
        out.push_str("## Summary\n\n");
        out.push_str(summary.trim());
        out.push_str("\n\n");
    }

    if !meeting.action_items.is_empty() {
        out.push_str("## Action Items\n\n");
        for item in &meeting.action_items {
            out.push_str(&format!("- [ ] {}\n", item.trim()));
        }
        out.push('\n');
    }

    if !meeting.timestamped_notes.is_empty() {
        let mut notes: Vec<_> = meeting.timestamped_notes.iter().collect();
        notes.sort_by(|a, b| a.start_seconds.total_cmp(&b.start_seconds));
        out.push_str("## Notes\n\n");
        for note in notes {
            out.push_str(&format!(
                "- `{}` {}\n",
                timestamp(note.start_seconds),
                note.text.trim()
            ));
        }
        out.push('\n');
    }

    if let Some(notes) = meeting.notes.as_deref().filter(|s| !s.trim().is_empty()) {
        out.push_str("## Written Notes\n\n");
        out.push_str(notes.trim());
        out.push_str("\n\n");
    }

    if !meeting.transcript.is_empty() {
        let mut lines: Vec<_> = meeting.transcript.0.iter().collect();
        lines.sort_by(|a, b| a.start_seconds.total_cmp(&b.start_seconds));
        out.push_str("## Transcript\n\n");
        for line in lines {
            out.push_str(&format!(
                "**{}** `{}`\n\n{}\n\n",
                line.speaker.trim(),
                timestamp(line.start_seconds),
                line.text.trim()
            ));
        }
    }

    out.trim_end().to_string() + "\n"
}

/// The Markdown text of one saved meeting (the UI copies it).
#[tauri::command]
pub fn export_meeting_markdown(state: State<ShellStore>, id: String) -> Result<String, String> {
    let uuid = Uuid::parse_str(id.trim()).map_err(|_| "Meeting id must be a GUID.".to_string())?;
    let meeting = state.store.load(uuid).map_err(|error| error.to_string())?;
    Ok(meeting_markdown(&meeting))
}

#[cfg(test)]
mod tests {
    use super::*;
    use biscotti_core::models::{TimestampedNote, TranscriptSegment};

    #[test]
    fn timestamps_are_hours_minutes_seconds() {
        assert_eq!(timestamp(0.0), "0:00:00");
        assert_eq!(timestamp(65.9), "0:01:05");
        assert_eq!(timestamp(3_723.0), "1:02:03");
    }

    #[test]
    fn empty_sections_are_omitted_and_content_is_ordered() {
        let mut meeting = Meeting::new("  Planning  ");
        meeting.summary = Some("Decided the port.  ".into());
        meeting.action_items = vec!["Diego: ship".into()];
        meeting.timestamped_notes = vec![
            TimestampedNote {
                text: "later".into(),
                start_seconds: 90.0,
            },
            TimestampedNote {
                text: "early".into(),
                start_seconds: 5.0,
            },
        ];
        meeting.transcript.push(TranscriptSegment {
            speaker: "Maya".into(),
            text: " Hello there. ".into(),
            start_seconds: 12.0,
            end_seconds: 14.0,
            ..TranscriptSegment::default()
        });
        let markdown = meeting_markdown(&meeting);
        assert!(markdown.starts_with("# Planning\n"));
        assert!(markdown.contains("## Summary\n\nDecided the port."));
        assert!(markdown.contains("- [ ] Diego: ship"));
        assert!(markdown.contains("- `0:00:05` early"));
        assert!(markdown.contains("**Maya** `0:00:12`\n\nHello there."));
        assert!(!markdown.contains("## Written Notes"));
        assert!(!markdown.contains("Attendees"));
        let early = markdown.find("early").unwrap();
        let later = markdown.find("later").unwrap();
        assert!(early < later);
    }

    #[test]
    fn an_empty_meeting_is_still_a_valid_document() {
        let meeting = Meeting::new("");
        let markdown = meeting_markdown(&meeting);
        assert!(markdown.starts_with("# Untitled meeting\n"));
        assert!(markdown.contains("**When:**"));
        assert!(markdown.ends_with('\n'));
    }

    #[test]
    fn written_notes_and_attendees_appear_when_present() {
        let mut meeting = Meeting::new("Sync");
        meeting.notes = Some("Remember the budget.".into());
        meeting.calendar_attendees = vec!["Maya Chen".into()];
        meeting.tags = vec!["client".into()];
        let markdown = meeting_markdown(&meeting);
        assert!(markdown.contains("- **Attendees:** Maya Chen"));
        assert!(markdown.contains("- **Tags:** client"));
        assert!(markdown.contains("## Written Notes\n\nRemember the budget."));
    }
}
