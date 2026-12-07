# Encrypted meeting audio in Rust

**Status:** Accepted (implementation in progress, part of the cutover #138)

## Decision

The Rust audio container is a byte-compatible port of the .NET
`EncryptedAudioWriter`/`EncryptedAudioReader` (`Biscotti.Core/Audio`), living in
`biscotti-core::audio`:

- 8-byte magic `BISCWAV1`, version, PCM format (16 kHz, mono, 16-bit), channel
  id, frame size (4 KiB), and a DPAPI-wrapped 256-bit meeting key in the header.
- AES-256-GCM frames: the nonce is the channel id (big endian) plus the frame
  index; the header, frame index and plaintext length are authenticated as
  associated data.
- The meeting key is random per meeting and only ever persisted wrapped by
  DPAPI (current user), reusing `crypto::protect`/`crypto::unprotect`.
- A truncated tail keeps the preceding authenticated frames and is reported;
  a bad tag is a hard error; a plaintext legacy WAV is detected by the magic and
  rejected by the reader.

The recorder in the Tauri shell (`src-tauri/src/recording.rs`) wraps two
writers as capture `Sink`s, creates the meeting first (`recording` status),
starts the dual-channel WASAPI recorder, and on stop seals both files and sets
`transcriptionPending`.

## Alternatives

- A new Rust-only container format: simpler, but every existing recording
  would become unreadable at the cutover.
- Protecting the whole file with DPAPI: buffers the entire recording and
  cannot support a live reader.
- Unauthenticated AES-CTR: modified ciphertext would silently modify audio.

## Why

- Byte compatibility means old meetings migrate without re-encoding and the
  old app can still read new recordings during the transition.
- Small authenticated frames bound loss on a crash to one tail frame per
  channel and allow the live worker to read windows.
- DPAPI-wrapping only the key keeps large audio away from DPAPI.

## Remaining

Playback WAV streaming, live-worker random access while recording, and the
migration of legacy plaintext WAVs. Final transcription already reads the
encrypted containers through a window source
(`src-tauri/src/transcription.rs`).
