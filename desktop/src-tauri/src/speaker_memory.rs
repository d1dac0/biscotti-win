//! Opt-in local speaker memory and the Speakers tab commands.
//!
//! Voice samples are acoustic feature vectors computed on this PC and written
//! to a DPAPI-protected file beside the meetings. Nothing leaves the machine.
//! Recognition only suggests a name: the user applies it explicitly.

use std::path::{Path, PathBuf};

use biscotti_core::models::{Meeting, TranscriptSegment};
use biscotti_core::{default_data_root, Store};
use biscotti_transcription::diarization::{
    feature_distance, AcousticEmbedder, SpeakerEmbedder,
};
use biscotti_transcription::wav::SAMPLE_RATE;
use serde::{Deserialize, Serialize};
use tauri::State;

use crate::commands::ShellStore;
use crate::transcription::read_pcm_i16;

/// File beside the meetings that holds remembered speakers.
pub const SPEAKERS_JSON: &str = "speakers.json";
/// Shortest segment that can be remembered or matched.
pub const MIN_ENROLL_SECONDS: f64 = 2.0;
/// Remembered vectors kept per meeting and person.
pub const MAX_VECTORS: usize = 5;
/// Distance at or below which a voice may be suggested.
pub const MATCH_DISTANCE: f32 = 0.6;
/// How much the runner-up must lose by for a suggestion.
pub const MATCH_MARGIN: f32 = 0.15;
/// Lines read per group when suggesting a name.
const SUGGEST_LINES: usize = 5;

/// One saved sample: the vectors from a single meeting.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoredSample {
    pub meeting_id: String,
    pub vectors: Vec<Vec<f32>>,
}

/// A named person and the voice samples the user chose to remember.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct StoredPerson {
    pub name: String,
    pub samples: Vec<StoredSample>,
}

/// The whole protected store.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct SpeakerStore {
    pub people: Vec<StoredPerson>,
}

impl SpeakerStore {
    /// Where the store lives: `%LOCALAPPDATA%\BiscottiWin\speakers.json`.
    pub fn path() -> Result<PathBuf, String> {
        default_data_root()
            .map(|root| root.join(SPEAKERS_JSON))
            .map_err(|error| error.to_string())
    }

    /// Reads and unlocks the store; a missing file is an empty store.
    pub fn load(path: &Path) -> Result<Self, String> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let envelope = std::fs::read(path)
            .map_err(|error| format!("Could not read remembered speakers: {error}"))?;
        let plaintext = biscotti_core::unprotect(&envelope)
            .map_err(|error| format!("Remembered speakers could not be unlocked: {error}"))?;
        serde_json::from_slice(&plaintext)
            .map_err(|error| format!("Remembered speakers are unreadable: {error}"))
    }

    /// Protects and writes the store atomically.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("Could not create the Biscotti folder: {error}"))?;
        }
        let json = serde_json::to_vec(self)
            .map_err(|error| format!("Remembered speakers could not be written: {error}"))?;
        biscotti_core::write_protected_atomic(path, &json)
            .map_err(|error| format!("Remembered speakers could not be written: {error}"))
    }

    /// Names in the order they were remembered.
    pub fn names(&self) -> Vec<String> {
        self.people
            .iter()
            .map(|person| person.name.clone())
            .collect()
    }

    /// Adds or replaces one meeting's vectors for a person.
    pub fn remember(&mut self, name: &str, meeting_id: &str, vectors: Vec<Vec<f32>>) {
        let name = name.trim();
        if name.is_empty() || vectors.is_empty() {
            return;
        }
        let vectors: Vec<Vec<f32>> = vectors.into_iter().take(MAX_VECTORS).collect();
        if !self
            .people
            .iter()
            .any(|person| person.name.eq_ignore_ascii_case(name))
        {
            self.people.push(StoredPerson {
                name: name.to_string(),
                samples: Vec::new(),
            });
        }
        let person = self
            .people
            .iter_mut()
            .find(|person| person.name.eq_ignore_ascii_case(name))
            .expect("just inserted");
        person.samples.retain(|sample| sample.meeting_id != meeting_id);
        person.samples.push(StoredSample {
            meeting_id: meeting_id.to_string(),
            vectors,
        });
    }

    /// Removes a person and every voice sample; returns whether it existed.
    pub fn forget(&mut self, name: &str) -> bool {
        let before = self.people.len();
        self.people
            .retain(|person| !person.name.eq_ignore_ascii_case(name.trim()));
        self.people.len() != before
    }

    /// Best matching person for a voice, only with clear evidence.
    ///
    /// The source meeting is excluded so a person is never matched against
    /// themselves from the same audio.
    pub fn suggest(&self, embedding: &[f32], exclude_meeting: &str) -> Option<String> {
        let mut scored: Vec<(&str, f32)> = self
            .people
            .iter()
            .filter_map(|person| {
                let best = person
                    .samples
                    .iter()
                    .filter(|sample| sample.meeting_id != exclude_meeting)
                    .flat_map(|sample| sample.vectors.iter())
                    .map(|vector| feature_distance(vector, embedding))
                    .fold(f32::INFINITY, f32::min);
                best.is_finite()
                    .then_some((person.name.as_str(), best))
            })
            .collect();
        scored.sort_by(|a, b| a.1.total_cmp(&b.1));
        let (name, distance) = *scored.first()?;
        if distance > MATCH_DISTANCE {
            return None;
        }
        if let Some((_, runner_up)) = scored.get(1) {
            if runner_up - distance < MATCH_MARGIN {
                return None;
            }
        }
        Some(name.to_string())
    }
}

