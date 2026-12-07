//! Download and model-store behaviour, exercised with an in-memory source.

use std::collections::VecDeque;
use std::io::{Cursor, Read};
use std::sync::Mutex;

use biscotti_transcription::models::{
    DownloadProgress, DownloadResponse, DownloadSource, ModelStore, WhisperModel,
};
use biscotti_transcription::{Result, TranscriptionError};

/// One scripted response.
struct Scripted {
    status: u16,
    content_length: Option<u64>,
    content_range_from: Option<u64>,
    body: Vec<u8>,
}

/// In-memory download source that serves scripted responses.
struct MemorySource {
    responses: Mutex<VecDeque<Scripted>>,
    requests: Mutex<Vec<(String, Option<u64>)>>,
}

impl MemorySource {
    fn new(responses: Vec<Scripted>) -> Self {
        Self {
            responses: Mutex::new(responses.into()),
            requests: Mutex::new(Vec::new()),
        }
    }

    fn requests(&self) -> Vec<(String, Option<u64>)> {
        self.requests.lock().unwrap().clone()
    }
}

impl DownloadSource for MemorySource {
    fn get(&self, url: &str, range_from: Option<u64>) -> Result<DownloadResponse> {
        self.requests
            .lock()
            .unwrap()
            .push((url.to_string(), range_from));
        let scripted = self
            .responses
            .lock()
            .unwrap()
            .pop_front()
            .expect("no scripted response left");
        Ok(DownloadResponse {
            status: scripted.status,
            content_length: scripted.content_length,
            content_range_from: scripted.content_range_from,
            body: Box::new(Cursor::new(scripted.body)),
        })
    }
}

/// A small model so tests do not need gigabytes: floor = 1 MB.
fn test_model() -> WhisperModel {
    WhisperModel {
        id: "test-tiny",
        display_name: "Test Tiny",
        file_name: "ggml-test-tiny.bin",
        approx_bytes: 1_200_000,
    }
}

fn payload(len: usize, seed: u8) -> Vec<u8> {
    (0..len).map(|i| (i % 251) as u8 ^ seed).collect()
}

fn captured(handle: &std::sync::Arc<Mutex<Vec<DownloadProgress>>>) -> Vec<DownloadProgress> {
    handle.lock().unwrap().clone()
}

#[test]
fn is_downloaded_requires_a_plausibly_complete_file() {
    let dir = tempfile::tempdir().unwrap();
    let store = ModelStore::new(dir.path());
    let model = test_model();
    assert!(!store.is_downloaded(model));

    std::fs::write(store.model_path(model), vec![0u8; 600_000]).unwrap();
    assert!(
        !store.is_downloaded(model),
        "half a model is not downloaded"
    );

    std::fs::write(store.model_path(model), vec![0u8; 1_100_000]).unwrap();
    assert!(store.is_downloaded(model));
}

#[test]
fn fresh_download_writes_the_model_and_reports_progress() {
    let dir = tempfile::tempdir().unwrap();
    let store = ModelStore::new(dir.path());
    let model = test_model();
    let bytes = payload(1_100_000, 7);
    let source = MemorySource::new(vec![Scripted {
        status: 200,
        content_length: Some(bytes.len() as u64),
        content_range_from: None,
        body: bytes.clone(),
    }]);
    let handle = std::sync::Arc::new(Mutex::new(Vec::new()));
    let sink = handle.clone();
    let path = store
        .ensure_downloaded(model, &source, move |p| sink.lock().unwrap().push(p))
        .unwrap();

    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    assert!(
        !store
            .model_path(model)
            .with_file_name("ggml-test-tiny.bin.part")
            .exists()
    );
    let requests = source.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].1, None);
    let log = captured(&handle);
    assert!(!log.is_empty());
    assert!(log.last().unwrap().fraction >= 0.99);
}

#[test]
fn an_existing_part_file_is_resumed() {
    let dir = tempfile::tempdir().unwrap();
    let store = ModelStore::new(dir.path());
    let model = test_model();
    let bytes = payload(1_100_000, 3);
    let split = 400_000;
    std::fs::create_dir_all(dir.path()).unwrap();
    std::fs::write(dir.path().join("ggml-test-tiny.bin.part"), &bytes[..split]).unwrap();

    let source = MemorySource::new(vec![Scripted {
        status: 206,
        content_length: Some((bytes.len() - split) as u64),
        content_range_from: Some(split as u64),
        body: bytes[split..].to_vec(),
    }]);
    let path = store.ensure_downloaded(model, &source, |_| {}).unwrap();

    assert_eq!(std::fs::read(path).unwrap(), bytes);
    assert_eq!(source.requests()[0].1, Some(split as u64));
}

