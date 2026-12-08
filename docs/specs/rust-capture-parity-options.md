# Rust capture ports per-app loopback and echo cancellation

**Status:** Accepted

Issue: #177

## Decision

The Rust capture crate keeps whole-device WASAPI loopback as its default, and ports the two .NET capture features in follow-up slices instead of dropping them:

- **Per-app loopback** uses `ActivateAudioInterfaceAsync` with
  `AUDIOCLIENT_ACTIVATION_PARAMS` (`AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK`,
  `TargetProcessId`, `ProcessLoopbackMode`) against
  `VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK`, then opens the resulting
  `IAudioClient` as a normal loopback capture stream. The selected process is
  per recording. On Windows versions without process loopback, or when the
  process exits, capture falls back to device loopback and says so in the
  recording status.
- **Microphone echo cancellation** requests the Windows communications
  processing pipeline with `IAudioClient2::SetClientProperties`
  (`AudioCategory_Communications`) before `Initialize`, then, after it, gets
  `IAcousticEchoCancellationControl` from `IAudioClient::GetService` and calls
  `SetEchoCancellationRenderEndpoint` with the selected output endpoint. When
  the endpoint does not expose the control (Windows 11 22H2 is the minimum), the
  microphone is still recorded, and the status says echo cancellation is
  unavailable. Separate channels are never claimed to cancel echo by
  themselves.

`docs/specs/per-app-loopback-capture.md` and
`docs/specs/windows-microphone-echo-control.md` stay the behavioral reference;
only their .NET implementation notes are replaced by this Rust path.

## Scope of the first slice

Implemented: process-tree capture through `ActivateAudioInterfaceAsync` on the
process-loopback virtual device (the activation blob is allocated with the COM
allocator because Windows frees it after activation), start-time fallback to
whole-device loopback with a `ProcessLoopbackFallback` device warning, the
communications-mode request on the microphone, and the
`IAcousticEchoCancellationControl` reference when the endpoint exposes it
(Windows 11 22H2+). The echo status is reported per recording instead of being
claimed.

Not yet: re-opening device loopback when the target process exits *during* a
recording. That channel then stops and reports its error, while the microphone
keeps recording. A process-exit watcher can add the mid-recording fallback
later without changing the request shape.

## Alternatives

- **Document both as not possible:** rejected. The `windows` crate already
  exposes the interfaces used above, and the .NET app shipped both features on
  the same OS APIs, so "not possible" would be false.
- **Port both in #177:** rejected because each needs real audio hardware to
  verify, and #177's user-visible deliverable is onboarding readiness. Landing
  unverified COM capture paths would be worse than a recorded decision.
- **Bundle a software AEC engine (WebRTC):** rejected for the reasons in the
  .NET decision: native runtime packaging, clock synchronization between the
  separately clocked channels, delay estimation and device changes.

## Why

Onboarding must reflect what a recording will really do, so #177 adds a check that opens both default channels briefly: a denied Windows microphone permission fails `IAudioClient::Initialize` with `E_ACCESSDENIED`, which no amount of device enumeration can see. Keeping the two capture features on the follow-up list preserves the .NET app's behavior instead of silently regressing it, and each slice can be verified on hardware with the existing headphones-versus-speakers walkthrough.
