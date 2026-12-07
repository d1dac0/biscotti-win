//! Store behaviour: layout, atomic writes, corrupt-record recovery, tags.

use std::fs;

use tempfile::TempDir;
use uuid::Uuid;

use biscotti_core::{
    crypto, AppSettings, Error, Meeting, MeetingProcessingStatus, Store, TranscriptSegment,
    MEETING_JSON,
};

fn temp_store() -> (TempDir, Store) {
    let dir = TempDir::new().unwrap();
    let store = Store::open(dir.path().join("Meetings"));
    (dir, store)
}

fn sample(title: &str) -> Meeting {
    let mut meeting = Meeting::new(title);
    meeting.summary = Some("Decided to ship the local-only build.".to_owned());
    meeting.tags = vec!["client".to_owned()];
    meeting.transcript = vec![
        TranscriptSegment {
            speaker: "You".to_owned(),
            text: "Let's keep everything on the machine.".to_owned(),
            start_seconds: 0.0,
            end_seconds: 4.5,
            ..TranscriptSegment::default()
        },
        TranscriptSegment {
            speaker: "Speaker 2".to_owned(),
            text: "Agreed, no uploads.".to_owned(),
            start_seconds: 4.5,
            end_seconds: 8.0,
            ..TranscriptSegment::default()
        },
    ]
    .into();
    meeting
}

#[test]
fn create_then_load_round_trips_every_field() {
    let (_dir, store) = temp_store();
    let meeting = sample("Privacy review");

    store.create(&meeting).unwrap();
    assert!(store.exists(meeting.id));
    let loaded = store.load(meeting.id).unwrap();

    assert_eq!(loaded, meeting);
}

#[test]
fn records_are_encrypted_on_disk() {
    let (_dir, store) = temp_store();
    let meeting = sample("Secret roadmap");
    store.create(&meeting).unwrap();

    let bytes = fs::read(store.meeting_path(meeting.id)).unwrap();
    assert!(bytes.starts_with(b"v1:"), "expected a v1 envelope");
    let raw = String::from_utf8_lossy(&bytes);
    assert!(!raw.contains("Secret roadmap"));
    assert!(!raw.contains("keep everything on the machine"));
}

#[test]
fn create_refuses_to_replace_an_existing_meeting() {
    let (_dir, store) = temp_store();
    let meeting = sample("Standup");
    store.create(&meeting).unwrap();

    match store.create(&meeting) {
        Err(Error::AlreadyExists(id)) => assert_eq!(id, meeting.id),
        other => panic!("expected AlreadyExists, got {other:?}"),
    }
}

#[test]
fn save_replaces_content_and_leaves_no_temp_files() {
    let (_dir, store) = temp_store();
    let mut meeting = sample("Draft title");
    store.create(&meeting).unwrap();

    meeting.title = "Final title".to_owned();
    store.save(&meeting).unwrap();

    assert_eq!(store.load(meeting.id).unwrap().title, "Final title");
    let entries: Vec<String> = fs::read_dir(store.meeting_dir(meeting.id))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(entries, vec![MEETING_JSON.to_owned()]);
}

#[test]
fn list_returns_newest_first_and_ignores_non_meetings() {
    let (_dir, store) = temp_store();
    let mut older = sample("Older");
    older.started_utc -= chrono::Duration::days(2);
    let newer = sample("Newer");
    store.create(&older).unwrap();
    store.create(&newer).unwrap();

    // Staging folder, an empty folder, and a stray file must not appear.
    let staging = store.root().join(".import-abc123");
    fs::create_dir_all(&staging).unwrap();
    fs::write(staging.join(MEETING_JSON), b"not read").unwrap();
    fs::create_dir_all(store.root().join("not-a-meeting")).unwrap();
    fs::write(store.root().join("notes.txt"), b"stray").unwrap();

    let list = store.list().unwrap();
    assert!(list.problems.is_empty(), "{:?}", list.problems);
    let titles: Vec<&str> = list.meetings.iter().map(|m| m.title.as_str()).collect();
    assert_eq!(titles, vec!["Newer", "Older"]);
}

#[test]
fn a_truncated_record_is_reported_and_left_untouched() {
    let (_dir, store) = temp_store();
    let good = sample("Good");
    let broken = sample("Broken");
    store.create(&good).unwrap();
    store.create(&broken).unwrap();

    let path = store.meeting_path(broken.id);
    let original = fs::read(&path).unwrap();
    fs::write(&path, &original[..20]).unwrap();
    let truncated = fs::read(&path).unwrap();

    let list = store.list().unwrap();
    assert_eq!(list.meetings.len(), 1);
    assert_eq!(list.meetings[0].id, good.id);
    assert_eq!(list.problems.len(), 1);
    assert_eq!(list.problems[0].meeting_id, Some(broken.id));
    assert_eq!(list.problems[0].path, path);

    // Recovery means "keep serving the rest and never touch the broken file".
    assert_eq!(fs::read(&path).unwrap(), truncated);
    assert!(matches!(store.load(broken.id), Err(Error::BadEnvelope)));
}

