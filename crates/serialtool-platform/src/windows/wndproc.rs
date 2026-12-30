//! Win32 `SetWindowSubclass` hook for:
//! 1. `WM_DEVICECHANGE` (DBT_DEVNODES_CHANGED / DBT_DEVICEARRIVAL / DBT_DEVICEREMOVECOMPLETE)
//!    with 300ms debounce;
//! 2. `WM_NCHITTEST` returning `HTMAXBUTTON` over the custom titlebar maximize button so
//!    Windows 11 natively displays Snap Layouts on hover, plus `WM_NCLBUTTONDOWN`/`UP`
//!    interception to prevent legacy system button repainting;
//! 3. Exact client bounds and native resize borders for the frameless main window.

use std::ffi::c_void;
use std::sync::Arc;
mod file_drop;
pub use file_drop::{DropArea, FileDrop, local_disk_path};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_STYLE, GetWindowLongW, GetWindowRect, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTLEFT,
    HTMAXBUTTON, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, IsZoomed, NCCALCSIZE_PARAMS,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos,
    WM_DEVICECHANGE, WM_NCCALCSIZE, WM_NCDESTROY, WM_NCHITTEST, WM_NCLBUTTONDOWN, WM_NCLBUTTONUP,
    WS_THICKFRAME,
};

const SUBCLASS_ID: usize = 0x5354_1900; // "ST 1.9.0"
const DBT_DEVNODES_CHANGED: usize = 0x0007;

/// winit only assigns ICON_SMALL to secondary windows. Supply their large
/// taskbar / Alt+Tab icon through the process-local window class as well.
pub fn set_window_class_icon(hwnd_raw: isize) {
    use windows::Win32::Foundation::HINSTANCE;
    use windows::Win32::UI::WindowsAndMessaging::{
        GCLP_HICON, GWLP_HINSTANCE, GetWindowLongPtrW, LoadIconW, SetClassLongPtrW,
    };
    use windows::core::PCWSTR;

    let hwnd = HWND(hwnd_raw as *mut c_void);
    // SAFETY: called on the UI thread with the main window alive. winres
    // set_icon uses resource ID 1. LoadIconW returns a shared, module-owned icon.
    unsafe {
        let module = GetWindowLongPtrW(hwnd, GWLP_HINSTANCE);
        if module != 0
            && let Ok(icon) = LoadIconW(Some(HINSTANCE(module as *mut c_void)), PCWSTR(1 as _))
        {
            SetClassLongPtrW(hwnd, GCLP_HICON, icon.0 as isize);
        }
    }
}
const DBT_DEVICEARRIVAL: usize = 0x8000;
const DBT_DEVICEREMOVECOMPLETE: usize = 0x8004;

/// Shared lock-free state updated each frame by the custom titlebar and read by the WndProc hook.
pub struct WindowHookState {
    pub files: file_drop::FileDrops,
    /// Physical client-pixel rect of the maximize button `[left, top, right, bottom]`.
    max_btn_left: AtomicI32,
    max_btn_top: AtomicI32,
    max_btn_right: AtomicI32,
    max_btn_bottom: AtomicI32,
    /// Set by `WM_NCLBUTTONUP` on `HTMAXBUTTON` so the UI toggles maximize cleanly.
    maximize_requested: AtomicBool,
    /// Monotonic counter incremented when `WM_DEVICECHANGE` arrives.
    device_change_seq: AtomicU64,
    /// Epoch milliseconds of the last `WM_DEVICECHANGE` (for 300ms debounce).
    last_device_change_ms: AtomicU64,
    /// Count of `HTMAXBUTTON` hit-test responses (for diagnostic HUD).
    snap_hittest_count: AtomicU64,
    installed_at: Instant,
}

impl Default for WindowHookState {
    fn default() -> Self {
        Self::new()
    }
}

