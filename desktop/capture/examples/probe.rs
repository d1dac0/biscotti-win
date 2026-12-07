//! Manual hardware probe: lists audio devices and records a few seconds of
//! microphone plus system loopback into two WAV files.
//!
//! ```text
//! cargo run --example probe -- 10 .\probe-output
//! ```
//!
//! The first argument is the duration in seconds (default 10), the second the
//! output directory (default the current directory). Nothing leaves the
//! machine: the WAV files are written locally.

#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use biscotti_capture::engine::{CaptureEngine, WindowsCaptureEngine};
    use biscotti_capture::session::{DualChannelRecorder, RecordingRequest};
    use biscotti_capture::wav_writer::{WavSpec, WavWriter};

    let seconds: u64 = std::env::args()
        .nth(1)
        .and_then(|value| value.parse().ok())
        .unwrap_or(10);
    let output_dir = std::path::PathBuf::from(
        std::env::args()
            .nth(2)
            .unwrap_or_else(|| ".".to_string()),
    );
    std::fs::create_dir_all(&output_dir)?;

    let engine: Arc<dyn CaptureEngine> = Arc::new(WindowsCaptureEngine::new());
    let snapshot = engine.enumerate()?;
    println!("Capture endpoints:");
    for device in &snapshot.microphones {
        let marker = if snapshot.default_microphone.as_deref() == Some(&device.endpoint_id) {
            "*"
        } else {
            " "
        };
        println!(" {marker} {}  {}", device.name, device.endpoint_id);
    }
    println!("Render endpoints:");
    for device in &snapshot.outputs {
        let marker = if snapshot.default_output.as_deref() == Some(&device.endpoint_id) {
            "*"
        } else {
            " "
        };
        println!(" {marker} {}  {}", device.name, device.endpoint_id);
    }

    let microphone_path = output_dir.join("probe-mic.wav");
    let loopback_path = output_dir.join("probe-sys.wav");
    let recorder = DualChannelRecorder::start(
        engine,
        RecordingRequest::default(),
        Box::new(WavWriter::create(&microphone_path, WavSpec::MONO_16K)?),
        Box::new(WavWriter::create(&loopback_path, WavSpec::MONO_16K)?),
    )?;
    println!(
        "Recording {seconds}s from {} and {}",
        recorder.devices().microphone.name,
        recorder.devices().output.name
    );

    let deadline = Instant::now() + Duration::from_secs(seconds);
    let mut reported = 0;
    while Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(500));
        let status = recorder.status();
        println!(
            "{:>5.1}s  mic {:>8} B rms {:.3} | sys {:>8} B rms {:.3}{}",
            status.elapsed.as_secs_f64(),
            status.microphone.bytes,
            status.microphone.rms,
            status.loopback.bytes,
            status.loopback.rms,
            if status.silence_warning_active {
                "  [system audio silent]"
            } else {
                ""
            }
        );
        for warning in &status.device_warnings[reported..] {
            println!("  warning: {}", warning.message());
        }
        reported = status.device_warnings.len();
    }

    let summary = recorder.stop();
    println!(
        "Stopped after {:.1}s: mic {} frames ({} B), loopback {} frames ({} B)",
        summary.elapsed.as_secs_f64(),
        summary.microphone.frames,
        summary.microphone.bytes,
        summary.loopback.frames,
        summary.loopback.bytes
    );
    if let Some(skew) = summary.start_skew() {
        println!("Start skew between channels: {skew:?}");
    }
    if let Some(error) = &summary.microphone.error {
        println!("Microphone error: {error}");
    }
    if let Some(error) = &summary.loopback.error {
        println!("Loopback error: {error}");
    }
    println!("Wrote {}", microphone_path.display());
    println!("Wrote {}", loopback_path.display());
    Ok(())
}

#[cfg(not(windows))]
fn main() {
    eprintln!("The capture probe requires Windows (WASAPI).");
}
