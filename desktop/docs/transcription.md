# Rust transcription

**Status:** Accepted (implementation in progress, issue #135)

## Decision

Transcription runs on whisper.cpp through the `whisper-rs` crate, with the
engine behind a `Transcriber` trait so the live window worker, model store and
UI wiring are testable with a fake engine and no audio hardware.

Models are the same GGML files the .NET app used (`ggml-large-v3-turbo.bin`,
`ggml-small.bin`), stored in `%LOCALAPPDATA%\BiscottiWin\Models`, downloaded
from the whisper.cpp Hugging Face repository into `.part` files and renamed only
after a completeness check. An incomplete model is moved aside and replaced, so
the download action is also the repair path. Live transcription keeps the
existing design: serial, non-overlapping 30-second windows per channel, with
timestamps offset by window position.

CPU is the default build. CUDA is the `cuda` feature of this crate (exposed as
the shell's `cuda` feature), so a GPU build needs the CUDA toolkit at build
time rather than the .NET app's runtime download. The saved `WhisperRuntime`
setting picks `auto`, `cpu` or `gpu` when the context loads; a GPU load that
fails falls back to the CPU and logs why.

## Alternatives

- **A pure-Rust inference stack:** no mature Whisper implementation with
  comparable quality and performance; whisper.cpp is the reference CPU/GPU
  implementation and already powers the .NET app.
- **Keeping transcription in .NET behind IPC:** rejected when the user chose a
  full Rust rewrite with no .NET in the product.
- **Strictly resampling any WAV in the transcription crate:** the anti-alias
  filter belongs to the capture crate; silently resampling here would alias.
  The parser accepts 16 kHz only and says so.

## Why

- Same model files and same whisper.cpp engine keep transcript quality stable
  across the port, so any regression is attributable to the wiring, not the
  acoustic model.
- A trait-based engine keeps the test suite hardware-free, matching the
  existing `Biscotti.Tests` strategy and the capture crate's `FakeEngine`.
- Resumable downloads with a size floor keep multi-GB downloads safe on flaky
  connections and avoid treating a truncated file as ready.

## Scope of this slice

Implemented: model catalog and store, resumable downloads with progress,
WAV window handling, transcript merge/offset, live window worker, diarization
hook, whisper.cpp engine with CPU and optional word timestamps.

Deferred: acoustic diarization models, CUDA runtime download (the toolkit is a
build-time dependency in the Rust app), speaker-memory matching, and the Tauri
command surface.
