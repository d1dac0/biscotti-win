//! Windows integration for the shell: tray icon and menu, the global recording
//! hotkey, and local notifications.
//!
//! The tray, the hotkey and the frontend all drive the same recording toggle:
//! the backend emits `recording://toggle`, the frontend flips its state and
//! calls `set_recording_state` back, which updates the tray and (optionally)
//! sends a generic notification. Nothing here touches meeting content.
//!
//! The tray also carries three live sections: a running meeting app, the next
//! calendar events, and the auto-stop countdown. Detection only offers to
//! record; it never starts a recording by itself.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use biscotti_core::Store;
use serde::Serialize;
use tauri::menu::{IsMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{App, AppHandle, Emitter, Manager, State, Wry};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutEvent, ShortcutState};
use tauri_plugin_notification::NotificationExt;

use crate::meeting_watch;

/// Default shortcut, matching the .NET app.
pub const DEFAULT_HOTKEY: &str = "Ctrl+Alt+R";
/// Event that asks the frontend to flip its recording state.
pub const TOGGLE_EVENT: &str = "recording://toggle";
/// Event that asks the frontend to start a recording with a title.
pub const START_EVENT: &str = "recording://start";
/// Event that reports a calendar tray offer.
pub const CALENDAR_OFFER_EVENT: &str = "calendar://offer";
/// Event that reports the auto-stop countdown (`number` seconds or null).
pub const AUTO_STOP_EVENT: &str = "recording://auto-stop";
/// Event that reports a finished recording the backend stopped itself.
pub const STOPPED_EVENT: &str = "recording://stopped";
/// Event that reports running meeting apps (display names).
pub const MEETING_APPS_EVENT: &str = "meeting://apps";
/// Event that asks the frontend to navigate to a route.
pub const NAVIGATE_EVENT: &str = "navigation://route";
/// Event that reports a new recording status to the frontend (started/stopped).
pub const RECORDING_STATE_EVENT: &str = "recording://state";
/// Tray id, so the tray can be found later.
const TRAY_ID: &str = "main";
/// Ignore key auto-repeat within this window.
const HOTKEY_DEBOUNCE: Duration = Duration::from_millis(400);
/// How often running meeting apps are re-scanned.
const MEETING_SCAN: Duration = Duration::from_secs(10);
/// How often the tray calendar offers are refreshed.
const CALENDAR_REFRESH: Duration = Duration::from_secs(5 * 60);
/// Upcoming offers shown in the tray.
pub(crate) const TRAY_EVENT_LIMIT: usize = 3;
/// Only events starting within this horizon are offered.
pub(crate) const TRAY_EVENT_HORIZON_HOURS: i64 = 12;

/// Start-recording offer sent to the frontend.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct StartOffer {
    /// Suggested meeting title.
    pub title: String,
    /// App whose audio tree should be captured, when the offer came from one.
    pub process_id: Option<u32>,
}

/// Calendar offer sent to the frontend.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct CalendarOffer {
    /// Stable event id, so the frontend can re-resolve the occurrence.
    pub id: String,
    /// Event title.
    pub title: String,
}

/// One entry of the tray's upcoming list.
#[derive(Debug, Clone, PartialEq)]
pub struct TrayOffer {
    /// Stable event id.
    pub id: String,
    /// Event title used when a recording starts.
    pub title: String,
    /// Menu label with the local start time.
    pub label: String,
}

/// Shared state for the tray, hotkey and recording indicator.
pub struct IntegrationState {
    hotkey: Mutex<Option<Shortcut>>,
    recording: AtomicBool,
    tray_toggle_item: Mutex<Option<MenuItem<Wry>>>,
    auto_stop_item: Mutex<Option<MenuItem<Wry>>>,
    keep_item: Mutex<Option<MenuItem<Wry>>>,
    meeting_apps: Mutex<Vec<meeting_watch::MeetingApp>>,
    manual_meeting_apps: Mutex<Vec<meeting_watch::MeetingApp>>,
    upcoming_offers: Mutex<HashMap<String, String>>,
    last_auto_stop: Mutex<Option<u64>>,
    last_hotkey_press: Mutex<Option<Instant>>,
}

