//! Shared WASAPI machinery for the microphone and loopback streams.
//!
//! Both channels use shared-mode WASAPI in the device mix format and convert to
//! `f32` before handing samples to the crate's anti-alias resampler. Shared
//! mode is deliberate: it works without exclusive-mode permissions, matches
//! what the .NET recorder captured, and keeps the system's own processing
//! (including any communications-mode echo cancellation) intact.
//!
//! Capture runs on a dedicated thread that owns the COM interfaces. The public
//! [`WasapiStream`] only exposes a bounded ring, a stop flag and the format, so
//! callers never touch raw WASAPI handles.

use std::ffi::c_void;
use std::ptr;
use std::slice;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, HANDLE, RPC_E_CHANGED_MODE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY, AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED,
    AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_LOOPBACK, DEVICE_STATE_ACTIVE,
    IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator, WAVEFORMATEX,
    WAVEFORMATEXTENSIBLE, eCapture, eConsole, eRender,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::{GUID, HSTRING, PCWSTR};

use crate::devices::CaptureKind;
use crate::engine::{CaptureFormat, CaptureStream};
use crate::error::{CaptureError, Result};
use crate::ring::{AudioRing, PopResult, SharedRing};

const KSDATAFORMAT_SUBTYPE_PCM: GUID =
    GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71);
const KSDATAFORMAT_SUBTYPE_IEEE_FLOAT: GUID =
    GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);
const WAVE_FORMAT_PCM: u16 = 0x0001;
const WAVE_FORMAT_IEEE_FLOAT: u16 = 0x0003;
const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;

