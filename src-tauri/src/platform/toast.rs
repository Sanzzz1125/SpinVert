//! The result toast: a small window beside the circle after each batch.

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, LogicalPosition, Manager};

pub const TOAST: &str = "toast";
const W: f64 = 300.0;
const H: f64 = 84.0;
/// Gap between the circle's edge and the toast.
const GAP: f64 = 12.0;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub title: String,
    pub detail: String,
    pub reveal: Option<String>,
    pub ok: bool,
}

#[tauri::command]
pub fn show_toast(app: AppHandle, summary: Summary) {
    let (Some(main), Some(toast)) = (
        app.get_webview_window(super::MAIN_WINDOW),
        app.get_webview_window(TOAST),
    ) else {
        return;
    };
    let scale = main.scale_factor().unwrap_or(1.0);
    let (Ok(pos), Ok(size)) = (main.outer_position(), main.outer_size()) else {
        return;
    };
    let pos = pos.to_logical::<f64>(scale);
    let size = size.to_logical::<f64>(scale);
    let (cx, cy) = (pos.x + size.width / 2.0, pos.y + size.height / 2.0);
    let radius = super::CORE_DIAMETER / 2.0;

    // Right of the circle, or left when that would leave the screen.
    let screen_right = main
        .current_monitor()
        .ok()
        .flatten()
        .map(|m| {
            let p = m.position().to_logical::<f64>(m.scale_factor());
            let s = m.size().to_logical::<f64>(m.scale_factor());
            p.x + s.width
        })
        .unwrap_or(f64::MAX);
    let mut x = cx + radius + GAP;
    if x + W > screen_right {
        x = cx - radius - GAP - W;
    }
    let _ = toast.set_position(LogicalPosition::new(x, cy - H / 2.0));
    let _ = app.emit_to(TOAST, "toast", &summary);
    let _ = toast.show();
}

#[tauri::command]
pub fn hide_toast(app: AppHandle) {
    if let Some(t) = app.get_webview_window(TOAST) {
        let _ = t.hide();
    }
}
