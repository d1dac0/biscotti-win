//! Search ranking through the store, plus snippet shape.

use chrono::Duration;
use tempfile::TempDir;

use biscotti_core::{search, Meeting, SearchField, Store, TranscriptSegment};

fn store_with(meetings: Vec<Meeting>) -> (TempDir, Store) {
    let dir = TempDir::new().unwrap();
    let store = Store::open(dir.path().join("Meetings"));
    for meeting in meetings {
        store.create(&meeting).unwrap();
    }
    (dir, store)
}

fn meeting(title: &str, text: &str) -> Meeting {
    let mut meeting = Meeting::new(title);
    meeting.transcript = vec![TranscriptSegment {
        speaker: "You".to_owned(),
        text: text.to_owned(),
        ..TranscriptSegment::default()
    }]
    .into();
    meeting
}

#[test]
fn title_beats_transcript_even_when_older() {
    let mut titled = meeting("Budget review", "nothing relevant");
    titled.started_utc -= Duration::days(30);
    let spoken = meeting("Weekly sync", "we should look at the budget");
    let (_dir, store) = store_with(vec![titled, spoken]);

    let hits = store.search("budget").unwrap();
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].title, "Budget review");
    assert_eq!(hits[0].field, Some(SearchField::Title));
    assert_eq!(hits[0].rank, 0);
    assert_eq!(hits[1].field, Some(SearchField::Transcript));
    assert_eq!(hits[1].rank, 4);
}

#[test]
fn equal_rank_prefers_the_newest_meeting() {
    let mut older = meeting("Old sync", "the roadmap slipped");
    older.started_utc -= Duration::days(7);
    let newer = meeting("New sync", "the roadmap is on track");
    let (_dir, store) = store_with(vec![older, newer]);

    let hits = store.search("roadmap").unwrap();
    assert_eq!(hits[0].title, "New sync");
    assert_eq!(hits[1].title, "Old sync");
}

#[test]
fn tags_and_summaries_are_searchable() {
    let mut tagged = meeting("Planning", "unrelated");
    tagged.add_tag("Roadster");
    let mut summarized = meeting("Retro", "unrelated");
    summarized.summary = Some("Discussed the roadster mass".to_owned());
    let (_dir, store) = store_with(vec![tagged, summarized]);

    let hits = store.search("ROADSTER").unwrap();
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].field, Some(SearchField::Tag));
    assert_eq!(hits[1].field, Some(SearchField::Summary));
}

#[test]
fn search_is_literal_and_case_insensitive() {
    let (_dir, store) = store_with(vec![meeting("Standup", "Ship the build today")]);

    assert_eq!(store.search("SHIP THE BUILD").unwrap().len(), 1);
    assert!(store.search("ship*").unwrap().is_empty());
    assert!(store.search("shipping").unwrap().is_empty());
}

#[test]
fn an_empty_query_lists_everything_newest_first() {
    let mut older = meeting("Older", "text");
    older.started_utc -= Duration::days(1);
    let newer = meeting("Newer", "text");
    let (_dir, store) = store_with(vec![older, newer]);

    let hits = store.search("   ").unwrap();
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].title, "Newer");
    assert_eq!(hits[0].field, None);
    assert!(hits[0].snippet.is_empty());
}

#[test]
fn a_missing_match_returns_nothing() {
    let (_dir, store) = store_with(vec![meeting("Standup", "hello")]);
    assert!(store.search("budget").unwrap().is_empty());
}

#[test]
fn snippets_show_context_around_the_match() {
    let long = format!("{}needle{}", "a".repeat(200), "b".repeat(200));
    let hits = search(&[meeting("Notes", &long)], "needle");
    let snippet = &hits[0].snippet;
    assert!(snippet.starts_with("Transcript: …"));
    assert!(snippet.ends_with('…'));
    assert!(snippet.contains("needle"));
    assert!(!snippet.contains('\n'));
}

#[test]
fn search_does_not_write_a_search_index() {
    let (dir, store) = store_with(vec![meeting("Standup", "hello world")]);
    let before: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    store.search("hello").unwrap();
    let after: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(before, after);
}
