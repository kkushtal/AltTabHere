//! Turns "activate a window by hovering over it" off for a moment after a
//! switch. Otherwise moving the mouse right after Alt+Tab gives the focus back
//! to whatever window is under the pointer, and the switch looks like it never
//! happened.
//!
//! Windows takes the value of this setting through `uiParam` when disabling and
//! through a `BOOL` pointer when enabling, so the two calls differ.

use std::path::PathBuf;

use windows::core::BOOL;
use windows::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, SPI_GETACTIVEWINDOWTRACKING, SPI_SETACTIVEWINDOWTRACKING,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

/// Left on disk while the setting is off, so a crash cannot leave hovering
/// disabled forever: the next start restores it.
fn marker() -> PathBuf {
    std::env::temp_dir().join("alttabhere-hover-muted")
}

fn is_enabled() -> bool {
    let mut value = BOOL(0);
    unsafe {
        SystemParametersInfoW(
            SPI_GETACTIVEWINDOWTRACKING,
            0,
            Some(&mut value as *mut _ as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
            && value.as_bool()
    }
}

pub fn mute() {
    if !is_enabled() {
        return;
    }
    let _ = std::fs::write(marker(), b"1");
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_SETACTIVEWINDOWTRACKING,
            0,
            None,
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
    }
}

pub fn restore() {
    if !marker().exists() {
        return;
    }
    let on = BOOL(1);
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_SETACTIVEWINDOWTRACKING,
            0,
            Some(&on as *const _ as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
    }
    let _ = std::fs::remove_file(marker());
}

/// A previous run may have been killed before the timer fired.
pub fn restore_stale() {
    restore();
}
