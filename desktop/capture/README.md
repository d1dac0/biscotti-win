# biscotti-capture

Dual-channel WASAPI capture for Biscotti's Rust re-platform: the microphone and
the system output (loopback) as two independent channels, downmixed and
resampled to 16 kHz mono 16-bit PCM, streamed into a caller-supplied sink.

```text
mic endpoint ──► WASAPI capture thread ──► ring ──► DualChannelRecorder ──► Sink (WAV, encrypting sink, …)
system output ─► WASAPI loopback thread ─► ring ──►        │
                                                  monitor: elapsed, bytes, RMS, 30 s silence warnings,
                                                           device-change warnings
```

## Layers

| Module | Responsibility |
| --- | --- |
| `devices` | Render/capture endpoint enumeration, stable endpoint IDs, default-device resolution with recovery, mid-recording change warnings. |
| `engine` | `CaptureEngine` / `CaptureStream` traits, the Windows WASAPI implementation, and `FakeEngine` for hardware-free tests. |
| `wasapi_common` | Shared WASAPI machinery: event-driven shared-mode clients, format probing, `f32` conversion. |
| `wasapi_mic` / `wasapi_loopback` | The two endpoint kinds (the loopback client listens to a render endpoint). |
| `resample` | Anti-alias downmixer: 4 cascaded RBJ biquads before decimation, Bresenham emit schedule. Mirrors `Biscotti.Core/Audio/AntiAliasDecimator.cs`. |
| `ring` | Bounded ring buffer with blocking pop, timeout and close-wakeup. |
| `monitor` | Elapsed/bytes/RMS/peak/gap statistics and the 30-second loopback silence monitor. |
| `wav_writer` | Streaming 16-bit PCM WAV writer behind the `Sink` trait. |
| `session` | `DualChannelRecorder` wiring devices, streams, resampling, monitors and sinks. |

Storage and encryption deliberately live outside this crate: the recorder only
writes through `Sink`, so `biscotti-core` (or an encrypting sink) can own the
bytes.

## Usage

```rust
let engine: Arc<dyn CaptureEngine> = Arc::new(WindowsCaptureEngine::new());
let recorder = DualChannelRecorder::start(
    engine,
    RecordingRequest::default(),
    Box::new(WavWriter::create("mic.wav", WavSpec::MONO_16K)?),
    Box::new(WavWriter::create("sys.wav", WavSpec::MONO_16K)?),
)?;
std::thread::sleep(Duration::from_secs(10));
let summary = recorder.stop();
```

`RecordingRequest` selects devices (`DeviceSelection::Default` follows the
Windows default), the silence timeout, read timeout, ring size and watch
interval. `status()` returns a `RecordingStatus` snapshot for the UI.

## Probe

`cargo run --example probe` lists the active devices and, when given
`--record 10`, records 10 seconds of microphone and loopback into `mic.wav` /
`sys.wav` in the current directory.

## Tests

`cargo test` is hardware-free: `FakeEngine` covers the recorder, the resampler's
frequency response and emit schedule are checked numerically, and the WAV writer
round-trips through real files.

## Not covered yet

- Per-app loopback capture (`AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK`).
- Microphone echo cancellation / communications-mode AEC.
- An encrypting `Sink` implementation.
