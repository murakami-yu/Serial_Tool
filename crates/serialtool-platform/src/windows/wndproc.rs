//! Win32 `SetWindowSubclass` hook for:
//! 1. `WM_DEVICECHANGE` (DBT_DEVNODES_CHANGED / DBT_DEVICEARRIVAL / DBT_DEVICEREMOVECOMPLETE)
//!    with 300ms debounce;
//! 2. `WM_NCHITTEST` returning `HTMAXBUTTON` over the custom titlebar maximize button so
//!    Windows 11 natively displays Snap Layouts on hover, plus `WM_NCLBUTTONDOWN`/`UP`
//!    interception to prevent legacy system button repainting.

use std::ffi::c_void;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    HTMAXBUTTON, WM_DEVICECHANGE, WM_NCDESTROY, WM_NCHITTEST, WM_NCLBUTTONDOWN, WM_NCLBUTTONUP,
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
        let raw_ptr = Arc::into_raw(state);
        let ok = unsafe {
            SetWindowSubclass(
                HWND(hwnd_raw as *mut c_void),
                Some(subclass_proc),
                SUBCLASS_ID,
                raw_ptr as usize,
            )
            .as_bool()
        };
        if ok {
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
            WM_DEVICECHANGE => {
                if matches!(
                    wparam.0,
                    DBT_DEVNODES_CHANGED | DBT_DEVICEARRIVAL | DBT_DEVICEREMOVECOMPLETE
                ) {
                    state.last_device_change_ms.store(now_epoch_ms(), Ordering::Release);
                    state.device_change_seq.fetch_add(1, Ordering::AcqRel);
                }
            }
            WM_NCHITTEST => {
                let x = (lparam.0 & 0xFFFF) as i16 as i32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                let mut pt = POINT { x, y };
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
