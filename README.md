# Biscotti

Biscotti for Windows is a Rust and Tauri port of
[Biscotti for macOS](https://github.com/scosman/Biscotti), originally created by
[Steve Cosman](https://github.com/scosman). It records your microphone and
meeting audio separately, transcribes speech on your PC, and can summarize the
result with a local language model.

**Your meetings stay on your PC.** No account is required, no bot joins the
call, and audio, transcripts, summaries and models are never uploaded. Network
access is only used for model downloads and, if you connect one, your calendar.

## What it does

- **Record both sides of a meeting** - WASAPI microphone + system loopback,
  written as authenticated encrypted audio (`BISCWAV1`, AES-256-GCM with a
  DPAPI-wrapped per-meeting key).
- **Transcribe locally** - Whisper via whisper.cpp (CPU by default, optional
  CUDA build), live while recording and again for the final transcript.
- **Summarize locally** - Ollama on this PC produces the summary, action items,
  title and supported speaker names.
- **Review meetings** - searchable history, tags, transcript/summary/notes
  tabs, timestamp-linked playback, Markdown export and CSV import/export.
- **Connect calendars (optional)** - Google/Microsoft subscription links,
  Apple iCloud CalDAV, classic Outlook or a local `.ics` file; upcoming events
  feed the home screen and recording association.
- **Talk to your notes** - a read-only MCP server (`biscotti-mcp`) for MCP
  clients such as Claude Desktop or LM Studio.
- **Desktop conveniences** - tray icon, global recording shortcut, local
  notifications and single-instance launch.

## Layout

```text
desktop/            Tauri app (React UI) and the shell
  src/               React + TypeScript UI
  src-tauri/         Rust shell (tray, hotkey, commands)
  core/              models, encrypted storage, settings, audio container
  capture/           WASAPI microphone + loopback capture
  transcription/     Whisper engine, model store, live windows
  ai/                Ollama client, summaries, speaker matching
  calendar/          iCalendar, providers, protected connections
  mcp/               read-only MCP server binary
  docs/              decisions and guides for the Rust app
```

## Build and test

Prerequisites: Node 20+, a Rust toolchain, the MSVC C++ build tools and CMake
(whisper.cpp). Run the builds from a Visual Studio Developer shell.

```powershell
cd desktop
npm install
npm run build          # type-check + bundle the UI
cd src-tauri
cargo test             # shell tests (builds whisper.cpp on first run)
cargo check
```

Each crate is standalone and tested on its own:

```powershell
cd desktop/core; cargo test
```

Package a per-user ZIP (signed when the signing secrets are present):

```powershell
./tools/package-desktop.ps1 -Version 0.1.0
```

To build a GPU version that runs Whisper on an NVIDIA card, install the CUDA
toolkit and add `-Cuda`. The output is
`desktop/dist/Biscotti-<version>-win-x64-cuda.zip`, with the CUDA runtime DLLs
next to `Biscotti.exe`. The script opens the Visual Studio Developer shell by
itself, so a plain PowerShell window is enough:

```powershell
powershell -ExecutionPolicy Bypass -File tools\package-desktop.ps1 -Version 0.1.0 -Cuda
```

Unzip it, for example to `%LOCALAPPDATA%\Programs\Biscotti`, run
`Biscotti.exe`, and set Settings > Whisper runtime to Auto or GPU.

## Data and privacy

Meetings live in `%LOCALAPPDATA%\BiscottiWin` (protected meeting records and
encrypted audio). Models live beside them and are downloaded on demand.
Calendar credentials and subscription links are stored through the same
DPAPI-protected envelope. Nothing is sent to a server; the only local service
used is Ollama at `127.0.0.1:11434`.

## Upstream credit and licence

The original [Biscotti for macOS](https://github.com/scosman/Biscotti) is
copyright Steve Cosman and is licensed under
[PolyForm Perimeter 1.0.1](https://github.com/scosman/Biscotti/blob/f5f08c9c7cfb9811efcdb666bf65f9085cadcf6a/LICENSE.md).
The licence restricts providing competing products to others, even if a
competing product is free or ported to another platform. This Windows port is
for local/personal use; distribution requires the original author's permission.
