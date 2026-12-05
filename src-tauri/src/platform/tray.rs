//! Menu bar / system tray icon. Later phases add recent conversions, Undo
//! and settings here.

use tauri::{
    AppHandle, Runtime,
    image::Image,
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::TrayIconBuilder,
};

pub fn build<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    let toggle = MenuItem::with_id(
        app,
        "toggle",
        "Show / Hide Spinvert",
        true,
        Some("CmdOrCtrl+Shift+K"),
    )?;
    let quit = MenuItem::with_id(app, "quit", "Quit Spinvert", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&toggle, &PredefinedMenuItem::separator(app)?, &quit])?;

    // macOS tints a black template icon to match the light/dark menu bar;
    // other taskbars get the colour app icon so it never vanishes on dark themes.
    #[cfg(target_os = "macos")]
    let builder = TrayIconBuilder::with_id("main")
        .icon_templated(Image::from_bytes(include_bytes!("../../icons/tray.png"))?);
    #[cfg(not(target_os = "macos"))]
    let builder = TrayIconBuilder::with_id("main")
        .icon(Image::from_bytes(include_bytes!("../../icons/32x32.png"))?);

    builder
        .tooltip("Spinvert")
        .menu(&menu)
        .show_menu_on_left_click(true)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "toggle" => super::toggle_main(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .build(app)?;
    Ok(())
}
