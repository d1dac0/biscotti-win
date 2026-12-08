# Rust audio capture

**Status:** Accepted (implementation in progress, issue #134)

## Decision

The Rust re-platform captures audio with shared-mode WASAPI through the
`windows` crate, in two independent streams: a capture endpoint for the
microphone and a loopback stream on the render endpoint for system audio. Each
stream is converted to `f32`, downmixed to mono, filtered by four cascaded RBJ
Butterworth biquads, and decimated to 16 kHz with a Bresenham emit schedule.
The behaviour is a port of `Biscotti.Core/Audio/AntiAliasDecimator.cs` and
`DualChannelRecorder.cs`.

Capture code lives in a standalone crate, `desktop/capture`, behind
`CaptureEngine` / `CaptureStream` traits so the recorder, monitors and sinks can
be tested with `FakeEngine` and no audio hardware.

## Alternatives

- **Exclusive-mode WASAPI:** lower latency, but takes the device away from the
  meeting app and fails without exclusive permissions. Shared mode matches the
  .NET recorder and keeps the system's own processing intact.
- **cpal:** portable, but it hides the WASAPI loopback/device-notification
  details the product needs (default-device recovery, session changes, device
  identity), so we would end up writing the same code on top of it.
- **Windows Audio Session API (WASAPI) via winrt bindings:** heavier dependency;
  the `windows` crate already covers COM, endpoints and activation.

## Why

- Shared-mode loopback is the only way to record any meeting app without a bot
  joining the call, which is the product promise.
- Keeping the filter identical to the .NET implementation means the transcription
  input does not change when the engine moves, so quality regressions are
  attributable to the port, not the audio path.
- The trait split keeps tests deterministic on machines with no audio devices
  (the CI runner has none), matching the existing `Biscotti.Core` test strategy.

## Scope of this slice

Implemented: device enumeration and default resolution, mic + loopback streams,
anti-alias resampling, ring buffers, gap/start-offset tracking, RMS and 30 s
silence warnings, a 30 s auto-stop countdown after five quiet minutes, device-
change warnings, WAV sink, dual-channel recorder with start/stop/status, a
first-run access probe (`access::probe`), and a manual probe example.

The access probe opens both default channels briefly. A denied Windows
microphone permission surfaces there as an open error (`E_ACCESSDENIED`), not
as a missing device.

Deferred: nothing from the original scope. Per-app loopback is available when a
recording request names a process (`ActivateAudioInterfaceAsync` process-tree
capture), and the microphone asks Windows for communications-mode AEC with the
selected output as reference when the endpoint exposes it. The remaining
hardening is tracked in
[rust capture parity options](../../docs/specs/rust-capture-parity-options.md).
