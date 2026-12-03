//! Colors that follow the user's Windows settings.

use crate::settings::read_number;
use windows::core::{w, BOOL};
use windows::Win32::Foundation::COLORREF;
use windows::Win32::Graphics::Dwm::DwmGetColorizationColor;
use windows::Win32::Graphics::Gdi::{GetSysColor, COLOR_HIGHLIGHT, COLOR_WINDOW, COLOR_WINDOWTEXT};
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

#[derive(Clone, Copy)]
pub struct Theme {
    pub background: COLORREF,
    pub tile: COLORREF,
    /// Around tiles that are not selected.
    pub border: COLORREF,
    pub text: COLORREF,
    pub selection: COLORREF,
    pub dark: bool,
}

const fn rgb(r: u32, g: u32, b: u32) -> COLORREF {
    COLORREF(r | g << 8 | b << 16)
}

fn high_contrast() -> bool {
    let mut info = HIGHCONTRASTW { cbSize: size_of::<HIGHCONTRASTW>() as u32, ..Default::default() };
    unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            info.cbSize,
            Some(&mut info as *mut _ as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
            && info.dwFlags.contains(HCF_HIGHCONTRASTON)
    }
}

fn uses_dark_mode() -> bool {
    let key = w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    read_number(key, w!("AppsUseLightTheme"), 1) == 0
}

/// The "Text size" accessibility setting, in percent.
pub fn text_scale() -> i32 {
    let key = w!(r"Software\Microsoft\Accessibility");
    read_number(key, w!("TextScaleFactor"), 100).clamp(100, 225) as i32
}

fn accent() -> COLORREF {
    let (mut argb, mut opaque) = (0xFF0078D4u32, BOOL(0));
    unsafe {
        let _ = DwmGetColorizationColor(&mut argb, &mut opaque);
    }
    rgb(argb >> 16 & 0xFF, argb >> 8 & 0xFF, argb & 0xFF)
}

fn luminance(c: COLORREF) -> f32 {
    let channel = |shift: u32| {
        let v = (c.0 >> shift & 0xFF) as f32 / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * channel(0) + 0.7152 * channel(8) + 0.0722 * channel(16)
}

fn contrast(a: COLORREF, b: COLORREF) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// The accent color, or the text color when the accent would be hard to see.
fn visible_accent(accent: COLORREF, surfaces: [COLORREF; 2], text: COLORREF) -> COLORREF {
    if surfaces.iter().all(|&s| contrast(accent, s) >= 3.0) { accent } else { text }
}

/// Background, tile and text.
fn colors(dark: bool) -> [COLORREF; 3] {
    if dark {
        [rgb(32, 32, 32), rgb(45, 45, 45), rgb(255, 255, 255)]
    } else {
        [rgb(243, 243, 243), rgb(255, 255, 255), rgb(26, 26, 26)]
    }
}

pub fn load() -> Theme {
    if high_contrast() {
        let sys = |index| COLORREF(unsafe { GetSysColor(index) });
        let (background, text) = (sys(COLOR_WINDOW), sys(COLOR_WINDOWTEXT));
        return Theme {
            background,
            tile: background,
            border: text,
            text,
            selection: visible_accent(sys(COLOR_HIGHLIGHT), [background; 2], text),
            dark: luminance(background) < luminance(text),
        };
    }
    let dark = uses_dark_mode();
    let [background, tile, text] = colors(dark);
    let selection = visible_accent(accent(), [background, tile], text);
    Theme { background, tile, border: tile, text, selection, dark }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn low_contrast_accent_falls_back_to_text() {
        let [bg, tile, text] = colors(true);
        assert_eq!(visible_accent(rgb(40, 40, 40), [bg, tile], text), text);
        assert_eq!(visible_accent(rgb(0, 200, 255), [bg, tile], text), rgb(0, 200, 255));
        // Visible on the background, but not on the tile.
        assert_eq!(visible_accent(rgb(0x10, 0x7C, 0x10), [bg, tile], text), text);
    }

    #[test]
    fn text_is_readable_in_both_modes() {
        for dark in [true, false] {
            let [background, tile, text] = colors(dark);
            assert!(contrast(text, background) >= 4.5 && contrast(text, tile) >= 4.5);
        }
    }
}
