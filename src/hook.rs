//! Global keyboard hook. It runs on its own thread and does no slow work, so it never delays
//! the user's typing.

use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::{
    GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL,
};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const MSG_STEP: u32 = WM_APP + 1; // wparam: 1 = forward, 0 = backward
pub const MSG_ROW: u32 = WM_APP + 2; // wparam: 1 = down, 0 = up
pub const MSG_COMMIT: u32 = WM_APP + 3;
pub const MSG_CANCEL: u32 = WM_APP + 4;
pub const MSG_FAILED: u32 = WM_APP + 5; // the hook could not be installed
pub const MSG_DESKTOP: u32 = WM_APP + 7; // Win+D

const MSG_REINSTALL: u32 = WM_APP + 6; // to the hook thread

/// True from the first Alt+Tab until Alt is released or the switch is cancelled.
pub static ACTIVE: AtomicBool = AtomicBool::new(false);
pub static ENABLED: AtomicBool = AtomicBool::new(true);
/// Win+D for the monitor under the cursor; off unless the user turns it on.
pub static DESKTOP: AtomicBool = AtomicBool::new(false);
static TARGET: AtomicIsize = AtomicIsize::new(0);
static THREAD: AtomicU32 = AtomicU32::new(0);
/// One bit per captured key whose press was hidden and whose release is still to come.
static HIDDEN: AtomicU32 = AtomicU32::new(0);

/// Keys kept from other apps while switching. F4, Space, Enter and Delete do nothing here, but
/// with Alt they would act on the app behind the overlay.
const CAPTURED: [VIRTUAL_KEY; 10] = [
    VK_TAB, VK_LEFT, VK_RIGHT, VK_UP, VK_DOWN, VK_ESCAPE, VK_F4, VK_SPACE, VK_RETURN, VK_DELETE,
];

/// Keys whose hidden presses are tracked: the captured keys and D of Win+D.
const TRACKED: [VIRTUAL_KEY; 11] = [
    VK_TAB, VK_LEFT, VK_RIGHT, VK_UP, VK_DOWN, VK_ESCAPE, VK_F4, VK_SPACE, VK_RETURN, VK_DELETE,
    VK_D,
];

pub fn start(target: HWND) {
    TARGET.store(target.0 as isize, Ordering::Relaxed);
    std::thread::spawn(|| unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
        THREAD.store(GetCurrentThreadId(), Ordering::Relaxed);
        let mut hook = install();
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if msg.message == MSG_REINSTALL {
                if let Some(old) = hook {
                    let _ = UnhookWindowsHookEx(old);
                }
                HIDDEN.store(0, Ordering::Relaxed);
                hook = install();
            }
        }
    });
}

fn install() -> Option<HHOOK> {
    let hook = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), None, 0) };
    if hook.is_err() {
        post(MSG_FAILED, 0);
    }
    hook.ok()
}

/// Windows can drop a hook without telling when the system is too slow, for example around
/// sleep. Installing it again makes sure it works.
pub fn reinstall() {
    let thread = THREAD.load(Ordering::Relaxed);
    unsafe {
        let _ = PostThreadMessageW(thread, MSG_REINSTALL, WPARAM(0), LPARAM(0));
    }
}

fn post(message: u32, value: usize) {
    let hwnd = HWND(TARGET.load(Ordering::Relaxed) as *mut _);
    unsafe {
        let _ = PostMessageW(Some(hwnd), message, WPARAM(value), LPARAM(0));
    }
}

fn is_down(key: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(key.0 as i32) < 0 }
}

/// Windows would treat "Alt down, Alt up" (Tab is hidden from it) as a request to open the
/// focused app's menu, and a lone Win press as one to open Start. An unassigned key in between
/// prevents both.
fn mask_alt_press() {
    let key = |flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: VIRTUAL_KEY(0xE8), dwFlags: flags, ..Default::default() },
        },
    };
    let inputs = [key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP)];
    unsafe {
        SendInput(&inputs, size_of::<INPUT>() as i32);
    }
}

/// Hides a release only if its press was hidden, so no app is left with a stuck key. Also hides
/// the repeats of a hidden key that is still held after the switch ended.
fn handle(key: VIRTUAL_KEY, is_key_down: bool, alt: bool) -> bool {
    let bit = TRACKED.iter().position(|&k| k == key).map_or(0, |i| 1 << i);
    if !is_key_down && bit != 0 {
        return HIDDEN.fetch_and(!bit, Ordering::Relaxed) & bit != 0;
    }
    if process(key, is_key_down, alt) {
        HIDDEN.fetch_or(bit, Ordering::Relaxed);
        return true;
    }
    HIDDEN.load(Ordering::Relaxed) & bit != 0
}

