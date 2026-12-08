//! Draws the tray menu so that options that are on get a highlighted background, an accent bar
//! and a check mark, instead of only Windows' small check mark.

use crate::theme::{self, blend, Theme};
use std::cell::RefCell;
use windows::core::{w, PWSTR};
use windows::Win32::Foundation::{COLORREF, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::HiDpi::{
    GetDpiForMonitor, GetSystemMetricsForDpi, SystemParametersInfoForDpi, MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::WindowsAndMessaging::*;

/// How much of the accent tints an option that is on, without and with the pointer over it.
/// Low enough that the text keeps a 4.5:1 contrast with any accent.
const CHECKED_TINT: f32 = 0.18;
const CHECKED_HOT_TINT: f32 = 0.26;
const HOT_TINT: f32 = 0.09;
const DISABLED_TEXT: f32 = 0.45;

struct Item {
    text: Vec<u16>,
    submenu: bool,
}

struct Style {
    theme: Theme,
    dpi: i32,
    font: HFONT,
    icons: HFONT,
    background: HBRUSH,
}

impl Drop for Style {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(self.font.into());
            let _ = DeleteObject(self.icons.into());
            let _ = DeleteObject(self.background.into());
        }
    }
}

thread_local! {
    static ITEMS: RefCell<Vec<Item>> = const { RefCell::new(Vec::new()) };
    static STYLE: RefCell<Option<Style>> = const { RefCell::new(None) };
}

fn px(value: i32, dpi: i32) -> i32 {
    value * dpi / 96
}

fn colors(theme: &Theme) -> (COLORREF, COLORREF) {
    if theme.high_contrast {
        let sys = |index| COLORREF(unsafe { GetSysColor(index) });
        (sys(COLOR_MENU), sys(COLOR_MENUTEXT))
    } else {
        (theme.tile, theme.text)
    }
}

/// Prepares fonts and colors for a menu opened at `point`.
pub fn begin(point: POINT) {
    let theme = theme::load();
    let (mut dpi, mut unused) = (96u32, 96u32);
    unsafe {
        let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut unused);
    }
    let mut metrics = NONCLIENTMETRICSW {
        cbSize: size_of::<NONCLIENTMETRICSW>() as u32,
        ..Default::default()
    };
    let font = unsafe {
        let _ = SystemParametersInfoForDpi(
            SPI_GETNONCLIENTMETRICS.0,
            metrics.cbSize,
            Some(&mut metrics as *mut _ as *mut _),
            0,
            dpi,
        );
        CreateFontIndirectW(&metrics.lfMenuFont)
    };
    let icons = unsafe {
        CreateFontW(
            -px(12, dpi as i32),
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            DEFAULT_PITCH.0 as u32,
            w!("Segoe Fluent Icons"),
        )
    };
    let background = unsafe { CreateSolidBrush(colors(&theme).0) };
    ITEMS.with_borrow_mut(Vec::clear);
    STYLE.set(Some(Style {
        theme,
        dpi: dpi as i32,
        font,
        icons,
        background,
    }));
}

pub fn end() {
    STYLE.set(None);
    ITEMS.with_borrow_mut(Vec::clear);
}

/// Adds an item drawn by us. The text is still given to Windows for screen readers.
pub fn add(
    menu: HMENU,
    id: usize,
    text: &str,
    checked: bool,
    disabled: bool,
    submenu: Option<HMENU>,
) {
    let mut text: Vec<u16> = text.encode_utf16().chain([0]).collect();
    let index = ITEMS.with_borrow(Vec::len);
    let mut state = MENU_ITEM_STATE(0);
    if checked {
        state |= MFS_CHECKED;
    }
    if disabled {
        state |= MFS_DISABLED;
    }
    let info = MENUITEMINFOW {
        cbSize: size_of::<MENUITEMINFOW>() as u32,
        fMask: MIIM_FTYPE | MIIM_STRING | MIIM_ID | MIIM_STATE | MIIM_DATA | MIIM_SUBMENU,
        fType: MFT_OWNERDRAW,
        fState: state,
        wID: id as u32,
        hSubMenu: submenu.unwrap_or_default(),
        dwItemData: index,
        dwTypeData: PWSTR(text.as_mut_ptr()),
        ..Default::default()
    };
    unsafe {
        let _ = InsertMenuItemW(menu, u32::MAX, true, &info);
    }
    text.pop();
    ITEMS.with_borrow_mut(|items| {
        items.push(Item {
            text,
            submenu: submenu.is_some(),
        })
    });
}