impl WindowHookState {
    #[must_use]
    pub fn new() -> Self {
        Self {
            files: Default::default(),
            max_btn_left: AtomicI32::new(0),
            max_btn_top: AtomicI32::new(0),
            max_btn_right: AtomicI32::new(0),
            max_btn_bottom: AtomicI32::new(0),
            maximize_requested: AtomicBool::new(false),
            device_change_seq: AtomicU64::new(0),
            last_device_change_ms: AtomicU64::new(0),
            snap_hittest_count: AtomicU64::new(0),
            installed_at: Instant::now(),
        }
    }

    /// Report the maximize button's physical client-area bounding box (`[l, t, r, b]`).
    pub fn set_max_button_client_rect(&self, left: i32, top: i32, right: i32, bottom: i32) {
        self.max_btn_left.store(left, Ordering::Relaxed);
        self.max_btn_top.store(top, Ordering::Relaxed);
        self.max_btn_right.store(right, Ordering::Relaxed);
        self.max_btn_bottom.store(bottom, Ordering::Relaxed);
    }

    pub fn take_maximize_requested(&self) -> bool {
        self.maximize_requested.swap(false, Ordering::AcqRel)
    }

    /// Returns `Some(seq)` once 300ms has elapsed since the latest `WM_DEVICECHANGE`.
    pub fn poll_debounced_device_change(&self, last_handled_seq: u64) -> Option<u64> {
        let seq = self.device_change_seq.load(Ordering::Acquire);
        if seq == last_handled_seq {
            return None;
        }
        let now_ms = now_epoch_ms();
        let last_ms = self.last_device_change_ms.load(Ordering::Acquire);
        if now_ms.saturating_sub(last_ms) >= 300 {
            Some(seq)
        } else {
            None
        }
    }

    #[must_use]
    pub fn device_change_count(&self) -> u64 {
        self.device_change_seq.load(Ordering::Relaxed)
    }

    #[must_use]
    pub fn snap_hittest_count(&self) -> u64 {
        self.snap_hittest_count.load(Ordering::Relaxed)
    }

    #[must_use]
    pub fn uptime_ms(&self) -> u128 {
        self.installed_at.elapsed().as_millis()
    }
}

/// RAII handle that uninstalls the Win32 subclass on drop.
pub struct WindowSubclassGuard {
    hwnd_raw: isize,
    state_ptr: *const WindowHookState,
}

impl WindowSubclassGuard {
    pub fn install(hwnd_raw: isize, state: Arc<WindowHookState>) -> Option<Self> {
        if hwnd_raw == 0 {
            return None;
        }
        let hwnd = HWND(hwnd_raw as *mut c_void);
        let raw_ptr = Arc::into_raw(state);
        let ok = unsafe {
            SetWindowSubclass(hwnd, Some(subclass_proc), SUBCLASS_ID, raw_ptr as usize).as_bool()
        };
        if ok {
            unsafe { windows::Win32::UI::Shell::DragAcceptFiles(hwnd, true) };
            // winit has already calculated the initial client area before the app is created.
            // Recalculate once, without moving, resizing or activating the window.
            let _ = unsafe {
                SetWindowPos(
                    hwnd,
                    None,
                    0,
                    0,
                    0,
                    0,
                    SWP_FRAMECHANGED | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER,
                )
            };
            Some(Self {
                hwnd_raw,
                state_ptr: raw_ptr,
            })
        } else {
            unsafe {
                drop(Arc::from_raw(raw_ptr));
            }
            None
        }
    }
}

impl Drop for WindowSubclassGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = RemoveWindowSubclass(
                HWND(self.hwnd_raw as *mut c_void),
                Some(subclass_proc),
                SUBCLASS_ID,
            );
            drop(Arc::from_raw(self.state_ptr));
        }
    }
}

// winit 0.30's undecorated shadow offsets both vertical bounds by one physical
// pixel. The client then overhangs the window, and Windows resamples every row.
// Keep the top row non-client so DWM can round the corners and draw the shadow,
// but stop at the actual bottom edge. Leave maximized and native insets intact.
fn align_client_rect(outer: RECT, client: &mut RECT) {
    if outer.left == client.left
        && outer.right == client.right
        && outer.top.checked_add(1) == Some(client.top)
        && outer.bottom.checked_add(1) == Some(client.bottom)
    {
        client.bottom = outer.bottom;
    }
}

