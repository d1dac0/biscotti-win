//! The JSON shapes this crate reads and writes.

use biscotti_core::{
    AppSettings, CaptureStatus, Meeting, MeetingProcessingStatus, Tag, TranscriptSegment,
};

#[test]
fn dotnet_records_deserialize_with_missing_newer_fields() {
    let json = r#"{
        "Id": "00d887ec-db4d-4741-8c8c-ab69071e391e",
        "StartedUtc": "2026-10-20T15:53:23.2274485Z",
        "EndedUtc": "2026-10-20T15:54:41.9698443Z",
        "Title": "Roadster Mass Calculation",
        "Notes": null,
        "Summary": "Summary text.",
        "ActionItems": ["Send the numbers"],
        "Transcript": [
            { "Speaker": "You", "Text": " Thank you.", "StartSeconds": 0, "EndSeconds": 29.98 }
        ],
        "FutureField": { "ignored": true }
    }"#;
    let meeting: Meeting = serde_json::from_str(json).unwrap();

    assert_eq!(meeting.title, "Roadster Mass Calculation");
    assert_eq!(meeting.processing_status, MeetingProcessingStatus::Complete);
    assert_eq!(meeting.transcript.len(), 1);
    assert_eq!(meeting.transcript[0].speaker_key, None);
    assert_eq!(meeting.transcript[0].text, " Thank you.");
    assert_eq!(meeting.tags, Vec::<String>::new());
}

#[test]
fn camel_case_input_is_accepted_too() {
    let json = r#"{
        "id": "00d887ec-db4d-4741-8c8c-ab69071e391e",
        "startedUtc": "2026-10-20T15:53:23Z",
        "processingStatus": 5,
        "title": "Planning",
        "calendarAttendees": ["Ana"],
        "timestampedNotes": [{ "text": "Ask about budget", "startSeconds": 12.5 }],
        "transcript": [{ "speaker": "You", "text": "Hello", "startSeconds": 0, "endSeconds": 1 }]
    }"#;
    let meeting: Meeting = serde_json::from_str(json).unwrap();

    assert_eq!(meeting.title, "Planning");
    assert_eq!(
        meeting.processing_status,
        MeetingProcessingStatus::SummaryPending
    );
    assert_eq!(meeting.calendar_attendees, vec!["Ana".to_owned()]);
    assert_eq!(meeting.timestamped_notes[0].start_seconds, 12.5);
    assert_eq!(meeting.transcript[0].text, "Hello");
}

#[test]
fn serialization_keeps_the_pascal_case_on_disk_shape() {
    let mut meeting = Meeting::new("Standup");
    meeting.processing_status = MeetingProcessingStatus::Summarizing;
    meeting.transcript = vec![TranscriptSegment {
        speaker: "You".to_owned(),
        text: "Hi".to_owned(),
        ..TranscriptSegment::default()
    }]
    .into();

    let value = serde_json::to_value(&meeting).unwrap();
    assert_eq!(value["Title"], "Standup");
    assert_eq!(value["ProcessingStatus"], 6);
    assert_eq!(value["Transcript"][0]["Speaker"], "You");
    assert!(value["StartedUtc"].is_string());
    assert!(value["EndedUtc"].is_null());
    // Unknown-to-the-old-app field stays absent rather than null.
    assert!(value["Transcript"][0].get("SpeakerKey").is_none());
}

#[test]
fn processing_status_accepts_only_known_numbers() {
    assert!(serde_json::from_str::<MeetingProcessingStatus>("7").is_ok());
    assert!(serde_json::from_str::<MeetingProcessingStatus>("8").is_err());
    assert!(serde_json::from_str::<MeetingProcessingStatus>("\"Complete\"").is_err());
}

#[test]
fn tags_normalize_and_display() {
    let tag = Tag::parse("  Client    Work ").unwrap();
    assert_eq!(tag.as_str(), "Client Work");
    assert_eq!(tag.to_string(), "Client Work");
    assert!(Tag::parse(" \t\n ").is_none());
}

#[test]
fn capture_status_is_camel_case_for_ipc() {
    assert_eq!(
        serde_json::to_string(&CaptureStatus::Transcribing).unwrap(),
        "\"transcribing\""
    );
    assert!(CaptureStatus::Recording.is_busy());
    assert!(!CaptureStatus::Idle.is_busy());
}

#[test]
fn settings_defaults_match_the_dotnet_app() {
    let settings = AppSettings::default();
    assert!(settings.auto_stop_enabled);
    assert!(!settings.speaker_memory_enabled);
    assert_eq!(settings.whisper_model_id.as_deref(), Some("large-v3-turbo"));
    assert_eq!(settings.ollama_model.as_deref(), Some("gemma3:4b"));
    assert_eq!(settings.summary_length, "standard");
    assert_eq!(settings.recording_hotkey.as_deref(), Some("Ctrl+Alt+R"));
    assert!(settings.calendar_tray_navigation);
}

#[test]
fn partial_settings_files_keep_defaults_for_missing_keys() {
    let settings: AppSettings = serde_json::from_str(r#"{ "OllamaModel": "gemma3:12b" }"#).unwrap();
    assert_eq!(settings.ollama_model.as_deref(), Some("gemma3:12b"));
    assert_eq!(settings.spoken_language, biscotti_core::SpokenLanguage::Auto);
    assert!(settings.auto_stop_enabled);
    assert_eq!(settings.summary_length, "standard");
}

#[test]
fn spoken_language_persists_and_rejects_unsupported_values() {
    use biscotti_core::SpokenLanguage;

    for (value, expected) in [
        ("auto", SpokenLanguage::Auto),
        ("en", SpokenLanguage::English),
        ("es", SpokenLanguage::Spanish),
    ] {
        let settings: AppSettings =
            serde_json::from_value(serde_json::json!({ "SpokenLanguage": value })).unwrap();
        assert_eq!(settings.spoken_language, expected);
        assert_eq!(
            serde_json::to_value(settings).unwrap()["SpokenLanguage"],
            value
        );
        let mut meeting = Meeting::new("Language fixture");
        meeting.spoken_language = Some(expected);
        let stored: Meeting =
            serde_json::from_slice(&serde_json::to_vec(&meeting).unwrap()).unwrap();
        assert_eq!(stored.spoken_language, Some(expected));
    }
    let legacy: Meeting = serde_json::from_str(r#"{ "Title": "Old meeting" }"#).unwrap();
    assert_eq!(legacy.spoken_language, None);
    assert!(serde_json::from_str::<AppSettings>(r#"{ "SpokenLanguage": "invalid" }"#).is_err());
}