impl Default for IntegrationState {
    fn default() -> Self {
        Self {
            hotkey: Mutex::new(None),
            recording: AtomicBool::new(false),
            tray_toggle_item: Mutex::new(None),
            auto_stop_item: Mutex::new(None),
            keep_item: Mutex::new(None),
            meeting_apps: Mutex::new(Vec::new()),
            manual_meeting_apps: Mutex::new(Vec::new()),
            upcoming_offers: Mutex::new(HashMap::new()),
            last_auto_stop: Mutex::new(None),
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

fn toggle_text(recording: bool) -> &'static str {
    if recording {
        "Stop recording"
    } else {
        "Start recording"
    }
}

/// The tray menu plus the items updated in place later.
struct TrayMenu {
    menu: Menu<Wry>,
    toggle: MenuItem<Wry>,
    auto_stop: MenuItem<Wry>,
    keep: MenuItem<Wry>,
}

/// Builds the tray menu from the current state.
fn build_menu(app: &AppHandle) -> tauri::Result<TrayMenu> {
    let state = app.state::<IntegrationState>();
    let recording = state.recording.load(Ordering::Relaxed);

    let show = MenuItem::with_id(app, "show", "Show Biscotti", true, None::<&str>)?;
    let toggle = MenuItem::with_id(app, "toggle", toggle_text(recording), true, None::<&str>)?;
    let settings = MenuItem::with_id(app, "settings", "Settings", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let separator = PredefinedMenuItem::separator(app)?;
    let separator_bottom = PredefinedMenuItem::separator(app)?;

    let meeting_item = {
        let apps = lock(&state.meeting_apps);
        match apps.first() {
            Some(running) => Some(MenuItem::with_id(
                app,
                "meeting-app",
                format!("Record in {}", running.name),
                true,
                None::<&str>,
            )?),
            None => None,
        }
    };

    let manual_items: Vec<MenuItem<Wry>> = lock(&state.manual_meeting_apps)
        .iter()
        .map(|running| {
            MenuItem::with_id(
                app,
                format!("meeting-app-manual:{}", running.process_id),
                &running.name,
                true,
                None::<&str>,
            )
        })
        .collect::<tauri::Result<_>>()?;
    let manual_apps = if manual_items.is_empty() {
        None
    } else {
        let refs: Vec<&dyn IsMenuItem<Wry>> = manual_items
            .iter()
            .map(|item| item as &dyn IsMenuItem<Wry>)
            .collect();
        Some(Submenu::with_items(app, "Record a specific app", true, &refs)?)
    };

    let offers = crate::calendar::tray_offers(app);
    *lock(&state.upcoming_offers) = offers
        .iter()
        .map(|offer| (offer.id.clone(), offer.title.clone()))
        .collect();
    let upcoming_items: Vec<MenuItem<Wry>> = offers
        .iter()
        .map(|offer| {
            MenuItem::with_id(
                app,
                format!("event:{}", offer.id),
                &offer.label,
                true,
                None::<&str>,
            )
        })
        .collect::<tauri::Result<_>>()?;
    let upcoming = if upcoming_items.is_empty() {
        None
    } else {
        let refs: Vec<&dyn IsMenuItem<Wry>> = upcoming_items
            .iter()
            .map(|item| item as &dyn IsMenuItem<Wry>)
            .collect();
        Some(Submenu::with_items(
            app,
            "Upcoming meetings",
            true,
            &refs,
        )?)
    };

    let auto_stop = MenuItem::with_id(app, "auto-stop", "Auto-stop", false, None::<&str>)?;
    let keep = MenuItem::with_id(app, "keep-recording", "Keep recording", false, None::<&str>)?;

    let mut items: Vec<&dyn IsMenuItem<Wry>> = vec![&show, &toggle];
    if let Some(item) = meeting_item.as_ref() {
        items.push(item);
    }
    if let Some(submenu) = manual_apps.as_ref() {
        items.push(submenu);
    }
    if let Some(submenu) = upcoming.as_ref() {
        items.push(submenu);
    }
    items.push(&auto_stop);
    items.push(&keep);
    items.push(&separator);
    items.push(&settings);
    items.push(&quit);
    items.push(&separator_bottom);
    let menu = Menu::with_items(app, &items)?;
    Ok(TrayMenu {
        menu,
        toggle,
        auto_stop,
        keep,
    })
}

/// Applies the countdown text to the in-place tray items.
fn apply_auto_stop_text(app: &AppHandle, remaining: Option<u64>) {
    let state = app.state::<IntegrationState>();
    let recording = state.recording.load(Ordering::Relaxed);
    let text = match remaining {
        Some(seconds) => format!("Auto-stop in {seconds} s"),
        None if recording => "Auto-stop: watching system audio".to_string(),
        None => "Auto-stop after 5 min of silence".to_string(),
    };
    if let Some(item) = lock(&state.auto_stop_item).as_ref() {
        let _ = item.set_text(text);
        let _ = item.set_enabled(false);
    }
    let keep_item = lock(&state.keep_item);
    if let Some(item) = keep_item.as_ref() {
        let _ = item.set_enabled(remaining.is_some());
    }
}

fn refresh_tray_on_main(app: &AppHandle) -> tauri::Result<()> {
    let tray_menu = build_menu(app)?;
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        tray.set_menu(Some(tray_menu.menu))?;
    }
    let state = app.state::<IntegrationState>();
    *lock(&state.tray_toggle_item) = Some(tray_menu.toggle);
    *lock(&state.auto_stop_item) = Some(tray_menu.auto_stop);
    *lock(&state.keep_item) = Some(tray_menu.keep);
    let countdown = *lock(&state.last_auto_stop);
    apply_auto_stop_text(app, countdown);
    Ok(())
}

/// Rebuilds the tray menu on the main thread.
pub fn refresh_tray(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Err(error) = refresh_tray_on_main(&handle) {
            eprintln!("Biscotti: tray menu could not be updated: {error}");
        }
    });
}