/// Paints the menu's margins in the same color as the items.
pub fn set_background(menu: HMENU) {
    STYLE.with_borrow(|style| {
        let Some(style) = style else { return };
        let info = MENUINFO {
            cbSize: size_of::<MENUINFO>() as u32,
            fMask: MIM_BACKGROUND,
            hbrBack: style.background,
            ..Default::default()
        };
        unsafe {
            let _ = SetMenuInfo(menu, &info);
        }
    });
}

/// Handles WM_MEASUREITEM; returns false if the message is not for our menu.
pub fn measure(lparam: LPARAM) -> bool {
    let item = unsafe { &mut *(lparam.0 as *mut MEASUREITEMSTRUCT) };
    if item.CtlType != ODT_MENU {
        return false;
    }
    STYLE.with_borrow(|style| {
        let Some(style) = style else { return false };
        ITEMS.with_borrow(|items| {
            let Some(entry) = items.get(item.itemData) else {
                return false;
            };
            let mut size = windows::Win32::Foundation::SIZE::default();
            unsafe {
                let dc = GetDC(None);
                let old = SelectObject(dc, style.font.into());
                let _ = GetTextExtentPoint32W(dc, &entry.text, &mut size);
                SelectObject(dc, old);
                ReleaseDC(None, dc);
            }
            let p = |v| px(v, style.dpi);
            // Windows adds room for its own check mark; we draw ours inside our width.
            let system_check = unsafe { GetSystemMetricsForDpi(SM_CXMENUCHECK, style.dpi as u32) };
            let width = p(44) + size.cx + p(40);
            item.itemWidth = (width - system_check).max(size.cx) as u32;
            item.itemHeight = p(32).max(size.cy + p(12)) as u32;
            true
        })
    })
}

unsafe fn fill_round(dc: HDC, rect: RECT, color: COLORREF, radius: i32) {
    let brush = CreateSolidBrush(color);
    let old_brush = SelectObject(dc, brush.into());
    let old_pen = SelectObject(dc, GetStockObject(NULL_PEN));
    let _ = RoundRect(
        dc,
        rect.left,
        rect.top,
        rect.right + 1,
        rect.bottom + 1,
        radius,
        radius,
    );
    SelectObject(dc, old_pen);
    SelectObject(dc, old_brush);
    let _ = DeleteObject(brush.into());
}

unsafe fn draw_glyph(dc: HDC, font: HFONT, glyph: char, mut rect: RECT, color: COLORREF) {
    let old = SelectObject(dc, font.into());
    SetTextColor(dc, color);
    let mut text = [glyph as u16];
    DrawTextW(
        dc,
        &mut text,
        &mut rect,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );
    SelectObject(dc, old);
}

/// Handles WM_DRAWITEM; returns false if the message is not for our menu.
pub fn draw(lparam: LPARAM) -> bool {
    let item = unsafe { &*(lparam.0 as *const DRAWITEMSTRUCT) };
    if item.CtlType != ODT_MENU {
        return false;
    }
    STYLE.with_borrow(|style| {
        let Some(style) = style else { return false };
        ITEMS.with_borrow(|items| {
            let Some(entry) = items.get(item.itemData) else {
                return false;
            };
            unsafe { paint(style, entry, item) };
            true
        })
    })
}

