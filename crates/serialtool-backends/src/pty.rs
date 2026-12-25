//! Local ConPTY transport backend implementing [`BusBackend`] + [`TerminalResizeExt`].

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

use bytes::Bytes;
use crossbeam_channel::{Sender, unbounded};
#[cfg(windows)]
use serialtool_platform::windows::conpty::{ConPtyEvent, ConPtySession};

use crate::{
    BackendError, BackendEvent, BusBackend, SessionEvent, SessionKey, TerminalResizeExt, TimedChunk,
};

#[derive(Debug, Clone)]
pub struct ConPtyConfig {
    pub command_line: String,
    pub cols: u16,
    pub rows: u16,
    pub working_dir: Option<std::path::PathBuf>,
}

impl ConPtyConfig {
    #[must_use]
    pub fn new(command_line: impl Into<String>, cols: u16, rows: u16) -> Self {
        Self {
            command_line: command_line.into(),
            cols,
            rows,
            working_dir: None,
        }
    }
}

#[cfg(windows)]
struct ActivePty {
    key: SessionKey,
    session: Arc<ConPtySession>,
    running: Arc<AtomicBool>,
    silent_close: Arc<AtomicBool>,
    pump_thread: Option<JoinHandle<()>>,
}

/// Local shell ConPTY backend implementing [`BusBackend`] + [`TerminalResizeExt`].
pub struct ConPtyBackend {
    #[cfg(windows)]
    inner: Mutex<Option<ActivePty>>,
    events_tx: Sender<SessionEvent>,
    epoch: Instant,
    next_req_id: AtomicU64,
}

impl ConPtyBackend {
    #[must_use]
    pub fn new(events_tx: Sender<SessionEvent>) -> Self {
        Self {
            #[cfg(windows)]
            inner: Mutex::new(None),
            events_tx,
            epoch: Instant::now(),
            next_req_id: AtomicU64::new(1),
        }
    }

    #[cfg(windows)]
    pub fn open(&self, key: SessionKey, cfg: ConPtyConfig) -> Result<u32, BackendError> {
        self.close();
        if cfg.command_line.trim().is_empty() {
            return Err(BackendError::InvalidParameter(
                "本地终端命令行不能为空".into(),
            ));
        }

        let (pty_tx, pty_rx) = unbounded::<ConPtyEvent>();
        let session = ConPtySession::spawn(
            cfg.command_line,
            cfg.cols,
            cfg.rows,
            cfg.working_dir.as_deref(),
            pty_tx,
        )
        .map_err(|e| BackendError::Io(format!("启动本地 ConPTY 失败：{e}")))?;

        let pid = session.pid;
        let session = Arc::new(session);
        let running = Arc::new(AtomicBool::new(true));
        let silent_close = Arc::new(AtomicBool::new(false));

        let p_running = Arc::clone(&running);
        let p_silent = Arc::clone(&silent_close);
        let events_tx = self.events_tx.clone();
        let epoch = self.epoch;

        let pump_thread = thread::Builder::new()
            .name("ConPtyBackendPump".into())
            .spawn(move || {
                while let Ok(ev) = pty_rx.recv() {
                    match ev {
                        ConPtyEvent::Data(data) => {
                            let chunk = TimedChunk {
                                wall_time: SystemTime::now(),
                                mono_us: epoch.elapsed().as_micros() as u64,
                                data,
                            };
                            let _ = events_tx.try_send(SessionEvent {
                                key,
                                event: BackendEvent::Data(chunk),
                            });
                        }
                        ConPtyEvent::Exited(reason) => {
                            p_running.store(false, Ordering::SeqCst);
                            if !p_silent.load(Ordering::Acquire) {
                                let _ = events_tx.send(SessionEvent {
                                    key,
                                    event: BackendEvent::Disconnected { reason },
                                });
                            }
                            break;
                        }
                    }
                }
                p_running.store(false, Ordering::SeqCst);
            })
            .map_err(|e| BackendError::Io(format!("启动 ConPTY 转发线程失败：{e}")))?;

        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        *guard = Some(ActivePty {
            key,
            session,
            running,
            silent_close,
            pump_thread: Some(pump_thread),
        });
        Ok(pid)
    }

