//! Notification area icon and its menu.

use crate::i18n::{self, tr};
use crate::{autostart, hook, settings};
use std::sync::atomic::Ordering;
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const MSG_TRAY: u32 = WM_APP + 10;

const CMD_ENABLED: u32 = 1;
const CMD_AUTOSTART: u32 = 2;
const CMD_EXIT: u32 = 3;
const CMD_DESKTOP: u32 = 4;
const CMD_LANGUAGE: u32 = 100;

/// Two overlapping windows, drawn in code so no icon file is needed.
fn app_icon() -> HICON {
    const N: usize = 32;
    let mut pixels = [0u32; N * N];
    let mut fill = |x0: usize, y0: usize, x1: usize, y1: usize, color: u32| {
        for y in y0..y1 {
            pixels[y * N + x0..y * N + x1].fill(color);
        }
    };
    fill(2, 4, 22, 20, 0xFF6B7785);
    fill(9, 10, 31, 29, 0x00000000);
    fill(10, 11, 30, 28, 0xFF2B88D8);
    fill(12, 15, 28, 26, 0xFFFFFFFF);
    let mask = [0u8; N * N / 8];
    unsafe {
        CreateIcon(None, N as i32, N as i32, 1, 32, mask.as_ptr(), pixels.as_ptr() as *const u8)
            .unwrap_or_default()
    }
}

fn base_data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        ..Default::default()
    }
}

pub fn add(hwnd: HWND) {
    let mut data = base_data(hwnd);
    data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    data.uCallbackMessage = MSG_TRAY;
    data.hIcon = app_icon();
    for (slot, c) in data.szTip.iter_mut().zip(tr("app_name").encode_utf16()) {
        *slot = c;
    }
    unsafe {
        // The shell keeps its own copy of the icon.
        let _ = Shell_NotifyIconW(NIM_ADD, &data);
        let _ = DestroyIcon(data.hIcon);
    }
}

pub fn remove(hwnd: HWND) {
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &base_data(hwnd));
    }
}

fn checked(on: bool) -> MENU_ITEM_FLAGS {
    if on { MF_CHECKED } else { MF_UNCHECKED }
}

fn append(menu: HMENU, flags: MENU_ITEM_FLAGS, id: usize, text: &str) {
    unsafe {
        let _ = AppendMenuW(menu, flags, id, &HSTRING::from(text));
    }
}

pub fn show_error(hwnd: HWND, key: &'static str) {
    let (text, caption) = (HSTRING::from(tr(key)), HSTRING::from(tr("app_name")));
    unsafe {
        MessageBoxW(Some(hwnd), &text, &caption, MB_ICONERROR | MB_SETFOREGROUND);
    }
}

pub fn show_menu(hwnd: HWND) {
    let enabled = hook::ENABLED.load(Ordering::Relaxed);
    let starts_with_windows = autostart::is_enabled();
    let mut autostart_flags = checked(starts_with_windows);
    if !starts_with_windows && !autostart::is_allowed() {
        autostart_flags |= MF_GRAYED;
    }
    unsafe {
        let (Ok(menu), Ok(languages)) = (CreatePopupMenu(), CreatePopupMenu()) else { return };
        for (i, locale) in i18n::LOCALES.iter().enumerate() {
            let id = CMD_LANGUAGE as usize + i;
            append(languages, checked(i18n::current() == i as u32), id, locale.name);
        }
        append(menu, checked(enabled), CMD_ENABLED as usize, tr("enabled"));
        let desktop = hook::DESKTOP.load(Ordering::Relaxed);
        append(menu, checked(desktop), CMD_DESKTOP as usize, tr("desktop"));
        append(menu, autostart_flags, CMD_AUTOSTART as usize, tr("autostart"));
        append(menu, MF_POPUP, languages.0 as usize, tr("language"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        append(menu, MF_STRING, CMD_EXIT as usize, tr("exit"));

        let mut point = POINT::default();
        let _ = GetCursorPos(&mut point);
        let previous = GetForegroundWindow();
        let _ = SetForegroundWindow(hwnd); // lets the menu close on an outside click
        let flags = TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON;
        let command = TrackPopupMenu(menu, flags, point.x, point.y, None, hwnd, None).0 as u32;
        let _ = DestroyMenu(menu);
        // Do not leave the focus on our invisible window.
        if GetForegroundWindow() == hwnd {
            let _ = SetForegroundWindow(previous);
        }

        match command {
            0 => {}
            CMD_ENABLED => {
                hook::ENABLED.store(!enabled, Ordering::Relaxed);
                settings::set_enabled(!enabled);
            }
            CMD_DESKTOP => {
                let on = !hook::DESKTOP.load(Ordering::Relaxed);
                hook::DESKTOP.store(on, Ordering::Relaxed);
                settings::set_show_desktop(on);
            }
            CMD_AUTOSTART => {
                let result = if starts_with_windows {
                    autostart::disable()
                } else {
                    autostart::enable()
                };
                if result.is_err() {
                    show_error(hwnd, "autostart_failed");
                }
            }
            CMD_EXIT => {
                let _ = DestroyWindow(hwnd);
            }
            id => {
                i18n::set_current(id - CMD_LANGUAGE);
                settings::set_language(i18n::current());
                remove(hwnd);
                add(hwnd); // refreshes the tooltip
            }
        }
    }
}