/// Startup deadline for the first microphone packet, mirroring the .NET
/// recorder's bounded startup interval.
const STARTUP_TIMEOUT: Duration = Duration::from_secs(2);
const SETUP_TIMEOUT: Duration = Duration::from_secs(3);
const RING_SECONDS: u32 = 2;
const WAIT_SLICE_MS: u32 = 100;
const POLL_INTERVAL: Duration = Duration::from_millis(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SampleFormat {
    F32,
    I16,
    I32,
}

#[derive(Debug, Clone, Copy)]
struct DeviceFormat {
    sample_rate: u32,
    channels: u16,
    sample_format: SampleFormat,
}

/// Opens a shared-mode capture stream.
pub(crate) fn open_stream(
    kind: CaptureKind,
    endpoint_id: Option<&str>,
    buffer_duration: Duration,
) -> Result<WasapiStream> {
    let ring = Arc::new(AudioRing::new(ring_capacity()));
    let stop = Arc::new(AtomicBool::new(false));
    let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<CaptureFormat>>(1);

    let endpoint = endpoint_id.map(str::to_string);
    let device_id = endpoint
        .clone()
        .unwrap_or_else(|| format!("windows-default-{}", kind.label()));
    let thread_ring = Arc::clone(&ring);
    let thread_stop = Arc::clone(&stop);
    let handle = thread::Builder::new()
        .name(format!("biscotti-wasapi-{}", kind.label()))
        .spawn(move || {
            capture_thread(
                kind,
                endpoint.as_deref(),
                buffer_duration,
                &thread_ring,
                &thread_stop,
                &ready_tx,
            );
        })?;

    match ready_rx.recv_timeout(SETUP_TIMEOUT) {
        Ok(Ok(format)) => Ok(WasapiStream {
            format,
            device_id,
            ring,
            stop,
            thread: Some(handle),
            last_dropped: 0,
        }),
        Ok(Err(error)) => {
            stop.store(true, Ordering::SeqCst);
            let _ = handle.join();
            Err(error)
        }
        Err(_) => {
            stop.store(true, Ordering::SeqCst);
            ring.close_with_error("WASAPI setup did not finish in time");
            let _ = handle.join();
            Err(CaptureError::Windows(
                "WASAPI setup did not finish within three seconds".to_string(),
            ))
        }
    }
}

fn ring_capacity() -> usize {
    // 2 s of 48 kHz stereo, the usual shared-mode mix format.
    (48_000 * 2 * RING_SECONDS) as usize
}

fn capture_thread(
    kind: CaptureKind,
    endpoint_id: Option<&str>,
    buffer_duration: Duration,
    ring: &AudioRing,
    stop: &AtomicBool,
    ready: &mpsc::SyncSender<Result<CaptureFormat>>,
) {
    let _apartment = match ComApartment::init() {
        Ok(apartment) => apartment,
        Err(error) => {
            let _ = ready.send(Err(error));
            ring.close();
            return;
        }
    };

    // SAFETY: the COM apartment is initialised for this thread and every
    // interface created below is released before this function returns.
    let mut capture = match unsafe { setup_capture(kind, endpoint_id, buffer_duration) } {
        Ok(capture) => capture,
        Err(error) => {
            let _ = ready.send(Err(error));
            ring.close();
            return;
        }
    };
    let _ = ready.send(Ok(capture.format));

    // SAFETY: `capture` owns live WASAPI interfaces for the whole loop.
    unsafe { run_capture_loop(&mut capture, ring, stop) };

    // SAFETY: event and client come from setup_capture and are used once.
    unsafe {
        let _ = capture.client.Stop();
        if !capture.event.is_invalid() {
            let _ = CloseHandle(capture.event);
        }
    }
    ring.close();
}

struct ActiveCapture {
    client: IAudioClient,
    capture: IAudioCaptureClient,
    event: HANDLE,
    format: CaptureFormat,
    device_format: DeviceFormat,
    event_driven: bool,
}

// SAFETY: all members are used from the capture thread only. HANDLE is a raw
// pointer but is created and closed on the same thread.
unsafe impl Send for ActiveCapture {}

unsafe fn setup_capture(
    kind: CaptureKind,
    endpoint_id: Option<&str>,
    buffer_duration: Duration,
) -> Result<ActiveCapture> {
    // SAFETY: the caller initialised COM for this thread.
    let enumerator: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.map_err(|error| {
            CaptureError::DeviceEnumeration(error.message().to_string())
        })?;

    let flow = match kind {
        CaptureKind::Microphone => eCapture,
        CaptureKind::Loopback => eRender,
    };
    let device = match endpoint_id {
        Some(id) if !id.is_empty() => unsafe { enumerator.GetDevice(&HSTRING::from(id)) },
        _ => unsafe { enumerator.GetDefaultAudioEndpoint(flow, eConsole) },
    }
    .map_err(|error| {
        CaptureError::DeviceUnavailable(format!(
            "{} endpoint could not be opened: {}",
            kind.label(),
            error.message()
        ))
    })?;

    // SAFETY: device is live.
    let state = unsafe { device.GetState() }.map_err(|error| {
        CaptureError::DeviceUnavailable(format!("device state could not be read: {}", error.message()))
    })?;
    if state != DEVICE_STATE_ACTIVE {
        return Err(CaptureError::DeviceUnavailable(
            "the selected device is no longer active".to_string(),
        ));
    }

    // SAFETY: device is live; the interface is released with the struct.
    let client: IAudioClient = unsafe { device.Activate(CLSCTX_ALL, None) }.map_err(|error| {
        CaptureError::Windows(format!("audio client could not be activated: {}", error.message()))
    })?;

    // SAFETY: the returned format block is owned by this call and freed below.
    let mix_format = unsafe { client.GetMixFormat() }.map_err(|error| {
        CaptureError::UnsupportedFormat(format!("mix format unavailable: {}", error.message()))
    })?;
    let device_format = match unsafe { parse_format(mix_format) } {
        Ok(format) => format,
        Err(error) => {
            unsafe { CoTaskMemFree(Some(mix_format as *const c_void)) };
            return Err(error);
        }
    };
    let format = CaptureFormat::new(device_format.sample_rate, device_format.channels);

    let mut flags = AUDCLNT_STREAMFLAGS_EVENTCALLBACK;
    if kind == CaptureKind::Loopback {
        flags |= AUDCLNT_STREAMFLAGS_LOOPBACK;
    }
    let buffer = hns_units(buffer_duration);
    // SAFETY: mix_format is a valid WAVEFORMATEX for the shared-mode device.
    let initialised = unsafe {
        client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, buffer, 0, mix_format, None)
    };
    let mut event_driven = true;
    if let Err(error) = initialised {
        // Some loopback drivers reject event-driven shared mode; fall back to
        // polling the packet size instead of failing the recording.
        let fallback_flags = flags & !AUDCLNT_STREAMFLAGS_EVENTCALLBACK;
        // SAFETY: same arguments as above, minus the event flag.
        let fallback = unsafe {
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                fallback_flags,
                buffer,
                0,
                mix_format,
                None,
            )
        };
        if let Err(fallback_error) = fallback {
            unsafe { CoTaskMemFree(Some(mix_format as *const c_void)) };
            return Err(CaptureError::Windows(format!(
                "audio client could not be initialised: {} (fallback: {})",
                error.message(),
                fallback_error.message()
            )));
        }
        event_driven = false;
    }
    unsafe { CoTaskMemFree(Some(mix_format as *const c_void)) };

    // SAFETY: manual-reset false, initially unsignalled, unnamed event.
    let event = unsafe { CreateEventW(None, false, false, PCWSTR::null()) }.map_err(|error| {
        CaptureError::Windows(format!("capture event could not be created: {}", error.message()))
    })?;
    if event_driven {
        // SAFETY: event is live and was created for this client.
        if let Err(error) = unsafe { client.SetEventHandle(event) } {
            unsafe { let _ = CloseHandle(event); };
            return Err(CaptureError::Windows(format!(
                "capture event could not be attached: {}",
                error.message()
            )));
        }
    }

    // SAFETY: client was initialised above.
    let capture: IAudioCaptureClient = match unsafe { client.GetService() } {
        Ok(capture) => capture,
        Err(error) => {
            unsafe { let _ = CloseHandle(event); };
            return Err(CaptureError::Windows(format!(
                "capture service unavailable: {}",
                error.message()
            )));
        }
    };
    // SAFETY: client is initialised and the capture service is attached.
    if let Err(error) = unsafe { client.Start() } {
        unsafe { let _ = CloseHandle(event); };
        return Err(CaptureError::Windows(format!(
            "capture could not start: {}",
            error.message()
        )));
    }

    if kind == CaptureKind::Microphone {
        // The microphone must actually deliver a packet; loopback may stay
        // silent legitimately while nothing is playing.
        let deadline = Instant::now() + STARTUP_TIMEOUT;
        loop {
            let pending = unsafe { capture.GetNextPacketSize() }.unwrap_or(0);
            if pending > 0 {
                break;
            }
            if Instant::now() >= deadline {
                unsafe {
                    let _ = client.Stop();
                    let _ = CloseHandle(event);
                }
                return Err(CaptureError::Windows(
                    "the microphone did not provide audio within two seconds".to_string(),
                ));
            }
            thread::sleep(POLL_INTERVAL);
        }
    }

    Ok(ActiveCapture {
        client,
        capture,
        event,
        format,
        device_format,
        event_driven,
    })
}

