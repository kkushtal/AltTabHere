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
const TIMER_VERIFY: usize = 3;
const TIMER_HOVER: usize = 4;
const TIMER_WARM: usize = 5;
/// How long a tile must stay selected before its window is activated behind the
/// overlay, so a heavy app is already painted when Alt is released.
const WARM_DELAY_MS: u32 = 350;
/// The windows just activated; checked once shortly after, because another
/// window (or the hover setting) can take the focus back at once.
const VERIFY_DELAY_MS: u32 = 180;
/// How long "activate on hover" stays off after a switch.
const HOVER_MUTE_MS: u32 = 1500;

/// A quick Alt+Tab tap switches without ever drawing the overlay.
const SHOW_DELAY_MS: u32 = 100;
/// Catches an Alt release the hook could not see (lock screen, UAC prompt).
const WATCH_INTERVAL_MS: u32 = 100;
/// Total time to wait for other apps' icons.
const ICON_BUDGET: Duration = Duration::from_millis(60);

struct Item {
    title: Vec<u16>,
    icon: Option<AppIcon>,
    thumbnails: Vec<isize>,
    /// Number of windows in the entry; > 1 means a collapsed Snap group.
    count: usize,
}

impl Drop for Item {
    fn drop(&mut self) {
        unsafe {
            for id in self.thumbnails.drain(..) {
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
    entries: Vec<window_list::Entry>,
    selected: usize,
    view: Option<View>,
}

thread_local! {
    // Never borrowed across a Win32 call that can send messages back to our window.
    static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) };
    /// The window that had focus before the last switch.
    static PREVIOUS: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
static VERIFY: RefCell<Option<(Vec<HWND>, HWND)>> = const { RefCell::new(None) };
/// Foreground window from before a warm-up activation, restored on cancel.
static WARM_PREVIOUS: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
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
    select(overlay, |s| rotate(s.selected, s.entries.len(), forward));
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
        Some(v) if !s.entries.is_empty() => {
            layout::vertical_neighbor(&v.layout.tiles, s.selected, down)
        }
        _ => s.selected,
    });
}

fn begin(overlay: HWND, forward: bool) {
    let monitor = unsafe { MonitorFromPoint(cursor_pos(), MONITOR_DEFAULTTONEAREST) };
    let (entries, focused) = window_list::on_monitor(monitor, PREVIOUS.get());
    let selected = first_selection(entries.len(), focused, forward);
    let foreground = unsafe { GetForegroundWindow() };
    let mut report = format!(
        "BEGIN fg={foreground:?} focused={focused} entries={} selected={selected}",
        entries.len()
    );
    for (index, entry) in entries.iter().enumerate() {
        let title = String::from_utf16_lossy(&window_list::title(entry.leader()));
        report.push_str(&format!(
            "\n  [{index}] count={} windows={:?} \"{title}\"",
            entry.windows.len(),
            entry.windows
        ));
    }
    window_list::diag(&report);
    SESSION.set(Some(Session { monitor, entries, selected, view: None }));
    unsafe {
        SetTimer(Some(overlay), TIMER_SHOW, SHOW_DELAY_MS, None);
        SetTimer(Some(overlay), TIMER_WATCH, WATCH_INTERVAL_MS, None);
        SetTimer(Some(overlay), TIMER_WARM, WARM_DELAY_MS, None);
    }
}