#[test]
fn valid_encryption_around_corrupt_json_is_reported() {
    let (_dir, store) = temp_store();
    let id = Uuid::new_v4();
    let dir = store.meeting_dir(id);
    fs::create_dir_all(&dir).unwrap();
    let truncated_json = br#"{"Id":"#;
    fs::write(
        dir.join(MEETING_JSON),
        crypto::protect(truncated_json).unwrap(),
    )
    .unwrap();

    let list = store.list().unwrap();
    assert!(list.meetings.is_empty());
    assert_eq!(list.problems.len(), 1);
    assert!(list.problems[0].message.contains("parse"));
}

#[test]
fn a_record_whose_id_disagrees_with_its_folder_is_reported() {
    let (_dir, store) = temp_store();
    let meeting = sample("Mismatch");
    let folder = Uuid::new_v4();
    let dir = store.meeting_dir(folder);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join(MEETING_JSON),
        crypto::protect(&serde_json::to_vec(&meeting).unwrap()).unwrap(),
    )
    .unwrap();

    let list = store.list().unwrap();
    assert!(list.meetings.is_empty());
    assert_eq!(list.problems[0].meeting_id, Some(folder));
    assert!(list.problems[0].message.contains("folder"));
}

#[test]
fn records_written_by_the_dotnet_app_load_unchanged() {
    let (_dir, store) = temp_store();
    let id = Uuid::parse_str("00d887ec-db4d-4741-8c8c-ab69071e391e").unwrap();
    // PascalCase, numeric status, and fields the old build did not write yet.
    let json = r#"{
        "Id": "00d887ec-db4d-4741-8c8c-ab69071e391e",
        "StartedUtc": "2026-10-20T15:53:23.2274485Z",
        "EndedUtc": "2026-10-20T15:54:41.9698443Z",
        "Title": "Roadster Mass Calculation",
        "Notes": null,
        "Summary": "A short summary.",
        "ActionItems": ["Send the numbers"],
        "Transcript": [
            { "Speaker": "You", "Text": " Thank you.", "StartSeconds": 0, "EndSeconds": 29.98 }
        ]
    }"#;
    let dir = store.meeting_dir(id);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join(MEETING_JSON),
        crypto::protect(json.as_bytes()).unwrap(),
    )
    .unwrap();

    let meeting = store.load(id).unwrap();
    assert_eq!(meeting.id, id);
    assert_eq!(meeting.title, "Roadster Mass Calculation");
    assert_eq!(meeting.processing_status, MeetingProcessingStatus::Complete);
    assert_eq!(meeting.transcript.len(), 1);
    assert_eq!(meeting.transcript[0].speaker, "You");
    assert_eq!(meeting.transcript[0].end_seconds, 29.98);
    assert_eq!(meeting.action_items, vec!["Send the numbers".to_owned()]);
}

#[test]
fn deleting_a_meeting_removes_its_folder() {
    let (_dir, store) = temp_store();
    let meeting = sample("Temporary");
    store.create(&meeting).unwrap();
    assert!(store.delete(meeting.id).unwrap());
    assert!(!store.exists(meeting.id));
    assert!(!store.delete(meeting.id).unwrap());
    assert!(matches!(store.load(meeting.id), Err(Error::NotFound(_))));
}

#[test]
fn a_missing_root_lists_nothing() {
    let (_dir, store) = temp_store();
    let list = store.list().unwrap();
    assert!(list.meetings.is_empty());
    assert!(list.problems.is_empty());
}

#[test]
fn tags_are_added_renamed_and_removed_across_meetings() {
    let (_dir, store) = temp_store();
    let mut first = sample("First");
    first.tags.clear();
    let mut second = sample("Second");
    second.tags.clear();
    store.create(&first).unwrap();
    store.create(&second).unwrap();

    assert!(store.add_tag(first.id, "  Client   work ").unwrap());
    assert!(!store.add_tag(first.id, "client work").unwrap());
    assert!(store.add_tag(second.id, "client work").unwrap());

    let tags = store.tags().unwrap();
    assert_eq!(tags.len(), 1);
    assert!(tags[0].tag.eq_ignore_ascii_case("client work"));
    assert_eq!(tags[0].count, 2);

    let changed = store.rename_tag("CLIENT WORK", "customer").unwrap();
    assert_eq!(changed.len(), 2);
    assert_eq!(store.tags().unwrap()[0].tag, "customer");

    let changed = store.delete_tag("customer").unwrap();
    assert_eq!(changed.len(), 2);
    assert!(store.tags().unwrap().is_empty());
}

#[test]
fn settings_round_trip_and_fall_back_to_defaults() {
    let (dir, store) = temp_store();
    let settings = AppSettings {
        ollama_model: Some("gemma3:12b".to_owned()),
        auto_stop_enabled: false,
        ..AppSettings::default()
    };
    store.save_settings(&settings).unwrap();

    let path = dir.path().join("settings.json");
    assert_eq!(store.settings_path(), path);
    assert_eq!(store.load_settings(), settings);

    fs::write(&path, b"{ not json").unwrap();
    assert_eq!(store.load_settings(), AppSettings::default());
}

#[test]
fn corrupt_files_are_never_deleted_by_list() {
    let (_dir, store) = temp_store();
    let meeting = sample("Keep me");
    store.create(&meeting).unwrap();
    let path = store.meeting_path(meeting.id);
    fs::write(&path, b"garbage").unwrap();

    let list = store.list().unwrap();
    assert!(list.has_problems());
    assert_eq!(fs::read(&path).unwrap(), b"garbage");
}
