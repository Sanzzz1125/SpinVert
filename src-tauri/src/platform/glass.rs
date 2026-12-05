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

/// Animate the glass to `scale` x its resting size, in step with the CSS core.
#[cfg(target_os = "macos")]
pub fn set_scale<R: Runtime>(window: &WebviewWindow<R>, scale: f64) {
    let _ = window.run_on_main_thread(move || unsafe { mac::set_scale(scale) });
}

#[cfg(not(target_os = "macos"))]
pub fn set_scale<R: Runtime>(_window: &WebviewWindow<R>, _scale: f64) {}

#[cfg(target_os = "macos")]
mod mac {
    use objc2::{
        msg_send,
        rc::{Allocated, Retained},
        runtime::{AnyClass, AnyObject, Bool, MessageReceiver},
        sel,
    };
    use objc2_foundation::{NSPoint, NSRect, NSSize};
    use std::cell::RefCell;

    /// Duration and curve match `.core` in src/app/app.css (180ms ease-out).
    const ANIMATION_SECS: f64 = 0.18;

    struct Glass {
        view: Retained<AnyObject>,
        center: NSPoint,
        diameter: f64,
    }

    thread_local! {
        // AppKit objects live on the main thread only.
        static GLASS: RefCell<Option<Glass>> = const { RefCell::new(None) };
    }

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
        // CoreAnimation clamps the radius to half the side, so one radius
        // keeps the view circular at every size during the shrink animation.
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
        let center = NSPoint::new(
            frame.origin.x + diameter / 2.0,
            frame.origin.y + diameter / 2.0,
        );
        GLASS.with_borrow_mut(|g| {
            *g = Some(Glass {
                view: glass,
                center,
                diameter,
            })
        });
        true
    }

    /// # Safety
    /// Must run on the main thread.
    pub unsafe fn set_scale(scale: f64) {
        GLASS.with_borrow(|g| {
            let Some(g) = g else { return };
            let d = g.diameter * scale;
            let frame = NSRect::new(
                NSPoint::new(g.center.x - d / 2.0, g.center.y - d / 2.0),
                NSSize::new(d, d),
            );
            let (Some(ctx_cls), Some(curve_cls)) = (
                AnyClass::get(c"NSAnimationContext"),
                AnyClass::get(c"CAMediaTimingFunction"),
            ) else {
                let _: () = unsafe { msg_send![&*g.view, setFrame: frame] };
                return;
            };
            unsafe {
                let _: () = msg_send![ctx_cls, beginGrouping];
                let ctx: Retained<AnyObject> = msg_send![ctx_cls, currentContext];
                let _: () = msg_send![&*ctx, setDuration: ANIMATION_SECS];
                // `functionWithControlPoints::::` has unnamed selector parts,
                // which msg_send! cannot spell. Autoreleased; retained by ctx.
                let curve: *mut AnyObject = MessageReceiver::send_message(
                    curve_cls,
                    sel!(functionWithControlPoints::::),
                    (0.22f32, 1.0f32, 0.36f32, 1.0f32),
                );
                let _: () = msg_send![&*ctx, setTimingFunction: curve];
                let animator: Retained<AnyObject> = msg_send![&*g.view, animator];
                let _: () = msg_send![&*animator, setFrame: frame];
                let _: () = msg_send![ctx_cls, endGrouping];
            }
        });
    }

    unsafe fn new_view(cls: &AnyClass, frame: NSRect) -> Retained<AnyObject> {
        let alloc: Allocated<AnyObject> = unsafe { msg_send![cls, alloc] };
        unsafe { msg_send![alloc, initWithFrame: frame] }
    }
}