unsafe fn run_capture_loop(capture: &mut ActiveCapture, ring: &AudioRing, stop: &AtomicBool) {
    let mut scratch: Vec<f32> = Vec::with_capacity(16_384);
    while !stop.load(Ordering::Relaxed) {
        if capture.event_driven {
            // SAFETY: event is a live handle owned by ActiveCapture.
            let signalled = unsafe { WaitForSingleObject(capture.event, WAIT_SLICE_MS) };
            if signalled == WAIT_TIMEOUT {
                continue;
            }
            if signalled != WAIT_OBJECT_0 {
                ring.close_with_error("the audio capture event failed");
                return;
            }
        } else {
            thread::sleep(POLL_INTERVAL);
        }

        loop {
            // SAFETY: capture client is live and initialised.
            let pending = match unsafe { capture.capture.GetNextPacketSize() } {
                Ok(pending) => pending,
                Err(error) => {
                    ring.close_with_error(format!(
                        "the audio device stopped responding: {}",
                        error.message()
                    ));
                    return;
                }
            };
            if pending == 0 {
                break;
            }
            if let Err(error) = unsafe { drain_packet(capture, ring, &mut scratch) } {
                ring.close_with_error(error.to_string());
                return;
            }
        }
    }
}

unsafe fn drain_packet(
    capture: &ActiveCapture,
    ring: &AudioRing,
    scratch: &mut Vec<f32>,
) -> Result<()> {
    let mut data: *mut u8 = ptr::null_mut();
    let mut frames = 0_u32;
    let mut flags = 0_u32;
    // SAFETY: the caller holds a live capture client.
    unsafe {
        capture
            .capture
            .GetBuffer(&mut data, &mut frames, &mut flags, None, None)
    }
    .map_err(|error| CaptureError::Windows(error.message().to_string()))?;

    let channels = usize::from(capture.device_format.channels.max(1));
    let sample_count = frames as usize * channels;
    let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null();
    let discontinuity = flags & AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32 != 0;

    scratch.clear();
    if silent {
        scratch.resize(sample_count, 0.0);
    } else {
        // SAFETY: WASAPI guarantees `frames * block_align` readable bytes.
        unsafe { convert_to_f32(data, sample_count, capture.device_format, scratch) };
    }
    if discontinuity {
        // The device dropped audio; let the consumer pad the timeline.
        ring.note_gap(sample_count);
    }

    // SAFETY: the buffer was acquired above and is released exactly once.
    let released = unsafe { capture.capture.ReleaseBuffer(frames) };
    ring.push(scratch);
    released.map_err(|error| CaptureError::Windows(error.message().to_string()))
}

