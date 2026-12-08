//! Settings stored in the registry for the current user.

use windows::core::{w, PCWSTR};
use windows::Win32::System::Registry::*;

const APP_KEY: PCWSTR = w!(r"Software\AltTabHere");
const LANGUAGE: PCWSTR = w!("Language");
const ENABLED: PCWSTR = w!("Enabled");
const SHOW_DESKTOP: PCWSTR = w!("ShowDesktop");

/// Reads a number from the current user's registry.
pub fn read_number(key: PCWSTR, name: PCWSTR, default: u32) -> u32 {
    let mut value = 0u32;
    let mut size = 4u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            name,
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut _ as *mut _),
            Some(&mut size),
        )
    };
    if result.is_ok() { value } else { default }
}

fn write_number(name: PCWSTR, value: u32) {
    unsafe {
        let _ = RegSetKeyValueW(
            HKEY_CURRENT_USER,
            APP_KEY,
            name,
            REG_DWORD.0,
            Some(&value as *const _ as *const _),
            4,
        );
    }
}

pub fn language() -> u32 {
    read_number(APP_KEY, LANGUAGE, 0)
}

pub fn set_language(index: u32) {
    write_number(LANGUAGE, index);
}

pub fn enabled() -> bool {
    read_number(APP_KEY, ENABLED, 1) != 0
}

pub fn set_enabled(enabled: bool) {
    write_number(ENABLED, enabled as u32);
}

pub fn show_desktop() -> bool {
    read_number(APP_KEY, SHOW_DESKTOP, 0) != 0
}

pub fn set_show_desktop(on: bool) {
    write_number(SHOW_DESKTOP, on as u32);
}

pub fn delete_all() {
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, APP_KEY);
    }
}
