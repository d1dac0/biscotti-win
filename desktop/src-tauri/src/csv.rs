//! CSV v1 transfer: the same columns as the .NET app so old exports import.

use std::collections::HashSet;

use biscotti_core::models::{Meeting, TimestampedNote, Transcript, TranscriptSegment};
use biscotti_core::Store;
use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use tauri::State;
use uuid::Uuid;

use crate::commands::ShellStore;

/// The v1 header, exactly as the .NET app writes it.
pub const CSV_COLUMNS: [&str; 11] = [
    "Version",
    "Id",
    "StartedUtc",
    "EndedUtc",
    "Title",
    "Summary",
    "Notes",
    "CalendarAttendees",
    "ActionItems",
    "Transcript",
    "TimestampedNotes",
];
/// Maximum CSV size accepted for import.
pub const MAX_CSV_BYTES: usize = 32 * 1024 * 1024;
/// Maximum meetings accepted from one CSV.
pub const MAX_CSV_MEETINGS: usize = 10_000;

/// A note in the v1 CSV shape (PascalCase, like the .NET serializer).
#[derive(Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "PascalCase")]
struct TransferNote {
    #[serde(alias = "text")]
    text: String,
    #[serde(alias = "startSeconds")]
    start_seconds: f64,
}

/// What an import would do.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ImportPreviewDto {
    pub ready: usize,
    pub duplicates: usize,
    pub invalid_rows: Vec<String>,
    pub meetings: Vec<ImportRowDto>,
}

/// One meeting in the preview.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ImportRowDto {
    pub id: String,
    pub title: String,
    pub started_utc: String,
}

/// The result of an applied import.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ImportResultDto {
    pub imported: usize,
    pub duplicates: usize,
}

fn iso(moment: DateTime<Utc>) -> String {
    moment.to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn quote(cell: &str) -> String {
    format!("\"{}\"", cell.replace('"', "\"\""))
}

fn write_row(output: &mut String, cells: &[String]) {
    output.push_str(
        &cells
            .iter()
            .map(|cell| quote(cell))
            .collect::<Vec<_>>()
            .join(","),
    );
    output.push_str("\r\n");
}

/// Renders meetings as CSV v1 (a header row plus one row per meeting).
pub fn render_csv(meetings: &[Meeting]) -> String {
    let mut output = String::new();
    write_row(
        &mut output,
        &CSV_COLUMNS
            .iter()
            .map(|c| c.to_string())
            .collect::<Vec<_>>(),
    );
    for meeting in meetings {
        let notes: Vec<TransferNote> = meeting
            .timestamped_notes
            .iter()
            .map(|note| TransferNote {
                text: note.text.clone(),
                start_seconds: note.start_seconds,
            })
            .collect();
        let cells = vec![
            "1".to_string(),
            meeting.id.to_string(),
            iso(meeting.started_utc),
            meeting.ended_utc.map(iso).unwrap_or_default(),
            meeting.title.clone(),
            meeting.summary.clone().unwrap_or_default(),
            meeting.notes.clone().unwrap_or_default(),
            serde_json::to_string(&meeting.calendar_attendees).unwrap_or_else(|_| "[]".into()),
            serde_json::to_string(&meeting.action_items).unwrap_or_else(|_| "[]".into()),
            serde_json::to_string(&meeting.transcript.0).unwrap_or_else(|_| "[]".into()),
            serde_json::to_string(&notes).unwrap_or_else(|_| "[]".into()),
        ];
        write_row(&mut output, &cells);
    }
    output
}

/// Splits CSV text into rows of cells, keeping quoted content verbatim.
fn read_rows(csv: &str) -> Result<Vec<Vec<String>>, String> {
    let chars: Vec<char> = csv.chars().collect();
    let mut rows = Vec::new();
    let mut cells: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut closed_quote = false;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if quoted {
            if c != '"' {
                field.push(c);
            } else if chars.get(i + 1) == Some(&'"') {
                field.push('"');
                i += 1;
            } else {
                quoted = false;
                closed_quote = true;
            }
            i += 1;
            continue;
        }
        if c == ',' || c == '\r' || c == '\n' {
            cells.push(std::mem::take(&mut field));
            closed_quote = false;
            if c == ',' {
                i += 1;
                continue;
            }
            if c == '\r' && chars.get(i + 1) == Some(&'\n') {
                i += 1;
            }
            rows.push(std::mem::take(&mut cells));
            i += 1;
        } else if c == '"' && field.is_empty() && !closed_quote {
            quoted = true;
            i += 1;
        } else if c == '"' || closed_quote {
            return Err("Malformed CSV quoting. No meetings were imported.".to_string());
        } else {
            field.push(c);
            i += 1;
        }
    }
    if quoted {
        return Err("Unclosed CSV quote. No meetings were imported.".to_string());
    }
    if !field.is_empty() || closed_quote || !cells.is_empty() {
        cells.push(field);
        rows.push(cells);
    }
    Ok(rows)
}

