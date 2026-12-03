//! The switch session: which windows are listed, which one is selected, and the overlay.

use crate::layout::{self, Layout, Metrics};
use crate::theme::{self, Theme};
use crate::window_list::{self, AppIcon};
use crate::{hook, i18n};
use std::cell::{Cell, RefCell};
use std::sync::atomic::Ordering;
use std::time::Duration;
use windows::core::{w, BOOL, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Accessibility::NotifyWinEvent;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_MENU};
use windows::Win32::UI::WindowsAndMessaging::*;

const TIMER_SHOW: usize = 1;
const TIMER_WATCH: usize = 2;

/// A quick Alt+Tab tap switches without ever drawing the overlay.
const SHOW_DELAY_MS: u32 = 100;
/// Catches an Alt release the hook could not see (lock screen, UAC prompt).
const WATCH_INTERVAL_MS: u32 = 100;
/// Total time to wait for other apps' icons.
const ICON_BUDGET: Duration = Duration::from_millis(60);

struct Item {
    title: Vec<u16>,
    icon: Option<AppIcon>,
    thumbnail: Option<isize>,
}

impl Drop for Item {
    fn drop(&mut self) {
        if let Some(id) = self.thumbnail {
            unsafe {
                let _ = DwmUnregisterThumbnail(id);
            }
        }
    }
}

struct View {
    items: Vec<Item>,
    layout: Layout,
    theme: Theme,
    dpi: i32,
    font: HFONT,
    header: i32,
    /// Ignore the cursor until it really moves, or it would steal the selection on open.
    cursor: POINT,
}

impl View {
    fn px(&self, value: i32) -> i32 {
        scale(value, self.dpi)
    }
}

impl Drop for View {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(self.font.into());
        }
    }
}

struct Session {
    monitor: HMONITOR,
    windows: Vec<HWND>,
    selected: usize,
    view: Option<View>,
}

thread_local! {
    // Never borrowed across a Win32 call that can send messages back to our window.
    static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) };
    /// The window that had focus before the last switch.
    static PREVIOUS: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
}

fn scale(value: i32, dpi: i32) -> i32 {
    value * dpi / 96
}

fn cursor_pos() -> POINT {
    let mut point = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut point);
    }
    point
}

fn rotate(index: usize, len: usize, forward: bool) -> usize {
    match len {
        0 => 0,
        _ if forward => (index + 1) % len,
        _ => (index + len - 1) % len,
    }
}

fn first_selection(len: usize, focused: bool, forward: bool) -> usize {
    match (len, forward) {
        (0 | 1, _) => 0,
        (n, false) => n - 1,
        // If the first window already has focus, start from the next one.
        (_, true) => focused as usize,
    }
}

pub fn step(overlay: HWND, forward: bool) {
    if SESSION.with_borrow(|s| s.is_none()) {
        return begin(overlay, forward);
    }
    select(overlay, |s| rotate(s.selected, s.windows.len(), forward));
}

pub fn move_row(overlay: HWND, down: bool) {
    // Rows are known only once the overlay is laid out.
    if SESSION.with_borrow(|s| s.as_ref().is_some_and(|s| s.view.is_none())) {
        unsafe {
            let _ = KillTimer(Some(overlay), TIMER_SHOW);
        }
        show(overlay);
    }
    select(overlay, |s| match &s.view {
        Some(v) if !s.windows.is_empty() => {
            layout::vertical_neighbor(&v.layout.tiles, s.selected, down)
        }
        _ => s.selected,
    });
}

fn begin(overlay: HWND, forward: bool) {
    let monitor = unsafe { MonitorFromPoint(cursor_pos(), MONITOR_DEFAULTTONEAREST) };
    let (windows, focused) = window_list::on_monitor(monitor, PREVIOUS.get());
    let selected = first_selection(windows.len(), focused, forward);
    SESSION.set(Some(Session { monitor, windows, selected, view: None }));
    unsafe {
        SetTimer(Some(overlay), TIMER_SHOW, SHOW_DELAY_MS, None);
        SetTimer(Some(overlay), TIMER_WATCH, WATCH_INTERVAL_MS, None);
    }
}

