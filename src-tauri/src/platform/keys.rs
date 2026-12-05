//! Is Option/Alt held right now? OS drag events carry no modifier keys, so
//! the ring polls this while a drag is over the window.

#[tauri::command]
pub fn option_key_down() -> bool {
    imp::option_down()
}

#[cfg(target_os = "macos")]
mod imp {
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventSourceFlagsState(state_id: i32) -> u64;
    }
    const COMBINED_SESSION_STATE: i32 = 0;
    const MASK_ALTERNATE: u64 = 0x0008_0000;

    pub fn option_down() -> bool {
        // Thread-safe C call; reads the live keyboard state.
        unsafe { CGEventSourceFlagsState(COMBINED_SESSION_STATE) & MASK_ALTERNATE != 0 }
    }
}

#[cfg(windows)]
mod imp {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetAsyncKeyState(v_key: i32) -> i16;
    }
    const VK_MENU: i32 = 0x12;

    pub fn option_down() -> bool {
        unsafe { GetAsyncKeyState(VK_MENU) as u16 & 0x8000 != 0 }
    }
}

/// Wayland can't read global key state; Linux gets a Compress slice instead.
#[cfg(not(any(target_os = "macos", windows)))]
mod imp {
    pub fn option_down() -> bool {
        false
    }
}
