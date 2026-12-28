//! Non-blocking, generation-fenced main connection manager (`Serial` / `TCP` / `SSH`).
//!
//! Guarantees:
//! - Never blocks the UI thread during `CreateFileW` (e.g. unreachable Bluetooth virtual COM),
//!   TCP SYN connect, or SSH handshake/TOFU/auth.
//! - Manual abort immediately cancels the active [`ConnectCancelToken`] (Win32
//!   `CancelSynchronousIo` for Serial; Tokio `Notify` for TCP/SSH), advances the monotonic
//!   `connect_generation`, and returns the UI to idle immediately so the user can switch to
//!   another COM port without waiting for a stubborn driver to unwind.
//! - Late-resolving stale `Ok(transport)` after cancellation or generation mismatch ALWAYS
//!   closes/drops the handle on a background thread and NEVER mutates app state.
//! - Late-resolving stale `Err(...)` after cancellation is silently dropped.
//! - [`DrainingPortRegistry`] prevents double-opening the *exact same* still-draining port
//!   while allowing any *other* port to connect immediately.

use std::sync::Arc;

use crossbeam_channel::{Receiver, bounded};
use serialtool_backends::{
    BackendError, BusBackend, ConnectCancelToken, DrainingPortRegistry, HostKeyChallengeHook,
    KnownHostsStore, SerialBackend, SerialLineParams, SerialPortConfig, SessionEvent, SessionKey,
    SshBackend, SshConfig, TcpBackend, TcpConfig, validate_serial_line_params,
};

/// Active transport held by the main Debug connection.
pub enum MainTransport {
    None,
    Serial(Arc<SerialBackend>),
    Tcp(Arc<TcpBackend>),
    Ssh(Arc<SshBackend>),
    #[cfg(test)]
    Mock(Arc<dyn BusBackend>),
}

impl MainTransport {
    #[must_use]
    pub fn as_bus(&self) -> Option<Arc<dyn BusBackend>> {
        match self {
            Self::None => None,
            Self::Serial(b) => Some(b.clone()),
            Self::Tcp(b) => Some(b.clone()),
            Self::Ssh(b) => Some(b.clone()),
            #[cfg(test)]
            Self::Mock(b) => Some(b.clone()),
        }
    }

    pub fn close(&self) {
        match self {
            Self::None => {}
            Self::Serial(b) => b.close(),
            Self::Tcp(b) => b.close(),
            Self::Ssh(b) => b.close(),
            #[cfg(test)]
            Self::Mock(b) => b.close(),
        }
    }
}

/// Parameters describing one main connection attempt.
#[derive(Clone)]
pub enum MainConnectRequest {
    Serial {
        cfg: SerialPortConfig,
        rts: bool,
        dtr: bool,
    },
    Tcp {
        cfg: TcpConfig,
    },
    Ssh {
        cfg: SshConfig,
        known_hosts: KnownHostsStore,
        host_key_hook: HostKeyChallengeHook,
    },
}

impl MainConnectRequest {
    #[must_use]
    pub fn target_label(&self) -> String {
        match self {
            Self::Serial { cfg, .. } => format!("{} · {}", cfg.port_name, cfg.params.baud_rate),
            Self::Tcp { cfg } => format!("TCP {}:{}", cfg.host, cfg.port),
            Self::Ssh { cfg, .. } => format!("SSH {}@{}", cfg.username, cfg.host),
        }
    }

    #[must_use]
    pub fn serial_port_name(&self) -> Option<&str> {
        match self {
            Self::Serial { cfg, .. } => Some(cfg.port_name.as_str()),
            _ => None,
        }
    }

    /// Synchronous fast validation before spawning any background worker thread.
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::Serial { cfg, .. } => {
                if cfg.port_name.trim().is_empty() {
                    return Err("请先选择可用串口".into());
                }
                validate_serial_line_params(cfg.params).map_err(|e| e.to_string())
            }
            Self::Tcp { cfg } => {
                if cfg.host.trim().is_empty() {
                    return Err("目标主机不能为空".into());
                }
                if cfg.port == 0 {
                    return Err("端口号必须大于 0".into());
                }
                Ok(())
            }
            Self::Ssh { cfg, .. } => {
                if cfg.host.trim().is_empty() {
                    return Err("SSH 主机地址不能为空".into());
                }
                if cfg.port == 0 {
                    return Err("SSH 端口必须大于 0".into());
                }
                if cfg.username.trim().is_empty() {
                    return Err("SSH 用户名不能为空".into());
                }
                if let Some(ref kp) = cfg.key_file_path
                    && !kp.as_os_str().is_empty()
                {
                    SshBackend::load_private_key(kp, cfg.key_passphrase.as_deref())
                        .map_err(|e| e.to_string())?;
                } else if cfg
                    .password
                    .as_deref()
                    .is_none_or(str::is_empty)
                {
                    return Err("未配置认证方式：请填写密码或选择私钥文件".into());
                }
                Ok(())
            }
        }
    }
}

