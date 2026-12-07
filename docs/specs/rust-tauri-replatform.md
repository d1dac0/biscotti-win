# Re-platform on Rust + Tauri with 1:1 macOS visual parity

**Status:** Accepted

## Decision

Replace the WPF/.NET desktop app with a Tauri 2 app: a Rust shell and a
React/TypeScript webview UI, with **no .NET in the shipped product**. Every
engine concern moves to Rust crates — meeting storage and encryption, WASAPI
capture, Whisper transcription, local summarization, tray/hotkey/calendar/MCP.

The macOS Biscotti app (`scosman/Biscotti`, SwiftUI) is the visual source of
truth. Its design tokens — palette, type ramp, 8-pt spacing, radii, shadows and
chrome — are reproduced exactly, including light and dark values.

The legacy `Biscotti.Win`, `Biscotti.Core` and `Biscotti.Mcp` projects stay
buildable and unchanged until parity, then are deleted in one cutover PR.
New code lives under `desktop/`:

- `desktop/` — Tauri app (React UI, `src-tauri/` Rust shell)
- `desktop/core` — meetings, storage, DPAPI-equivalent encryption, search
- `desktop/capture` — WASAPI microphone + loopback capture
- `desktop/transcription` — Whisper, model management
- `desktop/ai` — Ollama client, summaries, speaker mapping

Phases and issues: #132 (shell + design system), #133 (data), #134 (capture),
#135 (transcription), #136 (AI), #137 (Windows integration), #138 (cutover).

## Alternatives

**Keep `.NET` as a sidecar behind the Tauri UI.** Fastest route to the new look
and zero regression risk in capture/transcription, but the user explicitly asked
for no .NET, and it ships two runtimes, two signing stories and a permanent IPC
contract to maintain.

**WinUI 3 / WinAppSDK rewrite.** Native on Windows, but keeps C# and cannot
express the macOS chrome, typography and spacing at pixel parity — the stated
goal — without the same custom drawing work.

**Restyle the existing WPF screens.** XAML cannot reproduce the Mac type ramp,
0.5 px hairlines, translucent sidebar and custom traffic lights closely enough,
and the request is a re-platform, not a restyle.

## Why

- A webview UI is the only practical way to reproduce a SwiftUI design system
  pixel-for-pixel on Windows, and it can be inspected in a plain browser for
  screenshots and regression comparison.
- Tauri keeps the binary small, uses the OS WebView2 runtime already present on
  Windows 10/11, and gives Rust direct access to WASAPI, DPAPI and the tray.
- Separate crates keep the UI independent of the engine and let capture,
  transcription and storage be tested without audio hardware or a network,
  mirroring the existing `Biscotti.Core` / `Biscotti.Tests` split.
- A phased cutover keeps a working app available the whole time; the legacy app
  reads the same `%LOCALAPPDATA%\BiscottiWin` data the new one will migrate.

## Consequences

- Two desktop apps temporarily; CI/build must cover both until #138.
- **Fonts:** Newsreader Display and JetBrains Mono are OFL and can be bundled.
  SF Pro is not redistributable, so Inter is the substitute; check metric drift
  on headings and buttons.
- **Licence:** `scosman/Biscotti` is PolyForm Perimeter 1.0.1, whose competition
  clause explicitly includes ports to another platform or language. Local and
  personal builds are unaffected; distributing this port needs the author's
  permission. The "no copying of source, artwork or bundled fonts" wording in
  `mac-parity-ui-alignment.md` and `windows-dark-palette.md` was scoped to those
  WPF tasks; this decision is the newer, explicit direction and supersedes that
  constraint for this re-platform.
- Capture and transcription are the risky parts: Whisper.net behaviour, CUDA
  runtime loading and WASAPI loopback all need equivalent Rust implementations
  before parity is real.
- User data must survive the cutover; #133 reads the existing folder and #138
  proves a migrated meeting opens.

## Validation plan

- Every phase lands as a runnable app: `cargo test` for engine crates, plus
  `npm.cmd run build` and `npm.cmd run tauri dev` for the shell.
- #132 ships light and dark Home screenshots from the running UI.
- #138 runs the full walkthrough (record → transcribe → summarize → reopen) and
  verifies a legacy meeting opens in the new app.
