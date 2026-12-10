//! Win+D for one monitor: minimizes the windows on the monitor under the cursor, and the next
//! Win+D on that monitor brings them back.

use crate::window_list;
use std::cell::RefCell;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Gdi::{MonitorFromPoint, MonitorFromWindow, HMONITOR, MONITOR_DEFAULTTONEAREST};
use windows::Win32::UI::WindowsAndMessaging::*;

thread_local! {
    /// Per monitor: the windows the last Win+D minimized, most recently used first.
    static MINIMIZED: RefCell<Vec<(HMONITOR, Vec<HWND>)>> = const { RefCell::new(Vec::new()) };
}

#[derive(Debug, PartialEq)]
enum Action {
    Minimize,
    Restore,
}

/// Restores only when nothing on the monitor was opened since and something is left to restore,
/// like the Windows Win+D.
fn decide(open_now: usize, still_minimized: usize) -> Action {
    if open_now == 0 && still_minimized > 0 {
        Action::Restore
    } else {
        Action::Minimize
    }
}

fn is_minimized(hwnd: HWND) -> bool {
    unsafe { IsWindow(Some(hwnd)).as_bool() && IsIconic(hwnd).as_bool() }
}

pub fn toggle() {
    let mut cursor = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut cursor);
    }
    let monitor = unsafe { MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST) };
    let (entries, _) = window_list::on_monitor(monitor, HWND::default());
    let open: Vec<HWND> = entries
        .into_iter()
        .flat_map(|entry| entry.windows)
        .filter(|&h| unsafe { !IsIconic(h).as_bool() })
        .collect();
    let saved = MINIMIZED.with_borrow_mut(|all| {
        let index = all.iter().position(|(m, _)| *m == monitor)?;
        Some(all.swap_remove(index).1)
    });
    let saved: Vec<HWND> = saved
        .unwrap_or_default()
        .into_iter()
        .filter(|&h| is_minimized(h))
        .collect();

    if decide(open.len(), saved.len()) == Action::Restore {
        restore(&saved);
    } else if !open.is_empty() {
        minimize(&open);
        MINIMIZED.with_borrow_mut(|all| all.push((monitor, open)));
    }
}

fn minimize(windows: &[HWND]) {
    unsafe {
        let focus = GetForegroundWindow();
        for &hwnd in windows {
            // Without activating anything, so the focus does not jump to another monitor.
            let _ = ShowWindowAsync(hwnd, SW_SHOWMINNOACTIVE);
        }
        // The focused window is gone from view; hand the focus to the desktop as Windows does.
        if windows.contains(&focus) {
            let _ = SetForegroundWindow(GetShellWindow());
        }
    }
}

fn restore(windows: &[HWND]) {
    unsafe {
        // Bottom first, so the stacking order comes back as it was.
        for &hwnd in windows.iter().rev() {
            let _ = ShowWindowAsync(hwnd, SW_RESTORE);
        }
    }
    if let Some(&top) = windows.first() {
        let monitor = unsafe { MonitorFromWindow(top, MONITOR_DEFAULTTONEAREST) };
        window_list::activate(top, monitor);
    }
}

#[cfg(test)]
mod tests {
    use super::{decide, Action};

    #[test]
    fn second_press_restores_only_if_nothing_changed() {
        assert_eq!(decide(0, 3), Action::Restore);
        // A window was opened or restored by hand since.
        assert_eq!(decide(1, 3), Action::Minimize);
        // The minimized windows were closed or restored meanwhile.
        assert_eq!(decide(0, 0), Action::Minimize);
    }
}
