//! Per-connection background session actor & independent [`SessionLogger`].
//!
//! Architectural guarantees (Section 2.5):
//! 1. Timeout framing, auto-reply scheduling, and logging run entirely in a background thread —
//!    they keep running without pause when the window is minimized, occluded, or displaying another tab.
//! 2. After the last packet arrives and the bus goes silent, the background timer flushes the pending
//!    frame, evaluates auto-reply rules, and logs to disk.
//! 3. Switching ports bumps [`SessionKey::generation`], immediately cancelling any queued delayed
//!    auto-reply from the previous port so Port A replies NEVER leak onto Port B.
//! 4. [`SessionLogger`] uses a bounded chunk+byte queue, 16 KiB `BufWriter`, 500ms flush tick,
//!    never silently drops old records without incrementing explicit drop/error counters, and
//!    reports exact undrained counts if close exceeds 3s.

use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use bytes::Bytes;
use crossbeam_channel::{Receiver, Sender, bounded};
use serialtool_core::text_decode::{StreamTextDecoder, TextEncodingMode};
use serialtool_core::{AutoReplyRule, RxTimeoutAssembler, format_hex};

use crate::{BackendEvent, BusBackend, SessionEvent, SessionKey};

#[derive(Debug, Clone)]
pub struct SessionLoggerConfig {
    pub max_chunks: usize,
    pub max_bytes: usize,
    pub flush_interval: Duration,
    pub close_drain_timeout: Duration,
}

