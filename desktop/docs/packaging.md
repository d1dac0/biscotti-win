# Packaging the Rust desktop app

**Status:** Accepted (implementation in progress, part of the cutover #138)

## Decision

Ship the Rust + Tauri app as a **per-user ZIP** first: `Biscotti.exe` plus a
short `RUNNING.txt`, produced by `tools/package-desktop.ps1` into
`desktop/dist/Biscotti-<version>-win-x64.zip` with a SHA-256 sidecar.

- No administrator rights: unzip and run.
- The WebView2 runtime is a Windows 10/11 system component; no runtime is
  bundled.
- Whisper models and the Ollama model are downloaded on first use from
  Settings, never in the package.
- Meeting data stays in `%LOCALAPPDATA%\BiscottiWin`, so upgrades replace the
  exe and keep the data.

The build needs the MSVC C++ toolchain and CMake for whisper.cpp. The script
enters the Visual Studio Developer environment through vswhere when it isn't
already in one.

## GPU (CUDA) ZIP

`tools/package-desktop.ps1 -Cuda` builds `--features cuda` and produces
`Biscotti-<version>-win-x64-cuda.zip` next to the CPU ZIP.

- **The CUDA runtime ships in the ZIP:** `cudart64_*`, `cublas64_*` and
  `cublasLt64_*` from the toolkit are copied next to `Biscotti.exe`. The exe
  imports them at load time, so without them it wouldn't start unless the
  toolkit's `bin\x64` folder was on `PATH`. These libraries are on NVIDIA's
  redistributable list. The NVIDIA driver (`nvcuda.dll`) is not shipped; the
  user's driver provides it.
- **Ninja is the CMake generator** for CUDA builds. The Visual Studio
  generator fails with an empty `CudaToolkitDir` (found in #193).
- **The ZIP is large:** cuBLAS adds several hundred MB. That cost is why the
  CPU ZIP stays the default, and the GPU ZIP is an opt-in build.

Alternatives considered: requiring the toolkit's `bin\x64` on `PATH` (it
breaks a double-click launch, and `PATH` order isn't under our control);
linking CUDA statically (whisper-rs/ggml link the CUDA libraries dynamically
on Windows); building through `tauri dev` (that's a developer loop, not a
standalone exe).

## Alternatives

- **MSI/NSIS installer via `tauri build`:** nicer install/uninstall story, but
  it adds a bundler toolchain and an uninstaller that must be careful with the
  data folder. The .NET app already had a ZIP package; matching it keeps the
  cutover simple. An installer can be added after parity.
- **Portable single exe only:** the frontend is embedded, but a README with the
  data location and WebView2 note is worth the extra file.
- **Bundling WebView2:** doubles the package for a runtime Windows already has.

## Why

- The product is per-user and local-first; a ZIP matches that and the existing
  release process (`docs/windows-release.md`).
- Keeping models out of the package keeps it small and lets users pick
  Whisper Small or Large v3 Turbo.

## Signing

Decided: the Rust/Tauri app is the release target, shipped as the per-user ZIP,
and `Biscotti.exe` is signed with the existing Windows signing certificate.

`tools/package-desktop.ps1 -Sign` uses `WINDOWS_SIGNING_PFX_BASE64` /
`WINDOWS_SIGNING_PFX_PASSWORD` (the same `windows-release` environment secrets
as the .NET release) and `signtool` with SHA-256 and a timestamp.
`.github/workflows/release-desktop.yml` builds, signs and publishes the ZIP on a
`desktop-v*` tag.

Until a signed release is published, SmartScreen may warn on first run of a
locally built exe.

## Verification

- `tools/package-desktop.ps1 -SkipBuild` was run against a release build:
  the ZIP contains `Biscotti.exe` (17.7 MB) and `RUNNING.txt`, and the SHA-256
  sidecar was written.
- The release exe is built with `cargo build --release` from the developer
  shell; the app itself is verified by the shell test suite.
- Not run: installing the ZIP on a clean machine (manual step).