/// Completed outcome delivered from a background connect worker.
pub struct MainConnectOutcome {
    pub generation: u64,
    pub key: SessionKey,
    pub target_label: String,
    pub result: Result<EstablishedMainConn, BackendError>,
}

pub struct EstablishedMainConn {
    pub transport: MainTransport,
    pub ev_rx: Receiver<SessionEvent>,
    pub serial_params: Option<SerialLineParams>,
    pub serial_port_name: Option<String>,
}

struct PendingConnect {
    key: SessionKey,
    generation: u64,
    target_label: String,
    cancel: ConnectCancelToken,
    result_rx: Receiver<MainConnectOutcome>,
}

/// Coordinates non-blocking connect attempts with monotonic generation fencing and
/// per-port draining protection.
#[derive(Default)]
pub struct MainConnectManager {
    generation: u64,
    pending: Option<PendingConnect>,
    draining_ports: DrainingPortRegistry,
}

impl MainConnectManager {
    pub fn sharing_ports(&self) -> Self {
        Self {
            draining_ports: self.draining_ports.clone(),
            pending: None,
            generation: 0,
        }
    }

    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[cfg(test)]
    #[must_use]
    pub fn is_connecting(&self) -> bool {
        self.pending.is_some()
    }

    #[cfg(test)]
    #[must_use]
    pub fn current_generation(&self) -> u64 {
        self.generation
    }

    #[must_use]
    pub fn draining_ports(&self) -> &DrainingPortRegistry {
        &self.draining_ports
    }

