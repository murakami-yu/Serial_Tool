//! Cancellable connection primitives for Serial (Win32 `CancelSynchronousIo`),
//! TCP/SSH/Telnet (Tokio `Notify`), and RTT, plus per-port draining guards so
//! abandoning a stalled Bluetooth virtual COM port never blocks connecting to
//! another port or double-opening the still-draining port.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::Notify;

use crate::BackendError;

#[cfg(windows)]
#[derive(Debug)]
struct OwnedThreadHandle(isize);

#[cfg(windows)]
impl OwnedThreadHandle {
    fn as_handle(&self) -> windows::Win32::Foundation::HANDLE {
        windows::Win32::Foundation::HANDLE(self.0 as *mut std::ffi::c_void)
    }

    fn duplicate_current_thread() -> Option<Self> {
        use windows::Win32::Foundation::{DUPLICATE_HANDLE_OPTIONS, DuplicateHandle, HANDLE};
        use windows::Win32::System::Threading::{
            GetCurrentProcess, GetCurrentThread, THREAD_SYNCHRONIZE, THREAD_TERMINATE,
        };

        let mut dup = HANDLE::default();
        let desired_access = THREAD_TERMINATE.0 | THREAD_SYNCHRONIZE.0;
        let ok = unsafe {
            DuplicateHandle(
                GetCurrentProcess(),
                GetCurrentThread(),
                GetCurrentProcess(),
                &raw mut dup,
                desired_access,
                false,
                DUPLICATE_HANDLE_OPTIONS(0),
            )
        };
        if ok.is_ok() && !dup.is_invalid() {
            Some(Self(dup.0 as isize))
        } else {
            None
        }
    }
}

#[cfg(windows)]
impl Drop for OwnedThreadHandle {
    fn drop(&mut self) {
        use windows::Win32::Foundation::{CloseHandle, HANDLE};
        if self.0 != 0 && self.0 != -1 {
            unsafe {
                let _ = CloseHandle(HANDLE(self.0 as *mut std::ffi::c_void));
            }
            self.0 = 0;
        }
    }
}

type CancelHook = Arc<dyn Fn() + Send + Sync>;

struct ConnectCancelInner {
    cancelled: AtomicBool,
    cancel_io_attempts: AtomicU64,
    notify: Notify,
    hook: Mutex<Option<CancelHook>>,
    #[cfg(windows)]
    thread_handle: Mutex<Option<OwnedThreadHandle>>,
}

/// Cloneable cancellation token shared between the UI thread and a blocking/async connect worker.
///
/// - On Windows synchronous I/O (`CreateFileW` on a Bluetooth COM port, `SetCommState`, etc.),
///   registering the worker thread via [`Self::register_current_thread`] allows [`Self::cancel`]
///   to invoke `CancelSynchronousIo(hThread)` immediately, with automatic micro-race re-pulsing
///   and RAII handle cleanup.
/// - On async Tokio transports (TCP, SSH, Telnet), [`Self::cancelled`] wakes `tokio::select!`
///   immediately without waiting for OS connect timeouts.
#[derive(Clone)]
pub struct ConnectCancelToken {
    inner: Arc<ConnectCancelInner>,
}

impl Default for ConnectCancelToken {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for ConnectCancelToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConnectCancelToken")
            .field("cancelled", &self.is_cancelled())
            .field("cancel_io_attempts", &self.cancel_io_attempts())
            .finish()
    }
}

