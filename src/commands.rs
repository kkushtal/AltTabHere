//! Command line switches used by the installer.

use crate::{autostart, settings};
use windows::core::w;
use windows::Win32::Foundation::{CloseHandle, LPARAM, WPARAM};
use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetWindowThreadProcessId, PostMessageW, WM_CLOSE,
};

/// Runs a switch and returns the exit code, or None for a normal start.
pub fn run() -> Option<i32> {
    let ok = match std::env::args().nth(1)?.as_str() {
        "--quit" => quit_running(),
        "--enable-autostart" => autostart::enable().is_ok(),
        "--uninstall" => {
            settings::delete_all();
            let removed = !autostart::is_enabled() || autostart::disable().is_ok();
            quit_running() && removed
        }
        _ => false,
    };
    Some(!ok as i32)
}

/// Closes the running copy and waits for it, so that its file can be replaced.
fn quit_running() -> bool {
    unsafe {
        let Ok(hwnd) = FindWindowW(w!("AltTabHere"), None) else { return true };
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let Ok(process) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else { return false };
        let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        let exited = WaitForSingleObject(process, 5000).0 == 0;
        let _ = CloseHandle(process);
        exited
    }
}