/// Whether a transcript line belongs to the group identified by key/label.
pub fn in_group(line: &TranscriptSegment, key: Option<&str>, label: &str) -> bool {
    match (key, line.speaker_key.as_deref()) {
        (Some(group), Some(line_key)) => group == line_key,
        (None, None) => line.speaker == label,
        _ => false,
    }
}

/// Renames every line of one group; other groups keep their labels.
pub fn rename_group(
    transcript: &mut [TranscriptSegment],
    key: Option<&str>,
    label: &str,
    name: &str,
) {
    for line in transcript {
        if in_group(line, key, label) {
            line.speaker = name.to_string();
        }
    }
}

/// One speaker group in a meeting's transcript.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SpeakerRow {
    /// Stable key when diarization ran; `None` for legacy gap labels.
    pub key: Option<String>,
    /// Current display label.
    pub label: String,
    /// Number of transcript lines.
    pub lines: usize,
    /// Remembered person this group sounds like, if any.
    pub suggestion: Option<String>,
}

/// Groups transcript lines by stable key, or by label for legacy lines.
pub fn speaker_rows(transcript: &[TranscriptSegment]) -> Vec<SpeakerRow> {
    let mut rows: Vec<SpeakerRow> = Vec::new();
    for line in transcript {
        let key = line.speaker_key.clone();
        let existing = rows.iter().position(|row| match (&row.key, &key) {
            (Some(group), Some(line_key)) => group == line_key,
            (None, None) => row.label == line.speaker,
            _ => false,
        });
        match existing {
            Some(index) => rows[index].lines += 1,
            None => rows.push(SpeakerRow {
                key,
                label: line.speaker.clone(),
                lines: 1,
                suggestion: None,
            }),
        }
    }
    rows
}

/// Embeds up to `limit` usable segments of one group.
pub fn group_embeddings(
    transcript: &[TranscriptSegment],
    pcm: &[i16],
    key: Option<&str>,
    label: &str,
    limit: usize,
) -> Vec<Vec<f32>> {
    let embedder = AcousticEmbedder;
    let scale = f64::from(SAMPLE_RATE);
    transcript
        .iter()
        .filter(|line| in_group(line, key, label))
        .filter(|line| line.end_seconds - line.start_seconds >= MIN_ENROLL_SECONDS)
        .filter_map(|line| {
            let start = (line.start_seconds * scale).max(0.0) as usize;
            let end = ((line.end_seconds * scale) as usize).min(pcm.len());
            if end <= start {
                return None;
            }
            embedder.embed(&pcm[start..end])
        })
        .take(limit)
        .collect()
}