impl ConnectCancelToken {
    #[must_use]
    pub fn new() -> Self {
        Self {
            inner: Arc::new(ConnectCancelInner {
                cancelled: AtomicBool::new(false),
                cancel_io_attempts: AtomicU64::new(0),
                notify: Notify::new(),
                hook: Mutex::new(None),
                #[cfg(windows)]
                thread_handle: Mutex::new(None),
            }),
        }
    }

    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.inner.cancelled.load(Ordering::Acquire)
    }

    /// Number of Win32 `CancelSynchronousIo` calls issued for this token (diagnostics & tests).
    #[must_use]
    pub fn cancel_io_attempts(&self) -> u64 {
        self.inner.cancel_io_attempts.load(Ordering::Acquire)
    }

    /// Register an optional callback invoked when [`Self::cancel`] is triggered.
    pub fn set_on_cancel_hook(&self, hook: CancelHook) {
        let already = {
            let mut guard = self.inner.hook.lock().unwrap_or_else(|e| e.into_inner());
            *guard = Some(hook.clone());
            self.is_cancelled()
        };
        if already {
            hook();
        }
    }

    /// Await cancellation inside an async Tokio future (race-free even if already cancelled).
    pub async fn cancelled(&self) {
        loop {
            let notified = self.inner.notify.notified();
            if self.is_cancelled() {
                return;
            }
            notified.await;
            if self.is_cancelled() {
                return;
            }
        }
    }

    /// Register the current OS thread so [`Self::cancel`] can interrupt blocking Win32 I/O
    /// (such as Bluetooth RFCOMM `CreateFileW`) via `CancelSynchronousIo`.
    ///
    /// Returns `Err(BackendError::Cancelled)` immediately if cancellation was already requested.
    pub fn register_current_thread(&self) -> Result<ThreadCancelGuard, BackendError> {
        if self.is_cancelled() {
            return Err(BackendError::Cancelled);
        }

        #[cfg(windows)]
        {
            let dup = OwnedThreadHandle::duplicate_current_thread();
            {
                let mut guard = self
                    .inner
                    .thread_handle
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                *guard = dup;
            }
            // Race-free double-check AFTER publishing the handle: if `cancel()` ran in the gap,
            // unregister & close the handle right now and bail out before entering `CreateFileW`.
            if self.is_cancelled() {
                let mut guard = self
                    .inner
                    .thread_handle
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                *guard = None;
                return Err(BackendError::Cancelled);
            }
        }

        Ok(ThreadCancelGuard {
            inner: Arc::clone(&self.inner),
        })
    }

    /// Trigger immediate cancellation. Safe to call multiple times from any thread.
    pub fn cancel(&self) {
        let first = !self.inner.cancelled.swap(true, Ordering::SeqCst);
        self.inner.notify.notify_waiters();

        if first
            && let Some(hook) = self
                .inner
                .hook
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
        {
            hook();
        }

        #[cfg(windows)]
        self.pulse_cancel_synchronous_io(first);
    }

    #[cfg(windows)]
    fn pulse_cancel_synchronous_io(&self, spawn_retry_if_not_found: bool) {
        use windows::Win32::Foundation::ERROR_NOT_FOUND;
        use windows::Win32::System::IO::CancelSynchronousIo;

        let needs_retry = {
            let guard = self
                .inner
                .thread_handle
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if let Some(ref handle) = *guard {
                self.inner
                    .cancel_io_attempts
                    .fetch_add(1, Ordering::AcqRel);
                match unsafe { CancelSynchronousIo(handle.as_handle()) } {
                    Ok(()) => false,
                    Err(err) => err.code() == ERROR_NOT_FOUND.to_hresult(),
                }
            } else {
                false
            }
        };

        // Eliminate the classic `register -> cancel(ERROR_NOT_FOUND) -> CreateFileW enters kernel`
        // micro-race by re-pulsing a few times only while the thread guard is still active.
        if needs_retry && spawn_retry_if_not_found {
            let inner = Arc::clone(&self.inner);
            let _ = std::thread::Builder::new()
                .name("CancelSyncIoRetry".into())
                .spawn(move || {
                    for delay_ms in [15u64, 60, 150, 350] {
                        std::thread::sleep(Duration::from_millis(delay_ms));
                        let guard = inner
                            .thread_handle
                            .lock()
                            .unwrap_or_else(|e| e.into_inner());
                        let Some(ref handle) = *guard else {
                            break;
                        };
                        inner.cancel_io_attempts.fetch_add(1, Ordering::AcqRel);
                        if unsafe { CancelSynchronousIo(handle.as_handle()) }.is_ok() {
                            break;
                        }
                    }
                });
        }
    }
}

/// RAII guard that unregisters and closes the duplicated Win32 thread handle when the
/// blocking open section returns (or unwinds).
pub struct ThreadCancelGuard {
    inner: Arc<ConnectCancelInner>,
}

impl Drop for ThreadCancelGuard {
    fn drop(&mut self) {
        #[cfg(windows)]
        {
            let mut guard = self
                .inner
                .thread_handle
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            // Drops `OwnedThreadHandle` -> `CloseHandle` while holding mutex, so
            // `CancelSynchronousIo` can never race with handle closure.
            *guard = None;
        }
        #[cfg(not(windows))]
        {
            let _ = &self.inner;
        }
    }
}

/// Tracks serial ports that currently have an in-flight or abandoned draining open thread.
///
/// Prevents double-opening the *same* still-draining port (e.g. a stubborn Bluetooth RFCOMM
/// driver taking extra seconds to unwind after `CancelSynchronousIo`) while immediately allowing
/// any *other* COM port (e.g. `COM4`) to connect without waiting.
#[derive(Debug, Clone, Default)]
pub struct DrainingPortRegistry {
    counts: Arc<Mutex<HashMap<String, usize>>>,
}

impl DrainingPortRegistry {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn normalize(port_name: &str) -> String {
        port_name.trim().to_ascii_uppercase()
    }