/// Win+D alone; Win+Shift+D and other combinations stay with Windows.
fn is_show_desktop() -> bool {
    ENABLED.load(Ordering::Relaxed)
        && DESKTOP.load(Ordering::Relaxed)
        && (is_down(VK_LWIN) || is_down(VK_RWIN))
        && !is_down(VK_SHIFT)
        && !is_down(VK_CONTROL)
        && !is_down(VK_MENU)
}

/// Returns true when the key must be hidden from the rest of the system.
fn process(key: VIRTUAL_KEY, is_key_down: bool, alt: bool) -> bool {
    if matches!(key, VK_LMENU | VK_RMENU | VK_MENU) {
        if !is_key_down && ACTIVE.swap(false, Ordering::Relaxed) {
            post(MSG_COMMIT, 0);
        }
        return false;
    }
    if !ACTIVE.load(Ordering::Relaxed) && key == VK_D && is_key_down && is_show_desktop() {
        mask_alt_press();
        post(MSG_DESKTOP, 0);
        return true;
    }
    if !ACTIVE.load(Ordering::Relaxed) {
        // Ctrl+Alt+Tab (also AltGr+Tab) and Win combinations stay with Windows.
        let starts = key == VK_TAB
            && is_key_down
            && alt
            && ENABLED.load(Ordering::Relaxed)
            && !is_down(VK_CONTROL)
            && !is_down(VK_LWIN)
            && !is_down(VK_RWIN);
        if !starts {
            return false;
        }
        ACTIVE.store(true, Ordering::Relaxed);
        mask_alt_press();
        post(MSG_STEP, !is_down(VK_SHIFT) as usize);
        return true;
    }
    if !CAPTURED.contains(&key) {
        return false;
    }
    match key {
        VK_TAB => {
            let shift = is_down(VK_SHIFT);
            if shift {
                // Alt+Shift with nothing between would switch the keyboard layout.
                mask_alt_press();
            }
            post(MSG_STEP, !shift as usize);
        }
        VK_RIGHT => post(MSG_STEP, 1),
        VK_LEFT => post(MSG_STEP, 0),
        VK_DOWN => post(MSG_ROW, 1),
        VK_UP => post(MSG_ROW, 0),
        VK_ESCAPE => {
            ACTIVE.store(false, Ordering::Relaxed);
            post(MSG_CANCEL, 0);
        }
        _ => {}
    }
    true
}

unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let info = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
        let down = matches!(wparam.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
        let alt = info.flags.contains(LLKHF_ALTDOWN);
        if handle(VIRTUAL_KEY(info.vkCode as u16), down, alt) {
            return LRESULT(1);
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

#[cfg(test)]
mod tests {
    use super::*;

    // One test, because the key state is shared.
    #[test]
    fn keys_are_hidden_only_as_whole_presses() {
        // A normal Tab passes through.
        assert!(!handle(VK_TAB, true, false));
        assert!(!handle(VK_TAB, false, false));

        ACTIVE.store(true, Ordering::Relaxed);
        // Pressed before the switch, released during it: the app must see the release.
        assert!(!handle(VK_RIGHT, false, true));
        // Pressed during the switch: both halves are hidden.
        assert!(handle(VK_F4, true, true));
        assert!(handle(VK_F4, false, true));
        // Esc ends the switch; its repeats and release stay hidden.
        assert!(handle(VK_ESCAPE, true, true));
        assert!(!ACTIVE.load(Ordering::Relaxed));
        assert!(handle(VK_ESCAPE, true, true));
        assert!(handle(VK_ESCAPE, false, true));
        assert!(!handle(VK_ESCAPE, true, true));

        // Other keys always pass, and releasing Alt ends the switch.
        ACTIVE.store(true, Ordering::Relaxed);
        assert!(!handle(VIRTUAL_KEY(b'A' as u16), true, true));
        assert!(!handle(VK_LMENU, false, false));
        assert!(!ACTIVE.load(Ordering::Relaxed));

        // D without Win, or with the option off, always passes.
        assert!(!handle(VK_D, true, false));
        assert!(!handle(VK_D, false, false));
    }
}