    /// Start a real non-blocking connection attempt on a dedicated cancellable worker thread.
    pub fn start_connect(
        &mut self,
        key: SessionKey,
        req: MainConnectRequest,
        wake_ui: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<String, String> {
        req.validate()?;

        // Same-port draining guard: block re-opening the exact same still-draining port
        // while allowing any other COM port to open immediately!
        let drain_guard = if let Some(port) = req.serial_port_name() {
            Some(self.draining_ports.try_acquire(port)?)
        } else {
            None
        };

        // Cancel any previously in-flight attempt cleanly
        let _ = self.cancel_active();

        self.generation += 1;
        let generation = self.generation;
        let target_label = req.target_label();
        let cancel = ConnectCancelToken::new();
        let worker_cancel = cancel.clone();
        let (result_tx, result_rx) = bounded::<MainConnectOutcome>(1);

        let thread_name = match &req {
            MainConnectRequest::Serial { .. } => "MainSerialConnect",
            MainConnectRequest::Tcp { .. } => "MainTcpConnect",
            MainConnectRequest::Ssh { .. } => "MainSshConnect",
        };

        let label_for_worker = target_label.clone();
        std::thread::Builder::new()
            .name(thread_name.into())
            .spawn(move || {
                // Keep `drain_guard` alive until the blocking driver open & any stale-handle
                // teardown completely finish!
                let _drain_guard = drain_guard;
                let (ev_tx, ev_rx) = bounded::<SessionEvent>(4096);

                let result: Result<EstablishedMainConn, BackendError> = match req {
                    MainConnectRequest::Serial { cfg, rts, dtr } => {
                        let backend = Arc::new(SerialBackend::new(ev_tx));
                        let port_name = cfg.port_name.clone();
                        let params = cfg.params;
                        match backend.open_cancellable(key, cfg, &worker_cancel) {
                            Ok(()) => {
                                if worker_cancel.is_cancelled() {
                                    backend.close();
                                    Err(BackendError::Cancelled)
                                } else {
                                    let _ = backend.set_rts(rts);
                                    let _ = backend.set_dtr(dtr);
                                    Ok(EstablishedMainConn {
                                        transport: MainTransport::Serial(backend),
                                        ev_rx,
                                        serial_params: Some(params),
                                        serial_port_name: Some(port_name),
                                    })
                                }
                            }
                            Err(err) => Err(err),
                        }
                    }
                    MainConnectRequest::Tcp { cfg } => {
                        let backend = Arc::new(TcpBackend::new(ev_tx));
                        match backend.open_cancellable(key, cfg, &worker_cancel) {
                            Ok(()) => {
                                if worker_cancel.is_cancelled() {
                                    backend.close();
                                    Err(BackendError::Cancelled)
                                } else {
                                    Ok(EstablishedMainConn {
                                        transport: MainTransport::Tcp(backend),
                                        ev_rx,
                                        serial_params: None,
                                        serial_port_name: None,
                                    })
                                }
                            }
                            Err(err) => Err(err),
                        }
                    }
                    MainConnectRequest::Ssh {
                        cfg,
                        known_hosts,
                        host_key_hook,
                    } => {
                        let backend = Arc::new(SshBackend::new(ev_tx, Some(known_hosts)));
                        backend.set_host_key_challenge_hook(host_key_hook);
                        match backend.open_cancellable(key, cfg, &worker_cancel) {
                            Ok(()) => {
                                if worker_cancel.is_cancelled() {
                                    backend.close();
                                    Err(BackendError::Cancelled)
                                } else {
                                    Ok(EstablishedMainConn {
                                        transport: MainTransport::Ssh(backend),
                                        ev_rx,
                                        serial_params: None,
                                        serial_port_name: None,
                                    })
                                }
                            }
                            Err(err) => Err(err),
                        }
                    }
                };

                // Stale-attempt safety: if cancelled or UI already dropped `result_rx`,
                // close any late-acquired handle RIGHT HERE on the background thread!
                if worker_cancel.is_cancelled() {
                    if let Ok(est) = result {
                        est.transport.close();
                    }
                    return;
                }

                let outcome = MainConnectOutcome {
                    generation,
                    key,
                    target_label: label_for_worker,
                    result,
                };
                if let Err(crossbeam_channel::SendError(unsent)) = result_tx.send(outcome)
                    && let Ok(est) = unsent.result
                {
                    est.transport.close();
                }
                wake_ui();
            })
            .map_err(|e| format!("无法启动后台连接线程：{e}"))?;

        self.pending = Some(PendingConnect {
            key,
            generation,
            target_label: target_label.clone(),
            cancel,
            result_rx,
        });
        Ok(target_label)
    }

    /// Test helper: start a cancellable connect attempt driven by a custom worker closure
    /// (e.g. simulating a slow Bluetooth driver or late-resolving stale session).
    #[cfg(test)]
    pub fn start_custom_for_test<F>(
        &mut self,
        key: SessionKey,
        target_label: String,
        serial_port_name: Option<String>,
        worker: F,
    ) -> Result<(u64, ConnectCancelToken), String>
    where
        F: FnOnce(SessionKey, ConnectCancelToken) -> Result<EstablishedMainConn, BackendError>
            + Send
            + 'static,
    {
        let drain_guard = if let Some(ref port) = serial_port_name {
            Some(self.draining_ports.try_acquire(port)?)
        } else {
            None
        };
        let _ = self.cancel_active();
        self.generation += 1;
        let generation = self.generation;
        let cancel = ConnectCancelToken::new();
        let worker_cancel = cancel.clone();
        let (result_tx, result_rx) = bounded::<MainConnectOutcome>(1);
        let label_clone = target_label.clone();

        std::thread::Builder::new()
            .name("TestCustomConnect".into())
            .spawn(move || {
                let _drain_guard = drain_guard;
                let res = worker(key, worker_cancel.clone());
                if worker_cancel.is_cancelled() {
                    if let Ok(est) = res {
                        est.transport.close();
                    }
                    return;
                }
                let outcome = MainConnectOutcome {
                    generation,
                    key,
                    target_label: label_clone,
                    result: res,
                };
                if let Err(crossbeam_channel::SendError(unsent)) = result_tx.send(outcome)
                    && let Ok(est) = unsent.result
                {
                    est.transport.close();
                }
            })
            .map_err(|e| e.to_string())?;

        self.pending = Some(PendingConnect {
            key,
            generation,
            target_label,
            cancel: cancel.clone(),
            result_rx,
        });
        Ok((generation, cancel))
    }

    /// Immediately abort any in-flight connect attempt and return its cancelled target label.
    /// Never blocks the UI thread.
    pub fn cancel_active(&mut self) -> Option<String> {
        let pending = self.pending.take()?;
        self.generation += 1;
        pending.cancel.cancel();
        // Dropping `pending.result_rx` guarantees any late-resolving worker sees `SendError`
        // and closes its late handle on the background thread immediately.
        drop(pending.result_rx);
        Some(pending.target_label)
    }

    /// Poll for completion of the active connect attempt.
    /// Any stale outcome (generation mismatch) has its transport closed in the background and is dropped.
    pub fn poll(&mut self) -> Option<MainConnectOutcome> {
        let pending = self.pending.as_ref()?;
        match pending.result_rx.try_recv() {
            Ok(outcome) => {
                let expected_gen = pending.generation;
                self.pending = None;
                if outcome.generation != expected_gen || outcome.generation != self.generation {
                    // Extra defense-in-depth: never let a stale transport escape into app state.
                    if let Ok(est) = outcome.result {
                        std::thread::spawn(move || {
                            est.transport.close();
                        });
                    }
                    return None;
                }
                Some(outcome)
            }
            Err(crossbeam_channel::TryRecvError::Empty) => None,
            Err(crossbeam_channel::TryRecvError::Disconnected) => {
                let pending = self.pending.take()?;
                Some(MainConnectOutcome {
                    generation: self.generation,
                    key: pending.key,
                    target_label: pending.target_label,
                    result: Err(BackendError::Cancelled),
                })
            }
        }
    }
}

impl Drop for MainConnectManager {
    fn drop(&mut self) {
        let _ = self.cancel_active();
    }
}
