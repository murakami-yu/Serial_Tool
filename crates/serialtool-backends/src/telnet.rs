//! RFC 854 Telnet IAC 5-state negotiator + async `TelnetBackend`.
//!
//! - `memchr(0xFF)` fast path on clean data
//! - `WILL ECHO(1) / SGA(3)` -> `DO`; other `WILL` -> `DONT`; `DO` -> `WONT`; `WONT`/`DONT` ignore
//! - `IAC IAC` -> single `0xFF` data byte; `IAC SB .. IAC SE` discarded cleanly across packet splits
//! - TX `0xFF` escaping with zero-copy fast path when no `0xFF` present
//! - Shared async write mutex preventing negotiation reply / user TX byte interleaving
//! - Automatic `negotiator.reset()` on reopen

use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use bytes::Bytes;
use crossbeam_channel::Sender;
use memchr::memchr;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{Mutex as AsyncMutex, mpsc};
use tokio::task::JoinHandle;
use tokio::time::timeout;

use crate::cancel::ConnectCancelToken;
use crate::errors::BackendErrors;
use crate::runtime::shared_runtime;
use crate::tcp::{
    DEFAULT_TCP_CONNECT_TIMEOUT_MS, DEFAULT_TCP_WRITE_TIMEOUT_MS, TcpConfig,
    connect_tcp_stream_cancellable,
};
use crate::{BackendError, BackendEvent, BusBackend, SessionEvent, SessionKey, TimedChunk};

const IAC: u8 = 255;
const DONT: u8 = 254;
const DO: u8 = 253;
const WONT: u8 = 252;
const WILL: u8 = 251;
const SB: u8 = 250;
const SE: u8 = 240;

const OPT_ECHO: u8 = 1;
const OPT_SGA: u8 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NegState {
    Data,
    Iac,
    Negotiate(u8),
    Sub,
    SubIac,
}

/// Output of [`TelnetNegotiator::feed`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TelnetFeedResult {
    pub data: Vec<u8>,
    pub replies: Vec<u8>,
}

/// RFC 854 5-state streaming Telnet IAC negotiator.
#[derive(Debug, Clone)]
pub struct TelnetNegotiator {
    state: NegState,
}

impl Default for TelnetNegotiator {
    fn default() -> Self {
        Self::new()
    }
}

