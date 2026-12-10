#![windows_subsystem = "windows"]

mod autostart;
mod commands;
mod desktop;
mod hook;
mod hover;
mod i18n;
mod layout;
mod menu_style;
mod settings;
mod switcher;
mod taskbar_groups;
mod theme;
mod tray;
mod window_list;

use std::sync::atomic::{AtomicU32, Ordering};
use windows::core::{w, Result};
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::RemoteDesktop::{
    WTSRegisterSessionNotification, NOTIFY_FOR_THIS_SESSION,
};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::*;

/// Sent by Explorer when the taskbar is recreated and tray icons must be added again.
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        hook::MSG_STEP => switcher::step(hwnd, wparam.0 != 0),
        hook::MSG_ROW => switcher::move_row(hwnd, wparam.0 != 0),
        hook::MSG_COMMIT => switcher::commit(hwnd),
        hook::MSG_CANCEL => switcher::cancel(hwnd),
        hook::MSG_DESKTOP => desktop::toggle(),
        hook::MSG_FAILED => {
            tray::show_error(hwnd, "hook_failed");
            let _ = DestroyWindow(hwnd);
        }
        WM_WTSSESSION_CHANGE if wparam.0 as u32 == WTS_SESSION_UNLOCK => hook::reinstall(),
        WM_POWERBROADCAST if wparam.0 as u32 == PBT_APMRESUMEAUTOMATIC => {
            hook::reinstall();
            return LRESULT(1);
        }
        WM_DISPLAYCHANGE => {
            hook::ACTIVE.store(false, Ordering::Relaxed);
            switcher::cancel(hwnd);
        }
        tray::MSG_TRAY => {
            if matches!(lparam.0 as u32, WM_RBUTTONUP | WM_LBUTTONUP) {
                tray::show_menu(hwnd);
            }
        }
        // Alt+F4 must not quit the app; the installer closes it with WM_CLOSE.
        WM_SYSCOMMAND if wparam.0 & 0xFFF0 == SC_CLOSE as usize => {}
        WM_MEASUREITEM if menu_style::measure(lparam) => return LRESULT(1),
        WM_DRAWITEM if menu_style::draw(lparam) => return LRESULT(1),
        WM_TIMER => switcher::on_timer(hwnd, wparam.0),
        WM_PAINT => switcher::paint(hwnd),
        WM_ERASEBKGND => return LRESULT(1),
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEMOVE => switcher::on_mouse_move(hwnd),
        WM_LBUTTONUP => switcher::on_click(hwnd),
        WM_DESTROY => {
            hover::restore();
            tray::remove(hwnd);
            PostQuitMessage(0);
        }
        _ if msg == TASKBAR_CREATED.load(Ordering::Relaxed) => tray::add(hwnd),
        _ => return DefWindowProcW(hwnd, msg, wparam, lparam),
    }
    LRESULT(0)
}

fn main() -> Result<()> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if let Some(code) = commands::run() {
            std::process::exit(code);
        }
        hover::restore_stale();
        let _mutex = CreateMutexW(None, false, w!("AltTabHere.SingleInstance"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return Ok(());
        }
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        i18n::set_current(settings::language());
        hook::ENABLED.store(settings::enabled(), Ordering::Relaxed);
        hook::DESKTOP.store(settings::show_desktop(), Ordering::Relaxed);
        TASKBAR_CREATED.store(RegisterWindowMessageW(w!("TaskbarCreated")), Ordering::Relaxed);
        taskbar_groups::start();

        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: w!("AltTabHere"),
            ..Default::default()
        };
        RegisterClassW(&class);
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class.lpszClassName,
            w!(""),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        )?;
        // We run elevated; Explorer does not, so its message must be let through.
        let created = TASKBAR_CREATED.load(Ordering::Relaxed);
        let _ = ChangeWindowMessageFilterEx(hwnd, created, MSGFLT_ALLOW, None);
        tray::add(hwnd);
        let _ = WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION);
        hook::start(hwnd);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}