/// Mean of a group's vectors, when there is at least one.
pub fn centroid(vectors: &[Vec<f32>]) -> Option<Vec<f32>> {
    let first = vectors.first()?;
    let mut mean = first.clone();
    for vector in &vectors[1..] {
        for (value, other) in mean.iter_mut().zip(vector) {
            *value += other;
        }
    }
    let count = vectors.len() as f32;
    for value in &mut mean {
        *value /= count;
    }
    Some(mean)
}

/// The Speakers tab payload for one meeting.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SpeakersDto {
    pub rows: Vec<SpeakerRow>,
    /// Whether the opt-in person store is on.
    pub memory_enabled: bool,
    /// Names currently remembered.
    pub remembered: Vec<String>,
}

fn parse_meeting_id(id: &str) -> Result<uuid::Uuid, String> {
    uuid::Uuid::parse_str(id.trim()).map_err(|_| "Meeting id must be a GUID.".to_string())
}

fn speakers_view(shell: &ShellStore, meeting: &Meeting) -> SpeakersDto {
    let memory_enabled = shell.store.load_settings().speaker_memory_enabled;
    let mut rows = speaker_rows(&meeting.transcript.0);
    if !memory_enabled {
        return SpeakersDto {
            rows,
            memory_enabled,
            remembered: Vec::new(),
        };
    }
    let store = SpeakerStore::path()
        .and_then(|path| SpeakerStore::load(&path))
        .unwrap_or_default();
    let pcm = read_pcm_i16(&shell.store.meeting_dir(meeting.id).join("sys.wav"));
    let meeting_id = meeting.id.to_string();
    for row in &mut rows {
        let vectors = group_embeddings(
            &meeting.transcript.0,
            &pcm,
            row.key.as_deref(),
            &row.label,
            SUGGEST_LINES,
        );
        if let Some(mean) = centroid(&vectors) {
            row.suggestion = store.suggest(&mean, &meeting_id);
        }
    }
    SpeakersDto {
        rows,
        memory_enabled,
        remembered: store.names(),
    }
}

/// Speaker groups in a saved meeting, with remembered-name suggestions.
#[tauri::command]
pub fn list_speakers(shell: State<ShellStore>, id: String) -> Result<SpeakersDto, String> {
    let meeting = shell
        .store
        .load(parse_meeting_id(&id)?)
        .map_err(|error| error.to_string())?;
    Ok(speakers_view(&shell, &meeting))
}

/// Renames one speaker group across its transcript lines and saves.
#[tauri::command]
pub fn rename_speaker(
    shell: State<ShellStore>,
    id: String,
    key: Option<String>,
    label: String,
    name: String,
) -> Result<SpeakersDto, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Enter a speaker name.".to_string());
    }
    let uuid = parse_meeting_id(&id)?;
    let mut meeting = shell.store.load(uuid).map_err(|error| error.to_string())?;
    rename_group(&mut meeting.transcript.0, key.as_deref(), &label, name);
    shell
        .store
        .save(&meeting)
        .map_err(|error| error.to_string())?;
    Ok(speakers_view(&shell, &meeting))
}