impl TelnetNegotiator {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            state: NegState::Data,
        }
    }

    /// Clear any partial IAC or subnegotiation state (must be called on reconnect/reopen).
    pub fn reset(&mut self) {
        self.state = NegState::Data;
    }

    /// Feed raw wire bytes and separate clean payload data from automatic IAC negotiation replies.
    #[must_use]
    pub fn feed(&mut self, input: &[u8]) -> TelnetFeedResult {
        if input.is_empty() {
            return TelnetFeedResult {
                data: Vec::new(),
                replies: Vec::new(),
            };
        }

        // Fast path: already in Data state and no 0xFF anywhere in chunk
        if self.state == NegState::Data && memchr(IAC, input).is_none() {
            return TelnetFeedResult {
                data: input.to_vec(),
                replies: Vec::new(),
            };
        }

        let mut data = Vec::with_capacity(input.len());
        let mut replies = Vec::new();
        let mut i = 0usize;

        while i < input.len() {
            match self.state {
                NegState::Data => {
                    if let Some(rel) = memchr(IAC, &input[i..]) {
                        if rel > 0 {
                            data.extend_from_slice(&input[i..i + rel]);
                        }
                        i += rel + 1;
                        self.state = NegState::Iac;
                    } else {
                        data.extend_from_slice(&input[i..]);
                        break;
                    }
                }
                NegState::Iac => {
                    let b = input[i];
                    i += 1;
                    match b {
                        IAC => {
                            data.push(IAC);
                            self.state = NegState::Data;
                        }
                        WILL | WONT | DO | DONT => {
                            self.state = NegState::Negotiate(b);
                        }
                        SB => {
                            self.state = NegState::Sub;
                        }
                        _ => {
                            // NOP(241), GA(249), etc.: single-byte IAC commands ignored
                            self.state = NegState::Data;
                        }
                    }
                }
                NegState::Negotiate(cmd) => {
                    let opt = input[i];
                    i += 1;
                    match cmd {
                        WILL => {
                            let reply_cmd = if opt == OPT_ECHO || opt == OPT_SGA {
                                DO
                            } else {
                                DONT
                            };
                            replies.extend_from_slice(&[IAC, reply_cmd, opt]);
                        }
                        DO => {
                            replies.extend_from_slice(&[IAC, WONT, opt]);
                        }
                        WONT | DONT => {
                            // Peer withdrawing / refusing: no reply needed
                        }
                        _ => {}
                    }
                    self.state = NegState::Data;
                }
                NegState::Sub => {
                    if let Some(rel) = memchr(IAC, &input[i..]) {
                        i += rel + 1;
                        self.state = NegState::SubIac;
                    } else {
                        break;
                    }
                }
                NegState::SubIac => {
                    let b = input[i];
                    i += 1;
                    match b {
                        SE => self.state = NegState::Data,
                        IAC => self.state = NegState::Sub, // Escaped 0xFF inside subnegotiation
                        _ => self.state = NegState::Sub,
                    }
                }
            }
        }

        TelnetFeedResult { data, replies }
    }

    /// Escape outgoing user data: doubles `0xFF` -> `0xFF 0xFF`.
    /// Zero-copy (`Cow::Borrowed`) fast path when `input` contains no `0xFF`.
    #[must_use]
    pub fn escape(input: &[u8]) -> Cow<'_, [u8]> {
        let Some(first) = memchr(IAC, input) else {
            return Cow::Borrowed(input);
        };
        let mut out = Vec::with_capacity(input.len() + 8);
        out.extend_from_slice(&input[..first]);
        for &b in &input[first..] {
            out.push(b);
            if b == IAC {
                out.push(IAC);
            }
        }
        Cow::Owned(out)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TelnetConfig {
    pub host: String,
    pub port: u16,
    pub connect_timeout_ms: u64,
}

impl TelnetConfig {
    #[must_use]
    pub fn new(host: impl Into<String>, port: u16) -> Self {
        Self {
            host: host.into(),
            port,
            connect_timeout_ms: DEFAULT_TCP_CONNECT_TIMEOUT_MS,
        }
    }
}

struct WriteJob {
    request_id: u64,
    data: Bytes,
}

struct ActiveTelnet {
    key: SessionKey,
    config: TelnetConfig,
    running: Arc<AtomicBool>,
    silent_close: Arc<AtomicBool>,
    write_tx: mpsc::Sender<WriteJob>,
    read_task: JoinHandle<()>,
    write_task: JoinHandle<()>,
}

/// Async RFC 854 Telnet backend with shared write lock preventing negotiation/user TX interleaving.
pub struct TelnetBackend {
    inner: Mutex<Option<ActiveTelnet>>,
    events_tx: Sender<SessionEvent>,
    epoch: Instant,
    next_req_id: AtomicU64,
}

impl TelnetBackend {
    #[must_use]
    pub fn new(events_tx: Sender<SessionEvent>) -> Self {
        Self {
            inner: Mutex::new(None),
            events_tx,
            epoch: Instant::now(),
            next_req_id: AtomicU64::new(1),
        }
    }

    pub fn open(&self, key: SessionKey, cfg: TelnetConfig) -> Result<(), BackendError> {
        let cancel = ConnectCancelToken::new();
        self.open_cancellable(key, cfg, &cancel)
    }

