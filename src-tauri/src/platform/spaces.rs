//! On macOS the circle is a non-activating floating NSPanel:
//! - it shows on every Space, including over full-screen apps;
//! - clicking or dropping on it never steals focus from the app you dragged from;
//! - it stays out of Mission Control and Cmd-` window cycling.
//! Elsewhere `alwaysOnTop` + `visibleOnAllWorkspaces` in tauri.conf.json is enough.

use tauri::{Runtime, WebviewWindow};

#[cfg(target_os = "macos")]
tauri_nspanel::tauri_panel! {
    panel!(CirclePanel {
        config: {
            // Key status is needed later for Cmd/Ctrl+V paste on the circle.
            can_become_key_window: true,
            can_become_main_window: false,
            is_floating_panel: true
        }
    })
}

#[cfg(target_os = "macos")]
pub fn configure<R: Runtime>(window: &WebviewWindow<R>) -> tauri::Result<()> {
    use tauri_nspanel::{CollectionBehavior, PanelLevel, StyleMask, WebviewWindowExt};

    let panel = window.to_panel::<CirclePanel<R>>()?;
    panel.set_level(PanelLevel::Floating.value());
    panel.set_collection_behavior(
        CollectionBehavior::new()
            .can_join_all_spaces()
            .stationary()
            .ignores_cycle()
            .full_screen_auxiliary()
            .value(),
    );
    if let Err(err) = panel.add_style_mask(StyleMask::empty().nonactivating_panel().value()) {
        eprintln!("spinvert: could not make the circle non-activating: {err:?}");
    }
    panel.set_hides_on_deactivate(false);
    Ok(())
}

#[cfg(not(target_os = "macos"))]
pub fn configure<R: Runtime>(_window: &WebviewWindow<R>) -> tauri::Result<()> {
    Ok(())
}