unsafe fn convert_to_f32(
    data: *const u8,
    sample_count: usize,
    format: DeviceFormat,
    out: &mut Vec<f32>,
) {
    match format.sample_format {
        SampleFormat::F32 => {
            // SAFETY: caller guarantees sample_count f32 values.
            let samples = unsafe { slice::from_raw_parts(data as *const f32, sample_count) };
            out.extend_from_slice(samples);
        }
        SampleFormat::I16 => {
            // SAFETY: caller guarantees sample_count i16 values.
            let samples = unsafe { slice::from_raw_parts(data as *const i16, sample_count) };
            out.extend(samples.iter().map(|sample| f32::from(*sample) / 32_768.0));
        }
        SampleFormat::I32 => {
            // SAFETY: caller guarantees sample_count i32 values.
            let samples = unsafe { slice::from_raw_parts(data as *const i32, sample_count) };
            out.extend(
                samples
                    .iter()
                    .map(|sample| *sample as f32 / 2_147_483_648.0),
            );
        }
    }
}

unsafe fn parse_format(format: *const WAVEFORMATEX) -> Result<DeviceFormat> {
    if format.is_null() {
        return Err(CaptureError::UnsupportedFormat(
            "device returned no mix format".to_string(),
        ));
    }
    // WAVEFORMATEX is packed, so fields are read with read_unaligned instead of
    // creating references into the block.
    // SAFETY: WASAPI returns a valid WAVEFORMATEX (or WAVEFORMATEXTENSIBLE).
    let tag = unsafe { ptr::read_unaligned(ptr::addr_of!((*format).wFormatTag)) };
    let channels = unsafe { ptr::read_unaligned(ptr::addr_of!((*format).nChannels)) };
    let sample_rate = unsafe { ptr::read_unaligned(ptr::addr_of!((*format).nSamplesPerSec)) };
    let bits = unsafe { ptr::read_unaligned(ptr::addr_of!((*format).wBitsPerSample)) };
    if channels == 0 || sample_rate == 0 {
        return Err(CaptureError::UnsupportedFormat(format!(
            "device mix format has {channels} channels at {sample_rate} Hz"
        )));
    }
    let sub_format = if tag == WAVE_FORMAT_EXTENSIBLE {
        // SAFETY: an extensible tag guarantees the larger structure.
        unsafe {
            ptr::read_unaligned(ptr::addr_of!(
                (*(format as *const WAVEFORMATEXTENSIBLE)).SubFormat
            ))
        }
    } else {
        GUID::zeroed()
    };
    let sample_format = if tag == WAVE_FORMAT_IEEE_FLOAT
        || (tag == WAVE_FORMAT_EXTENSIBLE && sub_format == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT)
    {
        match bits {
            32 => SampleFormat::F32,
            other => {
                return Err(CaptureError::UnsupportedFormat(format!(
                    "{other}-bit float mix format is not supported"
                )));
            }
        }
    } else if tag == WAVE_FORMAT_PCM
        || (tag == WAVE_FORMAT_EXTENSIBLE && sub_format == KSDATAFORMAT_SUBTYPE_PCM)
    {
        match bits {
            16 => SampleFormat::I16,
            32 => SampleFormat::I32,
            other => {
                return Err(CaptureError::UnsupportedFormat(format!(
                    "{other}-bit integer mix format is not supported"
                )));
            }
        }
    } else {
        return Err(CaptureError::UnsupportedFormat(format!(
            "mix format tag {tag:#06x} is not PCM or IEEE float"
        )));
    };
    Ok(DeviceFormat {
        sample_rate,
        channels,
        sample_format,
    })
}

