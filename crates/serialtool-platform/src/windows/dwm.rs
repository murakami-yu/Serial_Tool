//! Windows 11 DWM integration: rounded corners (`DWMWCP_ROUND`), immersive dark mode,
//! and dynamic alpha-blended border color (`DWMWA_BORDER_COLOR`).

use std::ffi::c_void;
use std::mem::size_of;

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_ROUND, DwmSetWindowAttribute,
};

/// Enable Win11 rounded corners on `hwnd` (safely ignored on Win10).
pub fn enable_rounded_corners(hwnd_raw: isize) -> bool {
    if hwnd_raw == 0 {
        return false;
    }
    let hwnd = HWND(hwnd_raw as *mut c_void);
    let pref = DWMWCP_ROUND.0;
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&raw const pref).cast(),
            size_of::<i32>() as u32,
        )
        .is_ok()
    }
}

/// Apply Win11 immersive dark mode and alpha-blended `COLORREF` (`0x00BBGGRR`) border color.
pub fn apply_theme_attributes(
    hwnd_raw: isize,
    bg_rgb: [u8; 3],
    border_rgba: [u8; 4],
) -> (bool, bool) {
    if hwnd_raw == 0 {
        return (false, false);
    }
    let hwnd = HWND(hwnd_raw as *mut c_void);

    let luma = (0.299 * f64::from(bg_rgb[0])
        + 0.587 * f64::from(bg_rgb[1])
        + 0.114 * f64::from(bg_rgb[2]))
        / 255.0;
    let dark_mode: i32 = i32::from(luma < 0.4);
    let dark_ok = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&raw const dark_mode).cast(),
            size_of::<i32>() as u32,
        )
        .is_ok()
    };

    let solid = blend_over(border_rgba, bg_rgb);
    let colorref: u32 =
        u32::from(solid[0]) | (u32::from(solid[1]) << 8) | (u32::from(solid[2]) << 16);
    let border_ok = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            (&raw const colorref).cast(),
            size_of::<u32>() as u32,
        )
        .is_ok()
    };

    (dark_ok, border_ok)
}

fn blend_over(fg: [u8; 4], bg: [u8; 3]) -> [u8; 3] {
    if fg[3] == 255 {
        return [fg[0], fg[1], fg[2]];
    }
    let a = f64::from(fg[3]) / 255.0;
    let inv = 1.0 - a;
    [
        (f64::from(fg[0]) * a + f64::from(bg[0]) * inv)
            .round()
            .clamp(0.0, 255.0) as u8,
        (f64::from(fg[1]) * a + f64::from(bg[1]) * inv)
            .round()
            .clamp(0.0, 255.0) as u8,
        (f64::from(fg[2]) * a + f64::from(bg[2]) * inv)
            .round()
            .clamp(0.0, 255.0) as u8,
    ]
}
