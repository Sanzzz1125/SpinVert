mod convert;
mod platform;
mod state;

use tauri::{DragDropEvent, Manager, WindowEvent};

use state::grants::Grants;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(platform::panel_plugin())
        .plugin(platform::shortcut::plugin())
        .manage(Grants::default())
        .invoke_handler(tauri::generate_handler![
            platform::glass::native_glass,
            platform::set_ring_open,
            platform::keys::option_key_down,
            convert::convert_batch,
            convert::compress_estimate,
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

            let window = app
                .get_webview_window(platform::MAIN_WINDOW)
                .expect("main window is declared in tauri.conf.json");

            platform::spaces::configure(&window)?;
            platform::glass::install(&window);
            platform::passthrough::start(&window);
            // Created hidden so Space/glass setup applies before first paint.
            window.show()?;
            platform::tray::build(app.handle())?;
            platform::shortcut::register(app.handle());
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building Spinvert")
        .run(|_app, event| {
            // Never leave LibreOffice or ffmpeg running after Spinvert quits.
            if let tauri::RunEvent::Exit = event {
                convert::process::kill_all();
            }
        });
}
