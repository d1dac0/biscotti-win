# biscotti-transcription

Local Whisper transcription for Biscotti's Rust re-platform: everything runs
on-device after a one-time model download.

| Module | Responsibility |
| --- | --- |
| `models` | Whisper GGML catalog (`large-v3-turbo`, `small`), `%LOCALAPPDATA%\BiscottiWin\Models` store, resumable `.part` downloads, completeness checks. |
| `engine` | `Transcriber` trait, `TranscribeOptions`, `FakeTranscriber` for tests. |
| `whisper_engine` | `WhisperEngine` backed by whisper.cpp via `whisper-rs` (feature `whisper`). |
| `wav` | WAV window writing and parsing to 16 kHz mono `f32` samples. |
| `transcript` | `TranscriptLine`/`TranscriptWord`, channel merge, timestamp offsets. |
| `live` | Serial 30-second window transcription over growing `AudioWindowSource`s. |
| `diarization` | `SpeakerLabeller` hook plus the gap-based fallback. |

## Usage

```rust
use biscotti_transcription::engine::{TranscribeOptions, Transcriber};
use biscotti_transcription::whisper_engine::WhisperEngine;

let mut engine = WhisperEngine::load(std::path::Path::new("ggml-small.bin"))?;
let lines = engine.transcribe(&std::fs::read("window.wav")?, &TranscribeOptions {
    speaker: "You".into(),
    language: Some("en".into()),
    ..TranscribeOptions::default()
})?;
```

Models:

```rust
use biscotti_transcription::models::{HttpDownloadSource, ModelStore, WhisperModel};

let store = ModelStore::app_data_default();
let path = store.ensure_downloaded(
    WhisperModel::SMALL,
    &HttpDownloadSource::new(),
    |progress| println!("{:.0}% {}", progress.fraction * 100.0, progress.phase),
)?;
```

## Features

- `download` (default): HTTP downloads with `ureq`.
- `whisper`: real inference with `whisper-rs`. The Tauri app enables it. Building
  it needs a C++ toolchain and CMake; with Visual Studio installed, run the
  build from a Developer shell (or add VS's CMake to `PATH`). On Windows,
  prefer the Ninja generator (`CMAKE_GENERATOR=Ninja`) and a short
  `CARGO_TARGET_DIR`, because MSBuild's file tracker fails on long paths.
- `cuda`: GPU inference (`whisper-rs/cuda`) instead of CPU. Like the .NET app,
  the caller decides when to use it and must fall back to CPU when the runtime
  is unavailable.

## Live transcription

`LiveWorker` mirrors the .NET worker: each channel is a growing
`AudioWindowSource`; every `process_once()` transcribes at most one window per
channel through the single `Transcriber`; `begin_completing()` drains the final
partial windows. Timestamps are offset by the window's position, and a
truncated tail is reported once. The Tauri layer will implement
`AudioWindowSource` over the encrypted meeting files from `biscotti-core`.

## Tests

`cargo test` is hardware-free (fake engine, in-memory download source, temp
dirs). The real-model test is ignored by default:

```text
set BISCOTTI_WHISPER_MODEL=C:\path\ggml-small.bin
set BISCOTTI_WHISPER_WAV=C:\path\16k-mono.wav
cargo test --test whisper_real -- --ignored
```

## Not covered yet

Acoustic diarization (only the hook exists), CUDA runtime download/activation,
and the Tauri command surface.