fn parse_utc(value: &str) -> Result<DateTime<Utc>, String> {
    DateTime::parse_from_rfc3339(value.trim())
        .map(|time| time.with_timezone(&Utc))
        .map_err(|_| "invalid date".to_string())
}

fn parse_json<T: serde::de::DeserializeOwned>(value: &str) -> Result<T, String> {
    serde_json::from_str(value).map_err(|_| "invalid timeline JSON".to_string())
}

fn valid_seconds(value: f64) -> bool {
    value.is_finite() && value >= 0.0
}

/// Parses a meeting row.
fn parse_meeting(cells: &[String]) -> Result<Meeting, String> {
    if cells.len() != CSV_COLUMNS.len() || cells[0] != "1" {
        return Err("wrong row".to_string());
    }
    let id = Uuid::parse_str(cells[1].trim()).map_err(|_| "invalid id".to_string())?;
    if id.is_nil() {
        return Err("invalid id".to_string());
    }
    let started = parse_utc(&cells[2])?;
    let ended = if cells[3].trim().is_empty() {
        None
    } else {
        Some(parse_utc(&cells[3])?)
    };
    if ended.is_some_and(|end| end < started) || cells[4].trim().is_empty() {
        return Err("invalid header fields".to_string());
    }
    let attendees: Vec<String> = parse_json(&cells[7])?;
    let actions: Vec<String> = parse_json(&cells[8])?;
    let transcript: Vec<TranscriptSegment> = parse_json(&cells[9])?;
    let notes: Vec<TransferNote> = parse_json(&cells[10])?;
    if transcript.iter().any(|line| {
        !valid_seconds(line.start_seconds)
            || !valid_seconds(line.end_seconds)
            || (line.end_seconds != 0.0 && line.end_seconds < line.start_seconds)
    }) || notes
        .iter()
        .any(|note| note.text.is_empty() || !valid_seconds(note.start_seconds))
    {
        return Err("invalid timeline".to_string());
    }

    let mut meeting = Meeting::new(cells[4].clone());
    meeting.id = id;
    meeting.started_utc = started;
    meeting.ended_utc = ended;
    meeting.title = cells[4].clone();
    meeting.summary = Some(cells[5].clone()).filter(|s| !s.is_empty());
    meeting.notes = Some(cells[6].clone()).filter(|s| !s.is_empty());
    meeting.calendar_attendees = attendees;
    meeting.action_items = actions;
    meeting.transcript = Transcript(transcript);
    meeting.timestamped_notes = notes
        .into_iter()
        .map(|note| TimestampedNote {
            text: note.text,
            start_seconds: note.start_seconds,
        })
        .collect();
    Ok(meeting)
}

/// Parses CSV v1, returning ready meetings, duplicate count and row errors.
pub fn parse_csv(
    csv: &str,
    existing: &[Uuid],
) -> Result<(Vec<Meeting>, usize, Vec<String>), String> {
    if csv.len() > MAX_CSV_BYTES {
        return Err("CSV exceeds the 32 MiB import limit.".to_string());
    }
    let csv = csv.trim_start_matches('\u{feff}');
    let rows = read_rows(csv)?;
    let mut rows = rows.into_iter();
    let header = rows.next().ok_or_else(|| "The CSV is empty.".to_string())?;
    if header != CSV_COLUMNS {
        return Err("Use a Biscotti Windows CSV v1 file. The header does not match; see docs/local-meeting-transfer.md.".to_string());
    }
    let mut seen: HashSet<Uuid> = existing.iter().copied().collect();
    let mut meetings = Vec::new();
    let mut duplicates = 0usize;
    let mut errors = Vec::new();
    for (index, row) in rows.enumerate() {
        let row_number = index + 2;
        if row_number > MAX_CSV_MEETINGS + 1 {
            return Err("CSV exceeds the 10,000 meeting limit.".to_string());
        }
        match parse_meeting(&row) {
            Ok(meeting) => {
                if seen.insert(meeting.id) {
                    meetings.push(meeting);
                } else {
                    duplicates += 1;
                }
            }
            // Never echo private row content in diagnostics.
            Err(_) => errors.push(format!(
                "Row {row_number}: invalid fields, dates or timeline. Check the CSV format."
            )),
        }
    }
    Ok((meetings, duplicates, errors))
}

/// All saved meetings as CSV v1 (the UI copies it).
#[tauri::command]
pub fn export_meetings_csv(state: State<ShellStore>) -> Result<String, String> {
    let list = state.store.list().map_err(|error| error.to_string())?;
    Ok(render_csv(&list.meetings))
}

fn existing_ids(store: &Store) -> Result<Vec<Uuid>, String> {
    Ok(store
        .list()
        .map_err(|error| error.to_string())?
        .meetings
        .iter()
        .map(|meeting| meeting.id)
        .collect())
}