fn select(overlay: HWND, choose: impl FnOnce(&Session) -> usize) {
    let changed = SESSION.with_borrow_mut(|s| {
        let s = s.as_mut()?;
        let old = s.selected;
        s.selected = choose(s);
        let view = s.view.as_ref()?;
        if old == s.selected {
            return None;
        }
        let margin = view.px(4);
        let rects = [old, s.selected].map(|i| {
            let t = view.layout.tiles[i];
            RECT {
                left: t.x - margin,
                top: t.y - margin,
                right: t.x + t.w + margin,
                bottom: t.y + t.h + margin,
            }
        });
        Some((rects, view.items[s.selected].title.clone()))
    });
    if let Some((rects, title)) = changed {
        for rect in &rects {
            unsafe {
                let _ = InvalidateRect(Some(overlay), Some(rect), false);
            }
        }
        announce(overlay, title);
    }
}

/// Lets screen readers speak the selected window's title.
fn announce(overlay: HWND, mut title: Vec<u16>) {
    title.push(0);
    unsafe {
        let _ = SetWindowTextW(overlay, PCWSTR(title.as_ptr()));
        NotifyWinEvent(EVENT_SYSTEM_ALERT, overlay, OBJID_WINDOW.0, 0);
    }
}

pub fn commit(overlay: HWND) {
    if let Some(session) = end(overlay) {
        // If the selected window was closed meanwhile, take the next one that is open.
        let (before, after) = session.windows.split_at(session.selected);
        let mut candidates = after.iter().chain(before);
        if let Some(&hwnd) = candidates.find(|&&h| unsafe { IsWindow(Some(h)).as_bool() }) {
            PREVIOUS.set(unsafe { GetForegroundWindow() });
            window_list::activate(hwnd);
        }
    }
}

pub fn cancel(overlay: HWND) {
    end(overlay);
}

fn end(overlay: HWND) -> Option<Session> {
    let session = SESSION.take()?;
    unsafe {
        let _ = KillTimer(Some(overlay), TIMER_SHOW);
        let _ = KillTimer(Some(overlay), TIMER_WATCH);
        let _ = ShowWindow(overlay, SW_HIDE);
    }
    Some(session)
}

pub fn on_timer(overlay: HWND, id: usize) {
    if id == TIMER_SHOW {
        unsafe {
            let _ = KillTimer(Some(overlay), TIMER_SHOW);
        }
        show(overlay);
    } else if unsafe { GetAsyncKeyState(VK_MENU.0 as i32) } >= 0 {
        // Normally the hook reported the release and a commit is already queued.
        hook::ACTIVE.store(false, Ordering::Relaxed);
        // No foreground window means the lock screen or a UAC prompt took over.
        if unsafe { GetForegroundWindow() }.is_invalid() {
            cancel(overlay);
        } else {
            commit(overlay);
        }
    }
}

fn aspect(hwnd: HWND) -> f32 {
    let mut rect = RECT::default();
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let mut placement = WINDOWPLACEMENT {
                length: size_of::<WINDOWPLACEMENT>() as u32,
                ..Default::default()
            };
            if GetWindowPlacement(hwnd, &mut placement).is_ok() {
                rect = placement.rcNormalPosition;
            }
        } else {
            let _ = GetWindowRect(hwnd, &mut rect);
        }
    }
    (rect.right - rect.left).max(1) as f32 / (rect.bottom - rect.top).max(1) as f32
}

fn create_font(height: i32) -> HFONT {
    unsafe {
        CreateFontW(
            -height, 0, 0, 0, FW_NORMAL.0 as i32, 0, 0, 0,
            DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY,
            DEFAULT_PITCH.0 as u32, w!("Segoe UI"),
        )
    }
}

