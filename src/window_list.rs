//! Finds the switchable windows on one monitor and brings one of them to the front.

use std::time::{Duration, Instant};
use windows::core::{w, BOOL, HSTRING};
use windows::Win32::Foundation::{E_FAIL, HWND, LPARAM, SIZE, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_ID;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    IsWindowEnabled, SendInput, INPUT, INPUT_MOUSE,
};
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_ICONONLY,
};
use windows::Win32::UI::WindowsAndMessaging::*;

pub enum AppIcon {
    /// Owned by the other app, must not be destroyed here.
    Shared(HICON),
    Owned(HBITMAP),
}

impl Drop for AppIcon {
    fn drop(&mut self) {
        if let AppIcon::Owned(bitmap) = self {
            unsafe {
                let _ = DeleteObject((*bitmap).into());
            }
        }
    }
}

pub fn title(hwnd: HWND) -> Vec<u16> {
    let mut buffer = [0u16; 256];
    let len = unsafe { GetWindowTextW(hwnd, &mut buffer) };
    buffer[..len as usize].to_vec()
}

fn ex_style(hwnd: HWND) -> WINDOW_EX_STYLE {
    WINDOW_EX_STYLE(unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32)
}

/// Hidden by DWM: suspended store apps and windows on other virtual desktops.
fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    unsafe {
        DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4).is_ok()
            && cloaked != 0
    }
}

/// A window that can be shown in the list by itself.
fn is_listable(hwnd: HWND) -> bool {
    let style = ex_style(hwnd);
    let hidden_style = style.contains(WS_EX_TOOLWINDOW) || style.contains(WS_EX_NOACTIVATE);
    let shown = unsafe { IsWindowVisible(hwnd).as_bool() && GetWindowTextLengthW(hwnd) > 0 };
    shown && (style.contains(WS_EX_APPWINDOW) || !hidden_style)
}

/// An app's main window and its dialogs share one entry: the last active one that can be
/// listed, so a floating palette does not hide its app.
fn represents_owner_group(hwnd: HWND) -> bool {
    unsafe {
        let owner = GetAncestor(hwnd, GA_ROOTOWNER);
        let popup = GetLastActivePopup(owner);
        let entry = if is_listable(popup) { popup } else { owner };
        entry == hwnd
    }
}

fn is_switchable(hwnd: HWND) -> bool {
    is_listable(hwnd)
        && (ex_style(hwnd).contains(WS_EX_APPWINDOW) || represents_owner_group(hwnd))
        && !is_cloaked(hwnd)
}

struct Search {
    monitor: HMONITOR,
    found: Vec<HWND>,
}

unsafe extern "system" fn collect(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let search = &mut *(lparam.0 as *mut Search);
    // For minimized windows this uses the position they will be restored to.
    if MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) == search.monitor && is_switchable(hwnd) {
        search.found.push(hwnd);
    }
    true.into()
}

fn rank(focused: bool, minimized: bool, topmost: bool, previous: bool) -> u8 {
    match (focused, minimized, topmost, previous) {
        (true, ..) => 0,
        (_, true, ..) => 4,
        (_, _, false, _) => 2,
        // So that Alt+Tab can go back and forth with an always-on-top window.
        (_, _, true, true) => 1,
        (_, _, true, false) => 3,
    }
}

fn root_owner(hwnd: HWND) -> HWND {
    unsafe { GetAncestor(hwnd, GA_ROOTOWNER) }
}

/// Windows on `monitor`, most recently used first. The bool tells whether the first one
/// already has focus. `previous` is the window the last switch left.
pub fn on_monitor(monitor: HMONITOR, previous: HWND) -> (Vec<HWND>, bool) {
    let mut search = Search { monitor, found: Vec::new() };
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&mut search as *mut _ as isize));
    }
    let foreground = unsafe { GetForegroundWindow() };
    let mut found = search.found;
    // Z-order is recency order, except that always-on-top windows are always first.
    found.sort_by_key(|&hwnd| {
        rank(
            hwnd == foreground,
            unsafe { IsIconic(hwnd).as_bool() },
            ex_style(hwnd).contains(WS_EX_TOPMOST),
            hwnd == previous,
        )
    });
    // Focus can be on an unlisted popup of the first window, or on nothing for a moment while
    // Windows changes the active window.
    let focused = foreground.is_invalid()
        || found.first().is_some_and(|&first| root_owner(first) == root_owner(foreground));
    (found, focused)
}

