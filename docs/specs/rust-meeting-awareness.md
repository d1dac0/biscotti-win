# Rust meeting awareness: app detection, tray offers and update checks

**Status:** Accepted

Issue: #175

## Decision

- **Meeting-app detection is process-based and offer-only.** The shell looks for known conferencing executables (Microsoft Teams, Zoom, Webex) and puts a "Record in <app>" item in the tray. Detection never starts a recording and never claims that a call is active: Windows exposes no shared call-state API, as recorded in [controllable recording auto-stop](controllable-recording-auto-stop.md).
- **Tray upcoming offers read the calendar service snapshot.** The tray shows at most the next three timed events starting within twelve hours, honoring `CalendarTrayNavigation`, and each item carries the stable event id. The frontend re-fetches the upcoming list and resolves that id before starting, so expired or cancelled events do nothing.
- **Auto-stop follows the accepted [controllable recording auto-stop](controllable-recording-auto-stop.md) behaviour.** After the loopback channel is armed by meaningful audio and stays quiet for five minutes, a thirty-second countdown appears in the window and tray. New output cancels it, Keep recording disables it for that recording, and expiry stops and saves the meeting. The controller lives in the capture crate so its transitions are tested with injected timestamps.
- **The update check is manual and metadata-only.** It reads the public GitHub releases API, compares the tag with the compiled version, and reports the result or opens the releases page. No meeting data, settings, device names or identifiers are sent, and nothing is downloaded or installed by the check.

## Alternatives

- Infer call state from audio sessions or meeting processes: rejected; session state is not call state, and a running app does not mean a meeting started.
- Persist calendar offers and trust them later: rejected; a stale offer could record against a cancelled or moved event.
- Bundle the Tauri updater plugin: deferred until releases are signed and a release channel exists; a manual check needs no updater infrastructure.
- Detect meeting apps through UI automation of each vendor: rejected as fragile, per-vendor work that needs maintenance and permissions.

## Why

These keep the Mac parity features on Windows without inventing permissions or call state Windows does not expose. Every network touch stays limited to public release metadata, and every recording start remains an explicit user action.