unsafe fn paint(style: &Style, entry: &Item, item: &DRAWITEMSTRUCT) {
    let (dc, rect) = (item.hDC, item.rcItem);
    let p = |v| px(v, style.dpi);
    let theme = &style.theme;
    let has = |flag: ODS_FLAGS| item.itemState.0 & flag.0 != 0;
    let (checked, hot) = (has(ODS_CHECKED), has(ODS_SELECTED));
    let disabled = has(ODS_DISABLED) || has(ODS_GRAYED);
    let (background, mut text_color) = colors(theme);

    let full = CreateSolidBrush(background);
    FillRect(dc, &rect, full);
    let _ = DeleteObject(full.into());

    let pill = RECT {
        left: rect.left + p(4),
        top: rect.top + p(2),
        right: rect.right - p(4),
        bottom: rect.bottom - p(2),
    };
    if theme.high_contrast {
        let sys = |index| COLORREF(GetSysColor(index));
        if hot && !disabled {
            fill_round(dc, pill, sys(COLOR_HIGHLIGHT), p(4));
            text_color = sys(COLOR_HIGHLIGHTTEXT);
        } else if checked {
            // A frame instead of a tint, since high contrast colors are fixed.
            let pen = CreatePen(PS_SOLID, p(2), sys(COLOR_HIGHLIGHT));
            let old_pen = SelectObject(dc, pen.into());
            let old_brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
            let _ = RoundRect(dc, pill.left, pill.top, pill.right, pill.bottom, p(4), p(4));
            SelectObject(dc, old_brush);
            SelectObject(dc, old_pen);
            let _ = DeleteObject(pen.into());
        }
        if disabled {
            text_color = sys(COLOR_GRAYTEXT);
        }
    } else {
        let tint = match (checked, hot && !disabled) {
            (true, true) => Some(blend(theme.selection, background, CHECKED_HOT_TINT)),
            (true, false) => Some(blend(theme.selection, background, CHECKED_TINT)),
            (false, true) => Some(blend(theme.text, background, HOT_TINT)),
            (false, false) => None,
        };
        if let Some(color) = tint {
            fill_round(dc, pill, color, p(4));
        }
        if checked {
            // Like the Windows 11 selection indicator.
            let middle = (pill.top + pill.bottom) / 2;
            let bar = RECT {
                left: pill.left,
                top: middle - p(8),
                right: pill.left + p(3),
                bottom: middle + p(8),
            };
            fill_round(dc, bar, theme.selection, p(3));
        }
        if disabled {
            text_color = blend(text_color, background, DISABLED_TEXT);
        }
    }

    SetBkMode(dc, TRANSPARENT);
    let column = RECT {
        left: rect.left + p(12),
        top: rect.top,
        right: rect.left + p(36),
        bottom: rect.bottom,
    };
    if checked {
        draw_glyph(dc, style.icons, '\u{E73E}', column, text_color); // CheckMark
    }
    if entry.submenu {
        let arrow = RECT {
            left: rect.right - p(32),
            ..rect
        };
        draw_glyph(dc, style.icons, '\u{E76C}', arrow, text_color); // ChevronRight
    }
    let old = SelectObject(dc, style.font.into());
    SetTextColor(dc, text_color);
    let mut label = RECT {
        left: rect.left + p(44),
        right: rect.right - p(32),
        ..rect
    };
    let mut text = entry.text.clone();
    DrawTextW(
        dc,
        &mut text,
        &mut label,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );
    SelectObject(dc, old);
    // Keeps Windows from drawing its own submenu arrow over ours.
    let _ = ExcludeClipRect(dc, rect.left, rect.top, rect.right, rect.bottom);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{colors_for_test, contrast};

    #[test]
    fn text_stays_readable_on_highlighted_options() {
        let accents = [
            COLORREF(0xD47800), // Windows blue
            COLORREF(0x00FFFF), // yellow
            COLORREF(0x10E810), // bright green
            COLORREF(0x0000E8), // red
            COLORREF(0xFFFFFF), // white, as when the accent falls back to the text color
            COLORREF(0x1A1A1A), // near black
        ];
        for dark in [true, false] {
            let [_, tile, text] = colors_for_test(dark);
            for accent in accents {
                for tint in [CHECKED_TINT, CHECKED_HOT_TINT] {
                    let ratio = contrast(text, blend(accent, tile, tint));
                    assert!(
                        ratio >= 4.5,
                        "dark={dark} accent={:06X} tint={tint}: {ratio}",
                        accent.0
                    );
                }
            }
        }
    }
}