    pub fn open_cancellable(
        &self,
        key: SessionKey,
        cfg: TelnetConfig,
        cancel: &ConnectCancelToken,
    ) -> Result<(), BackendError> {
        if cancel.is_cancelled() {
            return Err(BackendError::Cancelled);
        }
        self.close();
        let tcp_cfg = TcpConfig::with_timeout(cfg.host.clone(), cfg.port, cfg.connect_timeout_ms);
        let stream = shared_runtime().block_on(connect_tcp_stream_cancellable(&tcp_cfg, cancel))?;
        if cancel.is_cancelled() {
            drop(stream);
            return Err(BackendError::Cancelled);
        }
        let (mut reader, writer) = stream.into_split();

        let shared_writer = Arc::new(AsyncMutex::new(writer));
        let running = Arc::new(AtomicBool::new(true));
        let silent_close = Arc::new(AtomicBool::new(false));
        let (write_tx, mut write_rx) = mpsc::channel::<WriteJob>(256);

        let rt = shared_runtime().handle();

        // User TX writer task (escapes 0xFF and acquires shared_writer lock)
        let w_running = Arc::clone(&running);
        let w_writer = Arc::clone(&shared_writer);
        let w_events = self.events_tx.clone();
        let write_task = rt.spawn(async move {
            while let Some(job) = write_rx.recv().await {
                if !w_running.load(Ordering::Acquire) {
                    break;
                }
                let escaped = TelnetNegotiator::escape(&job.data);
                let res = {
                    let mut guard = w_writer.lock().await;
                    timeout(
                        Duration::from_millis(DEFAULT_TCP_WRITE_TIMEOUT_MS),
                        guard.write_all(&escaped),
                    )
                    .await
                };
                let ev = match res {
                    Ok(Ok(())) => BackendEvent::WriteCompleted {
                        request_id: job.request_id,
                        bytes: job.data.len(),
                    },
                    Ok(Err(err)) => BackendEvent::WriteFailed {
                        request_id: job.request_id,
                        written: 0,
                        reason: BackendErrors::format_io(&err, "Telnet 发送失败"),
                    },
                    Err(_) => BackendEvent::WriteFailed {
                        request_id: job.request_id,
                        written: 0,
                        reason: format!("Telnet 发送超时（{DEFAULT_TCP_WRITE_TIMEOUT_MS}ms）"),
                    },
                };
                let _ = w_events.send(SessionEvent { key, event: ev });
            }
            let mut guard = w_writer.lock().await;
            let _ = guard.shutdown().await;
        });

        // Reader task with fresh TelnetNegotiator (reset on every Open!)
        let r_running = Arc::clone(&running);
        let r_silent = Arc::clone(&silent_close);
        let r_writer = Arc::clone(&shared_writer);
        let r_events = self.events_tx.clone();
        let epoch = self.epoch;
        let read_task = rt.spawn(async move {
            let mut neg = TelnetNegotiator::new();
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
                        let parsed = neg.feed(&buf[..n]);
                        if !parsed.replies.is_empty() {
                            // Acquire shared writer mutex so IAC replies never interleave user bytes
                            let mut guard = r_writer.lock().await;
                            let _ = timeout(
                                Duration::from_millis(DEFAULT_TCP_WRITE_TIMEOUT_MS),
                                guard.write_all(&parsed.replies),
                            )
                            .await;
                        }
                        if !parsed.data.is_empty() {
                            let chunk = TimedChunk {
                                wall_time: SystemTime::now(),
                                mono_us: epoch.elapsed().as_micros() as u64,
                                data: Bytes::from(parsed.data),
                            };
                            let _ = r_events.try_send(SessionEvent {
                                key,
                                event: BackendEvent::Data(chunk),
                            });
                        }
                    }
                    Err(err) => {
                        r_running.store(false, Ordering::SeqCst);
                        if !r_silent.load(Ordering::Acquire) {
                            let _ = r_events.send(SessionEvent {
                                key,
                                event: BackendEvent::Disconnected {
                                    reason: BackendErrors::format_io(&err, "Telnet 连接断开"),
                                },
                            });
                        }
                        break;
                    }
                }
            }
        });

        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        *guard = Some(ActiveTelnet {
            key,
            config: cfg,
            running,
            silent_close,
            write_tx,
            read_task,
            write_task,
        });
        Ok(())
    }

    #[must_use]
    pub fn current_config(&self) -> Option<TelnetConfig> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|a| a.config.clone())
    }
}

impl BusBackend for TelnetBackend {
    fn name(&self) -> &'static str {
        "Telnet"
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
            active.silent_close.store(true, Ordering::SeqCst);
            active.running.store(false, Ordering::SeqCst);
            active.read_task.abort();
            drop(active.write_tx);
            active.write_task.abort();
        }
    }
}

impl Drop for TelnetBackend {
    fn drop(&mut self) {
        self.close();
    }
}
