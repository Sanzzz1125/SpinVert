//! Global Cmd/Ctrl+Shift+K shows or hides the circle from anywhere.

use tauri::{AppHandle, Runtime, plugin::TauriPlugin};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};

fn toggle_shortcut() -> Shortcut {
    #[cfg(target_os = "macos")]
    let primary = Modifiers::SUPER;
    #[cfg(not(target_os = "macos"))]
    let primary = Modifiers::CONTROL;
    Shortcut::new(Some(primary | Modifiers::SHIFT), Code::KeyK)
}

pub fn plugin<R: Runtime>() -> TauriPlugin<R> {
    tauri_plugin_global_shortcut::Builder::new()
        .with_handler(|app, shortcut, event| {
            if event.state() == ShortcutState::Pressed && *shortcut == toggle_shortcut() {
                super::toggle_main(app);
            }
        })
        .build()
}

/// Another app may already own the shortcut; that must not stop Spinvert starting.
pub fn register<R: Runtime>(app: &AppHandle<R>) {
    if let Err(err) = app.global_shortcut().register(toggle_shortcut()) {
        eprintln!("spinvert: could not register Cmd/Ctrl+Shift+K: {err}");
    }
}
