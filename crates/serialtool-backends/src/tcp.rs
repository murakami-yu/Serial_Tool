//! Async TCP client backend (`tokio::net::TcpStream` + `socket2` `TCP_NODELAY` & KeepAlive 20s/5s/3)
//! with 3s connect/write timeout, live endpoint hot-switch, and clean peer-FIN vs local-close distinction.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use bytes::Bytes;
use crossbeam_channel::Sender;
use socket2::{SockRef, TcpKeepalive};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, lookup_host};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::timeout;

use crate::cancel::ConnectCancelToken;
use crate::errors::{BackendErrorKind, BackendErrors};
use crate::runtime::shared_runtime;
use crate::{BackendError, BackendEvent, BusBackend, SessionEvent, SessionKey, TimedChunk};

pub const DEFAULT_TCP_CONNECT_TIMEOUT_MS: u64 = 3000;
pub const DEFAULT_TCP_WRITE_TIMEOUT_MS: u64 = 3000;
const WRITE_QUEUE_CAP: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TcpConfig {
    pub host: String,
    pub port: u16,
    pub connect_timeout_ms: u64,
}

impl TcpConfig {
    #[must_use]
    pub fn new(host: impl Into<String>, port: u16) -> Self {
        Self {
            host: host.into(),
            port,
            connect_timeout_ms: DEFAULT_TCP_CONNECT_TIMEOUT_MS,
        }
    }

    #[must_use]
    pub fn with_timeout(host: impl Into<String>, port: u16, connect_timeout_ms: u64) -> Self {
        Self {
            host: host.into(),
            port,
            connect_timeout_ms: connect_timeout_ms.clamp(200, 30_000),
        }
    }
}

struct WriteJob {
    request_id: u64,
    data: Bytes,
}

struct ActiveTcp {
    key: SessionKey,
    config: TcpConfig,
    running: Arc<AtomicBool>,
    silent_close: Arc<AtomicBool>,
    write_tx: mpsc::Sender<WriteJob>,
    read_task: JoinHandle<()>,
    write_task: JoinHandle<()>,
}

/// TCP client transport backend implementing [`BusBackend`].
pub struct TcpBackend {
    inner: Mutex<Option<ActiveTcp>>,
    events_tx: Sender<SessionEvent>,
    epoch: Instant,
    next_req_id: AtomicU64,
}

impl TcpBackend {
    #[must_use]
    pub fn new(events_tx: Sender<SessionEvent>) -> Self {
        Self {
            inner: Mutex::new(None),
            events_tx,
            epoch: crate::capture_epoch(),
            next_req_id: AtomicU64::new(1),
        }
    }

    /// Connect synchronously (runs on the shared Tokio runtime).
    pub fn open(&self, key: SessionKey, cfg: TcpConfig) -> Result<(), BackendError> {
        let cancel = ConnectCancelToken::new();
        self.open_cancellable(key, cfg, &cancel)
    }

    /// Connect with immediate cancellation support (aborts DNS lookup / TCP handshake via `tokio::select!`).
    pub fn open_cancellable(
        &self,
        key: SessionKey,
        cfg: TcpConfig,
        cancel: &ConnectCancelToken,
    ) -> Result<(), BackendError> {
        if cancel.is_cancelled() {
            return Err(BackendError::Cancelled);
        }
        self.close();
        let active = self.connect_session(key, cfg, cancel)?;
        if cancel.is_cancelled() {
            teardown_tcp(active);
            return Err(BackendError::Cancelled);
        }
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        *guard = Some(active);
        Ok(())
    }

