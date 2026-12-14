//! The meeting, transcript, tag and settings shapes shared with the UI.
//!
//! Serialized field names match the PascalCase JSON that the .NET app writes
//! today, so existing `meeting.json` files load unchanged. Every field also
//! accepts its camelCase spelling on the way in, which keeps newer callers
//! (and hand-edited files) working.

use std::fmt;
use std::ops::{Deref, DerefMut};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Longest tag, in characters, that [`Tag::parse`] keeps.
pub const MAX_TAG_LENGTH: usize = 40;

/// Most tags a single meeting may carry.
pub const MAX_TAGS_PER_MEETING: usize = 20;

/// Where a meeting sits in the record → transcribe → summarize pipeline.
///
/// Persisted as the integer the .NET app uses (`0`..=`7`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
pub enum MeetingProcessingStatus {
    /// Transcript and summary are both settled.
    #[default]
    Complete,
    /// Audio is still being captured.
    Recording,
    /// Audio is being transcribed.
    Transcribing,
    /// Transcription failed; saved audio can be retried.
    TranscriptionFailed,
    /// Audio was recovered but has not been transcribed yet.
    TranscriptionPending,
    /// A transcript exists and a summary has not been requested yet.
    SummaryPending,
    /// A local model is writing the summary.
    Summarizing,
    /// Summarization failed; the transcript is still saved.
    SummaryFailed,
}

impl MeetingProcessingStatus {
    /// Every status, in persistence order.
    pub const ALL: [Self; 8] = [
        Self::Complete,
        Self::Recording,
        Self::Transcribing,
        Self::TranscriptionFailed,
        Self::TranscriptionPending,
        Self::SummaryPending,
        Self::Summarizing,
        Self::SummaryFailed,
    ];

    /// Short stable identifier for logs and IPC.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Complete => "complete",
            Self::Recording => "recording",
            Self::Transcribing => "transcribing",
            Self::TranscriptionFailed => "transcriptionFailed",
            Self::TranscriptionPending => "transcriptionPending",
            Self::SummaryPending => "summaryPending",
            Self::Summarizing => "summarizing",
            Self::SummaryFailed => "summaryFailed",
        }
    }

    /// True when the meeting still needs the user's attention.
    pub fn needs_attention(self) -> bool {
        matches!(
            self,
            Self::Recording
                | Self::Transcribing
                | Self::TranscriptionFailed
                | Self::TranscriptionPending
                | Self::Summarizing
                | Self::SummaryPending
                | Self::SummaryFailed
        )
    }
}

impl TryFrom<u8> for MeetingProcessingStatus {
    type Error = String;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        Self::ALL
            .get(usize::from(value))
            .copied()
            .ok_or_else(|| format!("unknown meeting processing status {value}"))
    }
}

impl From<MeetingProcessingStatus> for u8 {
    fn from(status: MeetingProcessingStatus) -> Self {
        match status {
            MeetingProcessingStatus::Complete => 0,
            MeetingProcessingStatus::Recording => 1,
            MeetingProcessingStatus::Transcribing => 2,
            MeetingProcessingStatus::TranscriptionFailed => 3,
            MeetingProcessingStatus::TranscriptionPending => 4,
            MeetingProcessingStatus::SummaryPending => 5,
            MeetingProcessingStatus::Summarizing => 6,
            MeetingProcessingStatus::SummaryFailed => 7,
        }
    }
}

/// What the capture engine is doing right now.
///
/// This is a live, in-memory value: it is never written to `meeting.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CaptureStatus {
    /// Nothing is recording.
    #[default]
    Idle,
    /// Devices are being checked and files created.
    Starting,
    /// Microphone and system audio are being captured.
    Recording,
    /// A saved recording is being transcribed.
    Transcribing,
    /// A local model is writing a summary.
    Summarizing,
}

impl CaptureStatus {
    /// True while the engine holds the microphone or is busy with a meeting.
    pub fn is_busy(self) -> bool {
        !matches!(self, Self::Idle)
    }
}

/// One speaker turn in a transcript.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct TranscriptSegment {
    /// Stable speaker identity used for renaming; `None` when unknown.
    #[serde(default, alias = "speakerKey", skip_serializing_if = "Option::is_none")]
    pub speaker_key: Option<String>,
    /// Display label such as `You` or `Speaker 2`.
    #[serde(default, alias = "speaker")]
    pub speaker: String,
    /// Spoken text for this turn.
    #[serde(default, alias = "text")]
    pub text: String,
    /// Start offset from the beginning of the recording, in seconds.
    #[serde(default, alias = "startSeconds")]
    pub start_seconds: f64,
    /// End offset from the beginning of the recording, in seconds.
    #[serde(default, alias = "endSeconds")]
    pub end_seconds: f64,
}