    #[cfg(not(windows))]
    pub fn open(&self, _key: SessionKey, _cfg: ConPtyConfig) -> Result<u32, BackendError> {
        let _ = (&self.events_tx, self.epoch, &self.next_req_id);
        Err(BackendError::Io("ConPTY 仅支持 Windows 平台".into()))
    }

    /// Bounded synchronous teardown for application exit (prevents Loader Lock deadlock).
    #[cfg(windows)]
    pub fn dispose_for_exit_blocking(&self, timeout: Duration) -> bool {
        let old = self
            .inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(mut active) = old {
            active.silent_close.store(true, Ordering::SeqCst);
            active.running.store(false, Ordering::SeqCst);
            let ok = active.session.dispose_for_exit_blocking(timeout);
            if let Some(pt) = active.pump_thread.take() {
                let _ = pt.join();
            }
            return ok;
        }
        true
    }

    #[cfg(not(windows))]
    pub fn dispose_for_exit_blocking(&self, _timeout: Duration) -> bool {
        true
    }

    #[must_use]
    pub fn default_working_dir() -> Option<std::path::PathBuf> {
        std::env::var_os("USERPROFILE")
            .map(std::path::PathBuf::from)
            .filter(|p| Path::new(p).is_dir())
    }
}

impl BusBackend for ConPtyBackend {
    fn name(&self) -> &'static str {
        "ConPTY"
    }

    fn is_open(&self) -> bool {
        #[cfg(windows)]
        {
            self.inner
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
                .is_some_and(|a| a.running.load(Ordering::Acquire) && a.session.is_open())
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    fn try_write(&self, key: SessionKey, data: Bytes) -> Result<u64, BackendError> {
        #[cfg(windows)]
        {
            let session = {
                let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                let Some(active) = guard.as_ref() else {
                    return Err(BackendError::NotOpen);
                };
                if !active.running.load(Ordering::Acquire) || !active.session.is_open() {
                    return Err(BackendError::NotOpen);
                }
                if active.key != key {
                    return Err(BackendError::StaleGeneration {
                        expected: key,
                        actual: active.key,
                    });
                }
                Arc::clone(&active.session)
            };

            let req_id = self.next_req_id.fetch_add(1, Ordering::Relaxed);
            match session.write(&data) {
                Ok(()) => {
                    let _ = self.events_tx.send(SessionEvent {
                        key,
                        event: BackendEvent::WriteCompleted {
                            request_id: req_id,
                            bytes: data.len(),
                        },
                    });
                    Ok(req_id)
                }
                Err(err) => {
                    let msg = format!("ConPTY 写入失败：{err}");
                    let _ = self.events_tx.send(SessionEvent {
                        key,
                        event: BackendEvent::WriteFailed {
                            request_id: req_id,
                            written: 0,
                            reason: msg.clone(),
                        },
                    });
                    Err(BackendError::Io(msg))
                }
            }
        }
        #[cfg(not(windows))]
        {
            let _ = (key, data);
            Err(BackendError::NotOpen)
        }
    }

    fn close(&self) {
        #[cfg(windows)]
        {
            let old = self
                .inner
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take();
            if let Some(mut active) = old {
                active.silent_close.store(true, Ordering::SeqCst);
                active.running.store(false, Ordering::SeqCst);
                active.session.close_async();
                if let Some(pt) = active.pump_thread.take() {
                    let _ = pt.join();
                }
            }
        }
    }
}

impl TerminalResizeExt for ConPtyBackend {
    fn resize(&self, cols: u16, rows: u16) {
        #[cfg(windows)]
        {
            if let Ok(guard) = self.inner.lock()
                && let Some(active) = guard.as_ref()
            {
                active.session.resize(cols, rows);
            }
        }
        #[cfg(not(windows))]
        {
            let _ = (cols, rows);
        }
    }
}

impl Drop for ConPtyBackend {
    fn drop(&mut self) {
        self.close();
    }
}