    /// Hot-switch to a new TCP endpoint without dropping the old socket until the new one connects.
    pub fn switch_endpoint(&self, new_key: SessionKey, cfg: TcpConfig) -> Result<(), BackendError> {
        let cancel = ConnectCancelToken::new();
        let next = self.connect_session(new_key, cfg, &cancel)?;
        let old = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            guard.replace(next)
        };
        if let Some(old_tcp) = old {
            teardown_tcp(old_tcp);
        }
        Ok(())
    }

    #[must_use]
    pub fn current_config(&self) -> Option<TcpConfig> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|a| a.config.clone())
    }

    fn connect_session(
        &self,
        key: SessionKey,
        cfg: TcpConfig,
        cancel: &ConnectCancelToken,
    ) -> Result<ActiveTcp, BackendError> {
        if cancel.is_cancelled() {
            return Err(BackendError::Cancelled);
        }
        if cfg.host.trim().is_empty() {
            return Err(BackendError::InvalidParameter("目标主机不能为空".into()));
        }
        if cfg.port == 0 {
            return Err(BackendError::InvalidParameter("端口号必须大于 0".into()));
        }

        let stream = shared_runtime().block_on(connect_tcp_stream_cancellable(&cfg, cancel))?;
        if cancel.is_cancelled() {
            drop(stream);
            return Err(BackendError::Cancelled);
        }
        let (mut reader, mut writer) = stream.into_split();

        let running = Arc::new(AtomicBool::new(true));
        let silent_close = Arc::new(AtomicBool::new(false));
        let (write_tx, mut write_rx) = mpsc::channel::<WriteJob>(WRITE_QUEUE_CAP);

        let rt = shared_runtime().handle();

        // Writer task (3s write timeout per chunk, explicit WriteCompleted / WriteFailed)
        let w_running = Arc::clone(&running);
        let w_events = self.events_tx.clone();
        let write_task = rt.spawn(async move {
            while let Some(job) = write_rx.recv().await {
                if !w_running.load(Ordering::Acquire) {
                    break;
                }
                let res = timeout(
                    Duration::from_millis(DEFAULT_TCP_WRITE_TIMEOUT_MS),
                    writer.write_all(&job.data),
                )
                .await;
                let ev = match res {
                    Ok(Ok(())) => BackendEvent::WriteCompleted {
                        request_id: job.request_id,
                        bytes: job.data.len(),
                    },
                    Ok(Err(err)) => BackendEvent::WriteFailed {
                        request_id: job.request_id,
                        written: 0,
                        reason: BackendErrors::format_io(&err, "TCP 发送失败"),
                    },
                    Err(_) => BackendEvent::WriteFailed {
                        request_id: job.request_id,
                        written: 0,
                        reason: format!("TCP 发送超时（{DEFAULT_TCP_WRITE_TIMEOUT_MS}ms）"),
                    },
                };
                let _ = w_events.send(SessionEvent { key, event: ev });
            }
            let _ = writer.shutdown().await;
        });

        // Reader task (FIN -> "对端已关闭连接", local close -> silent)
        let r_running = Arc::clone(&running);
        let r_silent = Arc::clone(&silent_close);
        let r_events = self.events_tx.clone();
        let epoch = self.epoch;
        let read_task = rt.spawn(async move {
            let mut buf = [0u8; 8192];
            while r_running.load(Ordering::Acquire) {
                match reader.read(&mut buf).await {
                    Ok(0) => {
                        r_running.store(false, Ordering::SeqCst);
                        if !r_silent.load(Ordering::Acquire) {
                            let _ = r_events.send(SessionEvent {
                                key,
                                event: BackendEvent::Disconnected {
                                    reason: "对端已关闭连接".into(),
                                },
                            });
                        }
                        break;
                    }
                    Ok(n) => {
                        let chunk = TimedChunk {
                            wall_time: SystemTime::now(),
                            mono_us: epoch.elapsed().as_micros() as u64,
                            data: Bytes::copy_from_slice(&buf[..n]),
                        };
                        let _ = r_events.try_send(SessionEvent {
                            key,
                            event: BackendEvent::Data(chunk),
                        });
                    }
                    Err(err) => {
                        r_running.store(false, Ordering::SeqCst);
                        if !r_silent.load(Ordering::Acquire) {
                            let _ = r_events.send(SessionEvent {
                                key,
                                event: BackendEvent::Disconnected {
                                    reason: BackendErrors::format_io(&err, "TCP 连接断开"),
                                },
                            });
                        }
                        break;
                    }
                }
            }
        });

        Ok(ActiveTcp {
            key,
            config: cfg,
            running,
            silent_close,
            write_tx,
            read_task,
            write_task,
        })
    }
}

