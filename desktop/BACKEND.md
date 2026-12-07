# Backend: the Rust crate and the Tauri command surface

The Tauri app in `desktop/` is a thin shell over Rust crates in `desktop/core/`.
This file lists the public API those crates expose and the commands the shell
will register. It is written per slice; this section covers the meeting data
layer (`biscotti-core`, issue #133).

## Crates

| Crate | Folder | Purpose |
| --- | --- | --- |
| `biscotti-core` | `desktop/core/` | Models, encrypted meeting store, tags, history search |
| `biscotti-transcription` | `desktop/transcription/` | Whisper models and downloads, WAV handling, live windowed transcription |
| `biscotti-ai` | `desktop/ai/` | Local Ollama client, summary prompts and parsing, speaker-match evidence |
| `biscotti-calendar` | `desktop/calendar/` | Calendar providers, iCalendar parsing, protected connections, upcoming queries |
| `biscotti-mcp` | `desktop/mcp/` | Read-only MCP server (stdio) over the meeting store |

Each crate is standalone (no root workspace) so it can be built and tested on
its own: `cd desktop/core && cargo test`.

## `biscotti-core`

The full API is documented in `desktop/core/README.md`; the load-bearing choices
are in `desktop/docs/storage.md`. In short:

- `Store` is the facade: `open`, `open_default`, `create`, `create_new`, `save`,
  `load`, `list`, `delete`, `add_tag`, `remove_tag`, `tags`, `rename_tag`,
  `delete_tag`, `search`, `load_settings`, `save_settings`.
- `Store::list()` returns `MeetingList { meetings, problems }`. `problems` are
  meeting folders that could not be read; they are never modified or deleted.
- `Store::search(query)` returns `Vec<SearchHit>` with a labelled snippet, a
  `SearchField`, a rank and the meeting id. No index is written.
- `crypto` exposes the protected envelope helpers; the Tauri layer should not
  need them directly except for diagnostics.
- `Error` has a `Display` message written for users ("this data could not be
  decrypted: it belongs to a different Windows user or machine…").

Serialization: `Meeting` and the other persisted models use the on-disk
PascalCase shape. `SearchHit` and `TagSummary` are camelCase. The shell maps
persisted models to camelCase DTOs before sending them to the frontend.

## `biscotti-transcription`

The full API is documented in `desktop/transcription/README.md`; the
load-bearing choices are in `desktop/docs/transcription.md`. In short:

- `ModelStore::app_data_default()` roots models at
  `%LOCALAPPDATA%\BiscottiWin\Models`; `ensure_downloaded(model, source,
  progress)` downloads or resumes and returns the model path.
- Models: `WhisperModel::LARGE_V3_TURBO` (`ggml-large-v3-turbo.bin`, ~1.62 GB)
  and `WhisperModel::SMALL` (`ggml-small.bin`, ~466 MB). `is_downloaded`
  requires at least 90% of the approximate size so a truncated file never
  counts.
- `Transcriber` is the engine trait (`FakeTranscriber` in tests);
  `WhisperEngine::load(path)` is the whisper.cpp implementation behind the
  `whisper` feature and `WhisperEngine::with_threads` caps inference threads.
- `LiveWorker` reads 30-second windows per channel from an
  `AudioWindowSource`, offsets timestamps by window position and drains
  partial windows after `begin_completing()`.
- `merge_channels` and `GapBasedLabeller` are the pre-diarization fallbacks;
  `SpeakerLabeller` is the hook the acoustic labeller will implement.
- CUDA is the `cuda` feature (whisper.cpp build). Runtime download and
  activation are not ported yet: choose it only when the CUDA build is
  present, otherwise stay on CPU (same policy as the .NET app).

Serialization: `TranscriptLine { speaker, text, startSeconds, endSeconds,
words[] }` is mapped to camelCase DTOs by the shell.

## `biscotti-ai`

The full API is documented in `desktop/ai/README.md`; the load-bearing choices
are in `desktop/docs/summarization.md`. In short:

- `OllamaClient::new(model)` targets `http://127.0.0.1:11434`;
  `check_readiness()` returns `OllamaReadiness { serverAvailable, models,
  error }` with `describe(selected)` for the settings UI, and `generate(prompt)`
  is one non-streaming pass. Cloud/remote models are filtered out.
- `SummaryPreferences { length, guidance }` maps the settings fields
  (`summary_length`, `summary_guidance`) and validates them
  (`SummaryPreferences::from_settings`).
- `Summarizer::new(backend, preferences)` implements `LlmBackend` over either
  `OllamaClient` or `FakeBackend`; `summarize(segments, context, progress)`
  returns `Option<SummaryNotes>` (None for an empty transcript) and uses
  map-reduce above the 24 000-character budget.
- `SummaryNotes { summary, actionItems, title, participants }` is the parsed
  section contract; `parse_summary` is the parser.
- `supported_matches` filters the model's participant claims to the ones the
  transcript supports (roster only normalizes casing).

## `biscotti-calendar`

The full API is documented in `desktop/calendar/README.md`; the load-bearing
choices are in `desktop/docs/calendar.md`. In short:

- `model`: `CalendarMeeting` (with `conference_url`, `platform`,
  `is_meeting_like`, display helpers), `CalendarSchedule`, `CalendarInfo` and
  `CalendarQuery::{upcoming, near, best_match}` (seven-day window, 90-minute
  near window, 500-event cap).
- `ics::{read_schedule, read_schedule_file}`: parses iCalendar into a window
  with TZID/all-day/recurrence support; 10 MB and 2000-occurrence limits.
- `providers`: `CalendarSource` trait, `IcsFileSource`, `FeedSource` (Google /
  Microsoft subscription links), `ICloudSource` (CalDAV discovery + reports),
  `CompositeSource`, `source_for_connection`, and the redirect-validating
  `fetch_calendar`.
- `connections::CalendarConnectionStore`: load/save the protected connection
  list at `%LOCALAPPDATA%\BiscottiWin\Calendar\connections.dpapi`.
- `service::CalendarService`: `configure`, `refresh` (revision-gated),
  `upcoming`, `events_near`.

Serialization: `CalendarMeeting` and `CalendarConnection` are serde models;
the shell maps them to camelCase DTOs. `CalendarConnection`'s `Debug` is
redacted on purpose.

## `biscotti-mcp`

The full API is documented in `desktop/mcp/README.md`; the load-bearing
choices are in `desktop/docs/mcp.md`. In short:

- The binary is `biscotti-mcp` (`cargo run --bin biscotti-mcp`); it speaks MCP
  over stdio and keeps stdout clean.
- Tools keep the .NET names: `search-meetings` (`query`, `limit`),
  `get-meeting` (`meetingId`) and `get-transcript` (`meetingId`, `offset`,
  `limit`).
- `MeetingQueryService` reads `Store::open_default()` (the Meetings folder) and
  returns bounded, paginated, structured payloads; bad ids and missing
  meetings are `found: false` answers.
- `MeetingServer` is the `rmcp` server; tests call its handlers and also run
  the real binary through a stdio client.

## Planned Tauri commands

These are the commands the data layer enables. They are not registered yet; the
shell slice adds them in `desktop/src-tauri/`. Names and payloads are the
contract to implement against.

| Command | Rust call | Request | Response |
| --- | --- | --- | --- |
| `list_meetings` | `store.list()` | — | `{ meetings: MeetingDto[], problems: LoadProblem[] }` |
| `get_meeting` | `store.load(id)` | `{ id }` | `MeetingDto` |
| `create_meeting` | `store.create_new(title)` | `{ title }` | `MeetingDto` |
| `save_meeting` | `store.save(&meeting)` | `{ meeting }` | `MeetingDto` |
| `delete_meeting` | `store.delete(id)` | `{ id }` | `{ deleted: bool }` |
| `add_meeting_tag` | `commands::add_meeting_tag` | `{ id, tag }` | `string[]` (the meeting tags) |
| `remove_meeting_tag` | `commands::remove_meeting_tag` | `{ id, tag }` | `string[]` (the meeting tags) |
| `list_tags` | `commands::list_tags` | - | `{ name, count }[]` |
| `rename_tag` | `store.rename_tag(from, to)` | `{ from, to }` | `{ changed: string[] }` |
| `delete_tag` | `store.delete_tag(tag)` | `{ tag }` | `{ changed: string[] }` |
| `search_meetings` | `store.search(query)` | `{ query }` | `SearchHit[]` |
| `get_settings` | `store.load_settings()` | — | `SettingsDto` |
| `save_settings` | `store.save_settings(&settings)` | `{ settings }` | `SettingsDto` |
| `list_models` | `settings::list_models` | — | `ModelDto[]` (`{ id, displayName, approxBytes, downloaded }`) |
| `download_model` | `settings::download_model` | `{ id }` | `ModelDto`; emits `models://progress` (`{ id, fraction, phase }`) |
| `transcribe_audio` | `WhisperEngine::transcribe(wav, options)` | `{ wavBase64 or path, language?, vocabulary? }` | `TranscriptLineDto[]` |
| `start_live_transcription` | `LiveWorker::new` + a polling thread over `biscotti-core` audio | `{ meetingId }` | `{ started: true }` |
| `stop_live_transcription` | `begin_completing()` + drain | `{ meetingId }` | `{ lines, warnings }` |
| `check_ollama` | `settings::check_ollama` | — | `{ serverAvailable, models[], error, message, selected }` |
| `summarize_meeting` | `summaries::summarize_meeting` | `{ id }` | `{ meetingId, title, actionItemCount, participantMatches[] }` |
| `ask_meeting` | `build_custom_prompt` + `OllamaClient::generate` | `{ meetingId, question }` | `{ answer }` |
| `list_calendar_connections` | `calendar::list_calendar_connections` | - | `CalendarConnectionDto[]` (secrets redacted) |
| `save_calendar_connection` | `calendar::save_calendar_connection` | `{ input }` | `CalendarConnectionDto[]` |
| `delete_calendar_connection` | `calendar::delete_calendar_connection` | `{ id }` | `CalendarConnectionDto[]` |
| `upcoming_events` | `calendar::upcoming_events` | - | `{ events: UpcomingEventDto[], warnings[] }` |
| `read_audio_window` | `playback::read_audio_window` | `{ id, channel?, offsetSeconds?, seconds? }` | `{ pcmBase64, offsetSeconds, totalSeconds, sampleRate }` |
| `export_meeting_markdown` | `transfer::export_meeting_markdown` | `{ id }` | `string` (Markdown, no audio) |
| `export_meetings_csv` | `csv::export_meetings_csv` | - | `string` (CSV v1, all meetings) |
| `preview_meetings_csv` | `csv::preview_meetings_csv` | `{ csv }` | `{ ready, duplicates, invalidRows[], meetings[] }` |
| `import_meetings_csv` | `csv::import_meetings_csv` | `{ csv }` | `{ imported, duplicates }` |

Notes for the shell:

- Register the commands with `tauri::State<Store>`; `Store` is `Clone` and cheap
  (a path), so a single instance built at startup is enough.
- Commands are blocking file I/O. Use `async` commands that run the work on a
  blocking task, or keep them synchronous and accept the short stall; a meeting
  record is a few kilobytes.
- Map `Error` to `{ code, message }` with `code` from the variant
  (`notFound`, `alreadyExists`, `decrypt`, `badEnvelope`, `io`, `invalidInput`,
  …) and `message` from `Display`. Do not leak plaintext into logs.
- `list_meetings` must pass `problems` through to the UI. A corrupt record is a
  visible, non-destructive warning, not a silent omission.
- `get_settings`/`save_settings` are plaintext, as before; they never contain
  transcripts.

## Tauri shell integration (`src-tauri`)

Registered in the shell now (issue #137, decision in
`desktop/docs/windows-integration.md`):

| Command | Rust call | Request | Response |
| --- | --- | --- | --- |
| `recording_hotkey` | `integration::recording_hotkey` | — | `string \| null` |
| `set_recording_hotkey` | `integration::set_recording_hotkey` | `{ chord }` | the registered chord |
| `set_recording_state` | `integration::set_recording_state` | `{ recording, notify }` | `null` |

The shell emits these events to the UI:

| Event | Payload | When |
| --- | --- | --- |
| `recording://toggle` | `boolean` (currently recording) | Tray "Start/Stop recording" or the global hotkey |
| `recording://state` | `boolean` | After `set_recording_state`, as a mirror |
| `navigation://route` | `"settings"` | Tray "Settings" |
| `transcription://line` | `{ speaker, text, startSeconds, endSeconds }` | Live transcription produced a line while recording |

The hotkey is persisted in `biscotti-core` settings (`recording_hotkey`) and
the tray label follows the same recording state as the toolbar.

Also registered (issue #138, first slice):

| Command | Rust call | Request | Response |
| --- | --- | --- | --- |
| `list_meetings` | `commands::list_meetings` | — | `MeetingRow[]` (`{ id, title, startedUtc, endedUtc, durationSeconds, participants[], participantCount, summary, tags[], transcriptLineCount }`) |
| `get_meeting` | `commands::get_meeting` | `{ id }` | `MeetingDetailDto` (`{ id, title, startedUtc, endedUtc, processingStatus, summary, notes, actionItems[], tags[], calendarAttendees[], timestampedNotes[], transcript[] }`) |
| `get_settings` | `commands::get_settings` | — | `AppSettings` |
| `save_settings` | `commands::save_settings` | `{ settings }` | `AppSettings` |
| `start_recording` | `recording::start_recording` | `{ title? }` | `{ meetingId, startedUtc }` |
| `stop_recording` | `recording::stop_recording` | — | `{ meetingId, elapsedSeconds, micBytes, systemBytes, silenceWarnings }` |
| `recording_status` | `recording::recording_status` | — | `{ elapsedSeconds, micBytes, systemBytes, micRms, systemRms, silenceWarningActive, silenceWarnings, deviceWarnings[], liveLines } \| null` |
| `transcribe_meeting` | `transcription::transcribe_meeting` | `{ id }` | `{ meetingId, lineCount, durationSeconds }` |

Recording writes `mic.wav` and `sys.wav` in the meeting folder as authenticated
encrypted containers (`BISCWAV1`, AES-256-GCM frames, per-meeting key wrapped by
DPAPI) - see `desktop/docs/audio-encryption.md`. Starting creates the meeting
with status `recording`; stopping seals the files and sets it to
`transcriptionPending`. Live transcription runs while recording when the
selected Whisper model is downloaded: a background thread re-reads the growing
encrypted containers, feeds complete 30 s windows through `LiveWorker`, emits
`transcription://line` and saves the collected lines on stop (unless a final
transcript already exists).

The shell opens `biscotti-core`'s default store at startup and manages it as
`ShellStore` state. The frontend uses `list_meetings` when running under Tauri
and keeps fixtures in the plain browser preview.

## Boundaries

- No network access anywhere in `biscotti-core`; the audio, transcription,
  summarization and calendar slices keep their own crates.
- The data folder is `%LOCALAPPDATA%\BiscottiWin`; do not add paths to the
  frontend or commit anything from there.
- Audio encryption and playback are not part of this slice; `delete_meeting`
  removes the whole folder, including audio, because that is what the user asked
  for when deleting a meeting.