/// Stores the group's voice samples under its current label.
#[tauri::command]
pub fn remember_speaker(
    shell: State<ShellStore>,
    id: String,
    key: Option<String>,
    label: String,
) -> Result<SpeakersDto, String> {
    if !shell.store.load_settings().speaker_memory_enabled {
        return Err("Turn on Remember speaker names in Settings first.".to_string());
    }
    let uuid = parse_meeting_id(&id)?;
    let meeting = shell.store.load(uuid).map_err(|error| error.to_string())?;
    let pcm = read_pcm_i16(&shell.store.meeting_dir(uuid).join("sys.wav"));
    let vectors = group_embeddings(
        &meeting.transcript.0,
        &pcm,
        key.as_deref(),
        &label,
        MAX_VECTORS,
    );
    if vectors.len() < 2 {
        return Err(
            "At least two speech segments of two seconds are needed to remember a voice."
                .to_string(),
        );
    }
    let path = SpeakerStore::path()?;
    let mut store = SpeakerStore::load(&path)?;
    store.remember(&label, &uuid.to_string(), vectors);
    store.save(&path)?;
    Ok(speakers_view(&shell, &meeting))
}

/// Removes a remembered person and all their voice samples.
#[tauri::command]
pub fn forget_speaker(
    shell: State<ShellStore>,
    id: String,
    name: String,
) -> Result<SpeakersDto, String> {
    let path = SpeakerStore::path()?;
    let mut store = SpeakerStore::load(&path)?;
    if store.forget(&name) {
        store.save(&path)?;
    }
    let meeting = shell
        .store
        .load(parse_meeting_id(&id)?)
        .map_err(|error| error.to_string())?;
    Ok(speakers_view(&shell, &meeting))
}

