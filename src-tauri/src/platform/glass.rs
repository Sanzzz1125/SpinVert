//! Native glass behind the webview. CSS backdrop-filter cannot see the desktop
//! through a transparent window, so on macOS the blur comes from AppKit:
//! NSGlassEffectView (macOS 26+, Liquid Glass) or NSVisualEffectView before it.
//! Windows and Linux use the CSS frosted fallback in src/app/app.css.

use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{Runtime, WebviewWindow};

static INSTALLED: AtomicBool = AtomicBool::new(false);

/// Lets the frontend drop its CSS fallback when real glass is present.
#[tauri::command]
pub fn native_glass() -> bool {
    INSTALLED.load(Ordering::Relaxed)
}

#[cfg(target_os = "macos")]
pub fn install<R: Runtime>(window: &WebviewWindow<R>) {
    let result = window.with_webview(|webview| {
        // Runs on the main thread, as AppKit requires.
        let ok = unsafe { mac::install_behind(webview.inner().cast(), super::CORE_DIAMETER) };
        INSTALLED.store(ok, Ordering::Relaxed);
    });
    if let Err(err) = result {
        eprintln!("spinvert: native glass unavailable: {err}");
    }
}

#[cfg(not(target_os = "macos"))]
pub fn install<R: Runtime>(_window: &WebviewWindow<R>) {}

#[cfg(target_os = "macos")]
mod mac {
    use objc2::{
        msg_send,
        rc::{Allocated, Retained},
        runtime::{AnyClass, AnyObject, Bool},
    };
    use objc2_foundation::{NSPoint, NSRect, NSSize};

    const NS_WINDOW_BELOW: isize = -1;
    const MATERIAL_HUD_WINDOW: isize = 13;
    const BLENDING_BEHIND_WINDOW: isize = 0;
    /// Always active, so the glass doesn't go flat when Spinvert isn't focused.
    const STATE_ACTIVE: isize = 1;

    /// Adds a circular glass view centred under `webview` (a WKWebView).
    ///
    /// # Safety
    /// Must run on the main thread with a live WKWebView pointer.
    pub unsafe fn install_behind(webview: *mut AnyObject, diameter: f64) -> bool {
        let Some(webview) = (unsafe { webview.as_ref() }) else {
            return false;
        };
        let superview: Option<Retained<AnyObject>> = unsafe { msg_send![webview, superview] };
        let Some(superview) = superview else {
            return false;
        };

        let wf: NSRect = unsafe { msg_send![webview, frame] };
        let frame = NSRect::new(
            NSPoint::new(
                wf.origin.x + (wf.size.width - diameter) / 2.0,
                wf.origin.y + (wf.size.height - diameter) / 2.0,
            ),
            NSSize::new(diameter, diameter),
        );
        let radius = diameter / 2.0;

        let glass = if let Some(cls) = AnyClass::get(c"NSGlassEffectView") {
            let view = unsafe { new_view(cls, frame) };
            let _: () = unsafe { msg_send![&*view, setCornerRadius: radius] };
            view
        } else {
            let Some(cls) = AnyClass::get(c"NSVisualEffectView") else {
                return false;
            };
            let view = unsafe { new_view(cls, frame) };
            unsafe {
                let _: () = msg_send![&*view, setMaterial: MATERIAL_HUD_WINDOW];
                let _: () = msg_send![&*view, setBlendingMode: BLENDING_BEHIND_WINDOW];
                let _: () = msg_send![&*view, setState: STATE_ACTIVE];
                let _: () = msg_send![&*view, setWantsLayer: Bool::YES];
                let layer: Option<Retained<AnyObject>> = msg_send![&*view, layer];
                if let Some(layer) = layer {
                    let _: () = msg_send![&*layer, setCornerRadius: radius];
                    let _: () = msg_send![&*layer, setMasksToBounds: Bool::YES];
                }
            }
            view
        };

        unsafe {
            let _: () = msg_send![
                &*superview,
                addSubview: &*glass,
                positioned: NS_WINDOW_BELOW,
                relativeTo: webview
            ];
        }
        true
    }

    unsafe fn new_view(cls: &AnyClass, frame: NSRect) -> Retained<AnyObject> {
        let alloc: Allocated<AnyObject> = unsafe { msg_send![cls, alloc] };
        unsafe { msg_send![alloc, initWithFrame: frame] }
    }
}
