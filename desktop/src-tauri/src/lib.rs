//! Biscotti desktop shell. The window is undecorated: the React titlebar draws
//! the macOS traffic lights and owns the drag region. Business logic arrives
//! with the Rust data layer (epic #131, P1+).

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .run(tauri::generate_context!())
        .expect("error while running Biscotti");
}
