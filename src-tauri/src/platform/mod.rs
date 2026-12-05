//! OS integration: window chrome, tray, global shortcut, native glass.

pub mod glass;
pub mod passthrough;
pub mod shortcut;
pub mod spaces;
pub mod tray;

use tauri::{AppHandle, Manager, Runtime};

pub const MAIN_WINDOW: &str = "main";

/// Diameter of the glass core in CSS px (see CLAUDE.md, ring geometry).
pub const CORE_DIAMETER: f64 = 120.0;

/// Registers the NSPanel manager on macOS; a no-op plugin elsewhere.
pub fn panel_plugin<R: Runtime>() -> tauri::plugin::TauriPlugin<R> {
    #[cfg(target_os = "macos")]
    return tauri_nspanel::init();
    #[cfg(not(target_os = "macos"))]
    return tauri::plugin::Builder::new("spinvert-panel").build();
}

/// Show the circle if hidden, hide it if shown.
pub fn toggle_main<R: Runtime>(app: &AppHandle<R>) {
    let Some(window) = app.get_webview_window(MAIN_WINDOW) else {
        return;
    };
    if window.is_visible().unwrap_or(false) {
        let _ = window.hide();
    } else {
        let _ = window.show();
        let _ = window.set_focus();
    }
}