/// The ordered speaker turns of one meeting.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Transcript(pub Vec<TranscriptSegment>);

impl Transcript {
    /// An empty transcript.
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of speaker turns.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// True when no turn has been recorded.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Appends one turn.
    pub fn push(&mut self, segment: TranscriptSegment) {
        self.0.push(segment);
    }

    /// Every turn's text, one line each, in recording order.
    pub fn plain_text(&self) -> String {
        self.0
            .iter()
            .map(|segment| segment.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Total spoken seconds, taken from the last turn that reports an end.
    pub fn duration_seconds(&self) -> f64 {
        self.0
            .iter()
            .map(|segment| segment.end_seconds.max(segment.start_seconds))
            .fold(0.0, f64::max)
    }
}

impl Deref for Transcript {
    type Target = [TranscriptSegment];

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for Transcript {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl From<Vec<TranscriptSegment>> for Transcript {
    fn from(segments: Vec<TranscriptSegment>) -> Self {
        Self(segments)
    }
}

impl FromIterator<TranscriptSegment> for Transcript {
    fn from_iter<I: IntoIterator<Item = TranscriptSegment>>(iter: I) -> Self {
        Self(iter.into_iter().collect())
    }
}

impl IntoIterator for Transcript {
    type Item = TranscriptSegment;
    type IntoIter = std::vec::IntoIter<TranscriptSegment>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

impl<'a> IntoIterator for &'a Transcript {
    type Item = &'a TranscriptSegment;
    type IntoIter = std::slice::Iter<'a, TranscriptSegment>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

/// A note the user typed while recording, anchored to the audio timeline.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct TimestampedNote {
    /// Note text as typed.
    #[serde(default, alias = "text")]
    pub text: String,
    /// Offset from the beginning of the recording, in seconds.
    #[serde(default, alias = "startSeconds")]
    pub start_seconds: f64,
}

/// The summary block of a meeting: prose plus extracted action items.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeetingSummary {
    /// Summary prose; empty when no summary was produced.
    pub text: String,
    /// Action items extracted from the transcript.
    pub action_items: Vec<String>,
}

impl MeetingSummary {
    /// True when the local model produced nothing usable.
    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty() && self.action_items.is_empty()
    }
}

/// The source language passed to local speech recognition, not the summary.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SpokenLanguage {
    /// Let Whisper detect the language.
    #[default]
    #[serde(rename = "auto")]
    Auto,
    /// Recognize English speech.
    #[serde(rename = "en")]
    English,
    /// Recognize Spanish speech.
    #[serde(rename = "es")]
    Spanish,
}

impl SpokenLanguage {
    /// Whisper language code, or None for detection.
    pub fn whisper_code(self) -> Option<&'static str> {
        match self {
            Self::Auto => None,
            Self::English => Some("en"),
            Self::Spanish => Some("es"),
        }
    }
}

/// One meeting: metadata, tags, summary and transcript.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Meeting {
    /// Stable identifier; also the folder name under the meetings root.
    #[serde(default = "Uuid::new_v4", alias = "id")]
    pub id: Uuid,
    /// When capture started, in UTC.
    #[serde(default = "unix_epoch", alias = "startedUtc")]
    pub started_utc: DateTime<Utc>,
    /// When capture stopped; `None` while recording or if it never stopped.
    #[serde(default, alias = "endedUtc")]
    pub ended_utc: Option<DateTime<Utc>>,
    /// Pipeline position.
    #[serde(default, alias = "processingStatus")]
    pub processing_status: MeetingProcessingStatus,
    /// Language captured at recording or import; absent on legacy meetings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spoken_language: Option<SpokenLanguage>,
    /// User-facing title; may be empty until the summarizer suggests one.
    #[serde(default, alias = "title")]
    pub title: String,
    /// Free-form notes the user typed outside the timeline.
    #[serde(default, alias = "notes")]
    pub notes: Option<String>,
    /// Local-model summary prose.
    #[serde(default, alias = "summary")]
    pub summary: Option<String>,
    /// Short organizing labels.
    #[serde(default, alias = "tags")]
    pub tags: Vec<String>,
    /// Names from the linked calendar event, used to label speakers.
    #[serde(default, alias = "calendarAttendees")]
    pub calendar_attendees: Vec<String>,
    /// Follow-ups extracted by the summarizer.
    #[serde(default, alias = "actionItems")]
    pub action_items: Vec<String>,
    /// Notes anchored to the audio timeline.
    #[serde(default, alias = "timestampedNotes")]
    pub timestamped_notes: Vec<TimestampedNote>,
    /// Speaker turns in recording order.
    #[serde(default, alias = "transcript")]
    pub transcript: Transcript,
}