fn schedule_warm(overlay: HWND) {
    unsafe {
        let _ = KillTimer(Some(overlay), TIMER_WARM);
        SetTimer(Some(overlay), TIMER_WARM, WARM_DELAY_MS, None);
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
        Some((rects, announce_title(&view.items[s.selected])))
    });
    if let Some((rects, title)) = changed {
        for rect in &rects {
            unsafe {
                let _ = InvalidateRect(Some(overlay), Some(rect), false);
            }
        }
        announce(overlay, title);
    }
    if SESSION.with_borrow(|s| s.is_some()) {
        schedule_warm(overlay);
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

fn announce_title(item: &Item) -> Vec<u16> {
    let mut title = item.title.clone();
    if item.count > 1 {
        title.extend("  ·  ".encode_utf16());
        title.extend(item.count.to_string().encode_utf16());
    }
    title
}

pub fn commit(overlay: HWND) {
    if SESSION.with_borrow(|s| s.is_none()) {
        window_list::diag("COMMIT no session");
    }
    if let Some(session) = end(overlay) {
        WARM_PREVIOUS.take();
        // If the selected entry was closed meanwhile, take the next one that is open.
        let count = session.entries.len();
        for offset in 0..count {
            let entry = &session.entries[(session.selected + offset) % count];
            if entry
                .windows
                .iter()
                .any(|&hwnd| unsafe { IsWindow(Some(hwnd)).as_bool() })
            {
                PREVIOUS.set(unsafe { GetForegroundWindow() });
                window_list::diag(&format!(
                    "COMMIT selected={} offset={offset} windows={:?} fg_before={:?}",
                    session.selected,
                    entry.windows,
                    unsafe { GetForegroundWindow() }
                ));
                window_list::activate_entry(entry);
                window_list::diag(&format!(
                    "COMMIT done fg_after={:?}",
                    unsafe { GetForegroundWindow() }
                ));
                VERIFY.set(Some((entry.windows.clone(), entry.leader())));
                crate::hover::mute();
                unsafe {
                    SetTimer(Some(overlay), TIMER_VERIFY, VERIFY_DELAY_MS, None);
                    SetTimer(Some(overlay), TIMER_HOVER, HOVER_MUTE_MS, None);
                }
                break;
            }
        }
    }
}

pub fn cancel(overlay: HWND) {
    window_list::diag("CANCEL");
    let previous = WARM_PREVIOUS.take();
    end(overlay);
    unsafe {
        let _ = KillTimer(Some(overlay), TIMER_HOVER);
    }
    crate::hover::restore();
    if !previous.is_invalid() && unsafe { IsWindow(Some(previous)).as_bool() } {
        window_list::activate(previous);
    }
}

fn end(overlay: HWND) -> Option<Session> {
    let session = SESSION.take()?;
    unsafe {
        let _ = KillTimer(Some(overlay), TIMER_SHOW);
        let _ = KillTimer(Some(overlay), TIMER_WATCH);
        let _ = KillTimer(Some(overlay), TIMER_VERIFY);
        let _ = KillTimer(Some(overlay), TIMER_WARM);
        let _ = ShowWindow(overlay, SW_HIDE);
    }
    VERIFY.take();
    Some(session)
}

pub fn on_timer(overlay: HWND, id: usize) {
    if id == TIMER_SHOW {
        unsafe {
            let _ = KillTimer(Some(overlay), TIMER_SHOW);
        }
        show(overlay);
    } else if id == TIMER_VERIFY {
        unsafe {
            let _ = KillTimer(Some(overlay), TIMER_VERIFY);
        }
        let Some((windows, leader)) = VERIFY.take() else { return };
        let foreground = unsafe { GetForegroundWindow() };
        let leader_alive = unsafe { IsWindow(Some(leader)).as_bool() };
        let switching = SESSION.with_borrow(|s| s.is_some())
            || hook::ACTIVE.load(Ordering::Relaxed);
        window_list::diag(&format!(
            "verify fg={foreground:?} leader={leader:?} alive={leader_alive} switching={switching}"
        ));
        if leader_alive && !switching && !windows.contains(&foreground) {
            window_list::activate(leader);
        }
    } else if id == TIMER_HOVER {
        unsafe {
            let _ = KillTimer(Some(overlay), TIMER_HOVER);
        }
        crate::hover::restore();
    } else if id == TIMER_WARM {
        unsafe {
            let _ = KillTimer(Some(overlay), TIMER_WARM);
        }
        let target = SESSION.with_borrow(|s| {
            let s = s.as_ref()?;
            if s.view.is_none() {
                return None;
            }
            Some(s.entries.get(s.selected)?.windows.clone())
        });
        let Some(windows) = target else { return };
        let Some(&leader) = windows.first() else { return };
        let foreground = unsafe { GetForegroundWindow() };
        if windows.contains(&foreground) || !unsafe { IsWindow(Some(leader)).as_bool() } {
            return;
        }
        if WARM_PREVIOUS.get().is_invalid() {
            WARM_PREVIOUS.set(foreground);
        }
        crate::hover::mute();
        unsafe {
            SetTimer(Some(overlay), TIMER_HOVER, HOVER_MUTE_MS, None);
        }
        window_list::diag(&format!("warm windows={windows:?} fg_before={foreground:?}"));
        window_list::activate_entry(&window_list::Entry { windows });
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
    let Some((monitor, entries)) =
        SESSION.with_borrow(|s| s.as_ref().map(|s| (s.monitor, s.entries.clone())))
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
    let aspects: Vec<f32> = entries
        .iter()
        .map(|entry| window_list::entry_aspect(entry))
        .collect();
    let mut layout = layout::compute(&aspects, metrics, work_w * 85 / 100, work_h * 85 / 100);
    if entries.is_empty() {
        (layout.width, layout.height) = (px(360).min(work_w), px(96));
    }

    let mut icon_budget = ICON_BUDGET;
    let items: Vec<Item> = entries
        .iter()
        .zip(&layout.tiles)
        .map(|(entry, tile)| {
            let preview = RECT {
                left: tile.x + metrics.padding,
                top: tile.y + metrics.padding + metrics.header,
                right: tile.x + tile.w - metrics.padding,
                bottom: tile.y + tile.h - metrics.padding,
            };
            Item {
                title: window_list::title(entry.leader()),
                icon: window_list::icon(entry.leader(), px(20), &mut icon_budget),
                thumbnails: register_entry_thumbnails(overlay, entry, preview),
                count: entry.windows.len(),
            }
        })
        .collect();

    let (width, height) = (layout.width, layout.height);
    let theme = theme::load();
    let font = create_font(px(13) * text_scale / 100);
    let view = View { items, layout, theme, dpi, font, header, cursor: cursor_pos() };
    let title = SESSION.with_borrow_mut(|s| {
        // Loading icons can let messages through; the session may have changed meanwhile.
        let s = s.as_mut().filter(|s| s.entries == entries)?;
        let title = view.items.get(s.selected).map(announce_title);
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

/// Registers one live preview per window. A collapsed Snap group gets its real
/// layout inside the tile: halves stay halves, quadrants stay quadrants.
fn register_entry_thumbnails(
    overlay: HWND,
    entry: &window_list::Entry,
    area: RECT,
) -> Vec<isize> {
    if entry.windows.len() == 1 {
        return register_thumbnail(overlay, entry.windows[0], area)
            .into_iter()
            .collect();
    }

    let union = window_list::entry_rect(entry);
    let union_w = (union.right - union.left).max(1) as f32;
    let union_h = (union.bottom - union.top).max(1) as f32;
    let area_w = (area.right - area.left).max(1) as f32;
    let area_h = (area.bottom - area.top).max(1) as f32;

    let mut thumbnails = Vec::new();
    for &hwnd in &entry.windows {
        let rect = window_list::visible_rect(hwnd);
        let left = area.left + ((rect.left - union.left) as f32 * area_w / union_w) as i32;
        let top = area.top + ((rect.top - union.top) as f32 * area_h / union_h) as i32;
        let right = area.left + ((rect.right - union.left) as f32 * area_w / union_w) as i32;
        let bottom = area.top + ((rect.bottom - union.top) as f32 * area_h / union_h) as i32;
        let part = RECT {
            left: left.max(area.left),
            top: top.max(area.top),
            right: right.min(area.right),
            bottom: bottom.min(area.bottom),
        };
        if part.right - part.left < 4 || part.bottom - part.top < 4 {
            continue;
        }
        if let Some(id) = register_thumbnail(overlay, hwnd, part) {
            thumbnails.push(id);
        }
    }

    if thumbnails.is_empty() {
        if let Some(id) = register_thumbnail(overlay, entry.leader(), area) {
            thumbnails.push(id);
        }
    }
    thumbnails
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
    let badge_room = if item.count > 1 { px(30) } else { 0 };
    let mut rect = RECT {
        left,
        top,
        right: t.x + t.w - pad - badge_room,
        bottom: top + header,
    };
    let mut title = item.title.clone();
    let format = DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX;
    DrawTextW(dc, &mut title, &mut rect, format);

    if item.count > 1 {
        draw_count_badge(dc, view, t, item.count);
    }

    if item.thumbnails.is_empty() {
        if let Some(app_icon) = &item.icon {
            let room = t.h - header - 2 * pad;
            let big = px(48).min(room);
            draw_icon(
                dc,
                app_icon,
                t.x + (t.w - big) / 2,
                t.y + pad + header + (room - big) / 2,
                big,
            );
        }
    }
}

unsafe fn draw_count_badge(dc: HDC, view: &View, tile: layout::Tile, count: usize) {
    let px = |value| view.px(value);
    let (width, height) = (px(24), px(18));
    let left = tile.x + tile.w - width - px(6);
    let top = tile.y + px(4) + (view.header - height) / 2;
    let brush = CreateSolidBrush(view.theme.selection);
    let pen = CreatePen(PS_SOLID, 1, view.theme.selection);
    let (old_brush, old_pen) = (
        SelectObject(dc, brush.into()),
        SelectObject(dc, pen.into()),
    );
    let _ = RoundRect(
        dc,
        left,
        top,
        left + width,
        top + height,
        px(9),
        px(9),
    );
    SelectObject(dc, old_brush);
    SelectObject(dc, old_pen);
    let _ = DeleteObject(brush.into());
    let _ = DeleteObject(pen.into());

    let mut text: Vec<u16> = count.to_string().encode_utf16().collect();
    let mut rect = RECT {
        left,
        top,
        right: left + width,
        bottom: top + height,
    };
    let old_color = SetTextColor(dc, view.theme.background);
    DrawTextW(
        dc,
        &mut text,
        &mut rect,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );
    SetTextColor(dc, old_color);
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
