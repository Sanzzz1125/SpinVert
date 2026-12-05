mod platform;

use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(platform::panel_plugin())
        .plugin(platform::shortcut::plugin())
        .invoke_handler(tauri::generate_handler![
            platform::glass::native_glass,
            platform::set_ring_open
        ])
        .setup(|app| {
            // A desktop accessory: no Dock icon, lives in the menu bar tray.
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);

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
        .run(tauri::generate_context!())
        .expect("error while running Spinvert");
}