#[test]
fn a_server_that_ignores_the_range_restarts_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let store = ModelStore::new(dir.path());
    let model = test_model();
    let bytes = payload(1_100_000, 9);
    std::fs::write(dir.path().join("ggml-test-tiny.bin.part"), b"garbage").unwrap();

    let source = MemorySource::new(vec![Scripted {
        status: 200,
        content_length: Some(bytes.len() as u64),
        content_range_from: None,
        body: bytes.clone(),
    }]);
    let path = store.ensure_downloaded(model, &source, |_| {}).unwrap();
    assert_eq!(std::fs::read(path).unwrap(), bytes);
}

#[test]
fn a_416_deletes_the_partial_and_fails() {
    let dir = tempfile::tempdir().unwrap();
    let store = ModelStore::new(dir.path());
    let model = test_model();
    let part = dir.path().join("ggml-test-tiny.bin.part");
    std::fs::write(&part, b"stale").unwrap();
    let source = MemorySource::new(vec![Scripted {
        status: 416,
        content_length: None,
        content_range_from: None,
        body: Vec::new(),
    }]);
    let err = store.ensure_downloaded(model, &source, |_| {}).unwrap_err();
    assert!(matches!(err, TranscriptionError::Download(_)));
    assert!(!part.exists());
}

#[test]
fn an_invalid_content_range_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let store = ModelStore::new(dir.path());
    let model = test_model();
    std::fs::write(dir.path().join("ggml-test-tiny.bin.part"), vec![0u8; 100]).unwrap();
    let source = MemorySource::new(vec![Scripted {
        status: 206,
        content_length: Some(50),
        content_range_from: Some(999),
        body: vec![0u8; 50],
    }]);
    let err = store.ensure_downloaded(model, &source, |_| {}).unwrap_err();
    assert!(err.to_string().contains("invalid download range"));
}

#[test]
fn a_short_body_is_deleted_not_accepted() {
    let dir = tempfile::tempdir().unwrap();
    let store = ModelStore::new(dir.path());
    let model = test_model();
    let source = MemorySource::new(vec![Scripted {
        status: 200,
        content_length: Some(1_100_000),
        content_range_from: None,
        body: vec![0u8; 500_000],
    }]);
    let err = store.ensure_downloaded(model, &source, |_| {}).unwrap_err();
    assert!(err.to_string().contains("incomplete"));
    assert!(!dir.path().join("ggml-test-tiny.bin.part").exists());
    assert!(!store.model_path(model).exists());
}

#[test]
fn an_incomplete_existing_model_is_moved_aside_then_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let store = ModelStore::new(dir.path());
    let model = test_model();
    std::fs::write(store.model_path(model), vec![0u8; 10]).unwrap();
    let bytes = payload(1_100_000, 1);
    let source = MemorySource::new(vec![Scripted {
        status: 200,
        content_length: Some(bytes.len() as u64),
        content_range_from: None,
        body: bytes.clone(),
    }]);
    let path = store.ensure_downloaded(model, &source, |_| {}).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    let aside: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().contains(".corrupt-"))
        .collect();
    assert_eq!(aside.len(), 1);
}

#[test]
fn not_enough_disk_space_fails_before_downloading() {
    let dir = tempfile::tempdir().unwrap();
    let store = ModelStore::new(dir.path());
    let huge = WhisperModel {
        id: "huge",
        display_name: "Huge",
        file_name: "ggml-huge.bin",
        approx_bytes: 1_000_000_000_000_000,
    };
    let source = MemorySource::new(vec![]);
    let err = store.ensure_downloaded(huge, &source, |_| {}).unwrap_err();
    assert!(matches!(err, TranscriptionError::InsufficientDisk { .. }));
    assert!(source.requests().is_empty());
}

#[test]
fn an_http_error_status_fails_without_writing() {
    let dir = tempfile::tempdir().unwrap();
    let store = ModelStore::new(dir.path());
    let model = test_model();
    let source = MemorySource::new(vec![Scripted {
        status: 503,
        content_length: None,
        content_range_from: None,
        body: Vec::new(),
    }]);
    let err = store.ensure_downloaded(model, &source, |_| {}).unwrap_err();
    assert!(err.to_string().contains("503"));
    assert!(!store.model_path(model).exists());
}

#[test]
fn a_downloaded_model_short_circuits_the_source() {
    let dir = tempfile::tempdir().unwrap();
    let store = ModelStore::new(dir.path());
    let model = test_model();
    std::fs::write(store.model_path(model), vec![0u8; 1_100_000]).unwrap();
    let source = MemorySource::new(vec![]);
    let path = store.ensure_downloaded(model, &source, |_| {}).unwrap();
    assert!(path.exists());
    assert!(source.requests().is_empty());
}

/// The body reader is boxed, so this also proves the trait object is usable.
#[test]
fn download_response_body_is_readable() {
    let mut response = DownloadResponse {
        status: 200,
        content_length: Some(3),
        content_range_from: None,
        body: Box::new(Cursor::new(b"abc".to_vec())),
    };
    let mut text = String::new();
    response.body.read_to_string(&mut text).unwrap();
    assert_eq!(text, "abc");
}
