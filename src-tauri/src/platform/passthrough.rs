//! The window is a 320x320 square but only the circle is visible. Outside the
//! circle the window ignores the mouse so the desktop behind the transparent
//! corners stays clickable. A light poll (30 Hz, three cheap getters) decides.

use std::{
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Duration,
};
use tauri::{Runtime, WebviewWindow};

use super::CORE_DIAMETER;

/// While true (a drag is in progress or the ring is open) the whole window
/// takes input. Set by the ring in Phase 1.
pub static HOLD_OPEN: AtomicBool = AtomicBool::new(false);

const TICK: Duration = Duration::from_millis(33);
/// Extra sleep per tick while the circle is hidden (about 4 checks a second).
const HIDDEN_TICK: Duration = Duration::from_millis(220);
/// Extra CSS px around the core that still counts as "on the circle".
const MARGIN: f64 = 4.0;

pub fn start<R: Runtime>(window: &WebviewWindow<R>) {
    // Wayland cannot report a global cursor position; keep the window solid there.
    if cfg!(target_os = "linux") {
        return;
    }
    let window = window.clone();
    thread::Builder::new()
        .name("spinvert-passthrough".into())
        .spawn(move || {
            let mut ignoring = false;
            loop {
                thread::sleep(TICK);
                // Hidden circle: nothing to hit-test, so barely wake up.
                if !window.is_visible().unwrap_or(true) {
                    thread::sleep(HIDDEN_TICK);
                    continue;
                }
                let inside =
                    HOLD_OPEN.load(Ordering::Relaxed) || cursor_on_circle(&window).unwrap_or(true);
                if ignoring == inside {
                    ignoring = !inside;
                    let _ = window.set_ignore_cursor_events(ignoring);
                }
            }
        })
        .expect("spawn passthrough thread");
}

fn cursor_on_circle<R: Runtime>(window: &WebviewWindow<R>) -> tauri::Result<bool> {
    let cursor = window.cursor_position()?;
    let pos = window.outer_position()?;
    let size = window.outer_size()?;
    let scale = window.scale_factor()?;
    let cx = f64::from(pos.x) + f64::from(size.width) / 2.0;
    let cy = f64::from(pos.y) + f64::from(size.height) / 2.0;
    let dist = (cursor.x - cx).hypot(cursor.y - cy) / scale;
    Ok(dist <= CORE_DIAMETER / 2.0 + MARGIN)
}