fn show(overlay: HWND) {
    let Some((monitor, windows)) =
        SESSION.with_borrow(|s| s.as_ref().map(|s| (s.monitor, s.windows.clone())))
    else {
        return;
    };
    let (mut dpi_x, mut dpi_y) = (96u32, 96u32);
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
        let _ = GetMonitorInfoW(monitor, &mut info);
    }
    let dpi = dpi_x as i32;
    let px = |v| scale(v, dpi);
    let work = info.rcWork;
    let (work_w, work_h) = (work.right - work.left, work.bottom - work.top);
    let text_scale = theme::text_scale();
    let header = px(32) * text_scale / 100;
    let metrics = Metrics { preview_height: px(168), header, padding: px(8), gap: px(16) };
    let aspects: Vec<f32> = windows.iter().map(|&h| aspect(h)).collect();
    let mut layout = layout::compute(&aspects, metrics, work_w * 85 / 100, work_h * 85 / 100);
    if windows.is_empty() {
        (layout.width, layout.height) = (px(360).min(work_w), px(96));
    }

    let mut icon_budget = ICON_BUDGET;
    let items: Vec<Item> = windows
        .iter()
        .zip(&layout.tiles)
        .map(|(&hwnd, tile)| {
            let preview = RECT {
                left: tile.x + metrics.padding,
                top: tile.y + metrics.padding + metrics.header,
                right: tile.x + tile.w - metrics.padding,
                bottom: tile.y + tile.h - metrics.padding,
            };
            Item {
                title: window_list::title(hwnd),
                icon: window_list::icon(hwnd, px(20), &mut icon_budget),
                thumbnail: register_thumbnail(overlay, hwnd, preview),
            }
        })
        .collect();

    let (width, height) = (layout.width, layout.height);
    let theme = theme::load();
    let font = create_font(px(13) * text_scale / 100);
    let view = View { items, layout, theme, dpi, font, header, cursor: cursor_pos() };
    let title = SESSION.with_borrow_mut(|s| {
        // Loading icons can let messages through; the session may have changed meanwhile.
        let s = s.as_mut().filter(|s| s.windows == windows)?;
        let title = view.items.get(s.selected).map(|i| i.title.clone());
        s.view = Some(view);
        Some(title.unwrap_or_else(|| i18n::tr("no_windows").encode_utf16().collect()))
    });
    let Some(title) = title else { return };
    unsafe {
        let round = DWMWCP_ROUND;
        let dark = BOOL::from(theme.dark);
        let _ = DwmSetWindowAttribute(
            overlay,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &round as *const _ as *const _,
            4,
        );
        let _ = DwmSetWindowAttribute(
            overlay,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark as *const _ as *const _,
            4,
        );
        let _ = SetWindowPos(
            overlay,
            Some(HWND_TOPMOST),
            work.left + (work_w - width) / 2,
            work.top + (work_h - height) / 2,
            width,
            height,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        let _ = InvalidateRect(Some(overlay), None, false);
    }
    announce(overlay, title);
}

/// DWM draws the live preview itself. Returns None when there is no usable picture.
fn register_thumbnail(overlay: HWND, source: HWND, area: RECT) -> Option<isize> {
    unsafe {
        let id = DwmRegisterThumbnail(overlay, source).ok()?;
        let size = DwmQueryThumbnailSourceSize(id).unwrap_or_default();
        let (w, h) = (area.right - area.left, area.bottom - area.top);
        let ratio = (w as f32 / size.cx as f32).min(h as f32 / size.cy as f32).min(1.0);
        let (tw, th) = ((size.cx as f32 * ratio) as i32, (size.cy as f32 * ratio) as i32);
        let (left, top) = (area.left + (w - tw) / 2, area.top + (h - th) / 2);
        let properties = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE,
            rcDestination: RECT { left, top, right: left + tw, bottom: top + th },
            fVisible: true.into(),
            ..Default::default()
        };
        // Some minimized windows only offer their tiny title bar.
        let usable = size.cx >= 2 && size.cy >= 40;
        if !usable || DwmUpdateThumbnailProperties(id, &properties).is_err() {
            let _ = DwmUnregisterThumbnail(id);
            return None;
        }
        Some(id)
    }
}

pub fn on_mouse_move(overlay: HWND) {
    let now = cursor_pos();
    // Windows also sends this message when the cursor did not move.
    let moved = SESSION.with_borrow_mut(|s| {
        let view = s.as_mut().and_then(|s| s.view.as_mut());
        view.is_some_and(|v| std::mem::replace(&mut v.cursor, now) != now)
    });
    if moved {
        if let Some(index) = tile_at(overlay, now) {
            select(overlay, |_| index);
        }
    }
}

pub fn on_click(overlay: HWND) {
    if let Some(index) = tile_at(overlay, cursor_pos()) {
        select(overlay, |_| index);
        hook::ACTIVE.store(false, Ordering::Relaxed);
        commit(overlay);
    }
}

fn tile_at(overlay: HWND, mut point: POINT) -> Option<usize> {
    unsafe {
        let _ = ScreenToClient(overlay, &mut point);
    }
    SESSION.with_borrow(|s| {
        let view = s.as_ref()?.view.as_ref()?;
        view.layout.tiles.iter().position(|t| t.contains(point.x, point.y))
    })
}