impl Default for SessionLoggerConfig {
    fn default() -> Self {
        Self {
            max_chunks: 65_536,
            max_bytes: 32 * 1024 * 1024,
            flush_interval: Duration::from_millis(500),
            close_drain_timeout: Duration::from_secs(3),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct LoggerStats {
    pub written_chunks: u64,
    pub written_bytes: u64,
    pub dropped_chunks: u64,
    pub dropped_bytes: u64,
    pub write_errors: u64,
    pub last_error: Option<String>,
    pub undrained_on_close: u64,
}

enum LogMsg {
    Chunk(Bytes),
    Flush,
    Stop,
}

/// Independent background session file logger with explicit drop & write-error visibility.
pub struct SessionLogger {
    tx: Option<Sender<LogMsg>>,
    queued_bytes: Arc<AtomicU64>,
    max_bytes: usize,
    stats: Arc<Mutex<LoggerStats>>,
    worker: Option<JoinHandle<()>>,
    close_timeout: Duration,
    pub path: PathBuf,
}

impl SessionLogger {
    pub fn open(path: &Path, append: bool, cfg: SessionLoggerConfig) -> io::Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new()
            .create(true)
            .write(true)
            .append(append)
            .truncate(!append)
            .open(path)?;

        let (tx, rx) = bounded::<LogMsg>(cfg.max_chunks.max(64));
        let queued_bytes = Arc::new(AtomicU64::new(0));
        let stats = Arc::new(Mutex::new(LoggerStats::default()));

        let worker_qb = Arc::clone(&queued_bytes);
        let worker_stats = Arc::clone(&stats);
        let flush_interval = cfg.flush_interval;
        let worker = thread::Builder::new()
            .name("SessionLogger".into())
            .spawn(move || {
                run_logger_loop(file, rx, worker_qb, worker_stats, flush_interval);
            })?;

        Ok(Self {
            tx: Some(tx),
            queued_bytes,
            max_bytes: cfg.max_bytes.max(16 * 1024),
            stats,
            worker: Some(worker),
            close_timeout: cfg.close_drain_timeout,
            path: path.to_path_buf(),
        })
    }

    /// Non-blocking enqueue; never silently drops without recording explicit `dropped_chunks`/`dropped_bytes`.
    pub fn enqueue(&self, chunk: Bytes) -> bool {
        let Some(ref tx) = self.tx else {
            return false;
        };
        let len = chunk.len() as u64;
        let cur = self.queued_bytes.load(Ordering::Acquire);
        if cur.saturating_add(len) > self.max_bytes as u64 {
            if let Ok(mut s) = self.stats.lock() {
                s.dropped_chunks += 1;
                s.dropped_bytes += len;
                s.last_error = Some("会话日志队列达到字节上限，存在未落盘记录".into());
            }
            return false;
        }
        self.queued_bytes.fetch_add(len, Ordering::AcqRel);
        if tx.try_send(LogMsg::Chunk(chunk)).is_err() {
            self.queued_bytes.fetch_sub(len, Ordering::AcqRel);
            if let Ok(mut s) = self.stats.lock() {
                s.dropped_chunks += 1;
                s.dropped_bytes += len;
                s.last_error = Some("会话日志队列已满，存在未落盘记录".into());
            }
            return false;
        }
        true
    }

    pub fn request_flush(&self) {
        if let Some(ref tx) = self.tx {
            let _ = tx.try_send(LogMsg::Flush);
        }
    }

    #[must_use]
    pub fn stats(&self) -> LoggerStats {
        self.stats
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Close cleanly, draining pending chunks up to `close_drain_timeout` and returning final stats.
    pub fn close(mut self) -> LoggerStats {
        self.stop_inner();
        self.stats()
    }

    fn stop_inner(&mut self) {
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(LogMsg::Stop);
            drop(tx);
        }
        if let Some(worker) = self.worker.take() {
            let start = Instant::now();
            while !worker.is_finished() && start.elapsed() < self.close_timeout {
                thread::sleep(Duration::from_millis(10));
            }
            if worker.is_finished() {
                let _ = worker.join();
            } else if let Ok(mut s) = self.stats.lock() {
                s.undrained_on_close = self.queued_bytes.load(Ordering::Acquire);
                s.last_error = Some(format!(
                    "关闭日志超时（>{}ms），仍有 {} 字节 未落盘",
                    self.close_timeout.as_millis(),
                    s.undrained_on_close
                ));
            }
        }
    }
}

impl Drop for SessionLogger {
    fn drop(&mut self) {
        self.stop_inner();
    }
}

/// Per-terminal-session live logger (Section 6.2 M1):
/// 1. Atomically flushes the existing terminal scrollback snapshot on start.
/// 2. Seamlessly streams subsequent live raw chunks through [`StreamTextDecoder`] without overlap or gaps.
/// 3. Cleanly flushes incomplete multibyte tails when the user switches encoding mid-session.
pub struct TerminalSessionLogger {
    inner: Mutex<TerminalLogState>,
    logger: SessionLogger,
}

struct TerminalLogState {
    mode: TextEncodingMode,
    decoder: StreamTextDecoder,
    snapshot_written: bool,
}

impl TerminalSessionLogger {
    /// Start logging for a terminal tab: immediately enqueues `initial_scrollback` (if non-empty)
    /// before any live bytes arrive so history + live output have zero overlap and zero gaps.
    pub fn start(
        path: &Path,
        initial_scrollback: &str,
        encoding_mode: TextEncodingMode,
        cfg: SessionLoggerConfig,
    ) -> io::Result<Self> {
        let logger = SessionLogger::open(path, false, cfg)?;
        if !initial_scrollback.is_empty() {
            logger.enqueue(Bytes::copy_from_slice(initial_scrollback.as_bytes()));
        }
        Ok(Self {
            inner: Mutex::new(TerminalLogState {
                mode: encoding_mode,
                decoder: StreamTextDecoder::new(),
                snapshot_written: !initial_scrollback.is_empty(),
            }),
            logger,
        })
    }

    #[must_use]
    pub fn snapshot_was_written(&self) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .snapshot_written
    }

    /// Switch text encoding mid-session, flushing any buffered multibyte tail under the old mode first.
    pub fn set_encoding_mode(&self, next_mode: TextEncodingMode) {
        let mut st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let old_mode = st.mode;
        if old_mode == next_mode {
            return;
        }
        let tail = st.decoder.flush(old_mode, true);
        if !tail.is_empty() {
            self.logger.enqueue(Bytes::from(tail));
        }
        st.mode = next_mode;
    }

    /// Append live terminal RX bytes (decoded continuously without losing cross-chunk multibyte chars).
    pub fn append_live_bytes(&self, raw: &[u8]) {
        if raw.is_empty() {
            return;
        }
        let mut st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let mode = st.mode;
        let text = st.decoder.decode(raw, mode, true);
        if !text.is_empty() {
            self.logger.enqueue(Bytes::from(text));
        }
    }

    /// Flush decoder tail and close the underlying [`SessionLogger`] cleanly.
    pub fn close(self) -> LoggerStats {
        {
            let mut st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let mode = st.mode;
            let tail = st.decoder.flush(mode, true);
            if !tail.is_empty() {
                self.logger.enqueue(Bytes::from(tail));
            }
        }
        self.logger.close()
    }
}

fn run_logger_loop(
    file: File,
    rx: Receiver<LogMsg>,
    queued_bytes: Arc<AtomicU64>,
    stats: Arc<Mutex<LoggerStats>>,
    flush_interval: Duration,
) {
    let mut writer = BufWriter::with_capacity(16 * 1024, file);
    let mut last_flush = Instant::now();
    let mut dirty = false;

    loop {
        let wait = flush_interval.saturating_sub(last_flush.elapsed());
        match rx.recv_timeout(wait.max(Duration::from_millis(10))) {
            Ok(LogMsg::Chunk(bytes)) => {
                let len = bytes.len() as u64;
                queued_bytes.fetch_sub(len, Ordering::AcqRel);
                match writer.write_all(&bytes) {
                    Ok(()) => {
                        dirty = true;
                        if let Ok(mut s) = stats.lock() {
                            s.written_chunks += 1;
                            s.written_bytes += len;
                        }
                    }
                    Err(err) => {
                        if let Ok(mut s) = stats.lock() {
                            s.write_errors += 1;
                            s.dropped_chunks += 1;
                            s.dropped_bytes += len;
                            s.last_error = Some(format!("写入会话日志失败: {err}"));
                        }
                    }
                }
            }
            Ok(LogMsg::Flush) => {
                flush_writer(&mut writer, &stats);
                dirty = false;
                last_flush = Instant::now();
            }
            Ok(LogMsg::Stop) | Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                // Drain any remaining queued chunks before exiting
                while let Ok(msg) = rx.try_recv() {
                    if let LogMsg::Chunk(bytes) = msg {
                        let len = bytes.len() as u64;
                        queued_bytes.fetch_sub(len, Ordering::AcqRel);
                        if let Err(err) = writer.write_all(&bytes) {
                            if let Ok(mut s) = stats.lock() {
                                s.write_errors += 1;
                                s.dropped_chunks += 1;
                                s.dropped_bytes += len;
                                s.last_error = Some(format!("关闭排空写入失败: {err}"));
                            }
                        } else if let Ok(mut s) = stats.lock() {
                            s.written_chunks += 1;
                            s.written_bytes += len;
                        }
                    }
                }
                flush_writer(&mut writer, &stats);
                break;
            }
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
        }

        if dirty && last_flush.elapsed() >= flush_interval {
            flush_writer(&mut writer, &stats);
            dirty = false;
            last_flush = Instant::now();
        }
    }
}