impl BusBackend for TcpBackend {
    fn name(&self) -> &'static str {
        "TCP"
    }

    fn is_open(&self) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .is_some_and(|a| a.running.load(Ordering::Acquire))
    }

    fn try_write(&self, key: SessionKey, data: Bytes) -> Result<u64, BackendError> {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Some(active) = guard.as_ref() else {
            return Err(BackendError::NotOpen);
        };
        if !active.running.load(Ordering::Acquire) {
            return Err(BackendError::NotOpen);
        }
        if active.key != key {
            return Err(BackendError::StaleGeneration {
                expected: key,
                actual: active.key,
            });
        }
        let req_id = self.next_req_id.fetch_add(1, Ordering::Relaxed);
        active
            .write_tx
            .try_send(WriteJob {
                request_id: req_id,
                data,
            })
            .map_err(|_| BackendError::WriteQueueFull)?;
        Ok(req_id)
    }

    fn close(&self) {
        let old = self
            .inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(active) = old {
            teardown_tcp(active);
        }
    }
}

impl Drop for TcpBackend {
    fn drop(&mut self) {
        self.close();
    }
}

fn teardown_tcp(active: ActiveTcp) {
    active.silent_close.store(true, Ordering::SeqCst);
    active.running.store(false, Ordering::SeqCst);
    active.read_task.abort();
    drop(active.write_tx);
    active.write_task.abort();
}

/// Shared TCP stream connector applying `TCP_NODELAY` and KeepAlive (20s idle / 5s interval / 3 retries).
#[allow(dead_code)]
pub(crate) async fn connect_tcp_stream(cfg: &TcpConfig) -> Result<TcpStream, BackendError> {
    let cancel = ConnectCancelToken::new();
    connect_tcp_stream_cancellable(cfg, &cancel).await
}

/// Cancellable TCP stream connector aborting DNS lookup or TCP connect immediately when `cancel` fires.
pub(crate) async fn connect_tcp_stream_cancellable(
    cfg: &TcpConfig,
    cancel: &ConnectCancelToken,
) -> Result<TcpStream, BackendError> {
    if cancel.is_cancelled() {
        return Err(BackendError::Cancelled);
    }
    let addr_spec = format!("{}:{}", cfg.host.trim(), cfg.port);
    let dur = Duration::from_millis(cfg.connect_timeout_ms.max(200));

    let lookup_res = tokio::select! {
        biased;
        () = cancel.cancelled() => return Err(BackendError::Cancelled),
        res = timeout(dur, lookup_host(&addr_spec)) => res,
    };
    let addrs: Vec<SocketAddr> = match lookup_res {
        Ok(Ok(iter)) => iter.collect(),
        Ok(Err(err)) => {
            return Err(BackendError::Io(BackendErrors::format_io(
                &err,
                "TCP 连接失败",
            )));
        }
        Err(_) => {
            return Err(BackendError::Io(BackendErrors::format(
                &BackendErrorKind::Timeout(format!(
                    "连接 {}:{} 超时（{}ms）",
                    cfg.host, cfg.port, cfg.connect_timeout_ms
                )),
                "TCP 连接失败",
            )));
        }
    };

    if addrs.is_empty() {
        return Err(BackendError::Io(format!(
            "TCP 连接失败：无法解析目标主机名 {}",
            cfg.host
        )));
    }

    let mut last_err = None;
    for addr in addrs {
        let conn_res = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(BackendError::Cancelled),
            res = timeout(dur, TcpStream::connect(addr)) => res,
        };
        match conn_res {
            Ok(Ok(stream)) => {
                if cancel.is_cancelled() {
                    drop(stream);
                    return Err(BackendError::Cancelled);
                }
                configure_tcp_socket(&stream);
                return Ok(stream);
            }
            Ok(Err(err)) => last_err = Some(BackendErrors::format_io(&err, "TCP 连接失败")),
            Err(_) => {
                last_err = Some(format!(
                    "TCP 连接失败：连接 {}:{} 超时（{}ms）",
                    cfg.host, cfg.port, cfg.connect_timeout_ms
                ));
            }
        }
    }

    if cancel.is_cancelled() {
        return Err(BackendError::Cancelled);
    }

    Err(BackendError::Io(
        last_err.unwrap_or_else(|| "TCP 连接失败：无法建立连接".into()),
    ))
}

pub(crate) fn configure_tcp_socket(stream: &TcpStream) {
    let _ = stream.set_nodelay(true);
    let sock = SockRef::from(stream);
    let _ = sock.set_keepalive(true);
    #[cfg(any(windows, target_os = "linux"))]
    {
        let ka = TcpKeepalive::new()
            .with_time(Duration::from_secs(20))
            .with_interval(Duration::from_secs(5));
        #[cfg(target_os = "linux")]
        let ka = ka.with_retries(3);
        let _ = sock.set_tcp_keepalive(&ka);
    }
}
