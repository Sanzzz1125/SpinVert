//! OS integration: window chrome, tray, global shortcut, native glass.

pub mod codec;
pub mod glass;
pub mod keys;
pub mod passthrough;
pub mod paste;
pub mod shortcut;
pub mod spaces;
pub mod toast;
pub mod tray;
pub mod updates;
#[cfg(target_os = "macos")]
pub mod vision;

use tauri::{AppHandle, Manager, Runtime};

pub const MAIN_WINDOW: &str = "main";

/// Diameter of the glass core in CSS px (see CLAUDE.md, ring geometry).
pub const CORE_DIAMETER: f64 = 120.0;
/// Core scale while a drag is over the window; matches src/rings/rings.ts.
pub const CORE_DRAG_SCALE: f64 = 0.86;

/// The ring opened or closed: keep the whole window hit-testable while it is
/// open, and shrink the native glass in step with the CSS core.
#[tauri::command]
pub fn set_ring_open(window: tauri::WebviewWindow, open: bool) {
    passthrough::HOLD_OPEN.store(open, std::sync::atomic::Ordering::Relaxed);
    if open {
        // Stop ignoring the mouse right away rather than on the next poll.
        let _ = window.set_ignore_cursor_events(false);
    }
    glass::set_scale(&window, if open { CORE_DRAG_SCALE } else { 1.0 });
}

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
