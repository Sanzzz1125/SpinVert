//! Ring Workshop config (favourites, Direct Ring, lobby order). Stored as an
//! opaque JSON blob owned by the frontend; Rust only persists and broadcasts.

use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager};

use super::store;

const FILE: &str = "workshop.json";

#[tauri::command]
pub fn workshop_get() -> Value {
    store::load::<Option<Value>>(FILE).unwrap_or(Value::Null)
}

#[tauri::command]
pub fn workshop_set(app: AppHandle, config: Value) {
    store::save(FILE, &config);
    let _ = app.emit("workshop-changed", &config);
}

#[tauri::command]
pub fn open_workshop(app: AppHandle) {
    show(&app);
}

pub fn show(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("workshop") {
        let _ = w.center();
        let _ = w.show();
        let _ = w.set_focus();
    }
}