/// Shows or clears the auto-stop countdown in the tray and the window.
pub fn set_auto_stop_notice(app: &AppHandle, remaining: Option<u64>) {
    {
        let state = app.state::<IntegrationState>();
        let mut last = lock(&state.last_auto_stop);
        if *last == remaining {
            return;
        }
        *last = remaining;
    }
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || apply_auto_stop_text(&handle, remaining));
    let _ = app.emit(AUTO_STOP_EVENT, remaining);
}

fn create_tray(app: &App) -> tauri::Result<()> {
    let handle = app.handle();
    let tray_menu = build_menu(handle)?;

    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip("Biscotti")
        .menu(&tray_menu.menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| {
            let id = event.id.as_ref();
            if let Some(value) = id.strip_prefix("meeting-app-manual:") {
                if let Ok(pid) = value.parse::<u32>() {
                    let state = app.state::<IntegrationState>();
                    let running = lock(&state.manual_meeting_apps)
                        .iter()
                        .find(|running| running.process_id == pid)
                        .cloned();
                    if let Some(running) = running {
                        let _ = app.emit(
                            START_EVENT,
                            StartOffer {
                                title: format!("{} meeting", running.name),
                                process_id: Some(pid),
                            },
                        );
                        show_main(app);
                    }
                }
                return;
            }
            if let Some(event_id) = id.strip_prefix("event:") {
                let state = app.state::<IntegrationState>();
                if let Some(title) = lock(&state.upcoming_offers).get(event_id).cloned() {
                    let _ = app.emit(
                        CALENDAR_OFFER_EVENT,
                        CalendarOffer {
                            id: event_id.to_string(),
                            title,
                        },
                    );
                    show_main(app);
                }
                return;
            }
            match id {
                "show" => show_main(app),
                "toggle" => {
                    emit_toggle(app);
                    show_main(app);
                }
                "settings" => {
                    show_main(app);
                    let _ = app.emit(NAVIGATE_EVENT, "settings");
                }
                "keep-recording" => crate::recording::keep_recording_from_tray(app),
                "meeting-app" => {
                    let offer = {
                        let state = app.state::<IntegrationState>();
                        let apps = lock(&state.meeting_apps);
                        apps.first().cloned()
                    };
                    if let Some(running) = offer {
                        let _ = app.emit(
                            START_EVENT,
                            StartOffer {
                                title: format!("{} meeting", running.name),
                                process_id: Some(running.process_id),
                            },
                        );
                        show_main(app);
                    }
                }
                "quit" => app.exit(0),
                _ => {}
            }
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
    *lock(&state.tray_toggle_item) = Some(tray_menu.toggle);
    *lock(&state.auto_stop_item) = Some(tray_menu.auto_stop);
    *lock(&state.keep_item) = Some(tray_menu.keep);
    let countdown = *lock(&state.last_auto_stop);
    apply_auto_stop_text(handle, countdown);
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

/// Tauri setup: shared state and the persisted hotkey.
pub fn setup(app: &mut App) -> Result<(), Box<dyn std::error::Error>> {
    app.manage(IntegrationState::default());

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

/// Creates the tray and starts the detection/calendar refreshers.
///
/// Runs after every other state is managed, because the tray reads the
/// calendar and recorder state.
pub fn start_tray(app: &App) -> Result<(), Box<dyn std::error::Error>> {
    create_tray(app)?;

    // Meeting-app detection: offers only, never a recording.
    let handle = app.handle().clone();
    std::thread::Builder::new()
        .name("biscotti-meeting-watch".to_string())
        .spawn(move || {
            let mut previous: Vec<meeting_watch::MeetingApp> = Vec::new();
            let mut previous_manual: Vec<meeting_watch::MeetingApp> = Vec::new();
            loop {
                let ignored = handle
                    .state::<crate::commands::ShellStore>()
                    .store
                    .load_settings()
                    .ignored_meeting_apps;
                let manual_apps = meeting_watch::detect_running();
                let apps = meeting_watch::filter_offers(manual_apps.clone(), &ignored);
                if apps != previous || manual_apps != previous_manual {
                    previous = apps.clone();
                    previous_manual = manual_apps.clone();
                    {
                        let state = handle.state::<IntegrationState>();
                        *lock(&state.meeting_apps) = apps.clone();
                        *lock(&state.manual_meeting_apps) = manual_apps;
                    }
                    refresh_tray(&handle);
                    let names: Vec<String> =
                        apps.iter().map(|running| running.name.clone()).collect();
                    let _ = handle.emit(MEETING_APPS_EVENT, names);
                }
                std::thread::sleep(MEETING_SCAN);
            }
        })?;

    // Calendar offers: refresh sources, then rebuild the tray.
    let handle = app.handle().clone();
    std::thread::Builder::new()
        .name("biscotti-calendar-watch".to_string())
        .spawn(move || loop {
            if let Err(error) = crate::calendar::refresh_for_tray(&handle) {
                eprintln!("Biscotti: calendar tray refresh failed: {error}");
            }
            refresh_tray(&handle);
            std::thread::sleep(CALENDAR_REFRESH);
        })?;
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
        let _ = item.set_text(toggle_text(recording));
    }
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let _ = tray.set_tooltip(Some(if recording {
            "Biscotti - Recording"
        } else {
            "Biscotti"
        }));
    }
    if !recording {
        *lock(&state.last_auto_stop) = None;
    }
    let countdown = *lock(&state.last_auto_stop);
    apply_auto_stop_text(&app, countdown);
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
