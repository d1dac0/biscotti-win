//! Biscotti desktop shell. The window is undecorated: the React titlebar draws
//! the macOS traffic lights and owns the drag region. The tray, global hotkey
//! and notifications live in [`integration`]; the meeting store commands live
//! in [`commands`].

mod access;
mod calendar;
mod commands;
mod csv;
mod followups;
mod import;
mod integration;
mod meeting_watch;
mod playback;
mod process;
mod recording;
mod settings;
mod speaker_memory;
mod summaries;
mod transcription;
mod transfer;
mod update;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        // Must be the first plugin so a second launch is redirected early.
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            integration::show_main(app);
        }))
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(integration::on_shortcut)
                .build(),
        )
        .plugin(tauri_plugin_notification::init())
        .invoke_handler(tauri::generate_handler![
            access::check_capture_access,
            access::open_capture_settings,
            integration::recording_hotkey,
            meeting_watch::meeting_app_catalog,
            integration::set_recording_hotkey,
            integration::set_recording_state,
            commands::list_meetings,
            commands::get_meeting,
            commands::get_settings,
            commands::save_settings,
            commands::add_meeting_tag,
            commands::remove_meeting_tag,
            commands::list_tags,
            speaker_memory::list_speakers,
            speaker_memory::rename_speaker,
            speaker_memory::remember_speaker,
            speaker_memory::forget_speaker,
            speaker_memory::set_speaker_memory_enabled,
            commands::delete_meetings,
            recording::start_recording,
            recording::stop_recording,
            recording::recording_status,
            recording::keep_recording,
            recording::set_auto_stop_enabled,
            transcription::transcribe_meeting,
            summaries::summarize_meeting,
            settings::list_models,
            settings::download_model,
            settings::check_ollama,
            calendar::list_calendar_connections,
            calendar::save_calendar_connection,
            calendar::delete_calendar_connection,
            calendar::upcoming_events,
            playback::read_audio_window,
            transfer::export_meeting_markdown,
            csv::export_meetings_csv,
            csv::preview_meetings_csv,
            csv::import_meetings_csv,
            followups::ask_meeting,
            import::import_audio,
            update::check_for_updates,
            update::open_releases_page,
        ])
        .setup(|app| {
            integration::setup(app)?;
            commands::setup(app)?;
            recording::setup(app)?;
            transcription::setup(app)?;
            calendar::setup(app)?;
            // Reads the calendar and recorder state, so it runs last.
            integration::start_tray(app)?;
            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing the window hides it to the tray; Quit is explicit.
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .run(tauri::generate_context!())
        .expect("error while running Biscotti");
}