    #[must_use]
    pub fn is_draining(&self, port_name: &str) -> bool {
        let key = Self::normalize(port_name);
        if key.is_empty() {
            return false;
        }
        self.counts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key)
            .copied()
            .unwrap_or(0)
            > 0
    }

    /// Try to claim `port_name` for an open attempt. Fails immediately with a non-blocking
    /// Chinese diagnostic if an earlier abandoned open on the exact same port is still unwinding.
    pub fn try_acquire(&self, port_name: &str) -> Result<PortDrainGuard, String> {
        let key = Self::normalize(port_name);
        let mut guard = self.counts.lock().unwrap_or_else(|e| e.into_inner());
        let cur = guard.get(&key).copied().unwrap_or(0);
        if cur > 0 {
            return Err(format!(
                "{} 上一次连接仍在等待系统驱动释放，请稍候重试或切换其他串口",
                port_name.trim()
            ));
        }
        guard.insert(key.clone(), 1);
        Ok(PortDrainGuard {
            counts: Arc::clone(&self.counts),
            key,
        })
    }
}

/// RAII guard releasing the port entry from [`DrainingPortRegistry`] once the worker finishes.
pub struct PortDrainGuard {
    counts: Arc<Mutex<HashMap<String, usize>>>,
    key: String,
}

impl Drop for PortDrainGuard {
    fn drop(&mut self) {
        let mut guard = self.counts.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(cnt) = guard.get_mut(&self.key) {
            if *cnt <= 1 {
                guard.remove(&self.key);
            } else {
                *cnt -= 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancel_token_flags_hook_and_async_notify() {
        let token = ConnectCancelToken::new();
        assert!(!token.is_cancelled());
        let hit = Arc::new(AtomicBool::new(false));
        let hit_c = Arc::clone(&hit);
        token.set_on_cancel_hook(Arc::new(move || {
            hit_c.store(true, Ordering::SeqCst);
        }));

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .expect("rt");
        let t2 = token.clone();
        rt.block_on(async move {
            let waiter = tokio::spawn(async move {
                t2.cancelled().await;
            });
            tokio::time::sleep(Duration::from_millis(15)).await;
            token.cancel();
            tokio::time::timeout(Duration::from_millis(500), waiter)
                .await
                .expect("waiter must wake immediately")
                .expect("task join");
        });

        assert!(hit.load(Ordering::Acquire));
    }

    #[test]
    fn register_after_cancel_returns_cancelled_immediately() {
        let token = ConnectCancelToken::new();
        token.cancel();
        assert!(matches!(
            token.register_current_thread(),
            Err(BackendError::Cancelled)
        ));
    }

    #[test]
    fn draining_port_registry_blocks_same_port_only_and_releases_on_drop() {
        let reg = DrainingPortRegistry::new();
        let g7 = reg.try_acquire("COM7").expect("first COM7 acquire");
        assert!(reg.is_draining("com7"));
        assert!(!reg.is_draining("COM4"));

        // Same port (case-insensitive) is blocked immediately
        assert!(reg.try_acquire("com7").is_err());

        // Different port succeeds immediately!
        let g4 = reg.try_acquire("COM4").expect("COM4 should not be blocked");
        assert!(reg.is_draining("COM4"));

        drop(g7);
        assert!(!reg.is_draining("COM7"));
        let _g7_again = reg.try_acquire("COM7").expect("COM7 available after drop");
        drop(g4);
        assert!(!reg.is_draining("COM4"));
    }

    #[cfg(windows)]
    #[test]
    fn win32_register_thread_and_cancel_invokes_cancel_synchronous_io_and_cleans_up() {
        let token = ConnectCancelToken::new();
        let entered = Arc::new(AtomicBool::new(false));
        let release = Arc::new(AtomicBool::new(false));
        let entered_c = Arc::clone(&entered);
        let release_c = Arc::clone(&release);
        let t_worker = token.clone();

        let worker = std::thread::spawn(move || {
            let _guard = t_worker
                .register_current_thread()
                .expect("register thread handle");
            entered_c.store(true, Ordering::SeqCst);
            while !release_c.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(5));
            }
        });

        while !entered.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_millis(2));
        }

        token.cancel();
        assert!(token.is_cancelled());
        assert!(
            token.cancel_io_attempts() >= 1,
            "cancel() must issue CancelSynchronousIo while worker thread is registered"
        );

        release.store(true, Ordering::SeqCst);
        worker.join().expect("worker join");

        // After ThreadCancelGuard drops, the duplicated handle must be closed & cleared.
        assert!(
            token
                .inner
                .thread_handle
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_none()
        );
    }
}