fn hns_units(duration: Duration) -> i64 {
    let millis = duration.as_millis().clamp(10, 2_000) as i64;
    millis * 10_000
}

/// A running WASAPI capture channel.
pub struct WasapiStream {
    format: CaptureFormat,
    device_id: String,
    ring: SharedRing,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    last_dropped: u64,
}

impl CaptureStream for WasapiStream {
    fn format(&self) -> CaptureFormat {
        self.format
    }

    fn device_id(&self) -> &str {
        &self.device_id
    }

    fn read(&mut self, out: &mut [f32], timeout: Duration) -> Result<usize> {
        match self.ring.pop(out, timeout) {
            PopResult::Samples(count) => Ok(count),
            PopResult::Timeout => Ok(0),
            PopResult::Closed => Err(CaptureError::Disconnected(
                self.ring
                    .error()
                    .unwrap_or_else(|| "the capture thread stopped".to_string()),
            )),
        }
    }

    fn take_gap_frames(&mut self) -> u64 {
        let channels = u64::from(self.format.channels.max(1));
        let total = self.ring.dropped_samples();
        let delta = total.saturating_sub(self.last_dropped);
        self.last_dropped = total;
        delta / channels
    }

    fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.ring.close();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for WasapiStream {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Keeps a COM apartment alive for one thread.
pub(crate) struct ComApartment {
    uninitialise: bool,
}

impl ComApartment {
    pub(crate) fn init() -> Result<Self> {
        // SAFETY: CoInitializeEx has no preconditions. S_FALSE also means this
        // thread owns a reference that must be released.
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr.is_ok() {
            Ok(Self {
                uninitialise: true,
            })
        } else if hr == RPC_E_CHANGED_MODE {
            // Already in a single-threaded apartment; use it as-is.
            Ok(Self {
                uninitialise: false,
            })
        } else {
            Err(CaptureError::Windows(format!(
                "COM could not be initialised: {hr:?}"
            )))
        }
    }
}

impl Drop for ComApartment {
    fn drop(&mut self) {
        if self.uninitialise {
            // SAFETY: matches the successful CoInitializeEx above.
            unsafe { CoUninitialize() };
        }
    }
}