// The undecorated client fills the native sizing frame. Give its outer 6 DIP
// back to Windows, outside the title buttons and the in-app splitters.
fn resize_hit(rect: RECT, pt: POINT, dpi: u32) -> Option<u32> {
    if pt.x < rect.left || pt.x >= rect.right || pt.y < rect.top || pt.y >= rect.bottom {
        return None;
    }
    let edge = ((dpi.max(96) + 8) / 16) as i32;
    let left = pt.x < rect.left + edge;
    let right = pt.x >= rect.right - edge;
    let top = pt.y < rect.top + edge;
    let bottom = pt.y >= rect.bottom - edge;
    match (left, right, top, bottom) {
        (true, _, true, _) => Some(HTTOPLEFT),
        (_, true, true, _) => Some(HTTOPRIGHT),
        (true, _, _, true) => Some(HTBOTTOMLEFT),
        (_, true, _, true) => Some(HTBOTTOMRIGHT),
        (true, ..) => Some(HTLEFT),
        (_, true, ..) => Some(HTRIGHT),
        (_, _, true, _) => Some(HTTOP),
        (_, _, _, true) => Some(HTBOTTOM),
        _ => None,
    }
}

unsafe extern "system" fn subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    uid_subclass: usize,
    ref_data: usize,
) -> LRESULT {
    if msg == WM_NCDESTROY {
        // Per Win32 SetWindowSubclass contract, detach subclass before HWND teardown completes
        // while leaving `WindowSubclassGuard::drop` responsible for freeing `state_ptr` once.
        let _ = unsafe { RemoveWindowSubclass(hwnd, Some(subclass_proc), uid_subclass) };
        return unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
    }
    if ref_data != 0 {
        let state = unsafe { &*(ref_data as *const WindowHookState) };
        match msg {
            windows::Win32::UI::WindowsAndMessaging::WM_DROPFILES => {
                unsafe { state.files.receive(wparam) };
                return LRESULT(0);
            }
            windows::Win32::UI::WindowsAndMessaging::WM_SIZE
            | windows::Win32::UI::WindowsAndMessaging::WM_DPICHANGED => {
                state.files.publish(None);
            }
            WM_NCCALCSIZE if wparam.0 != 0 && lparam.0 != 0 => {
                // SAFETY: with TRUE wParam, Win32 supplies writable NCCALCSIZE_PARAMS
                // for this call. Do not hold a reference while the next handler runs.
                let params = lparam.0 as *mut NCCALCSIZE_PARAMS;
                let outer = unsafe { (*params).rgrc[0] };
                let result = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
                if result.0 == 0 {
                    align_client_rect(outer, unsafe { &mut (*params).rgrc[0] });
                }
                return result;
            }
            WM_DEVICECHANGE => {
                if matches!(
                    wparam.0,
                    DBT_DEVNODES_CHANGED | DBT_DEVICEARRIVAL | DBT_DEVICEREMOVECOMPLETE
                ) {
                    state
                        .last_device_change_ms
                        .store(now_epoch_ms(), Ordering::Release);
                    state.device_change_seq.fetch_add(1, Ordering::AcqRel);
                }
            }
            WM_NCHITTEST => {
                let x = (lparam.0 & 0xFFFF) as i16 as i32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                let mut pt = POINT { x, y };
                // Use screen pixels for both operands, including the one non-client
                // pixel at the top. The maximize button uses client coordinates.
                let mut rect = RECT::default();
                if !unsafe { IsZoomed(hwnd) }.as_bool()
                    && unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32 & WS_THICKFRAME.0 != 0
                    && unsafe { GetWindowRect(hwnd, &raw mut rect) }.is_ok()
                    && let Some(hit) = resize_hit(rect, pt, unsafe { GetDpiForWindow(hwnd) })
                {
                    return LRESULT(hit as isize);
                }
                if unsafe { ScreenToClient(hwnd, &raw mut pt).as_bool() } {
                    let l = state.max_btn_left.load(Ordering::Relaxed);
                    let t = state.max_btn_top.load(Ordering::Relaxed);
                    let r = state.max_btn_right.load(Ordering::Relaxed);
                    let b = state.max_btn_bottom.load(Ordering::Relaxed);
                    if r > l && b > t && pt.x >= l && pt.x <= r && pt.y >= t && pt.y <= b {
                        state.snap_hittest_count.fetch_add(1, Ordering::Relaxed);
                        return LRESULT(HTMAXBUTTON as isize);
                    }
                }
            }
            WM_NCLBUTTONDOWN if wparam.0 == HTMAXBUTTON as usize => {
                // Swallow legacy system non-client button press repaint
                return LRESULT(0);
            }
            WM_NCLBUTTONUP if wparam.0 == HTMAXBUTTON as usize => {
                state.maximize_requested.store(true, Ordering::Release);
                return LRESULT(0);
            }
            _ => {}
        }
    }

    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resize_borders_scale_on_all_sides_and_corners() {
        let rect = RECT {
            left: -1701,
            top: -1100,
            right: -1,
            bottom: -100,
        };
        for (dpi, edge) in [(96, 6), (120, 8), (144, 9), (192, 12)] {
            let hit = |x, y| resize_hit(rect, POINT { x, y }, dpi);
            let l = rect.left + edge - 1;
            let r = rect.right - edge;
            let t = rect.top + edge - 1;
            let b = rect.bottom - edge;
            assert_eq!(hit(l, t), Some(HTTOPLEFT));
            assert_eq!(hit(r, t), Some(HTTOPRIGHT));
            assert_eq!(hit(l, b), Some(HTBOTTOMLEFT));
            assert_eq!(hit(r, b), Some(HTBOTTOMRIGHT));
            assert_eq!(hit(l, -500), Some(HTLEFT));
            assert_eq!(hit(r, -500), Some(HTRIGHT));
            assert_eq!(hit(-800, t), Some(HTTOP));
            assert_eq!(hit(-800, b), Some(HTBOTTOM));
            assert_eq!(hit(l + 1, t + 1), None);
            assert_eq!(hit(r - 1, b - 1), None);
            assert_eq!(hit(rect.right, t), None);
            assert_eq!(hit(l, rect.bottom), None);
        }
    }

    #[test]
    fn frameless_shadow_does_not_push_client_below_window() {
        // Include fractional scaling, odd sizes, and a monitor above the primary.
        for (y, width, height) in [(76, 2040, 1230), (-1340, 1701, 1025), (0, 1360, 820)] {
            let outer = RECT {
                left: 76,
                top: y,
                right: 76 + width,
                bottom: y + height,
            };
            let mut client = RECT {
                top: y + 1,
                bottom: y + height + 1,
                ..outer
            };
            align_client_rect(outer, &mut client);
            assert_eq!(
                client,
                RECT {
                    top: outer.top + 1,
                    ..outer
                }
            );
            assert_eq!(client.bottom - client.top, height - 1);
        }
    }

    #[test]
    fn maximized_work_area_and_native_insets_are_unchanged() {
        let outer = RECT {
            left: -12,
            top: -12,
            right: 2572,
            bottom: 1380,
        };
        for expected in [
            outer,
            RECT {
                left: 0,
                top: 0,
                right: 2560,
                bottom: 1368,
            },
            RECT {
                top: outer.top + 1,
                ..outer
            },
            RECT {
                left: 0,
                top: outer.top + 1,
                bottom: outer.bottom + 1,
                ..outer
            },
        ] {
            let mut client = expected;
            align_client_rect(outer, &mut client);
            assert_eq!(client, expected);
        }
    }
}