fn flush_writer(writer: &mut BufWriter<File>, stats: &Mutex<LoggerStats>) {
    if let Err(err) = writer.flush()
        && let Ok(mut s) = stats.lock()
    {
        s.write_errors += 1;
        s.last_error = Some(format!("刷盘失败: {err}"));
    }
}

/// Completed frame notice delivered from background session to UI/subscribers (non-blocking display copy).
#[derive(Debug, Clone)]
pub struct SessionFrameNotice {
    /// Acquisition time of the first chunk, independent of UI polling and frame timeout.
    pub captured: Instant,
    pub key: SessionKey,
    pub seq: u64,
    pub is_tx: bool,
    pub bytes: Bytes,
    pub label: String,
}

#[derive(Debug, Clone, Default)]
pub struct SessionMetrics {
    pub rx_bytes: u64,
    pub tx_bytes: u64,
    pub frames_assembled: u64,
    pub auto_replies_triggered: u64,
    pub auto_replies_cancelled_by_switch: u64,
    pub write_completions: u64,
    pub write_failures: u64,
    pub display_dropped_notices: u64,
    pub last_error: Option<String>,
}

/// Control commands sent to [`BackgroundSession`].
pub enum SessionCommand {
    /// Switch active backend + bump generation (cancels all pending delayed replies from old generation!).
    SwitchBackend {
        new_key: SessionKey,
        backend: Arc<dyn BusBackend>,
    },
    /// Send manual TX bytes on the current generation.
    SendManual { data: Bytes, label: String },
    /// Replace active auto-reply rules.
    SetAutoReplies(Vec<AutoReplyRule>),
    /// Update timeout framing interval (ms).
    SetRxTimeoutMs(u32),
    /// Attach or detach independent session logger.
    SetLogger(Option<SessionLogger>),
    /// Shutdown background session cleanly.
    Shutdown,
}

struct PendingReply {
    due: Instant,
    key: SessionKey,
    rule_name: String,
    payload: Bytes,
}

