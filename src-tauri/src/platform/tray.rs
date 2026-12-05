//! Menu bar / system tray: show/hide, recent conversions, Undo, settings,
//! Ring Workshop. Rebuilt whenever history or settings change.

use tauri::{
    AppHandle, Manager, Runtime,
    image::Image,
    menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu},
    tray::TrayIconBuilder,
};

use crate::state::{history, settings};

const TRAY: &str = "main";
const QUALITIES: &[(u8, &str)] = &[
    (95, "Best (95)"),
    (85, "High (85)"),
    (75, "Medium (75)"),
    (60, "Small (60)"),
];
const SIZES: &[(u32, &str)] = &[
    (0, "Original size"),
    (3840, "4K (3840 px)"),
    (2560, "2560 px"),
    (1920, "1920 px"),
];

pub fn build<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    // macOS tints a black template icon to match the light/dark menu bar;
    // other taskbars get the colour app icon so it never vanishes on dark themes.
    #[cfg(target_os = "macos")]
    let builder = TrayIconBuilder::with_id(TRAY)
        .icon_templated(Image::from_bytes(include_bytes!("../../icons/tray.png"))?);
    #[cfg(not(target_os = "macos"))]
    let builder = TrayIconBuilder::with_id(TRAY)
        .icon(Image::from_bytes(include_bytes!("../../icons/32x32.png"))?);

    builder
        .tooltip("Spinvert")
        .menu(&menu(app)?)
        .show_menu_on_left_click(true)
        .on_menu_event(|app, event| on_menu(app, event.id.as_ref()))
        .build(app)?;
    Ok(())
}

/// Rebuild the menu (after a conversion, an undo or a settings change).
pub fn refresh<R: Runtime>(app: &AppHandle<R>) {
    if let (Some(tray), Ok(menu)) = (app.tray_by_id(TRAY), menu(app)) {
        let _ = tray.set_menu(Some(menu));
    }
}

fn file_name(path: &str) -> String {
    std::path::Path::new(path)
        .file_name()
        .map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned())
}

fn menu<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<Menu<R>> {
    let s = settings::get();
    let recent = history::recent(10);

    let toggle = MenuItem::with_id(
        app,
        "toggle",
        "Show / Hide Spinvert",
        true,
        Some("CmdOrCtrl+Shift+K"),
    )?;
    let update = super::updates::pending_version()
        .map(|v| {
            MenuItem::with_id(
                app,
                "update",
                format!("Install update {v} and restart"),
                true,
                None::<&str>,
            )
        })
        .transpose()?;

    let recent_menu = Submenu::with_id(app, "recent", "Recent", !recent.is_empty())?;
    for (i, e) in recent.iter().enumerate() {
        let first = e.outputs.first().map(|p| file_name(p)).unwrap_or_default();
        let more = if e.outputs.len() > 1 {
            format!(" +{}", e.outputs.len() - 1)
        } else {
            String::new()
        };
        recent_menu.append(&MenuItem::with_id(
            app,
            format!("recent:{i}"),
            format!("{first}{more}"),
            true,
            None::<&str>,
        )?)?;
    }
    let undo_label = recent.first().map_or_else(
        || "Undo last conversion".to_string(),
        |e| format!("Undo last conversion ({})", e.label),
    );
    let undo = MenuItem::with_id(app, "undo", undo_label, !recent.is_empty(), None::<&str>)?;

    let quality = Submenu::with_id(app, "quality", "JPEG quality", true)?;
    for (q, label) in QUALITIES {
        quality.append(&CheckMenuItem::with_id(
            app,
            format!("q:{q}"),
            *label,
            true,
            s.jpg_quality == *q,
            None::<&str>,
        )?)?;
    }
    let size = Submenu::with_id(app, "size", "Resize photos", true)?;
    for (px, label) in SIZES {
        size.append(&CheckMenuItem::with_id(
            app,
            format!("r:{px}"),
            *label,
            true,
            s.max_side == *px,
            None::<&str>,
        )?)?;
    }
    let save_to = Submenu::with_id(app, "saveto", "Save results", true)?;
    save_to.append(&CheckMenuItem::with_id(
        app,
        "out:beside",
        "Next to the original",
        true,
        !s.to_downloads,
        None::<&str>,
    )?)?;
    save_to.append(&CheckMenuItem::with_id(
        app,
        "out:downloads",
        "In Downloads",
        true,
        s.to_downloads,
        None::<&str>,
    )?)?;

    let speech = Submenu::with_id(app, "speech", "Transcription", true)?;
    speech.append(&CheckMenuItem::with_id(
        app,
        "speech:standard",
        "Standard (190 MB)",
        true,
        !s.accurate_speech,
        None::<&str>,
    )?)?;
    speech.append(&CheckMenuItem::with_id(
        app,
        "speech:accurate",
        "Accurate (574 MB, downloads on first use)",
        true,
        s.accurate_speech,
        None::<&str>,
    )?)?;

    let workshop = MenuItem::with_id(app, "workshop", "Ring Workshop…", true, Some("CmdOrCtrl+,"))?;
    let quit = MenuItem::with_id(app, "quit", "Quit Spinvert", true, None::<&str>)?;
    let sep = || PredefinedMenuItem::separator(app);

    let menu = Menu::new(app)?;
    if let Some(update) = &update {
        menu.append(update)?;
        menu.append(&sep()?)?;
    }
    menu.append_items(&[
        &toggle,
        &sep()?,
        &recent_menu,
        &undo,
        &sep()?,
        &quality,
        &size,
        &save_to,
        &speech,
        &workshop,
        &sep()?,
        &quit,
    ])?;
    Ok(menu)
}

fn on_menu<R: Runtime>(app: &AppHandle<R>, id: &str) {
    match id {
        "toggle" => super::toggle_main(app),
        "quit" => app.exit(0),
        "update" => super::updates::install(app),
        "undo" => {
            let _ = history::undo_last();
            refresh(app);
        }
        "workshop" => {
            if let Some(w) = app.get_webview_window("workshop") {
                let _ = w.center();
                let _ = w.show();
                let _ = w.set_focus();
            }
        }
        "speech:standard" | "speech:accurate" => {
            settings::update(|s| s.accurate_speech = id == "speech:accurate");
            refresh(app);
        }
        "out:beside" | "out:downloads" => {
            settings::update(|s| s.to_downloads = id == "out:downloads");
            refresh(app);
        }
        _ => {
            if let Some(i) = id
                .strip_prefix("recent:")
                .and_then(|i| i.parse::<usize>().ok())
            {
                if let Some(path) = history::recent(10)
                    .get(i)
                    .and_then(|e| e.outputs.first().cloned())
                {
                    use tauri_plugin_opener::OpenerExt;
                    let _ = app.opener().reveal_item_in_dir(path);
                }
            } else if let Some(q) = id.strip_prefix("q:").and_then(|q| q.parse::<u8>().ok()) {
                settings::update(|s| s.jpg_quality = q);
                refresh(app);
            } else if let Some(px) = id.strip_prefix("r:").and_then(|p| p.parse::<u32>().ok()) {
                settings::update(|s| s.max_side = px);
                refresh(app);
            }
        }
    }
}