/// What importing this CSV would do (nothing is written).
#[tauri::command]
pub fn preview_meetings_csv(
    state: State<ShellStore>,
    csv: String,
) -> Result<ImportPreviewDto, String> {
    let existing = existing_ids(&state.store)?;
    let (meetings, duplicates, invalid_rows) = parse_csv(&csv, &existing)?;
    Ok(ImportPreviewDto {
        ready: meetings.len(),
        duplicates,
        invalid_rows,
        meetings: meetings
            .iter()
            .map(|meeting| ImportRowDto {
                id: meeting.id.to_string(),
                title: meeting.title.clone(),
                started_utc: iso(meeting.started_utc),
            })
            .collect(),
    })
}

/// Imports the valid, non-duplicate meetings from a CSV.
#[tauri::command]
pub fn import_meetings_csv(
    state: State<ShellStore>,
    csv: String,
) -> Result<ImportResultDto, String> {
    let existing = existing_ids(&state.store)?;
    let (meetings, duplicates, _) = parse_csv(&csv, &existing)?;
    let mut imported = 0;
    for meeting in &meetings {
        state
            .store
            .create(meeting)
            .map_err(|error| error.to_string())?;
        imported += 1;
    }
    Ok(ImportResultDto {
        imported,
        duplicates,
    })
}
#[cfg(test)]
mod csv_tests {
    use super::*;
    use biscotti_core::models::TranscriptSegment;

    fn sample() -> Meeting {
        let mut meeting = Meeting::new("Planning, part 2");
        meeting.summary = Some("We planned.".into());
        meeting.notes = Some("Quote: \"ship it\"".into());
        meeting.calendar_attendees = vec!["Maya Chen".into()];
        meeting.action_items = vec!["Diego: port".into()];
        meeting.transcript.push(TranscriptSegment {
            speaker: "You".into(),
            text: "Hello, world".into(),
            start_seconds: 1.5,
            end_seconds: 3.0,
            ..TranscriptSegment::default()
        });
        meeting.timestamped_notes.push(TimestampedNote {
            text: "important".into(),
            start_seconds: 2.0,
        });
        meeting
    }

    #[test]
    fn a_meeting_round_trips() {
        let meeting = sample();
        let csv = render_csv(std::slice::from_ref(&meeting));
        assert!(csv.starts_with("\"Version\",\"Id\",\"StartedUtc\""));
        assert!(csv.contains("\"Planning, part 2\""));
        let (parsed, duplicates, errors) = parse_csv(&csv, &[]).unwrap();
        assert_eq!(duplicates, 0);
        assert!(errors.is_empty());
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].id, meeting.id);
        assert_eq!(parsed[0].title, meeting.title);
        assert_eq!(parsed[0].notes, meeting.notes);
        assert_eq!(parsed[0].transcript.0[0].text, "Hello, world");
        assert_eq!(parsed[0].timestamped_notes[0].text, "important");
    }

    #[test]
    fn existing_and_repeated_ids_are_duplicates() {
        let meeting = sample();
        let csv = render_csv(&[meeting.clone(), meeting.clone()]);
        let (parsed, duplicates, _) = parse_csv(&csv, &[meeting.id]).unwrap();
        assert!(parsed.is_empty());
        assert_eq!(duplicates, 2);
    }

    #[test]
    fn a_bad_header_is_rejected() {
        let csv = "\"Version\",\"Id\"\r\n\"1\",\"x\"\r\n";
        assert!(parse_csv(csv, &[]).unwrap_err().contains("header"));
    }

    #[test]
    fn bad_rows_are_reported_without_stopping_the_import() {
        let meeting = sample();
        let good = render_csv(std::slice::from_ref(&meeting));
        let bad = "\"1\",\"not-a-guid\",\"\",\"\",\"\",\"\",\"\",\"[]\",\"[]\",\"[]\",\"[]\"\r\n";
        let header = good.lines().next().unwrap().to_string() + "\r\n";
        let csv = header + bad + &good.lines().skip(1).collect::<Vec<_>>().join("\r\n");
        let (parsed, _, errors) = parse_csv(&csv, &[]).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(errors.len(), 1);
        assert!(errors[0].starts_with("Row 2:"));
        assert!(!errors[0].contains("not-a-guid"));
    }

    #[test]
    fn malformed_quoting_is_rejected() {
        assert!(parse_csv("\"Version\"\r\n\"unclosed\r\n", &[]).is_err());
    }

    #[test]
    fn unicode_and_blank_lines_survive() {
        let mut meeting = Meeting::new("Réunion");
        meeting.notes = Some("Line one\r\n\r\nLine three".into());
        let csv = render_csv(std::slice::from_ref(&meeting));
        let (parsed, _, errors) = parse_csv(&csv, &[]).unwrap();
        assert!(errors.is_empty());
        assert_eq!(parsed[0].title, "Réunion");
        assert_eq!(
            parsed[0].notes.as_deref(),
            Some("Line one\r\n\r\nLine three")
        );
    }
}