pub fn paint(overlay: HWND) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let dc = BeginPaint(overlay, &mut ps);
        let mut client = RECT::default();
        let _ = GetClientRect(overlay, &mut client);
        // Draw off screen first so nothing flickers.
        let memory = CreateCompatibleDC(Some(dc));
        let bitmap = CreateCompatibleBitmap(dc, client.right, client.bottom);
        let old = SelectObject(memory, bitmap.into());
        SESSION.with_borrow(|s| {
            if let Some((s, view)) = s.as_ref().and_then(|s| Some((s, s.view.as_ref()?))) {
                draw(memory, client, view, s.selected);
            }
        });
        let r = ps.rcPaint;
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let _ = BitBlt(dc, r.left, r.top, w, h, Some(memory), r.left, r.top, SRCCOPY);
        SelectObject(memory, old);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(memory);
        let _ = EndPaint(overlay, &ps);
    }
}

unsafe fn draw(dc: HDC, client: RECT, view: &View, selected: usize) {
    let background = CreateSolidBrush(view.theme.background);
    FillRect(dc, &client, background);
    let _ = DeleteObject(background.into());
    SetBkMode(dc, TRANSPARENT);
    SetTextColor(dc, view.theme.text);
    let old_font = SelectObject(dc, view.font.into());
    if view.items.is_empty() {
        let mut text: Vec<u16> = i18n::tr("no_windows").encode_utf16().collect();
        let mut rect = client;
        let format = DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX;
        DrawTextW(dc, &mut text, &mut rect, format);
    }
    for (i, (item, &tile)) in view.items.iter().zip(&view.layout.tiles).enumerate() {
        draw_tile(dc, view, item, tile, i == selected);
    }
    SelectObject(dc, old_font);
}

unsafe fn draw_tile(dc: HDC, view: &View, item: &Item, t: layout::Tile, selected: bool) {
    let px = |v| view.px(v);
    let brush = CreateSolidBrush(view.theme.tile);
    let pen = if selected {
        CreatePen(PS_SOLID, px(3), view.theme.selection)
    } else {
        CreatePen(PS_SOLID, 1, view.theme.border)
    };
    let (old_brush, old_pen) = (SelectObject(dc, brush.into()), SelectObject(dc, pen.into()));
    let _ = RoundRect(dc, t.x, t.y, t.x + t.w, t.y + t.h, px(12), px(12));
    SelectObject(dc, old_brush);
    SelectObject(dc, old_pen);
    let _ = DeleteObject(brush.into());
    let _ = DeleteObject(pen.into());

    let (pad, header, icon) = (px(8), view.header, px(20));
    let top = t.y + px(4);
    let mut left = t.x + px(12);
    if let Some(app_icon) = &item.icon {
        draw_icon(dc, app_icon, left, top + (header - icon) / 2, icon);
        left += icon + pad;
    }
    let mut rect = RECT { left, top, right: t.x + t.w - pad, bottom: top + header };
    let mut title = item.title.clone();
    let format = DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX;
    DrawTextW(dc, &mut title, &mut rect, format);

    if let (None, Some(app_icon)) = (item.thumbnail, &item.icon) {
        let room = t.h - header - 2 * pad;
        let big = px(48).min(room);
        draw_icon(dc, app_icon, t.x + (t.w - big) / 2, t.y + pad + header + (room - big) / 2, big);
    }
}

unsafe fn draw_icon(dc: HDC, icon: &AppIcon, x: i32, y: i32, size: i32) {
    match icon {
        AppIcon::Shared(handle) => {
            let _ = DrawIconEx(dc, x, y, *handle, size, size, 0, None, DI_NORMAL);
        }
        AppIcon::Owned(bitmap) => {
            let mut info = BITMAP::default();
            GetObjectW(
                (*bitmap).into(),
                size_of::<BITMAP>() as i32,
                Some(&mut info as *mut _ as *mut _),
            );
            let source = CreateCompatibleDC(Some(dc));
            let old = SelectObject(source, (*bitmap).into());
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
                ..Default::default()
            };
            let _ = AlphaBlend(
                dc, x, y, size, size, source, 0, 0, info.bmWidth, info.bmHeight, blend,
            );
            SelectObject(source, old);
            let _ = DeleteDC(source);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{first_selection, rotate};

    #[test]
    fn selection_starts_after_the_focused_window() {
        assert_eq!(first_selection(3, true, true), 1);
        assert_eq!(first_selection(3, false, true), 0);
        assert_eq!(first_selection(3, true, false), 2);
        assert_eq!(first_selection(1, true, true), 0);
        assert_eq!(first_selection(0, true, false), 0);
    }

    #[test]
    fn rotation_wraps_both_ways() {
        assert_eq!(rotate(2, 3, true), 0);
        assert_eq!(rotate(0, 3, false), 2);
        assert_eq!(rotate(0, 0, true), 0);
    }
}
