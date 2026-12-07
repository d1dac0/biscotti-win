//! Windows integration for the shell: tray icon and menu, the global recording
//! hotkey, and local notifications.
//!
//! The tray, the hotkey and the frontend all drive the same recording toggle:
//! the backend emits `recording://toggle`, the frontend flips its state and
//! calls `set_recording_state` back, which updates the tray and (optionally)
//! sends a generic notification. Nothing here touches meeting content.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use biscotti_core::Store;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{App, AppHandle, Emitter, Manager, State, Wry};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutEvent, ShortcutState};
use tauri_plugin_notification::NotificationExt;

/// Default shortcut, matching the .NET app.
pub const DEFAULT_HOTKEY: &str = "Ctrl+Alt+R";
/// Event that asks the frontend to flip its recording state.
pub const TOGGLE_EVENT: &str = "recording://toggle";
/// Event that asks the frontend to navigate to a route.
pub const NAVIGATE_EVENT: &str = "navigation://route";
/// Event that reports a new recording status to the frontend (started/stopped).
pub const RECORDING_STATE_EVENT: &str = "recording://state";
/// Tray id, so the tray can be found later.
const TRAY_ID: &str = "main";
/// Ignore key auto-repeat within this window.
const HOTKEY_DEBOUNCE: Duration = Duration::from_millis(400);

/// Shared state for the tray, hotkey and recording indicator.
pub struct IntegrationState {
    hotkey: Mutex<Option<Shortcut>>,
    recording: AtomicBool,
    tray_toggle_item: Mutex<Option<MenuItem<Wry>>>,
    last_hotkey_press: Mutex<Option<Instant>>,
}

impl Default for IntegrationState {
    fn default() -> Self {
        Self {
            hotkey: Mutex::new(None),
            recording: AtomicBool::new(false),
            tray_toggle_item: Mutex::new(None),
            last_hotkey_press: Mutex::new(None),
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Brings the main window back from the tray.
pub fn show_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

fn emit_toggle(app: &AppHandle) {
    let recording = app
        .state::<IntegrationState>()
        .recording
        .load(Ordering::Relaxed);
    let _ = app.emit(TOGGLE_EVENT, recording);
}

/// Registers the hotkey handler: on press, debounce, ask the frontend to
/// toggle, and surface the window.
pub fn on_shortcut(app: &AppHandle, _shortcut: &Shortcut, event: ShortcutEvent) {
    if event.state != ShortcutState::Pressed {
        return;
    }
    let state = app.state::<IntegrationState>();
    let mut last = lock(&state.last_hotkey_press);
    let now = Instant::now();
    if last.is_some_and(|previous| now.duration_since(previous) < HOTKEY_DEBOUNCE) {
        return;
    }
    *last = Some(now);
    drop(last);
    emit_toggle(app);
    show_main(app);
}

fn build_tray(app: &App) -> tauri::Result<()> {
    let show = MenuItem::with_id(app, "show", "Show Biscotti", true, None::<&str>)?;
    let toggle = MenuItem::with_id(app, "toggle", "Start recording", true, None::<&str>)?;
    let settings = MenuItem::with_id(app, "settings", "Settings", true, None::<&str>)?;
    let separator = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &toggle, &settings, &separator, &quit])?;

    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip("Biscotti")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show" => show_main(app),
            "toggle" => {
                emit_toggle(app);
                show_main(app);
            }
            "settings" => {
                show_main(app);
                let _ = app.emit(NAVIGATE_EVENT, "settings");
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;

    let state = app.state::<IntegrationState>();
    *lock(&state.tray_toggle_item) = Some(toggle);
    Ok(())
}

fn register_shortcut(
    app: &AppHandle,
    state: &IntegrationState,
    chord: &str,
) -> Result<String, String> {
    let trimmed = chord.trim();
    let requested: Shortcut = trimmed.parse().map_err(|_| {
        "Enter a shortcut with at least one modifier, such as Ctrl+Alt+R.".to_string()
    })?;
    let previous = *lock(&state.hotkey);
    if let Some(old) = previous {
        let _ = app.global_shortcut().unregister(old);
    }
    match app.global_shortcut().register(requested) {
        Ok(()) => {
            *lock(&state.hotkey) = Some(requested);
            Ok(trimmed.to_string())
        }
        Err(error) => {
            if let Some(old) = previous {
                let _ = app.global_shortcut().register(old);
            }
            Err(format!(
                "{trimmed} is already registered by another app or could not be registered ({error}). Choose a different shortcut."
            ))
        }
    }
}

/// Tauri setup: tray, persisted hotkey, and initial state.
pub fn setup(app: &mut App) -> Result<(), Box<dyn std::error::Error>> {
    app.manage(IntegrationState::default());
    build_tray(app)?;

    let chord = Store::open_default()
        .ok()
        .and_then(|store| store.load_settings().recording_hotkey)
        .unwrap_or_else(|| DEFAULT_HOTKEY.to_string());

    let handle = app.handle().clone();
    let state = app.state::<IntegrationState>();
    if let Err(error) = register_shortcut(&handle, &state, &chord) {
        // A conflict must not stop the app from starting; Settings can retry.
        eprintln!("Biscotti: global hotkey inactive: {error}");
    }
    Ok(())
}

/// The currently registered shortcut, for the Settings screen.
#[tauri::command]
pub fn recording_hotkey(state: State<IntegrationState>) -> Option<String> {
    lock(&state.hotkey)
        .as_ref()
        .map(|shortcut| shortcut.to_string())
}

/// Registers and persists a new recording shortcut.
#[tauri::command]
pub fn set_recording_hotkey(
    app: AppHandle,
    state: State<IntegrationState>,
    chord: String,
) -> Result<String, String> {
    let store =
        Store::open_default().map_err(|error| format!("Could not open settings: {error}"))?;
    let mut settings = store.load_settings();
    let previous = *lock(&state.hotkey);
    let display = register_shortcut(&app, &state, &chord)?;
    settings.recording_hotkey = Some(chord.trim().to_string());
    if let Err(error) = store.save_settings(&settings) {
        let _ = app
            .global_shortcut()
            .unregister(lock(&state.hotkey).take().expect("just registered"));
        if let Some(old) = previous {
            let _ = app.global_shortcut().register(old);
        }
        return Err(format!("The shortcut could not be saved: {error}"));
    }
    Ok(display)
}

/// Mirrors the frontend's recording state to the tray and notifies if asked.
#[tauri::command]
pub fn set_recording_state(
    app: AppHandle,
    state: State<IntegrationState>,
    recording: bool,
    notify: bool,
) -> Result<(), String> {
    state.recording.store(recording, Ordering::Relaxed);
    if let Some(item) = lock(&state.tray_toggle_item).as_ref() {
        let _ = item.set_text(if recording {
            "Stop recording"
        } else {
            "Start recording"
        });
    }
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let _ = tray.set_tooltip(Some(if recording {
            "Biscotti - Recording"
        } else {
            "Biscotti"
        }));
    }
    let _ = app.emit(RECORDING_STATE_EVENT, recording);
    if notify {
        // Generic text only: never transcript or summary content.
        let _ = app
            .notification()
            .builder()
            .title("Biscotti")
            .body(if recording {
                "Recording started."
            } else {
                "Recording stopped."
            })
            .show();
    }
    Ok(())
}
