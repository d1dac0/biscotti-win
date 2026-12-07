# Windows integration in the Tauri shell

**Status:** Accepted (implementation in progress, issue #137)

## Decision

The Tauri shell owns the Windows integration through official plugins and
Tauri's built-in tray support:

- **Tray**: `tauri`'s `tray-icon` feature. The tray shows Biscotti's icon and a
  menu with *Show Biscotti*, *Start/Stop recording*, *Settings* and *Quit*.
  Left-clicking the icon shows the window. Closing the window hides it to the
  tray; quitting is explicit.
- **Global hotkey**: `tauri-plugin-global-shortcut`, registered from Rust (not
  from the webview). The chord is stored in `biscotti-core`'s settings
  (`recording_hotkey`, default `Ctrl+Alt+R`). A conflict keeps the app running
  and reports a message the Settings screen shows; it never crashes startup.
  Key auto-repeat is debounced to one toggle per 400 ms.
- **Notifications**: `tauri-plugin-notification`, sent from Rust with generic
  text only ("Recording started/stopped"). Windows notification settings and
  Focus Assist decide whether they show; the app never includes transcript or
  summary content.
- **Single instance**: `tauri-plugin-single-instance` registered first, so a
  second launch focuses the existing window instead of creating a second app.

The tray, the hotkey and the toolbar button all drive the same recording state.
The backend emits `recording://toggle`, the React app flips its state, then
calls `set_recording_state` back so the tray label, tooltip and optional
notification follow. Navigation requests use `navigation://route`.

## Commands and events

| Command | Request | Response |
| --- | --- | --- |
| `recording_hotkey` | - | `string \| null` |
| `set_recording_hotkey` | `{ chord }` | the registered chord |
| `set_recording_state` | `{ recording, notify }` | `null` |

| Event | Direction | Payload |
| --- | --- | --- |
| `recording://toggle` | shell → UI | `boolean` (currently recording) |
| `recording://state` | shell → UI | `boolean` (mirror after a change) |
| `navigation://route` | shell → UI | `"settings"` |

## Alternatives

- **Win32 `RegisterHotKey` + `NotifyIcon` directly** (what the WPF app did):
  more code and unsafe FFI for exactly what the maintained plugins provide.
- **Registering the shortcut from JavaScript**: the webview must be alive and
  the shortcut must work while the window is hidden, so Rust owns it.
- **Custom in-app notification window**: can interrupt the user even when
  Windows would suppress a notification; the platform notification respects
  Focus Assist.
- **A named mutex plus named pipe for single instance** (the .NET design): the
  single-instance plugin implements the same guarantee with a callback that
  focuses the existing window.

## Why

- The tray and global hotkey must keep working when the window is hidden, so
  they belong in the Rust process, not the webview.
- Generic notification text keeps meeting content out of the Windows
  notification history.
- Persisting the chord in the existing `biscotti-core` settings avoids a
  second settings file and keeps the .NET and Rust apps consistent during the
  transition.
- Tauri's official plugins are maintained with Tauri 2 and are the supported
  path on Windows.

## Scope split

This issue delivers the tray, hotkey, notifications and single instance.
Calendar providers and the MCP server were split into their own issues
(#147 and #148) because each is a full port of its own subsystem.

## Verification

- `cargo clippy -D warnings`, `cargo fmt --check` and `npm run build` are clean.
- `npm run tauri dev` starts the app, registers the tray and the hotkey.
- Manual checks that still need a person: pressing the chord while another app
  owns it (conflict message), Focus Assist suppression, and tray menu clicks.
  Those are recorded as skipped where they were not run.