/// Turns speaker memory on or off; turning it off clears the store.
#[tauri::command]
pub fn set_speaker_memory_enabled(enabled: bool) -> Result<bool, String> {
    let store = Store::open_default().map_err(|error| error.to_string())?;
    let mut settings = store.load_settings();
    settings.speaker_memory_enabled = enabled;
    store
        .save_settings(&settings)
        .map_err(|error| error.to_string())?;
    if !enabled {
        if let Ok(path) = SpeakerStore::path() {
            if path.exists() {
                std::fs::remove_file(&path).map_err(|error| {
                    format!("Remembered speakers could not be cleared: {error}")
                })?;
            }
        }
    }
    Ok(enabled)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(speaker: &str, key: Option<&str>, start: f64, end: f64) -> TranscriptSegment {
        TranscriptSegment {
            speaker: speaker.to_string(),
            speaker_key: key.map(str::to_string),
            start_seconds: start,
            end_seconds: end,
            ..Default::default()
        }
    }

    fn tone(frequency: f32, seconds: f32) -> Vec<i16> {
        let samples = (seconds * f32::from(SAMPLE_RATE as u16)) as usize;
        (0..samples)
            .map(|index| {
                let phase = std::f32::consts::TAU * frequency * index as f32
                    / SAMPLE_RATE as f32;
                (phase.sin() * 0.5 * 32_767.0) as i16
            })
            .collect()
    }

    #[test]
    fn a_protected_store_round_trips_and_hides_names() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(SPEAKERS_JSON);
        let mut store = SpeakerStore::default();
        store.remember("Maya", "meeting-a", vec![vec![120.0, 5.0, 0.05, 0.01]]);
        store.save(&path).unwrap();
        let loaded = SpeakerStore::load(&path).unwrap();
        assert_eq!(loaded.names(), vec!["Maya"]);
        let raw = std::fs::read(&path).unwrap();
        assert!(!String::from_utf8_lossy(&raw).contains("Maya"));
    }

    #[test]
    fn remembering_the_same_meeting_replaces_its_sample() {
        let mut store = SpeakerStore::default();
        store.remember("Maya", "m1", vec![vec![1.0]]);
        store.remember("Maya", "m1", vec![vec![2.0], vec![3.0]]);
        assert_eq!(store.people.len(), 1);
        assert_eq!(store.people[0].samples.len(), 1);
        assert_eq!(store.people[0].samples[0].vectors, vec![vec![2.0], vec![3.0]]);
    }

    #[test]
    fn samples_are_capped_and_forget_removes_everything() {
        let mut store = SpeakerStore::default();
        store.remember("Maya", "m1", vec![vec![1.0]; MAX_VECTORS + 3]);
        assert_eq!(store.people[0].samples[0].vectors.len(), MAX_VECTORS);
        assert!(store.forget("maya"));
        assert!(store.people.is_empty());
        assert!(!store.forget("Maya"));
    }

    #[test]
    fn suggestions_need_distance_and_a_clear_margin() {
        let mut store = SpeakerStore::default();
        store.remember("Maya", "a", vec![vec![120.0, 0.0, 0.0, 0.0]]);
        store.remember("Jonas", "a", vec![vec![400.0, 0.0, 0.0, 0.0]]);
        assert_eq!(
            store.suggest(&[125.0, 0.0, 0.0, 0.0], "b"),
            Some("Maya".to_string())
        );
        // Too far from anyone.
        assert_eq!(store.suggest(&[260.0, 0.0, 0.0, 0.0], "b"), None);
        // A near tie is not evidence.
        store.remember("Ana", "a", vec![vec![126.0, 0.0, 0.0, 0.0]]);
        assert_eq!(store.suggest(&[123.0, 0.0, 0.0, 0.0], "b"), None);
    }

    #[test]
    fn the_source_meeting_is_excluded_from_matching() {
        let mut store = SpeakerStore::default();
        store.remember("Maya", "m1", vec![vec![120.0, 0.0, 0.0, 0.0]]);
        assert_eq!(store.suggest(&[120.0, 0.0, 0.0, 0.0], "m1"), None);
        assert_eq!(
            store.suggest(&[120.0, 0.0, 0.0, 0.0], "m2"),
            Some("Maya".to_string())
        );
    }

    #[test]
    fn groups_are_matched_by_key_before_label() {
        let keyed = line("Speaker 1", Some("system-1"), 0.0, 1.0);
        assert!(in_group(&keyed, Some("system-1"), "whatever"));
        assert!(!in_group(&keyed, Some("system-2"), "Speaker 1"));
        let legacy = line("Old", None, 0.0, 1.0);
        assert!(in_group(&legacy, None, "Old"));
        assert!(!in_group(&legacy, None, "Other"));
    }

    #[test]
    fn speaker_rows_group_by_key_and_fall_back_to_labels() {
        let transcript = vec![
            line("Speaker 1", Some("system-1"), 0.0, 1.0),
            line("Speaker 1", Some("system-1"), 1.0, 2.0),
            line("Speaker 2", Some("system-2"), 2.0, 3.0),
            line("Legacy", None, 3.0, 4.0),
            line("Legacy", None, 4.0, 5.0),
        ];
        let rows = speaker_rows(&transcript);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].lines, 2);
        assert_eq!(rows[1].key.as_deref(), Some("system-2"));
        assert_eq!(rows[2].key, None);
        assert_eq!(rows[2].lines, 2);
    }

    #[test]
    fn renaming_one_group_leaves_the_others() {
        let mut transcript = vec![
            line("Speaker 1", Some("system-1"), 0.0, 1.0),
            line("Speaker 2", Some("system-2"), 1.0, 2.0),
            line("Speaker 1", Some("system-1"), 2.0, 3.0),
        ];
        rename_group(&mut transcript, Some("system-1"), "Speaker 1", "Maya");
        assert_eq!(transcript[0].speaker, "Maya");
        assert_eq!(transcript[1].speaker, "Speaker 2");
        assert_eq!(transcript[2].speaker, "Maya");
    }

    #[test]
    fn group_embeddings_read_only_long_enough_matching_audio() {
        let pcm = tone(120.0, 4.0);
        let transcript = vec![
            line("Speaker 1", Some("system-1"), 0.0, 2.5),
            line("Speaker 1", Some("system-1"), 2.5, 3.5),
            line("Speaker 2", Some("system-2"), 0.0, 2.5),
        ];
        let vectors = group_embeddings(&transcript, &pcm, Some("system-1"), "Speaker 1", 5);
        assert_eq!(vectors.len(), 1, "the one-second line is too short");
    }
}