/// Generation-isolated background session runner (Section 2.5).
pub struct BackgroundSession {
    cmd_tx: Sender<SessionCommand>,
    metrics: Arc<Mutex<SessionMetrics>>,
    running: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl BackgroundSession {
    pub fn spawn(
        initial_key: SessionKey,
        initial_backend: Arc<dyn BusBackend>,
        backend_rx: Receiver<SessionEvent>,
        ui_notice_tx: Sender<SessionFrameNotice>,
        rx_timeout_ms: u32,
    ) -> Self {
        Self::spawn_with_wakeup(
            initial_key,
            initial_backend,
            backend_rx,
            ui_notice_tx,
            rx_timeout_ms,
            None,
        )
    }

    pub fn spawn_with_wakeup(
        initial_key: SessionKey,
        initial_backend: Arc<dyn BusBackend>,
        backend_rx: Receiver<SessionEvent>,
        ui_notice_tx: Sender<SessionFrameNotice>,
        rx_timeout_ms: u32,
        on_wakeup: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> Self {
        Self::spawn_with_monitor(
            initial_key, initial_backend, backend_rx, ui_notice_tx, rx_timeout_ms, on_wakeup, None,
        )
    }

    /// An interactive PTY needs the original stream even when Debug batches
    /// packets for a long time. The monitor never blocks the session worker.
    pub fn spawn_with_monitor(
        initial_key: SessionKey,
        initial_backend: Arc<dyn BusBackend>,
        backend_rx: Receiver<SessionEvent>,
        ui_notice_tx: Sender<SessionFrameNotice>,
        rx_timeout_ms: u32,
        on_wakeup: Option<Arc<dyn Fn() + Send + Sync>>,
        monitor: Option<Sender<Bytes>>,
    ) -> Self {
        let (cmd_tx, cmd_rx) = bounded::<SessionCommand>(256);
        let metrics = Arc::new(Mutex::new(SessionMetrics::default()));
        let running = Arc::new(AtomicBool::new(true));

        let m_clone = Arc::clone(&metrics);
        let r_clone = Arc::clone(&running);

        let worker = thread::Builder::new()
            .name("BackgroundSession".into())
            .spawn(move || {
                run_session_loop(
                    initial_key,
                    initial_backend,
                    backend_rx,
                    cmd_rx,
                    ui_notice_tx,
                    m_clone,
                    r_clone,
                    rx_timeout_ms,
                    on_wakeup,
                    monitor,
                );
            })
            .expect("spawn background session thread");

        Self {
            cmd_tx,
            metrics,
            running,
            worker: Some(worker),
        }
    }

    pub fn send_command(&self, cmd: SessionCommand) -> bool {
        self.cmd_tx.send(cmd).is_ok()
    }

    /// Manual sends must not stall other devices if a single queue is saturated.
    pub fn try_send_command(&self, cmd: SessionCommand) -> bool {
        self.cmd_tx.try_send(cmd).is_ok()
    }

    #[must_use]
    pub fn metrics(&self) -> SessionMetrics {
        self.metrics
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn shutdown(mut self) -> SessionMetrics {
        let _ = self.cmd_tx.try_send(SessionCommand::Shutdown);
        self.running.store(false, Ordering::SeqCst);
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
        self.metrics()
    }
}

impl Drop for BackgroundSession {
    fn drop(&mut self) {
        let _ = self.cmd_tx.try_send(SessionCommand::Shutdown);
        self.running.store(false, Ordering::SeqCst);
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_session_loop(
    mut current_key: SessionKey,
    mut backend: Arc<dyn BusBackend>,
    backend_rx: Receiver<SessionEvent>,
    cmd_rx: Receiver<SessionCommand>,
    ui_notice_tx: Sender<SessionFrameNotice>,
    metrics: Arc<Mutex<SessionMetrics>>,
    running: Arc<AtomicBool>,
    rx_timeout_ms: u32,
    on_wakeup: Option<Arc<dyn Fn() + Send + Sync>>,
    monitor: Option<Sender<Bytes>>,
) {
    let wake = || {
        if let Some(ref cb) = on_wakeup {
            cb();
        }
    };
    let epoch = crate::capture_epoch();
    let mut assembler = RxTimeoutAssembler::new(rx_timeout_ms, 65_536);
    let mut rules: Vec<AutoReplyRule> = Vec::new();
    let mut pending_replies: VecDeque<PendingReply> = VecDeque::new();
    let mut logger: Option<SessionLogger> = None;
    let mut seq = 0u64;

    while running.load(Ordering::Acquire) {
        // 1. Drain control commands first so generation switches take effect immediately
        while let Ok(cmd) = cmd_rx.try_recv() {
            match cmd {
                SessionCommand::SwitchBackend {
                    new_key,
                    backend: new_backend,
                } => {
                    // Cancel ALL queued delayed auto-replies from old generation!
                    let cancelled = pending_replies.len() as u64;
                    pending_replies.clear();
                    assembler.reset();
                    if cancelled > 0
                        && let Ok(mut m) = metrics.lock()
                    {
                        m.auto_replies_cancelled_by_switch += cancelled;
                    }
                    current_key = new_key;
                    backend = new_backend;
                }
                SessionCommand::SendManual { data, label } => {
                    dispatch_write(
                        current_key,
                        &backend,
                        data,
                        &label,
                        &mut seq,
                        logger.as_ref(),
                        &ui_notice_tx,
                        &metrics,
                    );
                }
                SessionCommand::SetAutoReplies(next) => {
                    rules = next;
                }
                SessionCommand::SetRxTimeoutMs(ms) => {
                    assembler.set_timeout_ms(ms);
                }
                SessionCommand::SetLogger(next_logger) => {
                    if let Some(prev) = logger.take() {
                        let _ = prev.close();
                    }
                    logger = next_logger;
                }
                SessionCommand::Shutdown => {
                    running.store(false, Ordering::SeqCst);
                    break;
                }
            }
        }
        if !running.load(Ordering::Acquire) {
            break;
        }

        // 2. Receive backend events with short wait so silent-after-last-packet timers & delayed replies fire promptly
        match backend_rx.recv_timeout(Duration::from_millis(5)) {
            Ok(ev) => {
                // Drain any pending control commands (e.g. SetLogger / SwitchBackend) BEFORE processing
                // the data event so control transitions are strictly ordered ahead of data.
                while let Ok(cmd) = cmd_rx.try_recv() {
                    match cmd {
                        SessionCommand::SwitchBackend {
                            new_key,
                            backend: new_backend,
                        } => {
                            let cancelled = pending_replies.len() as u64;
                            pending_replies.clear();
                            assembler.reset();
                            if cancelled > 0
                                && let Ok(mut m) = metrics.lock()
                            {
                                m.auto_replies_cancelled_by_switch += cancelled;
                            }
                            current_key = new_key;
                            backend = new_backend;
                        }
                        SessionCommand::SendManual { data, label } => {
                            dispatch_write(
                                current_key,
                                &backend,
                                data,
                                &label,
                                &mut seq,
                                logger.as_ref(),
                                &ui_notice_tx,
                                &metrics,
                            );
                        }
                        SessionCommand::SetAutoReplies(next) => {
                            rules = next;
                        }
                        SessionCommand::SetRxTimeoutMs(ms) => {
                            assembler.set_timeout_ms(ms);
                        }
                        SessionCommand::SetLogger(next_logger) => {
                            if let Some(prev) = logger.take() {
                                let _ = prev.close();
                            }
                            logger = next_logger;
                        }
                        SessionCommand::Shutdown => {
                            running.store(false, Ordering::SeqCst);
                        }
                    }
                }
                if !running.load(Ordering::Acquire) {
                    break;
                }
                // Generation isolation: ignore stale data from old port!
                if ev.key != current_key {
                    continue;
                }
                match ev.event {
                    BackendEvent::Data(chunk) => {
                        if let Some(tx) = &monitor
                            && tx.try_send(chunk.data.clone()).is_ok()
                        {
                            wake();
                        }
                        if let Ok(mut m) = metrics.lock() {
                            m.rx_bytes += chunk.data.len() as u64;
                        }
                        let ready_frames = assembler.push(chunk.mono_us, &chunk.data);
                        for f in ready_frames {
                            handle_assembled_frame(
                                current_key,
                                epoch + Duration::from_micros(f.first_mono_us),
                                Bytes::from(f.bytes),
                                &mut seq,
                                &mut rules,
                                &mut pending_replies,
                                logger.as_ref(),
                                &ui_notice_tx,
                                &metrics,
                            );
                            wake();
                        }
                    }
                    BackendEvent::WriteCompleted { bytes, .. } => {
                        if let Ok(mut m) = metrics.lock() {
                            m.write_completions += 1;
                            m.tx_bytes += bytes as u64;
                        }
                        wake();
                    }
                    BackendEvent::WriteFailed {
                        written, reason, ..
                    } => {
                        if let Ok(mut m) = metrics.lock() {
                            m.write_failures += 1;
                            m.tx_bytes += written as u64;
                            m.last_error = Some(reason);
                        }
                        wake();
                    }
                    BackendEvent::Disconnected { reason } => {
                        if let Some(frame) = assembler.poll_flush(u64::MAX) {
                            handle_assembled_frame(
                                current_key,
                                epoch + Duration::from_micros(frame.first_mono_us),
                                Bytes::from(frame.bytes),
                                &mut seq,
                                &mut rules,
                                &mut pending_replies,
                                logger.as_ref(),
                                &ui_notice_tx,
                                &metrics,
                            );
                        }
                        if let Ok(mut m) = metrics.lock() {
                            m.last_error = Some(reason);
                        }
                        wake();
                        break;
                    }
                    BackendEvent::Warning(w) => {
                        if let Ok(mut m) = metrics.lock() {
                            m.last_error = Some(w);
                        }
                        wake();
                    }
                }
            }
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
        }

        // 3. Poll silent-after-last-packet timeout framing
        let now_us = epoch.elapsed().as_micros() as u64;
        if let Some(frame) = assembler.poll_flush(now_us) {
            handle_assembled_frame(
                current_key,
                epoch + Duration::from_micros(frame.first_mono_us),
                Bytes::from(frame.bytes),
                &mut seq,
                &mut rules,
                &mut pending_replies,
                logger.as_ref(),
                &ui_notice_tx,
                &metrics,
            );
            wake();
        }

        // 4. Fire due delayed auto-replies ONLY if their generation still matches `current_key`
        let now = Instant::now();
        let mut remaining = VecDeque::with_capacity(pending_replies.len());
        while let Some(item) = pending_replies.pop_front() {
            if item.key != current_key {
                if let Ok(mut m) = metrics.lock() {
                    m.auto_replies_cancelled_by_switch += 1;
                }
                continue;
            }
            if now >= item.due {
                dispatch_write(
                    current_key,
                    &backend,
                    item.payload,
                    &format!("AUTO:{}", item.rule_name),
                    &mut seq,
                    logger.as_ref(),
                    &ui_notice_tx,
                    &metrics,
                );
            } else {
                remaining.push_back(item);
            }
        }
        pending_replies = remaining;
    }

    if let Some(active_logger) = logger.take() {
        let _ = active_logger.close();
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_assembled_frame(
    key: SessionKey,
    captured: Instant,
    frame_bytes: Bytes,
    seq: &mut u64,
    rules: &mut [AutoReplyRule],
    pending_replies: &mut VecDeque<PendingReply>,
    logger: Option<&SessionLogger>,
    ui_notice_tx: &Sender<SessionFrameNotice>,
    metrics: &Mutex<SessionMetrics>,
) {
    *seq += 1;
    let cur_seq = *seq;
    if let Ok(mut m) = metrics.lock() {
        m.frames_assembled += 1;
    }

    // Log BEFORE UI truncation/display!
    if let Some(log) = logger {
        let line = format!("#{cur_seq} RX [{}B] {}\n", frame_bytes.len(), format_hex(&frame_bytes));
        log.enqueue(Bytes::from(line));
    }

    // Evaluate auto-reply rules in background regardless of UI visibility
    for rule in rules.iter_mut() {
        if rule.matches(&frame_bytes) {
            if let Ok(mut m) = metrics.lock() {
                m.auto_replies_triggered += 1;
            }
            pending_replies.push_back(PendingReply {
                due: Instant::now() + Duration::from_millis(u64::from(rule.delay_ms)),
                key,
                rule_name: rule.name.clone(),
                payload: Bytes::copy_from_slice(&rule.reply_bytes),
            });
            if rule.once {
                rule.enabled = false;
            }
            break;
        }
    }

    // Best-effort non-blocking UI notice (display budget never blocks background framing/logging)
    if ui_notice_tx
        .try_send(SessionFrameNotice {
            captured,
            key,
            seq: cur_seq,
            is_tx: false,
            bytes: frame_bytes,
            label: "RX".into(),
        })
        .is_err()
        && let Ok(mut m) = metrics.lock()
    {
        m.display_dropped_notices += 1;
    }
}

#[allow(clippy::too_many_arguments)]
fn dispatch_write(
    key: SessionKey,
    backend: &Arc<dyn BusBackend>,
    data: Bytes,
    label: &str,
    seq: &mut u64,
    logger: Option<&SessionLogger>,
    ui_notice_tx: &Sender<SessionFrameNotice>,
    metrics: &Mutex<SessionMetrics>,
) {
    match backend.try_write(key, data.clone()) {
        Ok(_req_id) => {
            *seq += 1;
            let cur_seq = *seq;
            if let Some(log) = logger {
                let line = format!("#{cur_seq} {label} [{}B] {}\n", data.len(), format_hex(&data));
                log.enqueue(Bytes::from(line));
            }
            let _ = ui_notice_tx.try_send(SessionFrameNotice {
                captured: Instant::now(),
                key,
                seq: cur_seq,
                is_tx: true,
                bytes: data,
                label: label.to_string(),
            });
        }
        Err(err) => {
            if let Ok(mut m) = metrics.lock() {
                m.write_failures += 1;
                m.last_error = Some(err.to_string());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TimedChunk;
    use std::time::SystemTime;

    struct MockBackend {
        tag: &'static str,
        writes: Arc<Mutex<Vec<(SessionKey, Vec<u8>)>>>,
        fail_writes: bool,
        events_tx: Sender<SessionEvent>,
    }

    impl BusBackend for MockBackend {
        fn name(&self) -> &'static str {
            self.tag
        }
        fn is_open(&self) -> bool {
            true
        }
        fn try_write(&self, key: SessionKey, data: Bytes) -> Result<u64, crate::BackendError> {
            if self.fail_writes {
                let _ = self.events_tx.send(SessionEvent {
                    key,
                    event: BackendEvent::WriteFailed {
                        request_id: 1,
                        written: 0,
                        reason: "injected write failure".into(),
                    },
                });
                return Err(crate::BackendError::Io("injected write failure".into()));
            }
            self.writes
                .lock()
                .unwrap()
                .push((key, data.to_vec()));
            let _ = self.events_tx.send(SessionEvent {
                key,
                event: BackendEvent::WriteCompleted {
                    request_id: 1,
                    bytes: data.len(),
                },
            });
            Ok(1)
        }
        fn close(&self) {}
    }

    #[test]
    fn disconnect_flushes_last_chunk_before_display_channel_closes() {
        let (ev_tx, ev_rx) = bounded(4);
        let (ui_tx, ui_rx) = bounded(1);
        let key = SessionKey {
            id: 3,
            generation: 7,
        };
        let backend = Arc::new(MockBackend {
            tag: "Device3",
            writes: Arc::new(Mutex::new(vec![])),
            fail_writes: false,
            events_tx: ev_tx.clone(),
        });
        let session = BackgroundSession::spawn(key, backend, ev_rx, ui_tx, 5000);
        let epoch = crate::capture_epoch();
        let mono_us = epoch.elapsed().as_micros() as u64;
        let data = Bytes::from_static(b"last");
        ev_tx
            .send(SessionEvent {
                key,
                event: BackendEvent::Data(TimedChunk {
                    wall_time: SystemTime::now(),
                    mono_us,
                    data: data.clone(),
                }),
            })
            .unwrap();
        ev_tx
            .send(SessionEvent {
                key,
                event: BackendEvent::Disconnected {
                    reason: "EOF".into(),
                },
            })
            .unwrap();
        let last = ui_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(last.key, key);
        assert_eq!(last.captured, epoch + Duration::from_micros(mono_us));
        assert_eq!(last.bytes, data);
        assert!(matches!(
            ui_rx.recv_timeout(Duration::from_secs(2)),
            Err(crossbeam_channel::RecvTimeoutError::Disconnected)
        ));
        assert_eq!(session.shutdown().last_error.as_deref(), Some("EOF"));
    }

    #[test]
    fn silent_after_last_packet_frames_replies_and_logs_without_ui() {
        let dir = tempfile::tempdir().unwrap();
        let log_path = dir.path().join("session.log");
        let (ev_tx, ev_rx) = bounded(64);
        let (ui_tx, _ui_rx) = bounded(64);
        let writes = Arc::new(Mutex::new(Vec::new()));

        let key = SessionKey {
            id: 1,
            generation: 1,
        };
        let backend = Arc::new(MockBackend {
            tag: "PortA",
            writes: Arc::clone(&writes),
            fail_writes: false,
            events_tx: ev_tx.clone(),
        });

        let session = BackgroundSession::spawn(key, backend, ev_rx, ui_tx, 25);
        let logger = SessionLogger::open(&log_path, false, SessionLoggerConfig::default()).unwrap();
        session.send_command(SessionCommand::SetLogger(Some(logger)));
        session.send_command(SessionCommand::SetAutoReplies(vec![
            AutoReplyRule::from_hex("ping", "AA 55", "BB 66", 15, false).unwrap(),
        ]));

        // Inject last packet and then stay completely silent (no UI polling either!)
        ev_tx
            .send(SessionEvent {
                key,
                event: BackendEvent::Data(TimedChunk {
                    wall_time: SystemTime::now(),
                    mono_us: 1_000,
                    data: Bytes::from_static(&[0xAA, 0x55, 0x01]),
                }),
            })
            .unwrap();

        thread::sleep(Duration::from_millis(120));
        let metrics = session.shutdown();

        assert_eq!(metrics.frames_assembled, 1);
        assert_eq!(metrics.auto_replies_triggered, 1);
        let sent = writes.lock().unwrap();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].1, vec![0xBB, 0x66]);

        let log_text = std::fs::read_to_string(&log_path).unwrap();
        assert!(log_text.contains("RX [3B] AA 55 01"));
        assert!(log_text.contains("AUTO:ping [2B] BB 66"));
    }

    #[test]
    fn queued_delayed_reply_on_port_a_never_leaks_to_port_b_after_switch() {
        let (ev_tx, ev_rx) = bounded(64);
        let (ui_tx, _ui_rx) = bounded(64);
        let writes_a = Arc::new(Mutex::new(Vec::new()));
        let writes_b = Arc::new(Mutex::new(Vec::new()));

        let key_a = SessionKey {
            id: 1,
            generation: 1,
        };
        let key_b = SessionKey {
            id: 1,
            generation: 2,
        };

        let backend_a = Arc::new(MockBackend {
            tag: "PortA",
            writes: Arc::clone(&writes_a),
            fail_writes: false,
            events_tx: ev_tx.clone(),
        });
        let backend_b = Arc::new(MockBackend {
            tag: "PortB",
            writes: Arc::clone(&writes_b),
            fail_writes: false,
            events_tx: ev_tx.clone(),
        });

        let session = BackgroundSession::spawn(key_a, backend_a, ev_rx, ui_tx, 10);
        // Queue a 150ms delayed reply on Port A
        session.send_command(SessionCommand::SetAutoReplies(vec![
            AutoReplyRule::from_hex("delayed", "AA 55", "DE AD BE EF", 150, false).unwrap(),
        ]));

        ev_tx
            .send(SessionEvent {
                key: key_a,
                event: BackendEvent::Data(TimedChunk {
                    wall_time: SystemTime::now(),
                    mono_us: 1_000,
                    data: Bytes::from_static(&[0xAA, 0x55]),
                }),
            })
            .unwrap();

        // Wait for frame to assemble (10ms timeout) and schedule the 150ms delayed reply
        thread::sleep(Duration::from_millis(45));

        // Switch to Port B BEFORE the 150ms reply fires
        session.send_command(SessionCommand::SwitchBackend {
            new_key: key_b,
            backend: backend_b,
        });

        // Wait well past the original 150ms deadline
        thread::sleep(Duration::from_millis(220));
        let metrics = session.shutdown();

        assert!(
            writes_a.lock().unwrap().is_empty(),
            "Port A delayed reply should not have fired before switch"
        );
        assert!(
            writes_b.lock().unwrap().is_empty(),
            "CRITICAL: Port A's queued delayed reply MUST NEVER leak to Port B!"
        );
        assert!(metrics.auto_replies_cancelled_by_switch >= 1);
    }

    #[test]
    fn write_failure_is_explicitly_reported_in_metrics() {
        let (ev_tx, ev_rx) = bounded(64);
        let (ui_tx, _ui_rx) = bounded(64);
        let key = SessionKey {
            id: 1,
            generation: 1,
        };
        let backend = Arc::new(MockBackend {
            tag: "FaultyPort",
            writes: Arc::new(Mutex::new(Vec::new())),
            fail_writes: true,
            events_tx: ev_tx,
        });
        let session = BackgroundSession::spawn(key, backend, ev_rx, ui_tx, 20);
        session.send_command(SessionCommand::SendManual {
            data: Bytes::from_static(b"AT\r\n"),
            label: "TX".into(),
        });
        thread::sleep(Duration::from_millis(40));
        let metrics = session.shutdown();
        assert!(metrics.write_failures >= 1);
        assert!(metrics.last_error.is_some());
    }
}
