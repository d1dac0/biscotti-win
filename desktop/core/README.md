# biscotti-core

The Rust data layer for the Tauri build of Biscotti. It replaces the storage
half of the .NET `Biscotti.Core` project: meeting models, the
`%LOCALAPPDATA%\BiscottiWin` folder layout, crash-safe encrypted writes, tags
and history search.

No audio hardware, no network, no uploads. Everything the crate touches stays on
the machine.

## Data layout

```text
%LOCALAPPDATA%\BiscottiWin\
  settings.json                  preferences (plaintext, unchanged shape)
  Meetings\
    <meeting-id>\
      meeting.json               encrypted meeting record (v1: envelope)
      meeting.md                 legacy human-readable copy (not written here yet)
      mic.wav, sys.wav           audio, owned by the audio layer
```

A folder is a meeting when it has a `meeting.json`. Folders starting with `.`
(import staging), stray files and folders without a record are ignored.
`meeting.md` is left alone; see `../docs/storage.md`.

## Public API

Everything below is re-exported from the crate root.

### Models (`models`)

| Type | Shape on disk | Notes |
| --- | --- | --- |
| `Meeting` | `Id`, `StartedUtc`, `EndedUtc`, `ProcessingStatus`, `Title`, `Notes`, `Summary`, `Tags`, `CalendarAttendees`, `ActionItems`, `TimestampedNotes`, `Transcript` | PascalCase keys, numeric `ProcessingStatus`, matching the .NET files. Every field also accepts its camelCase spelling on input, and missing fields fall back to defaults. |
| `TranscriptSegment` | `SpeakerKey`, `Speaker`, `Text`, `StartSeconds`, `EndSeconds` | `SpeakerKey` is omitted when unknown. |
| `Transcript` | JSON array | Newtype over `Vec<TranscriptSegment>`; derefs to a slice, plus `plain_text()` and `duration_seconds()`. |
| `TimestampedNote` | `Text`, `StartSeconds` | A note anchored to the audio timeline. |
| `Tag` | string | Normalized: whitespace collapsed, at most 40 characters. |
| `TagSummary` | `{ tag, count }` | Distinct tags with meeting counts, camelCase. |
| `MeetingSummary` | `{ text, actionItems }` | Derived view of `Meeting::summary_view()`, camelCase. |
| `MeetingProcessingStatus` | integer `0..=7` | `Complete`, `Recording`, `Transcribing`, `TranscriptionFailed`, `TranscriptionPending`, `SummaryPending`, `Summarizing`, `SummaryFailed`. |
| `CaptureStatus` | string | Live engine state (`idle`, `starting`, `recording`, `transcribing`, `summarizing`); never persisted. |
| `AppSettings` | PascalCase | Same keys and defaults as the .NET settings file. |

Tag rules live on the meeting: `add_tag`, `remove_tag`, `rename_tag`, `has_tag`,
capped at 20 tags per meeting and case-insensitive.

### Store (`store`)

```rust
Store::open(root)                     // explicit meetings folder (tests, tools)
Store::open_default()                 // %LOCALAPPDATA%\BiscottiWin\Meetings
Store::root() -> &Path
Store::meeting_dir(id) / meeting_path(id)
Store::exists(id) -> bool

Store::create(&meeting)               // fails with AlreadyExists, never overwrites
Store::create_new(title) -> Meeting
Store::save(&meeting)                 // encrypted, atomic, verified
Store::load(id) -> Meeting
Store::list() -> MeetingList          // { meetings, problems }
Store::delete(id) -> bool             // removes the whole meeting folder

Store::add_tag(id, tag) -> bool
Store::remove_tag(id, tag) -> bool
Store::tags() -> Vec<TagSummary>
Store::rename_tag(from, to) -> Vec<Uuid>
Store::delete_tag(tag) -> Vec<Uuid>

Store::search(query) -> Vec<SearchHit>

Store::settings_path() / load_settings() / save_settings(&settings)
```

`MeetingList.problems` is how the crate recovers from damage: a truncated,
tampered or otherwise unreadable `meeting.json` becomes a `LoadProblem`
(path, meeting id, message) while every other meeting still loads. The broken
file is never rewritten or deleted.

### Encryption (`crypto`)

```rust
protect(&[u8]) -> Vec<u8>             // v1: envelope
protect_text(&str) -> String
unprotect(&[u8]) -> Vec<u8>           // v1: and legacy BISCOTTI-DPAPI:1
unprotect_text(&[u8]) -> String
write_protected_atomic(path, &[u8])   // temp + flush + verify + rename
```

Windows DPAPI (`CryptProtectData`, current-user scope) is the key holder; the
envelope is `v1:` followed by standard base64 of the DPAPI blob. A wrong user,
a different machine or a modified file fails with `Error::Decrypt`, which names
the cause. Legacy files written by the .NET app are read as they are.

### Search (`search`)

```rust
search(&[Meeting], query) -> Vec<SearchHit>
matches(&Meeting, query) -> bool
```

Literal, case-insensitive substring matching. `SearchHit` carries the meeting
id, title, start time, the matching `SearchField`, a snippet with surrounding
context and the field's rank. Ordering is rank, then newest meeting. There is no
search index on disk, by design.

### Errors

One `Error` enum for the whole crate, with a human-readable `Display`
implementation; `Result<T>` is `std::result::Result<T, Error>`. Variants cover
I/O with the action and path attached, invalid JSON with the path, missing and
duplicate meetings, protection/decryption failures, bad or newer envelopes, and
invalid input.

## Verification

```powershell
cd desktop/core
cargo test
cargo clippy -- -D warnings
```

The suite covers the encrypted round trip, tampered ciphertext, corrupt and
unknown envelopes, legacy .NET envelopes, atomic replacement (no temp files
left), truncated records, valid encryption around corrupt JSON, folder/id
mismatches, .NET PascalCase records, tag rules, settings fallback, search
ranking and snippet shape, and a check that searching writes nothing.
