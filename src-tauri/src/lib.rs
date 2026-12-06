mod convert;
mod platform;
mod state;

use tauri::{DragDropEvent, Manager, WindowEvent};

use state::grants::Grants;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .plugin(platform::panel_plugin())
        .plugin(platform::shortcut::plugin())
        .manage(Grants::default())
        .invoke_handler(tauri::generate_handler![
            platform::glass::native_glass,
            platform::set_ring_open,
            platform::keys::option_key_down,
            convert::convert_batch,
            convert::compress_estimate,
            state::models::missing_models,
            state::models::download_models,
            state::workshop::workshop_get,
            state::workshop::workshop_set,
            state::workshop::open_workshop,
            platform::toast::show_toast,
            platform::toast::hide_toast,
            platform::paste::paste_clipboard,
        ])
        // Rust sees native drops before the webview's JS can react, so the
        // grants list is always up to date when convert_batch arrives.
        .on_window_event(|window, event| {
            let grants = window.state::<Grants>();
            match event {
                WindowEvent::DragDrop(DragDropEvent::Enter { paths, .. }) => {
                    grants.set_hovering(paths)
                }
                WindowEvent::DragDrop(DragDropEvent::Drop { paths, .. }) => {
                    grants.add(paths);
                    grants.set_hovering([]);
                }
                WindowEvent::DragDrop(DragDropEvent::Leave) => grants.set_hovering([]),
                // Windows are created once at startup: closing one (the
                // Workshop's red button, Cmd+W) hides it so it can reopen.
                // Quitting is done from the tray.
                WindowEvent::CloseRequested { api, .. } => {
                    api.prevent_close();
                    let _ = window.hide();
                }
                _ => {}
            }
        })
        .setup(|app| {
            // A desktop accessory: no Dock icon, lives in the menu bar tray.
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);

            if let Ok(dir) = app.path().resource_dir() {
                convert::pdf::set_library_dirs(vec![dir.join("pdfium")]);
            }
            if let Ok(dir) = app.path().app_data_dir() {
                state::models::set_dir(dir.join("models"));
                state::store::set_dir(dir);
            }
            state::settings::init(app.path().download_dir().ok());

            let window = app
                .get_webview_window(platform::MAIN_WINDOW)
                .expect("main window is declared in tauri.conf.json");

            platform::spaces::configure(&window)?;
            if let Some(toast) = app.get_webview_window(platform::toast::TOAST) {
                platform::spaces::configure(&toast)?;
            }
            platform::glass::install(&window);
            platform::passthrough::start(&window);
            // Created hidden so Space/glass setup applies before first paint.
            window.show()?;
            platform::tray::build(app.handle())?;
            platform::shortcut::register(app.handle());
            platform::updates::start(app.handle());
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building Spinvert")
        .run(|_app, event| {
            // Never leave LibreOffice or ffmpeg running after Spinvert quits.
            if let tauri::RunEvent::Exit = event {
                convert::process::kill_all();
                convert::transcribe::unload();
            }
        });
}