impl Meeting {
    /// A fresh meeting titled `title`, started now.
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            id: Uuid::new_v4(),
            started_utc: Utc::now(),
            ended_utc: None,
            processing_status: MeetingProcessingStatus::Complete,
            spoken_language: None,
            title: title.into(),
            notes: None,
            summary: None,
            tags: Vec::new(),
            calendar_attendees: Vec::new(),
            action_items: Vec::new(),
            timestamped_notes: Vec::new(),
            transcript: Transcript::new(),
        }
    }

    /// The summary block this meeting carries.
    pub fn summary_view(&self) -> MeetingSummary {
        MeetingSummary {
            text: self.summary.clone().unwrap_or_default(),
            action_items: self.action_items.clone(),
        }
    }

    /// True when this meeting carries `tag`, ignoring case.
    pub fn has_tag(&self, tag: &str) -> bool {
        self.tags.iter().any(|existing| same_tag(existing, tag))
    }

    /// Adds a normalized tag unless it is blank, already present (ignoring
    /// case) or the meeting is at [`MAX_TAGS_PER_MEETING`].
    ///
    /// Returns `true` when the tag was added.
    pub fn add_tag(&mut self, tag: &str) -> bool {
        let Some(tag) = Tag::parse(tag) else {
            return false;
        };
        if self.tags.len() >= MAX_TAGS_PER_MEETING || self.has_tag(tag.as_str()) {
            return false;
        }
        self.tags.push(tag.as_str().to_owned());
        true
    }

    /// Removes `tag` ignoring case. Returns `true` when it was present.
    pub fn remove_tag(&mut self, tag: &str) -> bool {
        let Some(index) = self
            .tags
            .iter()
            .position(|existing| same_tag(existing, tag))
        else {
            return false;
        };
        self.tags.remove(index);
        true
    }

    /// Renames `from` to `to`, keeping the tag's position. A rename onto a tag
    /// the meeting already carries merges the two.
    ///
    /// Returns `true` when the meeting carried `from`.
    pub fn rename_tag(&mut self, from: &str, to: &str) -> bool {
        let Some(target) = Tag::parse(to) else {
            return false;
        };
        let Some(index) = self
            .tags
            .iter()
            .position(|existing| same_tag(existing, from))
        else {
            return false;
        };
        self.tags.remove(index);
        if !self.has_tag(target.as_str()) {
            let at = index.min(self.tags.len());
            self.tags.insert(at, target.as_str().to_owned());
        }
        true
    }
}

/// A normalized tag: collapsed whitespace, at most [`MAX_TAG_LENGTH`] chars.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Tag(String);

impl Tag {
    /// Normalizes `raw`, or returns `None` when nothing usable is left.
    pub fn parse(raw: &str) -> Option<Self> {
        let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
        if collapsed.is_empty() {
            return None;
        }
        let truncated: String = collapsed.chars().take(MAX_TAG_LENGTH).collect();
        let trimmed = truncated.trim_end();
        if trimmed.is_empty() {
            None
        } else {
            Some(Self(trimmed.to_owned()))
        }
    }

    /// The normalized text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Tag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A tag plus how many meetings carry it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TagSummary {
    /// Tag text, spelled the way it was first seen.
    pub tag: String,
    /// Number of meetings carrying the tag.
    pub count: usize,
}

impl TagSummary {
    /// Distinct tags across `meetings`, most used first, then alphabetical.
    pub fn summarize<'a>(meetings: impl IntoIterator<Item = &'a Meeting>) -> Vec<Self> {
        let mut seen: Vec<(String, usize)> = Vec::new();
        for meeting in meetings {
            for tag in &meeting.tags {
                match seen
                    .iter_mut()
                    .find(|(existing, _)| same_tag(existing, tag))
                {
                    Some((_, count)) => *count += 1,
                    None => seen.push((tag.clone(), 1)),
                }
            }
        }
        let mut summaries: Vec<Self> = seen
            .into_iter()
            .map(|(tag, count)| Self { tag, count })
            .collect();
        summaries.sort_by(|a, b| {
            b.count
                .cmp(&a.count)
                .then_with(|| a.tag.to_lowercase().cmp(&b.tag.to_lowercase()))
        });
        summaries
    }
}

