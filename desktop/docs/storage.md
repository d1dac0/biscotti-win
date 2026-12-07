# Rust storage: encryption envelope, atomic writes, migration

**Status:** Accepted (issue #133)

Notes for the Rust data layer in `desktop/core`. This file records the choices
that a later session should not have to re-derive. The code is the reference for
details; this is the why.

## Decision: DPAPI for the current user, wrapped in a versioned envelope

`meeting.json` is encrypted with Windows DPAPI (`CryptProtectData`,
`CRYPTPROTECT_UI_FORBIDDEN`, current-user scope) and stored as:

```text
v1:<standard base64 of the DPAPI blob>
```

DPAPI keeps the key in the Windows profile, so the app never holds a passphrase
and the data is unreadable to other Windows users on the same machine and to the
same user on another machine. The `v1:` prefix makes the format self-describing:
an unknown version is refused with a clear error instead of being misread, and
the file stays inspectable text (no binary marker to trip over in tooling).

### Alternatives

- **AES-256-GCM with a DPAPI-wrapped key** (what the audio container does). It
  would give explicit authenticated framing, but it adds a key file, a second
  failure mode, and its own envelope — for a few-kilobyte JSON document, DPAPI's
  own integrity check is enough.
- **SQLite/SQLCipher for the whole store.** A much larger migration, a new
  dependency for the audio-adjacent layers, and it changes the folder layout that
  the .NET app and users' backups already rely on.
- **No encryption, relying on NTFS ACLs.** Contradicts the product promise and
  the existing behaviour; a copied folder would leak every transcript.

### Why

It is the same protection the shipped app already uses, so existing files keep
working and there is no key migration. DPAPI also authenticates: a flipped byte
fails to decrypt, which the tests assert.

## Decision: the .NET container is read-only for compatibility

The shipped app writes `BISCOTTI-DPAPI:1\n` followed by the raw blob. The Rust
reader accepts that marker as well as `v1:`, so existing data folders load with
no conversion step.

New writes always use `v1:`. The old app cannot read `v1:` files, so **do not
point both builds at the same data folder once the Rust app has saved a
meeting**; the old app will report those records as unreadable. This is
acceptable because the Rust build replaces the WPF app rather than running
beside it, and it avoids carrying the binary marker forward forever.

## Decision: atomic write with read-back verification

`Store::save` and `Store::save_settings` never write in place:

1. serialize and encrypt;
2. write a uniquely named temp file next to the target
   (`meeting.json.tmp-<pid>-<n>`), opened with `create_new`;
3. `File::sync_all` so the bytes reach disk before the rename;
4. read the temp file back and decrypt it, comparing with the plaintext;
5. `fs::rename` over the target (on Windows this is `MoveFileEx` with
   `MOVEFILE_REPLACE_EXISTING`, an atomic directory-entry swap);
6. remove the temp file on any failure.

A crash at any point leaves the previous `meeting.json` intact, and a reader
never sees a half-written record. The read-back step costs one decrypt of a
small file and catches a bad protection call before it replaces a good record.

### Alternatives

- **Write to a fixed `meeting.json.tmp`.** Simpler, but two writers (or a
  leftover temp) collide. The unique suffix is free.
- **Write and rename without verification.** Faster, but a protection failure
  would silently replace good data with garbage.
- **Journal/WAL.** Overkill for one small document per meeting.

## Decision: a damaged record is reported, never repaired

`Store::list` returns `MeetingList { meetings, problems }`. A folder whose
`meeting.json` is truncated, tampered with, has a valid envelope around invalid
JSON, or whose record id disagrees with its folder name becomes a `LoadProblem`
with the path and id. The remaining meetings still load, and the broken file is
left byte-for-byte as it was.

The app should surface the problem ("this meeting could not be read; the file
was left untouched") rather than hide the folder or delete it. Silent repair
would either destroy evidence or overwrite a file the user might still rescue.

A `load(id)` of that meeting returns the underlying error, so an explicit open
fails loudly while the list stays usable.

## Decision: PascalCase on disk, camelCase accepted on input

The .NET files use PascalCase keys and integer enum values. The Rust models
serialize exactly that, so the existing app can still read what the Rust app
writes and the two shapes never diverge in one folder. Deserialization also
accepts camelCase spellings and missing fields, which keeps hand-edited files
and newer callers working.

`SearchHit` and `TagSummary` are the exception: they are never persisted and
serialize camelCase, ready for the Tauri IPC layer. The Tauri slice should map
`Meeting` to a camelCase DTO when it needs to hand a meeting to the frontend;
the crate does not carry two versions of every model.

## Migration from the existing folder

There is nothing to run. `Store::open_default()` reads
`%LOCALAPPDATA%\BiscottiWin\Meetings` directly:

- records written by any DPAPI-era .NET build load unchanged (tested with a
  captured PascalCase fixture);
- `settings.json` loads with the same keys and defaults; unknown keys are
  ignored and missing keys fall back to defaults;
- audio files and `meeting.md` are ignored by this crate and stay where they
  are;
- the first save of an existing meeting rewrites it as `v1:`, after which the
  old app can no longer read that one record (see above).

## Intentionally not covered yet

- **Plaintext pre-DPAPI records.** The reader only accepts protected envelopes.
  A record from a build older than the DPAPI work fails with a clear
  `BadEnvelope` problem instead of being guessed at. The shipped app already
  migrated such files on read; if one turns up, run a build that predates this
  port once, or add an explicit migration command.
- **`meeting.md`.** Not regenerated on save. Existing copies are preserved and
  deleted with the meeting folder, but they go stale. Regenerate on export or
  drop the file once the Tauri UI renders meetings itself.
- **Audio.** `mic.wav` / `sys.wav` encryption and playback stay in the audio
  layer (`Biscotti.Core.Audio.EncryptedAudioFile` today); this crate only
  deletes the folder.
- **Speaker memory and CSV transfer.** `SpeakerMemoryStore` and
  `MeetingTransfer` are separate slices.
- **Concurrency.** One process owns a data folder. Two writers to the same
  meeting are last-write-wins; the atomic rename guarantees a whole record, not
  a merge.
- **Non-Windows.** The crate compiles elsewhere for development, but protection
  returns `UnsupportedPlatform`. macOS needs its own keychain-backed
  implementation before the port targets it.
- **Search indexing.** Deliberate: the .NET app searches in memory and never
  writes an index, and this crate keeps that property (asserted by a test).