/// Windows of slow apps must not delay the overlay: `budget` limits the time spent asking them.
pub fn icon(hwnd: HWND, size: i32, budget: &mut Duration) -> Option<AppIcon> {
    let mut class = [0u16; 64];
    let len = unsafe { GetClassNameW(hwnd, &mut class) } as usize;
    if class[..len] == *unsafe { w!("ApplicationFrameWindow").as_wide() } {
        if let Ok(bitmap) = store_app_icon(hwnd, size) {
            return Some(AppIcon::Owned(bitmap));
        }
    }
    unsafe {
        for kind in [ICON_BIG, ICON_SMALL2] {
            if budget.is_zero() {
                break;
            }
            let started = Instant::now();
            let mut result = 0usize;
            let answered = SendMessageTimeoutW(
                hwnd,
                WM_GETICON,
                WPARAM(kind as usize),
                LPARAM(0),
                SMTO_ABORTIFHUNG | SMTO_BLOCK,
                20,
                Some(&mut result),
            );
            *budget = budget.saturating_sub(started.elapsed());
            if result != 0 {
                return Some(AppIcon::Shared(HICON(result as *mut _)));
            }
            if answered.0 == 0 {
                break;
            }
        }
        for index in [GCLP_HICON, GCLP_HICONSM] {
            let handle = GetClassLongPtrW(hwnd, index);
            if handle != 0 {
                return Some(AppIcon::Shared(HICON(handle as *mut _)));
            }
        }
    }
    None
}

/// Store apps do not expose a window icon; it comes from their Start menu entry.
fn store_app_icon(hwnd: HWND, size: i32) -> windows::core::Result<HBITMAP> {
    unsafe {
        let store: IPropertyStore = SHGetPropertyStoreForWindow(hwnd)?;
        let id = store.GetValue(&PKEY_AppUserModel_ID)?.to_string();
        if id.is_empty() {
            return Err(E_FAIL.into());
        }
        let path = HSTRING::from(format!("shell:AppsFolder\\{id}"));
        let item: IShellItemImageFactory = SHCreateItemFromParsingName(&path, None)?;
        item.GetImage(SIZE { cx: size, cy: size }, SIIGBF_ICONONLY)
    }
}

pub fn activate(mut hwnd: HWND) {
    unsafe {
        // A window blocked by its own dialog cannot be used; go to the dialog.
        let popup = GetLastActivePopup(hwnd);
        if !IsWindowEnabled(hwnd).as_bool()
            && IsWindowVisible(popup).as_bool()
            && IsWindowEnabled(popup).as_bool()
        {
            hwnd = popup;
        }
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindowAsync(hwnd, SW_RESTORE);
        }
        // Windows only lets the process that produced the last input change the
        // foreground window; an empty mouse event qualifies us.
        let input = [INPUT { r#type: INPUT_MOUSE, ..Default::default() }];
        SendInput(&input, size_of::<INPUT>() as i32);
        if !SetForegroundWindow(hwnd).as_bool() {
            SwitchToThisWindow(hwnd, true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::rank;

    #[test]
    fn order_is_focused_normal_topmost_minimized() {
        let focused = rank(true, false, false, false);
        let normal = rank(false, false, false, false);
        let topmost = rank(false, false, true, false);
        let minimized = rank(false, true, false, false);
        assert!(focused < normal && normal < topmost && topmost < minimized);
        // A focused always-on-top window is first; one just left comes right after it.
        assert_eq!(rank(true, false, true, true), focused);
        let just_left = rank(false, false, true, true);
        assert!(focused < just_left && just_left < normal);
    }
}