/// User preferences, stored next to the meetings as `settings.json`.
///
/// Defaults mirror the .NET app so an absent or partial file behaves the same.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct AppSettings {
    /// Stop recording automatically after sustained system-audio silence.
    pub auto_stop_enabled: bool,
    /// Catalog IDs whose automatic meeting offers are hidden.
    pub ignored_meeting_apps: Vec<String>,
    /// Remember named speakers locally between meetings (opt-in).
    pub speaker_memory_enabled: bool,
    /// Chosen microphone, by device index.
    pub mic_device_index: Option<i32>,
    /// Chosen microphone, by friendly name.
    pub mic_device_name: Option<String>,
    /// Chosen microphone, by endpoint id.
    pub mic_device_endpoint_id: Option<String>,
    /// Chosen speaker (loopback) device id.
    pub speaker_device_id: Option<String>,
    /// Whisper model id; `large-v3-turbo` by default.
    pub whisper_model_id: Option<String>,
    /// Spoken language of new recordings and imported audio.
    pub spoken_language: SpokenLanguage,
    /// Ollama model used for summaries.
    pub ollama_model: Option<String>,
    /// Summary length preference: `brief`, `standard` or `detailed`.
    pub summary_length: String,
    /// Extra guidance passed to the summarizer.
    pub summary_guidance: Option<String>,
    /// Names and terms that guide Whisper recognition.
    pub local_vocabulary: Option<String>,
    /// `cpu` or `gpu`; `None` until the first run picks one.
    pub whisper_runtime: Option<String>,
    /// Global start/stop shortcut, such as `Ctrl+Alt+R`.
    pub recording_hotkey: Option<String>,
    /// Local iCalendar export the app may read.
    pub calendar_file_path: Option<String>,
    /// Read meetings from Outlook's local calendar.
    pub use_outlook_calendar: bool,
    /// Calendar ids to show; `None` means all, an empty list means none.
    pub enabled_calendar_ids: Option<Vec<String>>,
    /// When to notify about upcoming events: `all`, `some` or `none`.
    pub calendar_notification_mode: String,
    /// Show a local notification near an event's start.
    pub calendar_start_notifications: bool,
    /// Offer upcoming events and recent meetings from the tray menu.
    pub calendar_tray_navigation: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            auto_stop_enabled: true,
            ignored_meeting_apps: Vec::new(),
            speaker_memory_enabled: false,
            mic_device_index: None,
            mic_device_name: None,
            mic_device_endpoint_id: None,
            speaker_device_id: None,
            whisper_model_id: Some("large-v3-turbo".to_owned()),
            spoken_language: SpokenLanguage::Auto,
            ollama_model: Some("gemma3:4b".to_owned()),
            summary_length: "standard".to_owned(),
            summary_guidance: None,
            local_vocabulary: None,
            whisper_runtime: None,
            recording_hotkey: Some("Ctrl+Alt+R".to_owned()),
            calendar_file_path: None,
            use_outlook_calendar: false,
            enabled_calendar_ids: None,
            calendar_notification_mode: "all".to_owned(),
            calendar_start_notifications: false,
            calendar_tray_navigation: true,
        }
    }
}

/// Case-insensitive tag comparison.
fn same_tag(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// Fallback for a meeting that predates `StartedUtc` being written.
fn unix_epoch() -> DateTime<Utc> {
    DateTime::UNIX_EPOCH
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tag_normalization_collapses_and_truncates() {
        assert_eq!(
            Tag::parse("  client   work ").unwrap().as_str(),
            "client work"
        );
        assert!(Tag::parse("   ").is_none());
        let long = "x".repeat(MAX_TAG_LENGTH + 10);
        assert_eq!(
            Tag::parse(&long).unwrap().as_str().chars().count(),
            MAX_TAG_LENGTH
        );
    }

    #[test]
    fn add_tag_is_case_insensitive_and_capped() {
        let mut meeting = Meeting::new("Standup");
        assert!(meeting.add_tag("Client"));
        assert!(!meeting.add_tag("client"));
        for index in 0..(MAX_TAGS_PER_MEETING * 2) {
            meeting.add_tag(&format!("tag {index}"));
        }
        assert_eq!(meeting.tags.len(), MAX_TAGS_PER_MEETING);
    }

    #[test]
    fn rename_tag_merges_into_existing() {
        let mut meeting = Meeting::new("Standup");
        meeting.add_tag("client");
        meeting.add_tag("work");
        assert!(meeting.rename_tag("CLIENT", "work"));
        assert_eq!(meeting.tags, vec!["work".to_owned()]);
    }

    #[test]
    fn tag_summary_counts_and_sorts() {
        let mut a = Meeting::new("A");
        a.add_tag("client");
        a.add_tag("work");
        let mut b = Meeting::new("B");
        b.add_tag("Client");
        let summaries = TagSummary::summarize([&a, &b]);
        assert_eq!(
            summaries[0],
            TagSummary {
                tag: "client".into(),
                count: 2
            }
        );
        assert_eq!(summaries[1].tag, "work");
    }

    #[test]
    fn processing_status_round_trips_through_u8() {
        for status in MeetingProcessingStatus::ALL {
            let value = u8::from(status);
            assert_eq!(MeetingProcessingStatus::try_from(value), Ok(status));
        }
        assert!(MeetingProcessingStatus::try_from(9).is_err());
    }
}
