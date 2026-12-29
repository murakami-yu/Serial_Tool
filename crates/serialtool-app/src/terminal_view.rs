//! View 2: v1.8.5-faithful Multi-Session VT Terminal (`TerminalView`) + all 4 modals:
//! - Pinned main-connection passthrough tab (`TerminalFrameBreakTracker`)
//! - Dynamic `+ 本地 Shell (ConPTY)` / `+ SSH` / `+ Telnet` / `+ J-Link RTT` tabs
//! - Saved session favorites (`terminal_sessions.json`), per-tab UTF-8/GB18030, timestamp injection,
//!   scrollback search, export scrollback, per-session continuous `TerminalSessionLogger`,
//!   inline disconnected reconnect banner, multi-line paste confirmation dialog
//! - `alacritty_terminal 0.26` renderer with exact v1.8.5 color semantics (alpha-preserving `TermText`,
//!   ANSI 37/97 harmonization, semantic ANSI preserved, `#000000` inverse safe), mouse selection
//!   (drag / word / line), `Ctrl+wheel` zoom, `egui 0.38` `ImeEvent` + bottom fallback IME bar
//! - Real M1 backend modals: `SshConnectDialog`, `TelnetConnectDialog`, `RttConnectDialog`
//!   (async USB probe scan + `rtt_last.json` auto-fill), and `HostKeyConfirmModal` (TOFU oneshot).

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use alacritty_terminal::event::{Event as TermEvent, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::term::Config as TermConfig;
use alacritty_terminal::term::cell::Flags as CellFlags;
use alacritty_terminal::vte::ansi::{self, Color as AnsiColor, NamedColor};
use bytes::Bytes;
use chrono::Local;
use crossbeam_channel::{Receiver, bounded};
use egui::{
    Align, Align2, Color32, Context, CornerRadius, Event, FontFamily, FontId, Id, ImeEvent, Key,
    Layout, Margin, Modifiers, Order, Panel, Pos2, Rect, RichText, Sense, Stroke, Ui,
    output::IMEOutput, vec2,
};
use serialtool_backends::{
    BackendError, BackendEvent, BusBackend, ConPtyBackend, ConPtyConfig, ConnectCancelToken,
    HostKeyDecision, KnownHostsStore, RttBackend, RttConfig, RttProbeScanResult, SessionEvent,
    SessionKey, SessionLoggerConfig, SshBackend, SshConfig, SshHostKeyChallenge, TelnetBackend,
    TelnetConfig, TerminalResizeExt, TerminalSessionLogger,
};
use serialtool_core::config::{RttLastUsedDto, SavedSessionDto};
use serialtool_core::framing::TerminalFrameBreakTracker;
use serialtool_core::text_decode::{StreamTextDecoder, TextEncodingMode};
use serialtool_platform::windows::conpty::preferred_shell_command;
use serialtool_ui::{
    ARGBColor, ButtonKind, IconId, Palette52, PerformanceProfile, TERMINAL_FONT_FAMILY,
    borderless_icon_btn, derive_ansi_bright_white, icon_text_button, idx, paint_icon,
    paint_icon_stroke, pick_high_contrast_badge_colors, primary_button, rounded_checkbox,
    status_dot, styled_combo, subtle_button,
};

mod preedit;
#[cfg(test)]
pub(crate) mod tests;

const MAX_INBOX_BYTES: usize = 4 * 1024 * 1024;
const RESIZE_DELAY: Duration = Duration::from_millis(80);
const MAX_PUMP_BYTES_PER_FRAME: usize = 64 * 1024;
const MONITOR_HISTORY_BYTES: usize = 64 * 1024;

static NEXT_TERM_SESSION_ID: AtomicU64 = AtomicU64::new(100);

#[derive(Clone, Copy)]
struct TermDims {
    cols: usize,
    lines: usize,
}

impl Dimensions for TermDims {
    fn total_lines(&self) -> usize {
        self.lines
    }
    fn screen_lines(&self) -> usize {
        self.lines
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

#[derive(Clone, Default)]
struct DummyListener;

impl EventListener for DummyListener {
    fn send_event(&self, _event: TermEvent) {}
}

/// Exact v1.8.5 terminal cell color resolver matching `AppearanceFullCustomizationTests`:
/// - Default foreground, ANSI White (37) and BrightWhite (97) harmonize with `term_fg` (preserving alpha)
/// - Semantic ANSI colors (Red 31, Green 32, Yellow 33, Blue 34, etc.) stay vivid & untouched
/// - ANSI BrightBlack (90) follows `term_muted` (preserving alpha)
/// - TrueColor pure black `#000000` and inverse cells NEVER mis-fallback to white-on-white!
#[must_use]
pub fn resolve_terminal_cell_colors(
    fg_ansi: AnsiColor,
    bg_ansi: AnsiColor,
    inverse: bool,
    term_fg: ARGBColor,
    term_bg: ARGBColor,
    term_muted: ARGBColor,
) -> (ARGBColor, ARGBColor) {
    let mut fg = map_ansi_color(fg_ansi, term_fg, term_bg, term_muted, true);
    let mut bg = map_ansi_color(bg_ansi, term_fg, term_bg, term_muted, false);
    if inverse {
        std::mem::swap(&mut fg, &mut bg);
    }
    (fg, bg)
}

fn map_ansi_color(
    color: AnsiColor,
    term_fg: ARGBColor,
    term_bg: ARGBColor,
    term_muted: ARGBColor,
    is_fg: bool,
) -> ARGBColor {
    match color {
        AnsiColor::Spec(rgb) => ARGBColor::rgb(rgb.r, rgb.g, rgb.b),
        AnsiColor::Named(named) => match named {
            NamedColor::Foreground | NamedColor::BrightForeground | NamedColor::DimForeground => {
                term_fg
            }
            NamedColor::Background => term_bg,
            NamedColor::White | NamedColor::DimWhite if is_fg => term_fg,
            NamedColor::BrightWhite if is_fg => derive_ansi_bright_white(term_fg, term_bg),
            NamedColor::BrightBlack if is_fg => term_muted,
            NamedColor::White => ARGBColor::rgb(0xD6, 0xD9, 0xE0),
            NamedColor::BrightWhite => ARGBColor::rgb(0xFF, 0xFF, 0xFF),
            NamedColor::DimWhite => ARGBColor::rgb(0xA0, 0xA4, 0xAC),
            NamedColor::Black => ARGBColor::rgb(0x0C, 0x0C, 0x0C),
            NamedColor::BrightBlack | NamedColor::DimBlack => ARGBColor::rgb(0x76, 0x76, 0x76),
            // Exact Windows Terminal Campbell semantic ANSI colors matching TerminalView.cs
            NamedColor::Red | NamedColor::DimRed => ARGBColor::rgb(0xC5, 0x0F, 0x1F),
            NamedColor::BrightRed => ARGBColor::rgb(0xE7, 0x48, 0x56),
            NamedColor::Green | NamedColor::DimGreen => ARGBColor::rgb(0x13, 0xA1, 0x0E),
            NamedColor::BrightGreen => ARGBColor::rgb(0x16, 0xC6, 0x0C),
            NamedColor::Yellow | NamedColor::DimYellow => ARGBColor::rgb(0xC1, 0x9C, 0x00),
            NamedColor::BrightYellow => ARGBColor::rgb(0xF9, 0xF1, 0xA5),
            NamedColor::Blue | NamedColor::DimBlue => ARGBColor::rgb(0x00, 0x37, 0xDA),
            NamedColor::BrightBlue => ARGBColor::rgb(0x3B, 0x78, 0xFF),
            NamedColor::Magenta | NamedColor::DimMagenta => ARGBColor::rgb(0x88, 0x17, 0x98),
            NamedColor::BrightMagenta => ARGBColor::rgb(0xB4, 0x00, 0x9E),
            NamedColor::Cyan | NamedColor::DimCyan => ARGBColor::rgb(0x3A, 0x96, 0xDD),
            NamedColor::BrightCyan => ARGBColor::rgb(0x61, 0xD6, 0xD6),
            NamedColor::Cursor => term_fg,
        },
        AnsiColor::Indexed(idx) => {
            if is_fg && idx == 7 {
                return term_fg;
            }
            if is_fg && idx == 15 {
                return derive_ansi_bright_white(term_fg, term_bg);
            }
            if is_fg && idx == 8 {
                return term_muted;
            }
            xterm_256_argb(idx)
        }
    }
}

fn xterm_256_argb(idx: u8) -> ARGBColor {
    match idx {
        0 => ARGBColor::rgb(0x0C, 0x0C, 0x0C),
        1 => ARGBColor::rgb(0xC5, 0x0F, 0x1F),
        2 => ARGBColor::rgb(0x13, 0xA1, 0x0E),
        3 => ARGBColor::rgb(0xC1, 0x9C, 0x00),
        4 => ARGBColor::rgb(0x00, 0x37, 0xDA),
        5 => ARGBColor::rgb(0x88, 0x17, 0x98),
        6 => ARGBColor::rgb(0x3A, 0x96, 0xDD),
        7 => ARGBColor::rgb(0xCC, 0xCC, 0xCC),
        8 => ARGBColor::rgb(0x76, 0x76, 0x76),
        9 => ARGBColor::rgb(0xE7, 0x48, 0x56),
        10 => ARGBColor::rgb(0x16, 0xC6, 0x0C),
        11 => ARGBColor::rgb(0xF9, 0xF1, 0xA5),
        12 => ARGBColor::rgb(0x3B, 0x78, 0xFF),
        13 => ARGBColor::rgb(0xB4, 0x00, 0x9E),
        14 => ARGBColor::rgb(0x61, 0xD6, 0xD6),
        15 => ARGBColor::rgb(0xF2, 0xF2, 0xF2),
        16..=231 => {
            let n = idx - 16;
            let r = n / 36;
            let g = (n % 36) / 6;
            let b = n % 6;
            let cv = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
            ARGBColor::rgb(cv(r), cv(g), cv(b))
        }
        232..=255 => {
            let gray = 8 + (idx - 232) * 10;
            ARGBColor::rgb(gray, gray, gray)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalTabKind {
    MainMonitor,
    LocalShell,
    Ssh,
    Telnet,
    Rtt,
}

impl TerminalTabKind {
    #[must_use]
    pub const fn badge_text(self) -> &'static str {
        match self {
            Self::MainMonitor => "MAIN",
            Self::LocalShell => "PS",
            Self::Ssh => "SSH",
            Self::Telnet => "TELNET",
            Self::Rtt => "RTT",
        }
    }

    #[must_use]
    pub fn badge_base_color(self, palette: &Palette52) -> ARGBColor {
        match self {
            Self::MainMonitor => palette.get(idx::ACCENT),
            Self::LocalShell => palette.get(idx::ACCENT),
            Self::Ssh => palette.get(idx::CMD),
            Self::Telnet => palette.get(idx::WARN),
            Self::Rtt => palette.get(idx::AUTO),
        }
    }
}

enum SessionBackendHandle {
    None,
    ConPty(Arc<ConPtyBackend>),
    Ssh(Arc<SshBackend>),
    Telnet(Arc<TelnetBackend>),
    Rtt(Arc<RttBackend>),
}

impl SessionBackendHandle {
    fn try_write(&self, key: SessionKey, data: Bytes) {
        match self {
            Self::None => {}
            Self::ConPty(b) => {
                let _ = b.try_write(key, data);
            }
            Self::Ssh(b) => {
                let _ = b.try_write(key, data);
            }
            Self::Telnet(b) => {
                let _ = b.try_write(key, data);
            }
            Self::Rtt(b) => {
                let _ = b.try_write(key, data);
            }
        }
    }

    fn resize(&self, cols: u16, rows: u16) {
        match self {
            Self::ConPty(b) => b.resize(cols, rows),
            Self::Ssh(b) => b.resize(cols, rows),
            Self::None | Self::Telnet(_) | Self::Rtt(_) => {}
        }
    }

    fn close(&self) {
        match self {
            Self::None => {}
            Self::ConPty(b) => b.close(),
            Self::Ssh(b) => b.close(),
            Self::Telnet(b) => b.close(),
            Self::Rtt(b) => b.close(),
        }
    }
}

#[derive(Debug, Clone)]
pub enum ReconnectSpec {
    LocalShell(String),
    Ssh(SshConfig),
    Telnet(TelnetConfig),
    Rtt(RttConfig),
}

struct TabConnectOutcome {
    key: SessionKey,
    result: Result<(SessionBackendHandle, Receiver<SessionEvent>), BackendError>,
}

struct TerminalEngine {
    term: alacritty_terminal::Term<DummyListener>,
    parser: ansi::Processor,
}


/// One terminal session tab backed by `alacritty_terminal 0.26` + real M1 backend + optional live logger.
pub struct TerminalSessionTab {
    pub id: u64,
    pub kind: TerminalTabKind,
    pub title: String,
    pub is_pinned: bool,
    pub session_key: SessionKey,
    pub is_connected: bool,
    pub is_connecting: bool,
    pub connecting_since: Option<Instant>,
    pub is_pending_start: bool,
    pub disconnect_reason: Option<String>,
    pub reconnect_spec: Option<ReconnectSpec>,

    // Terminal engine & encoding
    engine: Option<Box<TerminalEngine>>,
    defer_monitor: bool,
    deferred: VecDeque<u8>,
    display_gap: bool,
    pub cols: u16,
    pub rows: u16,
    pub scrollback_limit: usize,
    pub font_size: f32,
    pub use_gb18030: bool,
    pub inject_timestamp: bool,
    text_decoder: StreamTextDecoder,
    frame_break_tracker: TerminalFrameBreakTracker,
    at_line_start: bool,

    // Bounded display queue (4 MiB cap / 64 KiB per frame)
    inbox: VecDeque<Bytes>,
    inbox_bytes: usize,
    pub total_rx_bytes: u64,
    pub dropped_display_bytes: u64,

    // Per-session live logger (`TerminalSessionLogger`)
    pub live_logger: Option<TerminalSessionLogger>,
    pub live_log_path: Option<PathBuf>,

    // Mouse selection (visual row, col)
    sel_start: Option<(usize, usize)>,
    sel_end: Option<(usize, usize)>,

    // IME state (frozen anchor during active preedit)
    preedit: Option<preedit::Preedit>,
    pub use_fallback_input_bar: bool,
    pub fallback_input_buf: String,
    focus_requested: bool,

    // Resize debounce (80ms)
    pending_resize: Option<(u16, u16, Instant)>,

    // Backend transport
    backend: SessionBackendHandle,
    // The Debug session owns this SSH connection and its event receiver.
    // Its pinned tab gets a copy of the unframed PTY stream.
    main_ssh_rx: Option<Receiver<Bytes>>,
    event_rx: Option<Receiver<SessionEvent>>,
    connect_cancel: Option<ConnectCancelToken>,
    connect_rx: Option<Receiver<TabConnectOutcome>>,
}

impl TerminalSessionTab {
    #[must_use]
    pub fn new_main_monitor(scrollback: usize) -> Self {
        Self::new_base(
            1,
            TerminalTabKind::MainMonitor,
            "主连接 (未连接)".to_owned(),
            true,
            scrollback,
        )
    }

    fn new_base(
        id: u64,
        kind: TerminalTabKind,
        title: String,
        is_pinned: bool,
        scrollback: usize,
    ) -> Self {
        let cols = 100u16;
        let rows = 28u16;
        Self {
            id,
            kind,
            title,
            is_pinned,
            session_key: SessionKey { id, generation: 1 },
            is_connected: is_pinned,
            is_connecting: false,
            connecting_since: None,
            is_pending_start: false,
            disconnect_reason: None,
            reconnect_spec: None,
            engine: None,
            defer_monitor: is_pinned,
            deferred: VecDeque::new(),
            display_gap: false,
            cols,
            rows,
            scrollback_limit: scrollback,
            font_size: 14.0,
            use_gb18030: false,
            inject_timestamp: false,
            text_decoder: StreamTextDecoder::new(),
            frame_break_tracker: TerminalFrameBreakTracker::default(),
            at_line_start: true,
            inbox: VecDeque::new(),
            inbox_bytes: 0,
            total_rx_bytes: 0,
            dropped_display_bytes: 0,
            live_logger: None,
            live_log_path: None,
            sel_start: None,
            sel_end: None,
            preedit: None,
            use_fallback_input_bar: false,
            fallback_input_buf: String::new(),
            focus_requested: false,
            pending_resize: None,
            backend: SessionBackendHandle::None,
            main_ssh_rx: None,
            event_rx: None,
            connect_cancel: None,
            connect_rx: None,
        }
    }

    fn engine(&mut self) -> &mut TerminalEngine {
        self.engine.get_or_insert_with(|| {
            let cfg = TermConfig {
                scrolling_history: self.scrollback_limit,
                ..TermConfig::default()
            };
            let dims = TermDims {
                cols: self.cols as usize,
                lines: self.rows as usize,
            };
            Box::new(TerminalEngine {
                term: alacritty_terminal::Term::new(cfg, &dims, DummyListener),
                parser: ansi::Processor::new(),
            })
        })
    }

    pub fn engine_loaded(&self) -> bool {
        self.engine.is_some()
    }

    fn advance(&mut self, bytes: &[u8]) {
        let engine = self.engine();
        engine.parser.advance(&mut engine.term, bytes);
    }

    fn defer_bytes(&mut self, bytes: &[u8]) {
        let lost = (self.deferred.len() + bytes.len()).saturating_sub(MONITOR_HISTORY_BYTES);
        if lost > 0 {
            self.dropped_display_bytes += lost as u64;
            self.display_gap = true;
            self.deferred.drain(..lost.min(self.deferred.len()));
        }
        self.deferred.extend(&bytes[bytes.len().saturating_sub(MONITOR_HISTORY_BYTES)..]);
    }

    fn resume_monitor(&mut self) {
        self.defer_monitor = false;
        if self.display_gap {
            // A truncated escape sequence or partial multibyte character cannot span a gap.
            if let Some(engine) = self.engine.as_mut() {
                engine.parser = ansi::Processor::new();
            }
            self.text_decoder = StreamTextDecoder::new();
            self.at_line_start = true;
            self.display_gap = false;
        }
        if !self.deferred.is_empty() {
            let mut bytes = std::mem::take(&mut self.deferred);
            self.feed_to_vte(bytes.make_contiguous());
        }
    }

    pub fn attach_main_ssh(
        &mut self,
        key: SessionKey,
        ssh: &Arc<SshBackend>,
    ) -> crossbeam_channel::Sender<Bytes> {
        debug_assert!(self.is_pinned && self.id == key.id);
        let (tx, rx) = bounded(1024);
        self.main_ssh_rx = Some(rx);
        self.backend = SessionBackendHandle::Ssh(Arc::clone(ssh));
        self.session_key = key;
        self.pending_resize = Some((self.cols, self.rows, Instant::now()));
        tx
    }

    fn interactive(&self) -> bool {
        !self.is_pinned || self.main_ssh_rx.is_some()
    }

    fn drain_main_ssh(&mut self) {
        if let Some(rx) = self.main_ssh_rx.clone() {
            for chunk in rx.try_iter().take(rx.len()) {
                self.enqueue_bytes(chunk);
            }
        }
    }

    /// Called on the monitor belonging to each device, including parked slots.
    pub fn pump_monitor(&mut self, requested: bool) -> bool {
        self.drain_main_ssh();
        if requested || self.live_logger.is_some() || self.inject_timestamp {
            return self.pump();
        }
        self.defer_monitor = true;
        while let Some(chunk) = self.inbox.pop_front() {
            self.inbox_bytes -= chunk.len();
            self.defer_bytes(&chunk);
        }
        false
    }

    fn queue_monitor_bytes(&mut self, bytes: &[u8]) {
        if self.defer_monitor && self.live_logger.is_none() && !self.inject_timestamp {
            self.total_rx_bytes += bytes.len() as u64;
            self.defer_bytes(bytes);
        } else {
            self.enqueue_bytes(Bytes::copy_from_slice(bytes));
        }
    }

    pub fn sync_scrollback_limit(&mut self, limit: usize) {
        if self.scrollback_limit != limit {
            self.scrollback_limit = limit;
            // Rebuild config scrollback cleanly if needed on next clear; record limit immediately
        }
    }

    /// Feed raw bytes from the main connection into the pinned passthrough tab (`TerminalFrameBreakTracker`).
    pub fn feed_main_monitor_bytes(&mut self, data: &[u8]) {
        if data.is_empty() {
            return;
        }
        self.frame_break_tracker.on_raw_bytes_for_parser(data, true);
        self.queue_monitor_bytes(data);
    }

    /// Notify main monitor tab that a logical packet/timeout frame completed (inserts `\r\n` if needed).
    pub fn notify_main_frame_complete(&mut self, frame_raw: &[u8]) {
        if self.frame_break_tracker.on_frame_emitted(frame_raw, true) {
            self.queue_monitor_bytes(b"\r\n");
        }
    }

    pub fn enqueue_bytes(&mut self, data: Bytes) {
        if data.is_empty() {
            return;
        }
        // Live logger forks BEFORE display trimming/backpressure!
        if let Some(ref logger) = self.live_logger {
            logger.append_live_bytes(&data);
        }
        let len = data.len();
        self.total_rx_bytes += len as u64;
        while self.inbox_bytes.saturating_add(len) > MAX_INBOX_BYTES {
            let Some(old) = self.inbox.pop_front() else {
                break;
            };
            self.inbox_bytes = self.inbox_bytes.saturating_sub(old.len());
            self.dropped_display_bytes += old.len() as u64;
        }
        self.inbox_bytes += len;
        self.inbox.push_back(data);
    }

    /// Pump backend events & up to 64 KiB into `alacritty_terminal`. Returns `true` if UI needs repaint.
    pub fn pump(&mut self) -> bool {
        let mut dirty = !self.deferred.is_empty();
        if self.is_pinned {
            self.resume_monitor();
        }

        // Poll async background connect completion (SSH / Telnet / RTT)
        let connect_outcome = self
            .connect_rx
            .as_ref()
            .and_then(|rx| match rx.try_recv() {
                Ok(o) => Some(Ok(o)),
                Err(crossbeam_channel::TryRecvError::Empty) => None,
                Err(crossbeam_channel::TryRecvError::Disconnected) => Some(Err(())),
            });
        if let Some(res) = connect_outcome {
            self.connect_rx = None;
            self.connect_cancel = None;
            self.is_connecting = false;
            self.connecting_since = None;
            dirty = true;
            match res {
                Ok(outcome) if outcome.key == self.session_key => match outcome.result {
                    Ok((handle, ev_rx)) => {
                        self.backend = handle;
                        self.event_rx = Some(ev_rx);
                        self.is_connected = true;
                        self.focus_requested = true;
                        self.disconnect_reason = None;
                    }
                    Err(BackendError::Cancelled) => {
                        self.is_connected = false;
                        self.disconnect_reason = Some("已手动取消连接".into());
                    }
                    Err(err) => {
                        self.is_connected = false;
                        self.disconnect_reason = Some(err.to_string());
                    }
                },
                Ok(stale) => {
                    if let Ok((handle, _)) = stale.result {
                        std::thread::spawn(move || handle.close());
                    }
                }
                Err(()) => {
                    if !self.is_connected && self.disconnect_reason.is_none() {
                        self.disconnect_reason = Some("已手动取消连接".into());
                    }
                }
            }
        }

        // Flush debounced resize after 80ms
        // The first resize often happens while SSH is still negotiating its PTY.
        // Keep it until a real backend can receive the latest grid dimensions.
        if self.is_connected
            && let Some((c, r, since)) = self.pending_resize
            && since.elapsed() >= RESIZE_DELAY
        {
            self.backend.resize(c, r);
            self.pending_resize = None;
        }

        // Drain backend event channel
        let mut incoming = Vec::new();
        let mut disconnected: Option<String> = None;
        if let Some(ref rx) = self.event_rx {
            while let Ok(ev) = rx.try_recv() {
                if ev.key != self.session_key {
                    continue;
                }
                match ev.event {
                    BackendEvent::Data(chunk) => incoming.push(chunk.data),
                    BackendEvent::Disconnected { reason } => disconnected = Some(reason),
                    BackendEvent::Warning(w) => {
                        incoming.push(Bytes::from(format!("\r\n\x1b[33m[提示] {w}\x1b[0m\r\n")));
                    }
                    BackendEvent::WriteFailed { reason, .. } => {
                        incoming.push(Bytes::from(format!("\r\n\x1b[31m[写入失败] {reason}\x1b[0m\r\n")));
                    }
                    BackendEvent::WriteCompleted { .. } => {}
                }
            }
        }
        for chunk in incoming {
            self.enqueue_bytes(chunk);
            dirty = true;
        }
        if let Some(reason) = disconnected {
            self.is_connected = false;
            self.preedit = None;
            self.disconnect_reason = Some(reason);
            dirty = true;
        }

        // Pump up to 64 KiB per frame into VTE
        let mut consumed = 0usize;
        while consumed < MAX_PUMP_BYTES_PER_FRAME {
            let Some(chunk) = self.inbox.pop_front() else {
                break;
            };
            self.inbox_bytes = self.inbox_bytes.saturating_sub(chunk.len());
            consumed += chunk.len();
            self.feed_to_vte(&chunk);
            dirty = true;
        }

        dirty || !self.inbox.is_empty()
    }

    fn feed_to_vte(&mut self, chunk: &[u8]) {
        if !self.use_gb18030 && !self.inject_timestamp {
            self.advance(chunk);
            return;
        }
        let decoded = if self.use_gb18030 {
            self.text_decoder
                .decode(chunk, TextEncodingMode::Gbk, false)
        } else {
            self.text_decoder
                .decode(chunk, TextEncodingMode::Utf8, false)
        };
        if !self.inject_timestamp {
            self.advance(decoded.as_bytes());
            return;
        }
        let ts = Local::now().format("[%H:%M:%S%.3f] ").to_string();
        let mut out = String::with_capacity(decoded.len() + 32);
        for ch in decoded.chars() {
            if self.at_line_start && ch != '\r' && ch != '\n' {
                out.push_str("\x1b[90m");
                out.push_str(&ts);
                out.push_str("\x1b[0m");
                self.at_line_start = false;
            }
            out.push(ch);
            if ch == '\n' {
                self.at_line_start = true;
            }
        }
        self.advance(out.as_bytes());
    }

    pub fn write_user_bytes(&mut self, bytes: &[u8]) {
        if bytes.is_empty() || !self.interactive() || !self.is_connected {
            return;
        }
        if let Some(engine) = &mut self.engine {
            engine.term.scroll_display(Scroll::Bottom);
        }
        self.sel_start = None;
        self.sel_end = None;
        self.backend
            .try_write(self.session_key, Bytes::copy_from_slice(bytes));
    }

    #[allow(dead_code)]
    pub fn clear_screen(&mut self) {
        self.advance(b"\x1b[2J\x1b[H");
        self.sel_start = None;
        self.sel_end = None;
    }

    /// Extract visible + recent scrollback text cleanly for export or live-log initial snapshot.
    #[must_use]
    pub fn dump_scrollback_text(&self) -> String {
        let Some(engine) = self.engine.as_ref() else {
            return String::new();
        };
        let content = engine.term.renderable_content();
        let row_count = self.rows as usize;
        let display_offset = content.display_offset as i32;
        let mut lines: Vec<String> = vec![String::new(); row_count];
        for indexed in content.display_iter {
            let vr = indexed.point.line.0 + display_offset;
            if vr < 0 || (vr as usize) >= row_count {
                continue;
            }
            if indexed.cell.flags.contains(CellFlags::WIDE_CHAR_SPACER) {
                continue;
            }
            lines[vr as usize].push(indexed.cell.c);
        }
        let mut out = String::new();
        for l in lines {
            let trimmed = l.trim_end();
            if !trimmed.is_empty() {
                out.push_str(trimmed);
                out.push('\n');
            }
        }
        out
    }

    pub fn start_live_log(&mut self, path: PathBuf) -> std::io::Result<()> {
        if self.is_pinned {
            self.resume_monitor();
        }
        self.stop_live_log();
        let snapshot = self.dump_scrollback_text();
        let mode = if self.use_gb18030 {
            TextEncodingMode::Gbk
        } else {
            TextEncodingMode::Utf8
        };
        let logger = TerminalSessionLogger::start(
            &path,
            &snapshot,
            mode,
            SessionLoggerConfig::default(),
        )?;
        self.live_logger = Some(logger);
        self.live_log_path = Some(path);
        Ok(())
    }

    pub fn stop_live_log(&mut self) {
        if let Some(logger) = self.live_logger.take() {
            let _ = logger.close();
        }
    }

    pub fn set_gb18030(&mut self, gb: bool) {
        if self.use_gb18030 != gb {
            self.use_gb18030 = gb;
            if let Some(ref logger) = self.live_logger {
                logger.set_encoding_mode(if gb {
                    TextEncodingMode::Gbk
                } else {
                    TextEncodingMode::Utf8
                });
            }
        }
    }

    pub fn cancel_connecting(&mut self) -> bool {
        if !self.is_connecting && self.connect_cancel.is_none() {
            return false;
        }
        self.session_key.generation += 1;
        if let Some(cancel) = self.connect_cancel.take() {
            cancel.cancel();
        }
        self.connect_rx = None;
        self.is_connecting = false;
        self.connecting_since = None;
        self.is_connected = false;
        self.disconnect_reason = Some("已手动取消连接".into());
        self.enqueue_bytes(Bytes::from_static(
            b"\r\n\x1b[33m[\xe5\xb7\xb2\xe6\x89\x8b\xe5\x8a\xa8\xe5\x8f\x96\xe6\xb6\x88\xe8\xbf\x9e\xe6\x8e\xa5]\x1b[0m\r\n",
        ));
        true
    }

    pub fn close_backend(&mut self) {
        self.stop_live_log();
        self.session_key.generation += 1;
        if let Some(cancel) = self.connect_cancel.take() {
            cancel.cancel();
        }
        self.connect_rx = None;
        self.is_connecting = false;
        self.connecting_since = None;
        self.event_rx = None;
        if !self.is_pinned {
            self.backend.close();
        }
        self.main_ssh_rx = None;
        self.backend = SessionBackendHandle::None;
        self.preedit = None;
        self.focus_requested = false;
        self.pending_resize = None;
        self.is_connected = false;
    }

    fn selected_text(&self) -> Option<String> {
        let (a, b) = (self.sel_start?, self.sel_end?);
        if a == b {
            return None;
        }
        let (start, end) = if a <= b { (a, b) } else { (b, a) };
        let content = self.engine.as_ref()?.term.renderable_content();
        let display_offset = content.display_offset as i32;
        let row_count = self.rows as usize;
        let mut grid: Vec<Vec<char>> = vec![vec![' '; self.cols as usize]; row_count];
        for indexed in content.display_iter {
            let vr = indexed.point.line.0 + display_offset;
            let vc = indexed.point.column.0;
            if vr >= 0 && (vr as usize) < row_count && vc < self.cols as usize {
                grid[vr as usize][vc] = indexed.cell.c;
            }
        }
        let mut out = String::new();
        for r in start.0..=end.0.min(row_count.saturating_sub(1)) {
            let c0 = if r == start.0 { start.1 } else { 0 };
            let c1 = if r == end.0 {
                end.1.min(self.cols as usize)
            } else {
                self.cols as usize
            };
            if c0 < c1 {
                let s: String = grid[r][c0..c1].iter().collect();
                out.push_str(s.trim_end());
            }
            if r < end.0 {
                out.push('\n');
            }
        }
        if out.is_empty() { None } else { Some(out) }
    }
}

impl Drop for TerminalSessionTab {
    fn drop(&mut self) {
        self.close_backend();
    }
}

// ---------- 4 Modal Dialog States ----------

#[derive(Debug, Clone)]
pub struct SshDialogState {
    pub open: bool,
    pub host: String,
    pub port: String,
    pub user: String,
    pub auth_index: usize,
    pub password: String,
    pub key_path: String,
    pub key_passphrase: String,
    pub save_favorite: bool,
    pub favorite_name: String,
    pub error: Option<String>,
}

impl Default for SshDialogState {
    fn default() -> Self {
        Self {
            open: false,
            host: "192.168.1.100".into(),
            port: "22".into(),
            user: "root".into(),
            auth_index: 0,
            password: String::new(),
            key_path: String::new(),
            key_passphrase: String::new(),
            save_favorite: false,
            favorite_name: String::new(),
            error: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct TelnetDialogState {
    pub open: bool,
    pub host: String,
    pub port: String,
    pub save_favorite: bool,
    pub favorite_name: String,
    pub error: Option<String>,
}

impl Default for TelnetDialogState {
    fn default() -> Self {
        Self {
            open: false,
            host: "192.168.1.100".into(),
            port: "23".into(),
            save_favorite: false,
            favorite_name: String::new(),
            error: None,
        }
    }
}

pub struct RttDialogState {
    pub open: bool,
    pub device: String,
    pub speed_khz: i32,
    pub iface_idx: usize, // 0 = SWD, 1 = JTAG
    pub channel: i32,
    pub reset_target: bool,
    pub selected_sn: String,
    pub scan_in_flight: bool,
    pub scan_result: Option<RttProbeScanResult>,
    scan_rx: Option<Receiver<RttProbeScanResult>>,
    pub save_favorite: bool,
    pub favorite_name: String,
    pub error: Option<String>,
}

impl Default for RttDialogState {
    fn default() -> Self {
        Self {
            open: false,
            device: "STM32F407VG".into(),
            speed_khz: 4000,
            iface_idx: 0,
            channel: 0,
            reset_target: true,
            selected_sn: String::new(),
            scan_in_flight: false,
            scan_result: None,
            scan_rx: None,
            save_favorite: false,
            favorite_name: String::new(),
            error: None,
        }
    }
}

impl RttDialogState {
    pub fn apply_last_used(&mut self, last: &RttLastUsedDto) {
        if !last.device.is_empty() {
            self.device = last.device.clone();
        }
        self.speed_khz = last.speed_khz.clamp(1, 50_000);
        self.iface_idx = (last.iface as usize).min(1);
        self.channel = last.channel.clamp(0, 15);
        self.reset_target = last.reset;
        if !last.sn.is_empty() {
            self.selected_sn = last.sn.clone();
        }
    }

    pub fn trigger_async_scan(&mut self, ctx: &Context) {
        if self.scan_in_flight {
            return;
        }
        self.scan_in_flight = true;
        let (tx, rx) = bounded::<RttProbeScanResult>(1);
        self.scan_rx = Some(rx);
        let wake = ctx.clone();
        std::thread::Builder::new()
            .name("RttProbeScan".into())
            .spawn(move || {
                let (dummy_tx, _dummy_rx) = bounded::<SessionEvent>(1);
                let res = RttBackend::new(dummy_tx).scan_detailed();
                let _ = tx.send(res);
                wake.request_repaint();
            })
            .ok();
    }

    pub fn poll_scan(&mut self) {
        if let Some(ref rx) = self.scan_rx
            && let Ok(res) = rx.try_recv()
        {
            if self.selected_sn.is_empty()
                && let Some(first) = res.probes.first()
            {
                self.selected_sn = first.serial_number.to_string();
            }
            self.scan_result = Some(res);
            self.scan_in_flight = false;
            self.scan_rx = None;
        }
    }
}

/// Complete View 2 (`TerminalView`) state.
pub struct TerminalWorkspaceState {
    pub tabs: Vec<TerminalSessionTab>,
    pub active_tab_idx: usize,
    pub saved_sessions: Vec<SavedSessionDto>,
    pub selected_saved_idx: Option<usize>,
    pub save_popup_open: bool,
    pub save_name_buf: String,
    pub new_menu_open: bool,
    pub search_open: bool,
    pub search_query: String,
    pub search_match_count: usize,
    pub pending_multiline_paste: Option<String>,
    pub ssh_dialog: SshDialogState,
    pub telnet_dialog: TelnetDialogState,
    pub rtt_dialog: RttDialogState,
    pub pending_host_key: Option<SshHostKeyChallenge>,
    pub host_key_rx: Receiver<SshHostKeyChallenge>,
    pub host_key_tx: crossbeam_channel::Sender<SshHostKeyChallenge>,
    known_hosts_path: PathBuf,
    known_hosts: OnceLock<KnownHostsStore>,
    pub rtt_last: RttLastUsedDto,
    pub status_toast: Option<String>,
    auto_started_shell: bool,
}

impl TerminalWorkspaceState {
    pub fn active_ssh_connected(&self) -> bool {
        self.tabs.get(self.active_tab_idx).is_some_and(|tab| {
            tab.is_connected && (tab.kind == TerminalTabKind::Ssh || tab.main_ssh_rx.is_some())
        })
    }

    pub fn cancel_preedit(&mut self) {
        if let Some(tab) = self.tabs.get_mut(self.active_tab_idx) {
            tab.preedit = None;
        }
    }

    fn input_blocked(&self) -> bool {
        self.ssh_dialog.open
            || self.telnet_dialog.open
            || self.rtt_dialog.open
            || self.pending_host_key.is_some()
            || self.pending_multiline_paste.is_some()
            || self.new_menu_open
            || self.save_popup_open
    }

    #[must_use]
    pub fn new(
        scrollback: usize,
        known_hosts_path: PathBuf,
        _logs_dir: PathBuf,
        saved_sessions: Vec<SavedSessionDto>,
        rtt_last: Option<RttLastUsedDto>,
    ) -> Self {
        let (host_key_tx, host_key_rx) = bounded::<SshHostKeyChallenge>(8);
        let mut rtt_dialog = RttDialogState::default();
        let last = rtt_last.unwrap_or_default();
        rtt_dialog.apply_last_used(&last);
        let selected_saved_idx = if saved_sessions.is_empty() {
            None
        } else {
            Some(0)
        };
        Self {
            tabs: vec![TerminalSessionTab::new_main_monitor(scrollback)],
            active_tab_idx: 0,
            saved_sessions,
            selected_saved_idx,
            save_popup_open: false,
            save_name_buf: String::new(),
            new_menu_open: false,
            search_open: false,
            search_query: String::new(),
            search_match_count: 0,
            pending_multiline_paste: None,
            ssh_dialog: SshDialogState::default(),
            telnet_dialog: TelnetDialogState::default(),
            rtt_dialog,
            pending_host_key: None,
            host_key_rx,
            host_key_tx,
            known_hosts_path,
            known_hosts: OnceLock::new(),
            rtt_last: last,
            status_toast: None,
            auto_started_shell: false,
        }
    }

    pub fn known_hosts(&self) -> KnownHostsStore {
        self.known_hosts
            .get_or_init(|| KnownHostsStore::open(&self.known_hosts_path))
            .clone()
    }

    pub fn make_host_key_hook(&self, ctx: &Context) -> serialtool_backends::HostKeyChallengeHook {
        let tx = self.host_key_tx.clone();
        let wake = ctx.clone();
        Arc::new(move |challenge| {
            let _ = tx.send(challenge);
            wake.request_repaint();
        })
    }

    /// Pump independent sessions and global dialogs. Device routing services pinned monitors.
    pub fn pump_all(&mut self) -> bool {
        let mut dirty = false;
        self.rtt_dialog.poll_scan();
        if self.pending_host_key.is_none()
            && let Ok(ch) = self.host_key_rx.try_recv()
        {
            self.pending_host_key = Some(ch);
            dirty = true;
        }
        for tab in self.tabs.iter_mut().filter(|tab| !tab.is_pinned) {
            if tab.pump() {
                dirty = true;
            }
        }
        dirty
    }

    pub fn feed_main_monitor(&mut self, data: &[u8]) {
        if let Some(main_tab) = self.tabs.first_mut() {
            main_tab.feed_main_monitor_bytes(data);
        }
    }

    pub fn notify_main_frame_complete(&mut self, frame_raw: &[u8]) {
        if let Some(main_tab) = self.tabs.first_mut() {
            main_tab.notify_main_frame_complete(frame_raw);
        }
    }

    pub fn set_main_monitor_connected(&mut self, connected: bool, label: &str) {
        if let Some(main_tab) = self.tabs.first_mut() {
            if !connected {
                main_tab.drain_main_ssh();
                main_tab.main_ssh_rx = None;
                main_tab.backend = SessionBackendHandle::None;
                main_tab.pending_resize = None;
                main_tab.focus_requested = false;
                main_tab.preedit = None;
            }
            main_tab.is_connected = connected;
            main_tab.title = if connected && !label.is_empty() {
                format!("主连接 ({label})")
            } else {
                "主连接 (未连接)".to_owned()
            };
        }
    }

    pub fn focus_main_ssh(&mut self, ctx: &Context) {
        debug_assert!(self.tabs[0].main_ssh_rx.is_some());
        self.pending_multiline_paste = None;
        self.search_open = false;
        self.active_tab_idx = 0;
        self.tabs[0].focus_requested = true;
        ctx.memory_mut(|m| m.stop_text_input());
        ctx.request_repaint();
    }

    pub fn sync_scrollback_limit(&mut self, limit: usize) {
        for t in &mut self.tabs {
            t.sync_scrollback_limit(limit);
        }
    }

    pub fn dispose_all_for_exit(&mut self) {
        self.pending_host_key = None;
        for t in &mut self.tabs {
            t.close_backend();
        }
    }

    pub fn dismiss_host_key_for_session(&mut self, session_id: u64) {
        if self
            .pending_host_key
            .as_ref()
            .is_some_and(|ch| ch.key.id == session_id)
        {
            self.pending_host_key = None;
        }
    }

    /// Create a lazy-ready default PowerShell tab matching v1.8.5 (`02_terminal.png`, zero background process until user starts it!).
    pub fn ensure_ready_local_shell(&mut self, scrollback: usize) {
        if self.tabs.len() > 1 {
            return;
        }
        let cmd = preferred_shell_command();
        let title = if cmd.to_ascii_lowercase().contains("pwsh") {
            "PowerShell 7".to_owned()
        } else {
            "PowerShell 5".to_owned()
        };
        let id = NEXT_TERM_SESSION_ID.fetch_add(1, Ordering::AcqRel);
        let mut tab =
            TerminalSessionTab::new_base(id, TerminalTabKind::LocalShell, title, false, scrollback);
        tab.is_connected = false;
        tab.is_pending_start = true;
        tab.reconnect_spec = Some(ReconnectSpec::LocalShell(cmd));
        self.tabs.push(tab);
        if self.tabs[0].main_ssh_rx.is_none() {
            self.active_tab_idx = self.tabs.len() - 1;
        }
    }

    pub fn open_local_shell(&mut self, ctx: &Context, scrollback: usize) {
        let cmd = preferred_shell_command();
        let title = if cmd.to_ascii_lowercase().contains("pwsh") {
            "PowerShell 7".to_owned()
        } else {
            "PowerShell 5".to_owned()
        };
        let id = NEXT_TERM_SESSION_ID.fetch_add(1, Ordering::AcqRel);
        let mut tab =
            TerminalSessionTab::new_base(id, TerminalTabKind::LocalShell, title, false, scrollback);
        self.start_backend_on_tab(&mut tab, ReconnectSpec::LocalShell(cmd), ctx);
        self.tabs.push(tab);
        self.active_tab_idx = self.tabs.len() - 1;
    }

    pub fn open_cmd_shell(&mut self, ctx: &Context, scrollback: usize) {
        let id = NEXT_TERM_SESSION_ID.fetch_add(1, Ordering::AcqRel);
        let mut tab = TerminalSessionTab::new_base(
            id,
            TerminalTabKind::LocalShell,
            "cmd".to_owned(),
            false,
            scrollback,
        );
        self.start_backend_on_tab(&mut tab, ReconnectSpec::LocalShell("cmd.exe".to_owned()), ctx);
        self.tabs.push(tab);
        self.active_tab_idx = self.tabs.len() - 1;
    }

    pub fn open_ssh_tab(&mut self, cfg: SshConfig, ctx: &Context, scrollback: usize) {
        let id = NEXT_TERM_SESSION_ID.fetch_add(1, Ordering::AcqRel);
        let title = format!("{}@{}", cfg.username, cfg.host);
        let mut tab = TerminalSessionTab::new_base(id, TerminalTabKind::Ssh, title, false, scrollback);
        self.start_backend_on_tab(&mut tab, ReconnectSpec::Ssh(cfg), ctx);
        self.tabs.push(tab);
        self.active_tab_idx = self.tabs.len() - 1;
    }

    pub fn open_telnet_tab(&mut self, cfg: TelnetConfig, ctx: &Context, scrollback: usize) {
        let id = NEXT_TERM_SESSION_ID.fetch_add(1, Ordering::AcqRel);
        let title = format!("{}:{}", cfg.host, cfg.port);
        let mut tab =
            TerminalSessionTab::new_base(id, TerminalTabKind::Telnet, title, false, scrollback);
        self.start_backend_on_tab(&mut tab, ReconnectSpec::Telnet(cfg), ctx);
        self.tabs.push(tab);
        self.active_tab_idx = self.tabs.len() - 1;
    }

    pub fn open_rtt_tab(&mut self, cfg: RttConfig, ctx: &Context, scrollback: usize) {
        let id = NEXT_TERM_SESSION_ID.fetch_add(1, Ordering::AcqRel);
        let title = format!("RTT {} ch{}", cfg.device, cfg.channel);
        let mut tab = TerminalSessionTab::new_base(id, TerminalTabKind::Rtt, title, false, scrollback);
        self.start_backend_on_tab(&mut tab, ReconnectSpec::Rtt(cfg), ctx);
        self.tabs.push(tab);
        self.active_tab_idx = self.tabs.len() - 1;
    }

    fn start_backend_on_tab(
        &self,
        tab: &mut TerminalSessionTab,
        spec: ReconnectSpec,
        ctx: &Context,
    ) {
        tab.close_backend();
        tab.is_pending_start = false;
        tab.session_key.generation += 1;
        tab.disconnect_reason = None;
        tab.reconnect_spec = Some(spec.clone());

        // Wakeup proxy channel so every incoming SessionEvent triggers immediate egui repaint
        let (raw_tx, raw_rx) = bounded::<SessionEvent>(4096);
        let (ev_tx, ev_rx) = bounded::<SessionEvent>(4096);
        let wake_ctx = ctx.clone();
        std::thread::Builder::new()
            .name(format!("TermWakeup-{}", tab.id))
            .spawn(move || {
                while let Ok(ev) = raw_rx.recv() {
                    if ev_tx.send(ev).is_err() {
                        break;
                    }
                    wake_ctx.request_repaint();
                }
            })
            .ok();

        let key = tab.session_key;

        match spec {
            ReconnectSpec::LocalShell(command) => {
                let backend = Arc::new(ConPtyBackend::new(raw_tx));
                let cfg = ConPtyConfig::new(command, tab.cols, tab.rows);
                #[cfg(windows)]
                let open_res = backend.open(key, cfg).map(|_| ());
                #[cfg(not(windows))]
                let open_res: Result<(), serialtool_backends::BackendError> =
                    Err(serialtool_backends::BackendError::Io("仅支持 Windows ConPTY".into()));
                match open_res {
                    Ok(()) => {
                        tab.backend = SessionBackendHandle::ConPty(backend);
                        tab.event_rx = Some(ev_rx);
                        tab.is_connected = true;
                        tab.focus_requested = true;
                    }
                    Err(err) => {
                        tab.is_connected = false;
                        tab.disconnect_reason = Some(err.to_string());
                    }
                }
            }
            ReconnectSpec::Ssh(mut cfg) => {
                cfg.cols = tab.cols;
                cfg.rows = tab.rows;
                let hook = self.make_host_key_hook(ctx);
                let known_hosts = self.known_hosts();
                let cancel = ConnectCancelToken::new();
                let worker_cancel = cancel.clone();
                let (res_tx, res_rx) = bounded::<TabConnectOutcome>(1);
                let wake2 = ctx.clone();

                tab.is_connecting = true;
                tab.connecting_since = Some(Instant::now());
                tab.is_connected = false;
                tab.connect_cancel = Some(cancel);
                tab.connect_rx = Some(res_rx);
                tab.enqueue_bytes(Bytes::from(format!(
                    "\x1b[90m正在连接 SSH {}@{}:{}...\x1b[0m\r\n",
                    cfg.username, cfg.host, cfg.port
                )));
                std::thread::Builder::new()
                    .name("SshConnect".into())
                    .spawn(move || {
                        let backend = Arc::new(SshBackend::new(raw_tx, Some(known_hosts)));
                        backend.set_host_key_challenge_hook(hook);
                        let res = backend
                            .open_cancellable(key, cfg, &worker_cancel)
                            .map(|()| (SessionBackendHandle::Ssh(Arc::clone(&backend)), ev_rx));
                        if worker_cancel.is_cancelled() {
                            backend.close();
                            return;
                        }
                        if let Err(crossbeam_channel::SendError(unsent)) =
                            res_tx.send(TabConnectOutcome { key, result: res })
                            && let Ok((handle, _)) = unsent.result
                        {
                            handle.close();
                        }
                        wake2.request_repaint();
                    })
                    .ok();
            }
            ReconnectSpec::Telnet(cfg) => {
                let cancel = ConnectCancelToken::new();
                let worker_cancel = cancel.clone();
                let (res_tx, res_rx) = bounded::<TabConnectOutcome>(1);
                let wake2 = ctx.clone();

                tab.is_connecting = true;
                tab.connecting_since = Some(Instant::now());
                tab.is_connected = false;
                tab.connect_cancel = Some(cancel);
                tab.connect_rx = Some(res_rx);
                tab.enqueue_bytes(Bytes::from(format!(
                    "\x1b[90m正在连接 Telnet {}:{}...\x1b[0m\r\n",
                    cfg.host, cfg.port
                )));
                std::thread::Builder::new()
                    .name("TelnetConnect".into())
                    .spawn(move || {
                        let backend = Arc::new(TelnetBackend::new(raw_tx));
                        let res = backend
                            .open_cancellable(key, cfg, &worker_cancel)
                            .map(|()| (SessionBackendHandle::Telnet(Arc::clone(&backend)), ev_rx));
                        if worker_cancel.is_cancelled() {
                            backend.close();
                            return;
                        }
                        if let Err(crossbeam_channel::SendError(unsent)) =
                            res_tx.send(TabConnectOutcome { key, result: res })
                            && let Ok((handle, _)) = unsent.result
                        {
                            handle.close();
                        }
                        wake2.request_repaint();
                    })
                    .ok();
            }
            ReconnectSpec::Rtt(cfg) => {
                let cancel = ConnectCancelToken::new();
                let worker_cancel = cancel.clone();
                let (res_tx, res_rx) = bounded::<TabConnectOutcome>(1);
                let wake2 = ctx.clone();

                tab.is_connecting = true;
                tab.connecting_since = Some(Instant::now());
                tab.is_connected = false;
                tab.connect_cancel = Some(cancel);
                tab.connect_rx = Some(res_rx);
                tab.enqueue_bytes(Bytes::from(format!(
                    "\x1b[90m正在连接 J-Link RTT {} ch{}...\x1b[0m\r\n",
                    cfg.device, cfg.channel
                )));
                std::thread::Builder::new()
                    .name("RttConnect".into())
                    .spawn(move || {
                        let backend = Arc::new(RttBackend::new(raw_tx));
                        let res = backend
                            .open_cancellable(key, cfg, &worker_cancel)
                            .map(|()| (SessionBackendHandle::Rtt(Arc::clone(&backend)), ev_rx));
                        if worker_cancel.is_cancelled() {
                            backend.close();
                            return;
                        }
                        if let Err(crossbeam_channel::SendError(unsent)) =
                            res_tx.send(TabConnectOutcome { key, result: res })
                            && let Ok((handle, _)) = unsent.result
                        {
                            handle.close();
                        }
                        wake2.request_repaint();
                    })
                    .ok();
            }
        }
        ctx.request_repaint();
    }
}

/// Actions emitted by `draw_terminal_view` to parent app.
#[derive(Debug, Clone, Default)]
pub struct TerminalViewOutput {
    pub saved_sessions_changed: bool,
    pub rtt_last_changed: bool,
    pub browse_ssh_key: bool,
    pub export_scrollback_tab_idx: Option<usize>,
    pub start_live_log_tab_idx: Option<usize>,
}

/// Draw View 2 (`TerminalView`) faithfully matching `TerminalViewPanel.xaml` (`02_terminal.png`).
pub fn draw_terminal_view(
    ui: &mut Ui,
    palette: &Palette52,
    perf: &PerformanceProfile,
    state: &mut TerminalWorkspaceState,
) -> TerminalViewOutput {
    let mut out = TerminalViewOutput::default();
    let ctx = ui.ctx().clone();

    // Ensure lazy-ready PowerShell tab exists matching v1.8.5 (`02_terminal.png`: zero extra process until started!)
    if !state.auto_started_shell {
        state.auto_started_shell = true;
        state.ensure_ready_local_shell(perf.terminal_scrollback());
    }

    if state.active_tab_idx >= state.tabs.len() {
        state.active_tab_idx = 0;
    }

    // 0. Dedicated external 30px bottom terminal status bar (sits directly on `TerminalBg` matching `02_terminal.png`!)
    Panel::bottom("terminal_external_status_bar")
        .exact_size(30.0)
        .frame(
            egui::Frame::new()
                .fill(palette.color32(idx::TERMINAL_BG))
                .inner_margin(Margin::symmetric(14, 0)),
        )
        .show(ui, |ui| {
            let tab = &mut state.tabs[state.active_tab_idx];
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let (dot_col, status_str) = if tab.is_pinned {
                    (
                        if tab.is_connected {
                            palette.color32(idx::OK)
                        } else {
                            palette.color32(idx::MUTED)
                        },
                        if tab.is_connected && tab.interactive() {
                            format!("{} · 已连接", tab.title)
                        } else if tab.is_connected {
                            format!("{} · 只读透传监控", tab.title)
                        } else {
                            "主连接未连接 · 在「调试」视图打开串口/TCP/SSH 后实时透传".to_owned()
                        },
                    )
                } else if tab.is_pending_start {
                    (
                        palette.color32(idx::MUTED),
                        format!("本地 {} 已就绪 · 按任意键或点击启动", tab.title),
                    )
                } else if tab.is_connecting {
                    let elapsed = tab
                        .connecting_since
                        .map_or(0.0, |t| t.elapsed().as_secs_f32());
                    ctx.request_repaint_after(Duration::from_millis(120));
                    (
                        palette.color32(idx::WARN),
                        format!("{} · 正在连接... ({elapsed:.1}s)", tab.title),
                    )
                } else if tab.is_connected {
                    (
                        palette.color32(idx::OK),
                        format!("{} · 已连接", tab.title),
                    )
                } else {
                    (
                        palette.color32(idx::ERR),
                        tab.disconnect_reason
                            .clone()
                            .unwrap_or_else(|| "会话已断开".to_owned()),
                    )
                };
                status_dot(ui, dot_col, 8.0);
                ui.label(
                    RichText::new(status_str)
                        .size(11.5)
                        .color(palette.color32(idx::TEXT)),
                );
                if tab.is_pinned && tab.dropped_display_bytes > 0 {
                    ui.label(
                        RichText::new("历史已截断").size(11.0).color(palette.color32(idx::WARN)),
                    ).on_hover_text(format!(
                        "已省略 {} 字节的终端显示内容。可在资源管理中选择持续处理。",
                        tab.dropped_display_bytes
                    ));
                }

                // Right: 尺寸 C×R   编码 [UTF-8 / GBK clickable]   日志 [关 / filename]
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let log_lbl = tab
                        .live_log_path
                        .as_ref()
                        .filter(|_| tab.live_logger.is_some())
                        .and_then(|p| p.file_name())
                        .and_then(|s| s.to_str())
                        .unwrap_or("关");
                    ui.label(
                        RichText::new(log_lbl)
                            .size(11.5)
                            .strong()
                            .color(if tab.live_logger.is_some() {
                                palette.color32(idx::ERR)
                            } else {
                                palette.color32(idx::TEXT)
                            }),
                    );
                    ui.label(RichText::new("日志").size(11.5).color(palette.color32(idx::MUTED)));

                    ui.add_space(10.0);
                    let enc_lbl = if tab.use_gb18030 { "GBK" } else { "UTF-8" };
                    if icon_text_button(
                        ui,
                        palette,
                        ButtonKind::Ghost,
                        None,
                        enc_lbl,
                        vec2(46.0, 22.0),
                    )
                    .on_hover_text("点击切换当前会话字符编码（UTF-8 / GBK）")
                    .clicked()
                    {
                        let next = !tab.use_gb18030;
                        tab.set_gb18030(next);
                    }
                    ui.label(RichText::new("编码").size(11.5).color(palette.color32(idx::MUTED)));

                    ui.add_space(10.0);
                    ui.label(
                        RichText::new(format!("{}×{}", tab.cols, tab.rows))
                            .monospace()
                            .size(11.5)
                            .strong()
                            .color(palette.color32(idx::TEXT)),
                    );
                    ui.label(RichText::new("尺寸").size(11.5).color(palette.color32(idx::MUTED)));
                });
            });
        });

    // 1. Top floating rounded toolbar card (`TermToolbarCard` in `02_terminal.png`)
    egui::Frame::new()
        .fill(palette.color32(idx::PANEL))
        .stroke(Stroke::new(0.85, palette.color32(idx::BORDER)))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::symmetric(10, 7))
        .outer_margin(Margin {
            left: 12,
            right: 12,
            top: 8,
            bottom: 8,
        })
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                // Left: 已保存 + wide styled_combo + IcoPlug 快速连接 + IcoSave 保存会话 + IcoTrash
                ui.label(
                    RichText::new("已保存")
                        .size(12.0)
                        .color(palette.color32(idx::MUTED)),
                );
                let saved_labels: Vec<String> = state
                    .saved_sessions
                    .iter()
                    .map(|s| s.name.clone())
                    .collect();
                let saved_refs: Vec<&str> = saved_labels.iter().map(String::as_str).collect();
                let mut sel_i = state.selected_saved_idx.unwrap_or(0);
                let disp = state
                    .selected_saved_idx
                    .and_then(|i| state.saved_sessions.get(i))
                    .map_or("", |s| s.name.as_str());
                if styled_combo(
                    ui,
                    palette,
                    "term_saved_combo",
                    disp,
                    "暂无已保存会话",
                    &saved_refs,
                    &mut sel_i,
                    224.0,
                    30.0,
                    true,
                ) && sel_i < state.saved_sessions.len()
                {
                    state.selected_saved_idx = Some(sel_i);
                }

                let has_saved = state
                    .selected_saved_idx
                    .is_some_and(|i| i < state.saved_sessions.len());
                ui.add_enabled_ui(has_saved, |ui| {
                    if icon_text_button(
                        ui,
                        palette,
                        ButtonKind::Tinted,
                        Some(IconId::Plug),
                        "快速连接",
                        vec2(84.0, 30.0),
                    )
                    .clicked()
                        && let Some(sel) = state
                            .selected_saved_idx
                            .and_then(|i| state.saved_sessions.get(i))
                            .cloned()
                    {
                        match sel.kind.as_str() {
                            "telnet" => {
                                state.open_telnet_tab(
                                    TelnetConfig::new(sel.host, sel.port as u16),
                                    &ctx,
                                    perf.terminal_scrollback(),
                                );
                            }
                            "rtt" => {
                                let mut cfg = RttConfig::new(sel.host);
                                cfg.speed_khz = sel.port.clamp(1, 50_000);
                                state.open_rtt_tab(cfg, &ctx, perf.terminal_scrollback());
                            }
                            _ => {
                                state.ssh_dialog.host = sel.host;
                                state.ssh_dialog.port = sel.port.to_string();
                                state.ssh_dialog.user = sel.user;
                                state.ssh_dialog.auth_index = (sel.auth_index as usize).min(1);
                                state.ssh_dialog.key_path = sel.key_path;
                                state.ssh_dialog.open = true;
                            }
                        }
                    }
                });

                if icon_text_button(
                    ui,
                    palette,
                    ButtonKind::Subtle,
                    Some(IconId::Save),
                    "保存会话",
                    vec2(84.0, 30.0),
                )
                .clicked()
                {
                    state.save_popup_open = !state.save_popup_open;
                    if let Some(tab) = state.tabs.get(state.active_tab_idx) {
                        state.save_name_buf = tab.title.clone();
                    }
                }

                ui.add_enabled_ui(has_saved, |ui| {
                    if borderless_icon_btn(
                        ui,
                        palette,
                        IconId::Trash,
                        30.0,
                        14.0,
                        "删除选中的已保存会话",
                        false,
                        true,
                    )
                    .clicked()
                        && let Some(idx_del) = state.selected_saved_idx
                        && idx_del < state.saved_sessions.len()
                    {
                        state.saved_sessions.remove(idx_del);
                        state.selected_saved_idx = if state.saved_sessions.is_empty() {
                            None
                        } else {
                            Some(idx_del.min(state.saved_sessions.len() - 1))
                        };
                        out.saved_sessions_changed = true;
                    }
                });

                // Right: Search (30x30 Subtle) + `● 日志` + `IcoClock 时间戳` + `IcoExport 导出` (exact `02_terminal.png`!)
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let tab = &mut state.tabs[state.active_tab_idx];
                    if icon_text_button(
                        ui,
                        palette,
                        ButtonKind::Subtle,
                        Some(IconId::Export),
                        "导出",
                        vec2(66.0, 30.0),
                    )
                    .on_hover_text("将当前标签全部内容（含滚回）另存为 txt")
                    .clicked()
                    {
                        out.export_scrollback_tab_idx = Some(state.active_tab_idx);
                    }

                    if icon_text_button(
                        ui,
                        palette,
                        if tab.inject_timestamp {
                            ButtonKind::Tinted
                        } else {
                            ButtonKind::Subtle
                        },
                        Some(IconId::Clock),
                        "时间戳",
                        vec2(78.0, 30.0),
                    )
                    .on_hover_text("开启/关闭当前标签每行行首 [HH:mm:ss.fff] 时间戳")
                    .clicked()
                    {
                        tab.inject_timestamp = !tab.inject_timestamp;
                    }

                    // `● 日志` button with red REC halo when active
                    let logging = tab.live_logger.is_some();
                    let (lr, l_resp) = ui.allocate_exact_size(vec2(64.0, 30.0), Sense::click());
                    let l_bg = if logging {
                        palette.color32(idx::DANGER_BG)
                    } else if l_resp.hovered() {
                        palette.color32(idx::FILL2)
                    } else {
                        palette.color32(idx::FILL)
                    };
                    ui.painter().rect_filled(lr, CornerRadius::same(9), l_bg);
                    if logging {
                        ui.painter().rect_stroke(
                            lr,
                            CornerRadius::same(9),
                            Stroke::new(1.0, palette.color32(idx::ERR)),
                            egui::StrokeKind::Inside,
                        );
                    }
                    let dot_c = Pos2::new(lr.left() + 16.0, lr.center().y);
                    if logging {
                        let e = palette.color32(idx::ERR);
                        ui.painter().circle_filled(
                            dot_c,
                            6.5,
                            Color32::from_rgba_unmultiplied(e.r(), e.g(), e.b(), 60),
                        );
                        ui.painter().circle_filled(dot_c, 3.5, e);
                    } else {
                        let m = palette.color32(idx::MUTED);
                        ui.painter().circle_filled(
                            dot_c,
                            3.5,
                            Color32::from_rgba_unmultiplied(m.r(), m.g(), m.b(), 150),
                        );
                    }
                    ui.painter().text(
                        Pos2::new(dot_c.x + 10.0, lr.center().y),
                        Align2::LEFT_CENTER,
                        "日志",
                        FontId::new(12.0, FontFamily::Proportional),
                        if logging {
                            palette.color32(idx::ERR)
                        } else {
                            palette.color32(idx::TEXT)
                        },
                    );
                    if l_resp
                        .on_hover_text("实时日志：数据持续落盘到 Logs/terminal/")
                        .clicked()
                    {
                        if logging {
                            tab.stop_live_log();
                            state.status_toast = Some("已停止终端实时日志".into());
                        } else {
                            out.start_live_log_tab_idx = Some(state.active_tab_idx);
                        }
                    }

                    // 30x30 rounded Search button
                    let (sr, s_resp) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::click());
                    let s_bg = if state.search_open {
                        palette.color32(idx::TINT_BG)
                    } else if s_resp.hovered() {
                        palette.color32(idx::FILL2)
                    } else {
                        palette.color32(idx::FILL)
                    };
                    ui.painter().rect_filled(sr, CornerRadius::same(9), s_bg);
                    paint_icon(
                        ui,
                        sr.center(),
                        14.0,
                        IconId::Search,
                        if state.search_open {
                            palette.color32(idx::TINT_TEXT)
                        } else {
                            palette.color32(idx::MUTED)
                        },
                    );
                    if s_resp.on_hover_text("在滚回缓冲中查找 (Ctrl+F)").clicked() {
                        state.search_open = !state.search_open;
                    }
                });
            });

            // Optional inline save-session row
            if state.save_popup_open {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("收藏名称:")
                            .size(11.5)
                            .color(palette.color32(idx::MUTED)),
                    );
                    ui.add(egui::TextEdit::singleline(&mut state.save_name_buf).desired_width(200.0));
                    if primary_button(ui, palette, "确定保存", vec2(74.0, 26.0)).clicked() {
                        if let Some(dto) = build_saved_dto_from_tab(
                            &state.tabs[state.active_tab_idx],
                            &state.save_name_buf,
                        ) {
                            state.saved_sessions.retain(|s| s.name != dto.name);
                            state.saved_sessions.push(dto);
                            state.selected_saved_idx = Some(state.saved_sessions.len() - 1);
                            state.save_popup_open = false;
                            out.saved_sessions_changed = true;
                        } else {
                            state.status_toast = Some("仅 SSH / Telnet / RTT 会话支持保存收藏".into());
                        }
                    }
                    if subtle_button(ui, palette, "取消", vec2(52.0, 26.0)).clicked() {
                        state.save_popup_open = false;
                    }
                });
            }
        });

    // 2. Windows Terminal integrated container (Tab strip seamlessly merged with canvas!)
    let term_bg = palette.color32(idx::TERM_CONTENT_BG);
    let strip_bg = palette.color32(idx::TERM_TAB_STRIP_BG);
    let term_fg = palette.color32(idx::TERM_TEXT);
    let term_muted = palette.color32(idx::TERM_MUTED);

    egui::Frame::new()
        .fill(term_bg)
        .stroke(Stroke::new(1.0, palette.color32(idx::BORDER)))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(0))
        .outer_margin(Margin {
            left: 12,
            right: 12,
            top: 0,
            bottom: 0,
        })
        .show(ui, |ui| {
            ui.set_min_size(ui.available_size());

            // Windows Terminal-style integrated tab strip (38px tall, active tab flush to bottom zero-seam!)
            let mut close_tab_idx: Option<usize> = None;
            egui::Frame::new()
                .fill(strip_bg)
                .corner_radius(CornerRadius {
                    nw: 11,
                    ne: 11,
                    sw: 0,
                    se: 0,
                })
                .inner_margin(Margin {
                    left: 10,
                    right: 10,
                    top: 6,
                    bottom: 0,
                })
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        for i in 0..state.tabs.len() {
                            let is_active = i == state.active_tab_idx;
                            let t = &state.tabs[i];
                            let (badge_bg, badge_fg) = if t.kind == TerminalTabKind::MainMonitor {
                                (
                                    ARGBColor::rgb(0x3A, 0x3D, 0x45),
                                    ARGBColor::rgb(0xD8, 0xDC, 0xE6),
                                )
                            } else {
                                pick_high_contrast_badge_colors(
                                    t.kind.badge_base_color(palette),
                                    7.2,
                                )
                            };

                            let tab_fill = if is_active {
                                term_bg
                            } else {
                                Color32::TRANSPARENT
                            };
                            let mut close_left = None;
                            let mut tab_rect = egui::Frame::new()
                                .fill(tab_fill)
                                .corner_radius(CornerRadius {
                                    nw: 8,
                                    ne: 8,
                                    sw: 0,
                                    se: 0,
                                })
                                .inner_margin(Margin {
                                    left: 10,
                                    right: if t.is_pinned { 10 } else { 7 },
                                    top: 7,
                                    bottom: 7,
                                })
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0;
                                        egui::Frame::new()
                                            .fill(badge_bg.to_color32())
                                            .corner_radius(CornerRadius::same(4))
                                            .inner_margin(Margin::symmetric(5, 1))
                                            .show(ui, |ui| {
                                                ui.label(
                                                    RichText::new(t.kind.badge_text())
                                                        .size(9.5)
                                                        .strong()
                                                        .color(badge_fg.to_color32()),
                                                );
                                            });
                                        ui.label(
                                            RichText::new(&t.title)
                                                .size(12.0)
                                                .strong()
                                                .color(if is_active { term_fg } else { term_muted }),
                                        );
                                        if t.live_logger.is_some() {
                                            status_dot(ui, palette.color32(idx::ERR), 6.0);
                                        }
                                        if t.is_pinned {
                                            let (lr, _) = ui.allocate_exact_size(vec2(13.0, 13.0), Sense::hover());
                                            paint_icon(ui, lr.center(), 11.5, IconId::Lock, term_muted);
                                        } else {
                                            let (_, xr) = ui.allocate_space(vec2(18.0, 18.0));
                                            close_left = Some(xr.left());
                                            let x_resp = ui.interact(
                                                xr, Id::unique(("term-close", t.id)), Sense::click(),
                                            ).on_hover_text("关闭此会话");
                                            if x_resp.hovered() {
                                                ui.painter().rect_filled(
                                                    xr,
                                                    CornerRadius::same(4),
                                                    Color32::from_white_alpha(24),
                                                );
                                            }
                                            paint_icon(
                                                ui,
                                                xr.center(),
                                                10.0,
                                                IconId::Xmark,
                                                if x_resp.hovered() { term_fg } else { term_muted },
                                            );
                                            if x_resp.clicked() {
                                                close_tab_idx = Some(i);
                                            }
                                        }
                                    });
                                })
                                .response
                                .rect;
                            // A later click target covering the X would steal its clicks.
                            if let Some(left) = close_left {
                                tab_rect.max.x = left;
                            }
                            let resp = ui.interact(tab_rect, Id::unique(("term-tab", t.id)), Sense::click());
                            if resp.clicked() {
                                state.active_tab_idx = i;
                                state.tabs[i].focus_requested = true;
                            }
                        }

                        // Thin divider + crisp `+` New Session button (`02_terminal.png`)
                        let (div_r, _) = ui.allocate_exact_size(vec2(10.0, 26.0), Sense::hover());
                        ui.painter().line_segment(
                            [
                                Pos2::new(div_r.center().x, div_r.center().y - 7.0),
                                Pos2::new(div_r.center().x, div_r.center().y + 7.0),
                            ],
                            Stroke::new(1.0, Color32::from_white_alpha(38)),
                        );

                        let (pr, plus_resp) =
                            ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
                        if state.new_menu_open || plus_resp.hovered() {
                            ui.painter().rect_filled(
                                pr,
                                CornerRadius::same(6),
                                Color32::from_white_alpha(26),
                            );
                        }
                        paint_icon(ui, pr.center(), 13.0, IconId::Plus, term_fg);
                        if plus_resp
                            .on_hover_text("新建会话（SSH / Telnet / 本地终端 / RTT）")
                            .clicked()
                        {
                            state.new_menu_open = !state.new_menu_open;
                        }

                        if state.new_menu_open {
                            let menu_pos = Pos2::new(pr.left(), pr.bottom() + 6.0);
                            let area = egui::Area::new(Id::NULL.with("term_new_session_menu"))
                                .order(Order::Foreground)
                                .fade_in(false)
                                .fixed_pos(menu_pos)
                                .show(&ctx, |ui| {
                                    egui::Frame::new()
                                        .fill(palette.color32(idx::POP_BG))
                                        .stroke(Stroke::new(1.0, palette.color32(idx::CONTROL_BORDER)))
                                        .corner_radius(CornerRadius::same(12))
                                        .inner_margin(Margin::same(5))
                                        .shadow(ui.style().visuals.popup_shadow)
                                        .show(ui, |ui| {
                                            ui.set_width(296.0);
                                            let menu_items: [(IconId, &str, &str); 5] = [
                                                (IconId::Globe, "SSH 远程会话", "密码 / 私钥 · Host key TOFU · resize 跟随"),
                                                (IconId::Telnet, "Telnet", "RFC 854 IAC 协商，自动接受服务器回显"),
                                                (IconId::Terminal, "本地 PowerShell", "ConPTY · 自动优先 PowerShell 7 / Windows PowerShell"),
                                                (IconId::Terminal, "本地命令提示符 (cmd)", "ConPTY · 经典 Windows cmd.exe"),
                                                (IconId::Cpu, "RTT（J-Link）", "SEGGER Real-Time Transfer · 同时仅一个连接"),
                                            ];
                                            for (mi, (ico, title, sub)) in menu_items.iter().enumerate() {
                                                let (mr, mresp) = ui.allocate_exact_size(vec2(286.0, 44.0), Sense::click());
                                                if mresp.hovered() {
                                                    ui.painter().rect_filled(mr, CornerRadius::same(8), palette.color32(idx::HOVER));
                                                }
                                                let box_r = Rect::from_min_size(Pos2::new(mr.left() + 8.0, mr.center().y - 14.0), vec2(28.0, 28.0));
                                                ui.painter().rect_filled(box_r, CornerRadius::same(7), palette.color32(idx::FILL));
                                                paint_icon(ui, box_r.center(), 15.0, *ico, palette.color32(idx::TEXT));
                                                ui.painter().text(
                                                    Pos2::new(box_r.right() + 10.0, mr.top() + 14.0),
                                                    Align2::LEFT_CENTER,
                                                    *title,
                                                    FontId::new(12.5, FontFamily::Proportional),
                                                    palette.color32(idx::TEXT),
                                                );
                                                ui.painter().text(
                                                    Pos2::new(box_r.right() + 10.0, mr.bottom() - 12.0),
                                                    Align2::LEFT_CENTER,
                                                    *sub,
                                                    FontId::new(11.0, FontFamily::Proportional),
                                                    palette.color32(idx::MUTED),
                                                );
                                                if mresp.clicked() {
                                                    state.new_menu_open = false;
                                                    match mi {
                                                        0 => {
                                                            state.ssh_dialog.error = None;
                                                            state.ssh_dialog.open = true;
                                                        }
                                                        1 => {
                                                            state.telnet_dialog.error = None;
                                                            state.telnet_dialog.open = true;
                                                        }
                                                        2 => state.open_local_shell(&ctx, perf.terminal_scrollback()),
                                                        3 => state.open_cmd_shell(&ctx, perf.terminal_scrollback()),
                                                        _ => {
                                                            state.rtt_dialog.error = None;
                                                            state.rtt_dialog.open = true;
                                                            state.rtt_dialog.trigger_async_scan(&ctx);
                                                        }
                                                    }
                                                }
                                            }
                                        });
                                });
                            if ctx.input(|i| i.key_pressed(Key::Escape)) {
                                state.new_menu_open = false;
                            } else if ctx.input(|i| i.pointer.any_pressed())
                                && let Some(pos) = ctx.input(|i| i.pointer.interact_pos())
                                && !pr.contains(pos)
                                && !area.response.rect.contains(pos)
                            {
                                state.new_menu_open = false;
                            }
                        }
                    });
                });

            if let Some(ci) = close_tab_idx
                && ci > 0
                && ci < state.tabs.len()
            {
                let removed = state.tabs.remove(ci);
                state.dismiss_host_key_for_session(removed.id);
                // Drop closes the backend. Preserve the active session when a tab
                // on its left is removed, even if more tabs are still on its right.
                if ci < state.active_tab_idx {
                    state.active_tab_idx -= 1;
                } else if ci == state.active_tab_idx {
                    state.active_tab_idx = ci.min(state.tabs.len() - 1);
                }
                state.tabs[state.active_tab_idx].focus_requested = true;
                ctx.request_repaint();
            }

            // Optional floating-style scrollback search bar with smooth slide/expand reveal
            let search_t = serialtool_ui::animate_bool_cubic(
                ui.ctx(),
                Id::NULL.with("terminal_search_bar_reveal"),
                state.search_open,
                0.18,
                0.15,
            );
            if search_t > 0.01 {
                let target_h = 34.0;
                let cur_h = (target_h * search_t).max(0.0);
                let (bar_rect, _) = ui.allocate_exact_size(
                    vec2(ui.available_width().max(0.0), cur_h),
                    Sense::hover(),
                );
                let shift_y = -(1.0 - search_t) * 10.0;
                let inner_rect = Rect::from_min_size(
                    Pos2::new(bar_rect.left(), bar_rect.top() + shift_y),
                    vec2(bar_rect.width().max(0.0), target_h),
                );
                let _ = serialtool_ui::paint_clipped_child(
                    ui,
                    "term_search_bar_inner",
                    bar_rect,
                    inner_rect,
                    search_t,
                    false,
                    |ui| {
                    egui::Frame::new()
                        .fill(palette.color32(idx::POP_BG))
                        .inner_margin(Margin::symmetric(10, 5))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let (sr, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                                paint_icon(ui, sr.center(), 13.5, IconId::Search, palette.color32(idx::MUTED));
                                let ed = ui.add(
                                    egui::TextEdit::singleline(&mut state.search_query)
                                        .desired_width(220.0)
                                        .align(Align2::LEFT_CENTER)
                                        .hint_text("在滚回中查找…"),
                                );
                                if ed.changed() {
                                    let dump = state.tabs[state.active_tab_idx].dump_scrollback_text();
                                    let q = state.search_query.to_lowercase();
                                    state.search_match_count = if q.is_empty() {
                                        0
                                    } else {
                                        dump.to_lowercase().matches(&q).count()
                                    };
                                }
                                if !state.search_query.is_empty() {
                                    ui.label(
                                        RichText::new(format!("命中 {} 处", state.search_match_count))
                                            .size(11.5)
                                            .color(palette.color32(idx::TINT_TEXT)),
                                    );
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if borderless_icon_btn(ui, palette, IconId::Xmark, 22.0, 11.5, "关闭搜索", false, false).clicked() {
                                        state.search_open = false;
                                    }
                                });
                            });
                        });
                });
            }

            // Lazy-ready overlay for unstarted local shell (exact `02_terminal.png`!)
            let mut start_pending_now = false;
            if let Some(tab) = state.tabs.get(state.active_tab_idx)
                && tab.is_pending_start
            {
                let avail_h = ui.available_height().max(200.0);
                let title_copy = tab.title.clone();
                let cmd_hint = match tab.reconnect_spec {
                    Some(ReconnectSpec::LocalShell(ref c)) => c.clone(),
                    _ => "powershell.exe -NoLogo".to_owned(),
                };
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), avail_h),
                    Layout::centered_and_justified(egui::Direction::TopDown),
                    |ui| {
                        ui.vertical_centered(|ui| {
                            ui.add_space(((avail_h - 170.0) * 0.5).max(20.0));
                            let (br, _) = ui.allocate_exact_size(vec2(48.0, 48.0), Sense::hover());
                            ui.painter().rect_filled(
                                br,
                                CornerRadius::same(12),
                                Color32::from_rgb(0x28, 0x2C, 0x34),
                            );
                            paint_icon_stroke(
                                ui,
                                br.center(),
                                24.0,
                                IconId::Terminal,
                                palette.color32(idx::ACCENT),
                                1.75,
                            );
                            ui.add_space(12.0);
                            ui.label(
                                RichText::new(format!("本地 {title_copy} 终端已就绪"))
                                    .size(14.0)
                                    .strong()
                                    .color(term_fg),
                            );
                            ui.add_space(6.0);
                            ui.label(
                                RichText::new(format!("按任意键或点击「启动终端」立即开启 ({cmd_hint})"))
                                    .size(12.0)
                                    .color(term_muted),
                            );
                            ui.label(
                                RichText::new("未启动前不派生后台进程，保持零额外内存占用。")
                                    .size(11.5)
                                    .color(term_muted),
                            );
                            ui.add_space(14.0);
                            if icon_text_button(
                                ui,
                                palette,
                                ButtonKind::Primary,
                                None,
                                "启动终端",
                                vec2(96.0, 32.0),
                            )
                            .clicked()
                            {
                                start_pending_now = true;
                            }
                        });
                    },
                );
                if !state.input_blocked() && !state.search_open && ui.input(|i| {
                    i.events
                        .iter()
                        .any(|e| matches!(e, Event::Key { pressed: true, key: Key::Enter | Key::Space, .. }))
                }) {
                    start_pending_now = true;
                }
            }

            if start_pending_now {
                if let Some(spec) = state.tabs[state.active_tab_idx].reconnect_spec.clone() {
                    let idx_cur = state.active_tab_idx;
                    let mut dummy = TerminalSessionTab::new_main_monitor(10);
                    std::mem::swap(&mut state.tabs[idx_cur], &mut dummy);
                    state.start_backend_on_tab(&mut dummy, spec, &ctx);
                    std::mem::swap(&mut state.tabs[idx_cur], &mut dummy);
                }
            }

            // Inline connecting abort banner (SSH / Telnet / RTT)
            let mut cancel_tab_connect = false;
            if let Some(tab) = state.tabs.get(state.active_tab_idx)
                && !tab.is_pinned
                && tab.is_connecting
            {
                let elapsed = tab
                    .connecting_since
                    .map_or(0.0, |t| t.elapsed().as_secs_f32());
                egui::Frame::new()
                    .fill(palette.color32(idx::WARN_BG))
                    .inner_margin(Margin::symmetric(12, 5))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            status_dot(ui, palette.color32(idx::WARN), 7.0);
                            ui.label(
                                RichText::new(format!(
                                    "正在连接 {}... ({elapsed:.1}s)",
                                    tab.title
                                ))
                                .size(12.0)
                                .color(palette.warn_text_color()),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if icon_text_button(
                                    ui,
                                    palette,
                                    ButtonKind::Danger,
                                    Some(IconId::Xmark),
                                    "取消连接",
                                    vec2(82.0, 24.0),
                                )
                                .on_hover_text("立即打断当前终端连接尝试（Esc）")
                                .clicked()
                                {
                                    cancel_tab_connect = true;
                                }
                            });
                        });
                    });
                if !state.ssh_dialog.open
                    && !state.telnet_dialog.open
                    && !state.rtt_dialog.open
                    && state.pending_host_key.is_none()
                    && !state.search_open
                    && !state.new_menu_open
                    && ctx.input(|i| i.key_pressed(Key::Escape))
                {
                    cancel_tab_connect = true;
                }
            }
            if cancel_tab_connect {
                let tab_id = state.tabs[state.active_tab_idx].id;
                state.tabs[state.active_tab_idx].cancel_connecting();
                state.dismiss_host_key_for_session(tab_id);
            }

            // Inline disconnected reconnect banner (only when NOT pending start and NOT connecting)
            let mut reconnect_now = false;
            if let Some(tab) = state.tabs.get(state.active_tab_idx)
                && !tab.is_pinned
                && !tab.is_pending_start
                && !tab.is_connecting
                && !tab.is_connected
                && tab.reconnect_spec.is_some()
            {
                egui::Frame::new()
                    .fill(palette.color32(idx::DANGER_BG))
                    .inner_margin(Margin::symmetric(12, 5))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let reason = tab
                                .disconnect_reason
                                .as_deref()
                                .unwrap_or("会话已断开");
                            ui.label(
                                RichText::new(format!("会话已断开：{reason}"))
                                    .size(12.0)
                                    .color(palette.color32(idx::ERR)),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if primary_button(ui, palette, "重新连接", vec2(74.0, 24.0)).clicked()
                                {
                                    reconnect_now = true;
                                }
                            });
                        });
                    });
            }
            if reconnect_now {
                if let Some(spec) = state.tabs[state.active_tab_idx].reconnect_spec.clone() {
                    let idx_cur = state.active_tab_idx;
                    let mut dummy = TerminalSessionTab::new_main_monitor(10);
                    std::mem::swap(&mut state.tabs[idx_cur], &mut dummy);
                    state.start_backend_on_tab(&mut dummy, spec, &ctx);
                    std::mem::swap(&mut state.tabs[idx_cur], &mut dummy);
                }
            }

            // Active terminal emulator viewport (when not showing pending-start overlay)
            if !state.tabs[state.active_tab_idx].is_pending_start {
                let mut multiline_paste: Option<String> = None;
                let input_enabled = !state.input_blocked() && !start_pending_now && !reconnect_now;
                draw_active_terminal_canvas(
                    ui,
                    palette,
                    &mut state.tabs[state.active_tab_idx],
                    input_enabled,
                    &mut multiline_paste,
                );
                if let Some(txt) = multiline_paste {
                    state.pending_multiline_paste = Some(txt);
                }
            }
        });

    // 3. Modals: Multi-line Paste Confirm, SSH Connect, Telnet Connect, RTT Connect, Host Key TOFU
    draw_multiline_paste_modal(&ctx, palette, state);
    draw_ssh_connect_modal(&ctx, palette, perf, state, &mut out);
    draw_telnet_connect_modal(&ctx, palette, perf, state, &mut out);
    draw_rtt_connect_modal(&ctx, palette, perf, state, &mut out);
    draw_host_key_confirm_modal(&ctx, palette, state);

    for (i, tab) in state.tabs.iter_mut().enumerate() {
        if i != state.active_tab_idx {
            tab.preedit = None;
        }
    }
    out
}

fn draw_active_terminal_canvas(
    ui: &mut Ui,
    palette: &Palette52,
    tab: &mut TerminalSessionTab,
    input_enabled: bool,
    multiline_paste_out: &mut Option<String>,
) {
    let font_id = FontId::new(tab.font_size, FontFamily::Name(TERMINAL_FONT_FAMILY.into()));
    let ppp = ui.ctx().pixels_per_point();
    // Round only the final position. Rounding every column accumulates drift.
    let cell_w = ui.fonts_mut(|f| f.glyph_width(&font_id, 'W')).max(1.0);
    let raw_cell_h = ui.fonts_mut(|f| f.row_height(&font_id)).max(15.0);
    let cell_h = (raw_cell_h * ppp).round() / ppp;

    let bottom_reserve = if tab.use_fallback_input_bar { 36.0 } else { 0.0 };
    let avail = ui.available_size();
    let canvas_h = (avail.y - bottom_reserve).max(160.0);
    let (_, rect) = ui.allocate_space(vec2(avail.x.max(240.0), canvas_h));
    let response = ui.interact(
        rect,
        Id::unique(("term-canvas", tab.id)),
        Sense::click_and_drag(),
    );
    let accepts_input =
        input_enabled && tab.is_connected && !tab.use_fallback_input_bar && tab.interactive();
    if response.clicked() || (accepts_input && tab.focus_requested && !ui.ctx().text_edit_focused()) {
        tab.focus_requested = false;
        response.request_focus();
        ui.ctx().request_repaint();
    }
    if accepts_input && response.has_focus() {
        tab.focus_requested = false;
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                response.id,
                egui::EventFilter {
                    tab: true,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: true,
                },
            );
        });
    }

    // Resize terminal grid + 80ms debounced backend resize
    let pad = 8.0;
    let new_cols = (((rect.width() - pad * 2.0) / cell_w).floor() as u16).clamp(20, 300);
    let new_rows = (((rect.height() - pad * 2.0) / cell_h).floor() as u16).clamp(4, 120);
    if new_cols != tab.cols || new_rows != tab.rows {
        tab.cols = new_cols;
        tab.rows = new_rows;
        tab.engine().term.resize(TermDims {
            cols: new_cols as usize,
            lines: new_rows as usize,
        });
        if tab.interactive() && (tab.is_connecting || tab.is_connected) {
            tab.pending_resize = Some((new_cols, new_rows, Instant::now()));
        }
    }
    if tab.is_connected && let Some((_, _, since)) = tab.pending_resize {
        ui.ctx().request_repaint_after(RESIZE_DELAY.saturating_sub(since.elapsed()));
    }
    if tab.is_pinned && tab.defer_monitor {
        tab.resume_monitor();
    }

    // Mouse wheel: Ctrl+wheel zooms 9..28pt, plain wheel scrolls history
    if response.hovered() {
        let (ctrl, scroll_y) = ui.input(|i| (i.modifiers.ctrl, i.smooth_scroll_delta.y));
        if ctrl && scroll_y.abs() > 0.1 {
            let step = if scroll_y > 0.0 { 1.0 } else { -1.0 };
            tab.font_size = (tab.font_size + step).clamp(9.0, 28.0);
        } else if !ctrl && scroll_y.abs() > 1.0 {
            let delta_lines = (scroll_y / 16.0).round() as i32;
            if delta_lines != 0 {
                tab.engine().term.scroll_display(Scroll::Delta(delta_lines));
            }
        }
    }

    // Mouse selection (drag / double-click word / triple-click line)
    let pos_to_cell = |p: Pos2| -> (usize, usize) {
        let r = (((p.y - rect.top() - pad) / cell_h).floor() as isize)
            .clamp(0, tab.rows.saturating_sub(1) as isize) as usize;
        let c = (((p.x - rect.left() - pad) / cell_w).floor() as isize)
            .clamp(0, tab.cols.saturating_sub(1) as isize) as usize;
        (r, c)
    };
    if response.drag_started_by(egui::PointerButton::Primary)
        && let Some(p) = response.interact_pointer_pos()
    {
        let cell = pos_to_cell(p);
        tab.sel_start = Some(cell);
        tab.sel_end = Some(cell);
    } else if response.dragged_by(egui::PointerButton::Primary)
        && let Some(p) = response.interact_pointer_pos()
    {
        tab.sel_end = Some(pos_to_cell(p));
    } else if response.double_clicked()
        && let Some(p) = response.interact_pointer_pos()
    {
        let (r, c) = pos_to_cell(p);
        tab.sel_start = Some((r, c.saturating_sub(4)));
        tab.sel_end = Some((r, (c + 5).min(tab.cols as usize)));
    } else if response.clicked_by(egui::PointerButton::Secondary) {
        if let Some(sel) = tab.selected_text() {
            ui.ctx().copy_text(sel);
            tab.sel_start = None;
            tab.sel_end = None;
        }
    }

    let term_bg_argb = palette.get(idx::TERM_CONTENT_BG);
    let term_fg_argb = palette.get(idx::TERM_TEXT);
    let term_muted_argb = palette.get(idx::TERM_MUTED);
    let cursor_col = palette.color32(idx::TERM_CURSOR);

    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, term_bg_argb.to_color32());

    // Paint selection highlight
    if let (Some(a), Some(b)) = (tab.sel_start, tab.sel_end)
        && a != b
    {
        let (start, end) = if a <= b { (a, b) } else { (b, a) };
        let sel_fill = palette.color32(idx::SELECTED);
        for r in start.0..=end.0.min(tab.rows.saturating_sub(1) as usize) {
            let c0 = if r == start.0 { start.1 } else { 0 };
            let c1 = if r == end.0 { end.1 } else { tab.cols as usize };
            if c1 > c0 {
                let sr = Rect::from_min_max(
                    Pos2::new(rect.left() + pad + c0 as f32 * cell_w, rect.top() + pad + r as f32 * cell_h),
                    Pos2::new(rect.left() + pad + c1 as f32 * cell_w, rect.top() + pad + (r + 1) as f32 * cell_h),
                );
                painter.rect_filled(sr, 0.0, sel_fill);
            }
        }
    }

    // Render ANSI-colored terminal grid
    tab.engine();
    let content = tab.engine.as_ref().unwrap().term.renderable_content();
    let display_offset = content.display_offset as i32;
    let cursor_point = content.cursor.point;
    // Keep ANSI text runs on the PTY grid. A fallback font (e.g. CJK) can have
    // a different advance, so position the next run from its actual column.
    let mut cells = content.display_iter.peekable();
    while let Some(indexed) = cells.next() {
        let vr = indexed.point.line.0 + display_offset;
        let cell = indexed.cell;
        if !(0..i32::from(tab.rows)).contains(&vr)
            || cell.flags.contains(CellFlags::WIDE_CHAR_SPACER)
        {
            continue;
        }
        let (fg, bg) = resolve_terminal_cell_colors(
            cell.fg,
            cell.bg,
            cell.flags.contains(CellFlags::INVERSE),
            term_fg_argb,
            term_bg_argb,
            term_muted_argb,
        );
        let col = indexed.point.column.0;
        let mut width = if cell.flags.contains(CellFlags::WIDE_CHAR) { 2 } else { 1 };
        let mut text = String::new();
        if !cell.flags.intersects(CellFlags::HIDDEN | CellFlags::LEADING_WIDE_CHAR_SPACER) {
            text.push(cell.c);
            if let Some(marks) = cell.zerowidth() {
                text.extend(marks);
            } else if cell.c.is_ascii() && width == 1 {
                // Batch plain monospace text without one layout per character.
                while let Some(next) = cells.next_if(|n| {
                    n.point.line == indexed.point.line
                        && n.cell.c.is_ascii()
                        && n.cell.zerowidth().is_none()
                        && n.cell.flags == cell.flags
                        && n.cell.fg == cell.fg
                        && n.cell.bg == cell.bg
                }) {
                    text.push(next.cell.c);
                    width += 1;
                }
            }
        }
        let pos = rect.min + vec2(pad + col as f32 * cell_w, pad + vr as f32 * cell_h);
        if bg != term_bg_argb {
            let bounds = Rect::from_min_size(pos, vec2(width as f32 * cell_w, cell_h));
            painter.rect_filled(bounds, 0.0, bg.to_color32());
        }
        text.truncate(text.trim_end_matches(' ').len());
        if !text.is_empty() {
            let galley = painter.layout_no_wrap(text, font_id.clone(), fg.to_color32());
            painter.galley(pos, galley, fg.to_color32());
        }
    }

    // Cursor
    let cur_row = (cursor_point.line.0 + display_offset).max(0) as f32;
    let cur_col = cursor_point.column.0 as f32;
    let cursor_rect = Rect::from_min_size(
        Pos2::new(
            rect.left() + pad + cur_col * cell_w,
            rect.top() + pad + cur_row * cell_h,
        ),
        vec2(cell_w, cell_h),
    );
    let show_cursor = tab.is_connected
        && content.cursor.shape != ansi::CursorShape::Hidden
        && cur_row < f32::from(tab.rows);

    // Keyboard & egui 0.38 ImeEvent handling
    if accepts_input && response.has_focus() {
        // Keystrokes from the frame that triggered a tab/view change belong
        // to the previous input (which can be the SSH credentials form).
        let events = if response.gained_focus() {
            Vec::new()
        } else {
            ui.input(|i| i.events.clone())
        };
        for ev in events {
            match ev {
                Event::Paste(text) => {
                    if text.contains('\n') || text.contains('\r') {
                        *multiline_paste_out = Some(text);
                    } else {
                        tab.write_user_bytes(text.as_bytes());
                    }
                }
                Event::Copy => {
                    if let Some(sel) = tab.selected_text() {
                        ui.ctx().copy_text(sel);
                    } else if ui.input(|i| i.modifiers.ctrl && !i.modifiers.shift) {
                        // egui-winit translates Ctrl+C into Copy instead of a Key event.
                        tab.write_user_bytes(b"\x03");
                    }
                }
                Event::Ime(ime_ev) => match ime_ev {
                    ImeEvent::Preedit { text, active_range_chars } => {
                        let cell = tab.preedit.as_ref()
                            .map_or((cur_col as usize, cur_row as usize), |p| p.cell);
                        tab.preedit = (!text.is_empty()).then_some(preedit::Preedit {
                            text, active: active_range_chars, cell,
                        });
                    }
                    ImeEvent::Commit(committed) => {
                        tab.preedit = None;
                        if !committed.is_empty() {
                            tab.write_user_bytes(committed.as_bytes());
                        }
                    }
                    ImeEvent::DeleteSurrounding { before_chars, after_chars } => {
                        if let Some(preedit) = &mut tab.preedit {
                            preedit.delete_surrounding(before_chars, after_chars);
                            if preedit.text.is_empty() {
                                tab.preedit = None;
                            }
                        }
                    }
                    _ => {}
                },
                Event::Text(txt) if tab.preedit.is_none() => {
                    tab.write_user_bytes(txt.as_bytes());
                }
                Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } if tab.preedit.is_none() => {
                    if let Some(seq) = map_key_to_vt(key, modifiers) {
                        tab.write_user_bytes(seq);
                    }
                }
                _ => {}
            }
        }

        let ime_anchor = tab.preedit.as_ref().map_or(cursor_rect, |preedit| {
            let grid = Rect::from_min_size(
                rect.min + vec2(pad, pad),
                vec2(cell_w * f32::from(tab.cols), cell_h * f32::from(tab.rows)),
            );
            preedit.paint(&painter, palette, font_id, grid, vec2(cell_w, cell_h))
        });
        ui.ctx().output_mut(|o| {
            o.ime = Some(IMEOutput {
                rect,
                cursor_rect: ime_anchor,
                purpose: Default::default(),
                should_interrupt_composition: false,
            });
        });
    } else {
        if input_enabled && response.has_focus()
            && ui.input(|i| i.events.contains(&Event::Copy))
            && let Some(sel) = tab.selected_text()
        {
            ui.ctx().copy_text(sel);
        }
        tab.preedit = None;
    }

    if show_cursor && tab.preedit.is_none() {
        if response.has_focus() {
            painter.rect_filled(
                Rect::from_min_size(cursor_rect.min, vec2(2.5, cell_h)),
                0.0,
                cursor_col,
            );
        } else {
            painter.rect_stroke(
                cursor_rect,
                0.0,
                Stroke::new(1.0, cursor_col),
                egui::StrokeKind::Inside,
            );
        }
    }

    // Optional bottom inline IME fallback input bar
    if tab.use_fallback_input_bar && tab.interactive() {
        egui::Frame::new()
            .fill(palette.color32(idx::SUB_CARD))
            .inner_margin(Margin::symmetric(10, 4))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("中文输入:").size(11.5).color(palette.color32(idx::MUTED)));
                    let ed = ui.add(
                        egui::TextEdit::singleline(&mut tab.fallback_input_buf)
                            .desired_width((ui.available_width() - 90.0).max(160.0))
                            .hint_text("输入中文或命令后按回车发送至终端"),
                    );
                    let enter = ed.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    if (primary_button(ui, palette, "发送", vec2(54.0, 24.0)).clicked() || enter)
                        && !tab.fallback_input_buf.is_empty()
                    {
                        let s = std::mem::take(&mut tab.fallback_input_buf);
                        tab.write_user_bytes(s.as_bytes());
                        tab.write_user_bytes(b"\r");
                        ed.request_focus();
                    }
                });
            });
    }

    // (Bottom status bar is now rendered outside TermWindowCard matching 02_terminal.png!)
}

/// Shared v1.8.5 `DesignSystem.xaml` frameless sheet modal helper (dimmed backdrop + rounded shadow card + vector-icon header).
fn show_sheet_modal(
    ctx: &Context,
    palette: &Palette52,
    id_salt: &str,
    icon: IconId,
    icon_color: Color32,
    title: &str,
    width: f32,
    closable: bool,
    body: impl FnOnce(&mut Ui),
) -> bool {
    let mut closed = false;
    let screen = ctx.content_rect();

    let (ent_op, ent_y) = serialtool_ui::animate_entrance(
        ctx,
        Id::NULL.with(id_salt).with("modal_ent"),
        true,
        -10.0,
        0.16,
        0.18,
    );
    let scrim_alpha = ((if palette.is_dark_theme() { 110.0 } else { 64.0 }) * ent_op)
        .round()
        .clamp(0.0, 255.0) as u8;

    // Subtle translucent modal backdrop scrim blocking clicks behind modal
    egui::Area::new(Id::NULL.with(id_salt).with("scrim"))
        .order(Order::Middle)
        .fade_in(false)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let (r, _) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter()
                .rect_filled(r, 0.0, Color32::from_black_alpha(scrim_alpha));
        });

    egui::Area::new(Id::NULL.with(id_salt).with("sheet"))
        .order(Order::Foreground)
        .fade_in(false)
        .anchor(Align2::CENTER_CENTER, vec2(0.0, ent_y))
        .show(ctx, |ui| {
            ui.multiply_opacity(ent_op);
            ui.style_mut().text_styles.insert(
                egui::TextStyle::Body,
                FontId::new(13.0, FontFamily::Proportional),
            );
            egui::Frame::new()
                .fill(palette.color32(idx::POP_BG))
                .stroke(Stroke::new(1.0, palette.color32(idx::BORDER)))
                .corner_radius(CornerRadius::same(16))
                .inner_margin(Margin::same(14))
                .shadow(ui.style().visuals.popup_shadow)
                .show(ui, |ui| {
                    let sheet_w = width.min((screen.width() - 32.0).max(320.0));
                    ui.set_min_width(sheet_w);
                    ui.set_max_width(sheet_w);
                    // Header row (locked to sheet_w so `×` is always flush top-right!)
                    ui.allocate_ui_with_layout(
                        vec2(sheet_w, 26.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.set_min_width(sheet_w);
                            let (ir, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                            paint_icon(ui, ir.center(), 15.5, icon, icon_color);
                            ui.label(
                                RichText::new(title)
                                    .size(13.5)
                                    .strong()
                                    .color(palette.color32(idx::TEXT)),
                            );
                            if closable {
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if borderless_icon_btn(
                                        ui,
                                        palette,
                                        IconId::Xmark,
                                        26.0,
                                        12.0,
                                        "关闭 (Esc)",
                                        false,
                                        false,
                                    )
                                    .clicked()
                                    {
                                        closed = true;
                                    }
                                });
                            }
                        },
                    );
                    ui.add_space(10.0);
                    body(ui);
                });
        });

    if closable && ctx.input(|i| i.key_pressed(Key::Escape)) {
        closed = true;
    }
    closed
}

fn draw_multiline_paste_modal(
    ctx: &Context,
    palette: &Palette52,
    state: &mut TerminalWorkspaceState,
) {
    let Some(ref pending) = state.pending_multiline_paste.clone() else {
        return;
    };
    let line_count = pending.lines().count();
    let mut confirm = false;
    let mut cancel = false;

    let esc_closed = show_sheet_modal(
        ctx,
        palette,
        "modal_multiline_paste",
        IconId::Warn,
        palette.color32(idx::WARN),
        "确认多行粘贴",
        420.0,
        true,
        |ui| {
            palette.card_frame().inner_margin(Margin::same(14)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new(format!(
                        "剪贴板包含 {line_count} 行文本，直接粘贴可能立即逐行执行命令。确认发送到当前终端？"
                    ))
                    .size(12.5)
                    .color(palette.color32(idx::TEXT)),
                );
                ui.add_space(8.0);
                let preview: String = pending.chars().take(240).collect();
                palette.subcard_frame().inner_margin(Margin::same(9)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new(preview)
                            .monospace()
                            .size(11.5)
                            .color(palette.color32(idx::MUTED)),
                    );
                });
            });
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if icon_text_button(
                        ui,
                        palette,
                        ButtonKind::Primary,
                        None,
                        "确认粘贴",
                        vec2(92.0, 32.0),
                    )
                    .clicked()
                    {
                        confirm = true;
                    }
                    if icon_text_button(
                        ui,
                        palette,
                        ButtonKind::Ghost,
                        None,
                        "取消",
                        vec2(74.0, 32.0),
                    )
                    .clicked()
                    {
                        cancel = true;
                    }
                });
            });
        },
    );

    if confirm {
        if let Some(txt) = state.pending_multiline_paste.take()
            && let Some(tab) = state.tabs.get_mut(state.active_tab_idx)
        {
            tab.write_user_bytes(txt.as_bytes());
        }
    } else if cancel || esc_closed {
        state.pending_multiline_paste = None;
    }
}

fn draw_ssh_connect_modal(
    ctx: &Context,
    palette: &Palette52,
    perf: &PerformanceProfile,
    state: &mut TerminalWorkspaceState,
    out: &mut TerminalViewOutput,
) {
    if !state.ssh_dialog.open {
        return;
    }
    let mut do_connect = false;
    let mut do_cancel = false;

    let esc_closed = show_sheet_modal(
        ctx,
        palette,
        "modal_ssh_connect",
        IconId::Globe,
        palette.color32(idx::TINT_TEXT),
        "新建 SSH 会话",
        436.0,
        true,
        |ui| {
            let d = &mut state.ssh_dialog;
            let lbl_w = 54.0;
            let auth_opts = ["密码", "私钥"];

            palette
                .card_frame()
                .inner_margin(Margin::symmetric(14, 12))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let inner_w = ui.available_width();
                    let field_w = (inner_w - lbl_w - 8.0).max(180.0);

                    // Row 0: 名称
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.add_sized(
                            vec2(lbl_w, 30.0),
                            egui::Label::new(
                                RichText::new("名称").color(palette.color32(idx::MUTED)),
                            ),
                        );
                        ui.add_sized(
                            vec2(field_w, 30.0),
                            egui::TextEdit::singleline(&mut d.favorite_name)
                                .hint_text("留空则使用 user@host"),
                        );
                    });
                    ui.add_space(6.0);

                    // Row 1: 主机 + 端口
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.add_sized(
                            vec2(lbl_w, 30.0),
                            egui::Label::new(
                                RichText::new("主机").color(palette.color32(idx::MUTED)),
                            ),
                        );
                        let host_w = (field_w - 108.0).max(120.0);
                        ui.add_sized(
                            vec2(host_w, 30.0),
                            egui::TextEdit::singleline(&mut d.host)
                                .hint_text("主机 IP 或域名"),
                        );
                        ui.label(RichText::new("端口").color(palette.color32(idx::MUTED)));
                        ui.add_sized(
                            vec2(64.0, 30.0),
                            egui::TextEdit::singleline(&mut d.port)
                                .align(Align2::CENTER_CENTER)
                                .font(FontId::monospace(12.5)),
                        );
                    });
                    ui.add_space(6.0);

                    // Row 2: 用户名
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.add_sized(
                            vec2(lbl_w, 30.0),
                            egui::Label::new(
                                RichText::new("用户名").color(palette.color32(idx::MUTED)),
                            ),
                        );
                        ui.add_sized(
                            vec2(field_w, 30.0),
                            egui::TextEdit::singleline(&mut d.user).hint_text("root"),
                        );
                    });
                    ui.add_space(6.0);

                    // Row 3: 认证 (`PasswordBox` / `AuthBox` styled_combo)
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.add_sized(
                            vec2(lbl_w, 30.0),
                            egui::Label::new(
                                RichText::new("认证").color(palette.color32(idx::MUTED)),
                            ),
                        );
                        let pw_w = (field_w - 92.0).max(110.0);
                        if d.auth_index == 0 {
                            ui.add_sized(
                                vec2(pw_w, 30.0),
                                egui::TextEdit::singleline(&mut d.password)
                                    .password(true)
                                    .hint_text("登录密码（不落盘）"),
                            );
                        } else {
                            ui.add_sized(
                                vec2(pw_w, 30.0),
                                egui::TextEdit::singleline(&mut d.key_passphrase)
                                    .password(true)
                                    .hint_text("私钥口令（无口令可留空）"),
                            );
                        }
                        styled_combo(
                            ui,
                            palette,
                            "modal_ssh_auth_combo",
                            auth_opts[d.auth_index.min(1)],
                            "密码",
                            &auth_opts,
                            &mut d.auth_index,
                            84.0,
                            30.0,
                            true,
                        );
                    });

                    // Row 4: 私钥路径 (only when KeyFile auth selected)
                    if d.auth_index == 1 {
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            ui.add_sized(
                                vec2(lbl_w, 30.0),
                                egui::Label::new(
                                    RichText::new("私钥").color(palette.color32(idx::MUTED)),
                                ),
                            );
                            let kp_w = (field_w - 68.0).max(120.0);
                            ui.add_sized(
                                vec2(kp_w, 30.0),
                                egui::TextEdit::singleline(&mut d.key_path)
                                    .hint_text("id_ed25519 / OpenSSH / PEM"),
                            );
                            if icon_text_button(
                                ui,
                                palette,
                                ButtonKind::Tinted,
                                None,
                                "浏览…",
                                vec2(60.0, 30.0),
                            )
                            .clicked()
                            {
                                out.browse_ssh_key = true;
                            }
                        });
                    }

                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        rounded_checkbox(ui, palette, &mut d.save_favorite);
                        ui.label(
                            RichText::new("保存到会话列表（不含密码/口令）")
                                .size(12.0)
                                .color(palette.color32(idx::TEXT)),
                        );
                    });
                });

            if let Some(ref err) = d.error {
                ui.add_space(7.0);
                ui.label(RichText::new(err).size(12.0).color(palette.color32(idx::ERR)));
            }

            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if icon_text_button(
                        ui,
                        palette,
                        ButtonKind::Primary,
                        None,
                        "连接",
                        vec2(88.0, 32.0),
                    )
                    .clicked()
                    {
                        do_connect = true;
                    }
                    if icon_text_button(
                        ui,
                        palette,
                        ButtonKind::Ghost,
                        None,
                        "取消",
                        vec2(74.0, 32.0),
                    )
                    .clicked()
                    {
                        do_cancel = true;
                    }
                });
            });
        },
    );

    if esc_closed || do_cancel {
        state.ssh_dialog.open = false;
    }
    if do_connect {
        let port = state.ssh_dialog.port.trim().parse::<u16>().unwrap_or(22);
        if state.ssh_dialog.host.trim().is_empty() || state.ssh_dialog.user.trim().is_empty() {
            state.ssh_dialog.error = Some("请填写主机地址与用户名".into());
        } else {
            let cfg = SshConfig {
                host: state.ssh_dialog.host.trim().to_owned(),
                port,
                username: state.ssh_dialog.user.trim().to_owned(),
                password: if state.ssh_dialog.auth_index == 0 {
                    Some(state.ssh_dialog.password.clone())
                } else {
                    None
                },
                key_file_path: if state.ssh_dialog.auth_index == 1 {
                    Some(PathBuf::from(state.ssh_dialog.key_path.trim()))
                } else {
                    None
                },
                key_passphrase: if state.ssh_dialog.auth_index == 1
                    && !state.ssh_dialog.key_passphrase.is_empty()
                {
                    Some(state.ssh_dialog.key_passphrase.clone())
                } else {
                    None
                },
                cols: 100,
                rows: 28,
            };
            if state.ssh_dialog.save_favorite {
                let name = if state.ssh_dialog.favorite_name.trim().is_empty() {
                    format!("{}@{}", cfg.username, cfg.host)
                } else {
                    state.ssh_dialog.favorite_name.trim().to_owned()
                };
                state.saved_sessions.retain(|s| s.name != name);
                state.saved_sessions.push(SavedSessionDto {
                    name,
                    kind: "ssh".into(),
                    host: cfg.host.clone(),
                    port: i32::from(cfg.port),
                    user: cfg.username.clone(),
                    auth_index: state.ssh_dialog.auth_index as i32,
                    key_path: state.ssh_dialog.key_path.clone(),
                    notes: String::new(),
                    extra: Default::default(),
                });
                state.selected_saved_idx = Some(state.saved_sessions.len() - 1);
                out.saved_sessions_changed = true;
            }
            state.ssh_dialog.open = false;
            state.open_ssh_tab(cfg, ctx, perf.terminal_scrollback());
        }
    }
}

fn draw_telnet_connect_modal(
    ctx: &Context,
    palette: &Palette52,
    perf: &PerformanceProfile,
    state: &mut TerminalWorkspaceState,
    out: &mut TerminalViewOutput,
) {
    if !state.telnet_dialog.open {
        return;
    }
    let mut do_connect = false;
    let mut do_cancel = false;

    let esc_closed = show_sheet_modal(
        ctx,
        palette,
        "modal_telnet_connect",
        IconId::Telnet,
        palette.color32(idx::TINT_TEXT),
        "新建 Telnet 会话",
        388.0,
        true,
        |ui| {
            let d = &mut state.telnet_dialog;
            let lbl_w = 46.0;
            palette
                .card_frame()
                .inner_margin(Margin::symmetric(14, 12))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let field_w = (ui.available_width() - lbl_w - 8.0).max(160.0);

                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.add_sized(
                            vec2(lbl_w, 30.0),
                            egui::Label::new(
                                RichText::new("名称").color(palette.color32(idx::MUTED)),
                            ),
                        );
                        ui.add_sized(
                            vec2(field_w, 30.0),
                            egui::TextEdit::singleline(&mut d.favorite_name)
                                .hint_text("留空则使用 host:port"),
                        );
                    });
                    ui.add_space(6.0);

                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.add_sized(
                            vec2(lbl_w, 30.0),
                            egui::Label::new(
                                RichText::new("主机").color(palette.color32(idx::MUTED)),
                            ),
                        );
                        let host_w = (field_w - 108.0).max(110.0);
                        ui.add_sized(
                            vec2(host_w, 30.0),
                            egui::TextEdit::singleline(&mut d.host)
                                .hint_text("主机 IP 或域名"),
                        );
                        ui.label(RichText::new("端口").color(palette.color32(idx::MUTED)));
                        ui.add_sized(
                            vec2(64.0, 30.0),
                            egui::TextEdit::singleline(&mut d.port)
                                .align(Align2::CENTER_CENTER)
                                .font(FontId::monospace(12.5)),
                        );
                    });

                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        rounded_checkbox(ui, palette, &mut d.save_favorite);
                        ui.label(
                            RichText::new("保存到会话列表")
                                .size(12.0)
                                .color(palette.color32(idx::TEXT)),
                        );
                    });
                });

            if let Some(ref err) = d.error {
                ui.add_space(7.0);
                ui.label(RichText::new(err).size(12.0).color(palette.color32(idx::ERR)));
            }

            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if icon_text_button(
                        ui,
                        palette,
                        ButtonKind::Primary,
                        None,
                        "连接",
                        vec2(88.0, 32.0),
                    )
                    .clicked()
                    {
                        do_connect = true;
                    }
                    if icon_text_button(
                        ui,
                        palette,
                        ButtonKind::Ghost,
                        None,
                        "取消",
                        vec2(74.0, 32.0),
                    )
                    .clicked()
                    {
                        do_cancel = true;
                    }
                });
            });
        },
    );

    if esc_closed || do_cancel {
        state.telnet_dialog.open = false;
    }
    if do_connect {
        let port = state.telnet_dialog.port.trim().parse::<u16>().unwrap_or(23);
        if state.telnet_dialog.host.trim().is_empty() {
            state.telnet_dialog.error = Some("请填写目标主机地址".into());
        } else {
            let cfg = TelnetConfig::new(state.telnet_dialog.host.trim(), port);
            if state.telnet_dialog.save_favorite {
                let name = if state.telnet_dialog.favorite_name.trim().is_empty() {
                    format!("{}:{}", cfg.host, cfg.port)
                } else {
                    state.telnet_dialog.favorite_name.trim().to_owned()
                };
                state.saved_sessions.retain(|s| s.name != name);
                state.saved_sessions.push(SavedSessionDto {
                    name,
                    kind: "telnet".into(),
                    host: cfg.host.clone(),
                    port: i32::from(cfg.port),
                    user: String::new(),
                    auth_index: 0,
                    key_path: String::new(),
                    notes: String::new(),
                    extra: Default::default(),
                });
                state.selected_saved_idx = Some(state.saved_sessions.len() - 1);
                out.saved_sessions_changed = true;
            }
            state.telnet_dialog.open = false;
            state.open_telnet_tab(cfg, ctx, perf.terminal_scrollback());
        }
    }
}

fn draw_rtt_connect_modal(
    ctx: &Context,
    palette: &Palette52,
    perf: &PerformanceProfile,
    state: &mut TerminalWorkspaceState,
    out: &mut TerminalViewOutput,
) {
    if !state.rtt_dialog.open {
        return;
    }
    let mut do_connect = false;
    let mut do_cancel = false;
    let mut do_rescan = false;

    let esc_closed = show_sheet_modal(
        ctx,
        palette,
        "modal_rtt_connect",
        IconId::Cpu,
        palette.color32(idx::TINT_TEXT),
        "新建 RTT 会话",
        452.0,
        true,
        |ui| {
            let d = &mut state.rtt_dialog;
            let lbl_w = 64.0;
            let iface_opts = ["SWD", "JTAG"];

            // Top probe detection SubCard (`RttConnectDialog.xaml`)
            palette
                .subcard_frame()
                .inner_margin(Margin::symmetric(10, 7))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let (status_txt, status_col) = if d.scan_in_flight {
                            ("正在检测 J-Link 探针…".to_owned(), palette.color32(idx::TINT_TEXT))
                        } else if let Some(ref res) = d.scan_result {
                            (
                                res.diagnostic_message.clone(),
                                if res.probes.is_empty() {
                                    palette.color32(idx::WARN)
                                } else {
                                    palette.ok_text_color()
                                },
                            )
                        } else {
                            ("等待检测本机 J-Link 探针".to_owned(), palette.color32(idx::MUTED))
                        };
                        ui.label(RichText::new(status_txt).size(11.8).color(status_col));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if icon_text_button(
                                ui,
                                palette,
                                ButtonKind::Ghost,
                                Some(IconId::Refresh),
                                "重扫",
                                vec2(58.0, 24.0),
                            )
                            .clicked()
                            {
                                do_rescan = true;
                            }
                        });
                    });
                });
            ui.add_space(9.0);

            palette
                .card_frame()
                .inner_margin(Margin::symmetric(14, 12))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let field_w = (ui.available_width() - lbl_w - 8.0).max(180.0);

                    // Row 0: 名称
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.add_sized(
                            vec2(lbl_w, 30.0),
                            egui::Label::new(
                                RichText::new("名称").color(palette.color32(idx::MUTED)),
                            ),
                        );
                        ui.add_sized(
                            vec2(field_w, 30.0),
                            egui::TextEdit::singleline(&mut d.favorite_name)
                                .hint_text("留空则用 器件 · RTT通道"),
                        );
                    });
                    ui.add_space(6.0);

                    // Row 1: 器件 + SWD/JTAG combo
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.add_sized(
                            vec2(lbl_w, 30.0),
                            egui::Label::new(
                                RichText::new("器件").color(palette.color32(idx::MUTED)),
                            ),
                        );
                        let dev_w = (field_w - 92.0).max(120.0);
                        ui.add_sized(
                            vec2(dev_w, 30.0),
                            egui::TextEdit::singleline(&mut d.device)
                                .font(FontId::monospace(12.5))
                                .hint_text("如 nRF52840_xxAA / STM32F407VG"),
                        );
                        styled_combo(
                            ui,
                            palette,
                            "modal_rtt_iface",
                            iface_opts[d.iface_idx.min(1)],
                            "SWD",
                            &iface_opts,
                            &mut d.iface_idx,
                            84.0,
                            30.0,
                            true,
                        );
                    });
                    ui.add_space(6.0);

                    // Row 2: 探针 S/N (probe picker + manual S/N)
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.add_sized(
                            vec2(lbl_w, 30.0),
                            egui::Label::new(
                                RichText::new("探针 S/N").color(palette.color32(idx::MUTED)),
                            ),
                        );
                        if let Some(ref res) = d.scan_result
                            && !res.probes.is_empty()
                        {
                            let mut labels: Vec<String> = vec!["自动选择默认探针".into()];
                            let mut sns: Vec<String> = vec![String::new()];
                            for p in &res.probes {
                                labels.push(p.display_name.clone());
                                sns.push(p.serial_number.to_string());
                            }
                            let label_refs: Vec<&str> =
                                labels.iter().map(String::as_str).collect();
                            let mut sel_i = sns
                                .iter()
                                .position(|s| s == &d.selected_sn)
                                .unwrap_or(0);
                            if styled_combo(
                                ui,
                                palette,
                                "modal_rtt_probe_combo",
                                label_refs[sel_i],
                                "自动选择默认探针",
                                &label_refs,
                                &mut sel_i,
                                field_w,
                                30.0,
                                true,
                            ) {
                                d.selected_sn = sns[sel_i].clone();
                            }
                        } else {
                            ui.add_sized(
                                vec2(field_w, 30.0),
                                egui::TextEdit::singleline(&mut d.selected_sn)
                                    .font(FontId::monospace(12.5))
                                    .hint_text("留空 = 默认 USB 探针"),
                            );
                        }
                    });
                    ui.add_space(6.0);

                    // Row 3: 速度 (kHz) + 通道
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.add_sized(
                            vec2(lbl_w, 30.0),
                            egui::Label::new(
                                RichText::new("速度").color(palette.color32(idx::MUTED)),
                            ),
                        );
                        let mut spd_s = d.speed_khz.to_string();
                        if ui
                            .add_sized(
                                vec2(96.0, 30.0),
                                egui::TextEdit::singleline(&mut spd_s)
                                    .align(Align2::CENTER_CENTER)
                                    .font(FontId::monospace(12.5)),
                            )
                            .changed()
                            && let Ok(v) = spd_s.trim().parse::<i32>()
                        {
                            d.speed_khz = v.clamp(1, 50_000);
                        }
                        ui.label(RichText::new("kHz").color(palette.color32(idx::MUTED)));
                        ui.add_space(8.0);
                        ui.label(RichText::new("通道").color(palette.color32(idx::MUTED)));
                        let ch_opts = ["0", "1", "2", "3"];
                        let mut ch_i = (d.channel.clamp(0, 3)) as usize;
                        if styled_combo(
                            ui,
                            palette,
                            "modal_rtt_ch_combo",
                            ch_opts[ch_i],
                            "0",
                            &ch_opts,
                            &mut ch_i,
                            64.0,
                            30.0,
                            false,
                        ) {
                            d.channel = ch_i as i32;
                        }
                    });

                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        rounded_checkbox(ui, palette, &mut d.reset_target);
                        ui.label(
                            RichText::new("连接后复位目标并运行（推荐：目标停机自愈）")
                                .size(12.0)
                                .color(palette.color32(idx::TEXT)),
                        );
                    });
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        rounded_checkbox(ui, palette, &mut d.save_favorite);
                        ui.label(
                            RichText::new("保存到会话列表")
                                .size(12.0)
                                .color(palette.color32(idx::TEXT)),
                        );
                    });
                });

            if let Some(ref err) = d.error {
                ui.add_space(7.0);
                ui.label(RichText::new(err).size(12.0).color(palette.color32(idx::ERR)));
            }

            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if icon_text_button(
                        ui,
                        palette,
                        ButtonKind::Primary,
                        None,
                        "连接",
                        vec2(88.0, 32.0),
                    )
                    .clicked()
                    {
                        do_connect = true;
                    }
                    if icon_text_button(
                        ui,
                        palette,
                        ButtonKind::Ghost,
                        None,
                        "取消",
                        vec2(74.0, 32.0),
                    )
                    .clicked()
                    {
                        do_cancel = true;
                    }
                });
            });
        },
    );

    if esc_closed || do_cancel {
        state.rtt_dialog.open = false;
    }
    if do_rescan {
        state.rtt_dialog.trigger_async_scan(ctx);
    }
    if do_connect {
        if state.rtt_dialog.device.trim().is_empty() {
            state.rtt_dialog.error =
                Some("请填写目标芯片型号（如 STM32F407VG / nRF52840_xxAA）".into());
        } else {
            let sn = state.rtt_dialog.selected_sn.trim().parse::<u32>().ok();
            let cfg = RttConfig {
                device: state.rtt_dialog.device.trim().to_owned(),
                speed_khz: state.rtt_dialog.speed_khz.clamp(1, 50_000),
                interface: state.rtt_dialog.iface_idx as i32,
                channel: state.rtt_dialog.channel.clamp(0, 15),
                control_block_address: None,
                serial_number: sn,
                reset_target: state.rtt_dialog.reset_target,
            };
            state.rtt_last = RttLastUsedDto {
                device: cfg.device.clone(),
                speed_khz: cfg.speed_khz,
                iface: cfg.interface,
                channel: cfg.channel,
                reset: cfg.reset_target,
                sn: state.rtt_dialog.selected_sn.clone(),
                extra: Default::default(),
            };
            out.rtt_last_changed = true;
            if state.rtt_dialog.save_favorite {
                let name = if state.rtt_dialog.favorite_name.trim().is_empty() {
                    format!("RTT {}", cfg.device)
                } else {
                    state.rtt_dialog.favorite_name.trim().to_owned()
                };
                state.saved_sessions.retain(|s| s.name != name);
                state.saved_sessions.push(SavedSessionDto {
                    name,
                    kind: "rtt".into(),
                    host: cfg.device.clone(),
                    port: cfg.speed_khz,
                    user: state.rtt_dialog.selected_sn.clone(),
                    auth_index: cfg.interface,
                    key_path: String::new(),
                    notes: String::new(),
                    extra: Default::default(),
                });
                state.selected_saved_idx = Some(state.saved_sessions.len() - 1);
                out.saved_sessions_changed = true;
            }
            state.rtt_dialog.open = false;
            state.open_rtt_tab(cfg, ctx, perf.terminal_scrollback());
        }
    }
}

pub(crate) fn draw_host_key_confirm_modal(
    ctx: &Context,
    palette: &Palette52,
    state: &mut TerminalWorkspaceState,
) {
    let Some(ref ch) = state.pending_host_key else {
        return;
    };
    let host = ch.host.clone();
    let port = ch.port;
    let algo = ch.algorithm.clone();
    let fp = ch.fingerprint_sha256.clone();
    let changed = ch.changed;

    let mut decision: Option<HostKeyDecision> = None;
    let esc_closed = show_sheet_modal(
        ctx,
        palette,
        "modal_hostkey_confirm",
        if changed { IconId::Warn } else { IconId::Shield },
        if changed {
            palette.color32(idx::ERR)
        } else {
            palette.color32(idx::TINT_TEXT)
        },
        "主机指纹确认",
        500.0,
        true,
        |ui| {
            palette
                .card_frame()
                .inner_margin(Margin::symmetric(16, 14))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new(if changed {
                            "主机公钥指纹已变更 — 存在安全风险！"
                        } else {
                            "首次连接到该服务器"
                        })
                        .size(14.5)
                        .strong()
                        .color(if changed {
                            palette.color32(idx::ERR)
                        } else {
                            palette.color32(idx::TEXT)
                        }),
                    );

                    if changed {
                        ui.add_space(8.0);
                        egui::Frame::new()
                            .fill(palette.color32(idx::DANGER_BG))
                            .stroke(Stroke::new(1.0, palette.color32(idx::ERR)))
                            .corner_radius(CornerRadius::same(9))
                            .inner_margin(Margin::symmetric(10, 8))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    let (ir, _) =
                                        ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                                    paint_icon(
                                        ui,
                                        ir.center(),
                                        15.5,
                                        IconId::Warn,
                                        palette.color32(idx::ERR),
                                    );
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(
                                                "远程主机的公钥指纹与本地 Config/known_hosts.json 记录不一致！可能是目标设备重装系统，也可能存在中间人攻击，请核对后再继续。",
                                            )
                                            .size(12.0)
                                            .strong()
                                            .color(palette.color32(idx::ERR)),
                                        )
                                        .wrap(),
                                    );
                                });
                            });
                    }

                    ui.add_space(10.0);
                    palette
                        .subcard_frame()
                        .inner_margin(Margin::symmetric(11, 9))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            let lbl_w = 42.0;
                            ui.horizontal(|ui| {
                                ui.allocate_ui_with_layout(
                                    vec2(lbl_w, 20.0),
                                    Layout::left_to_right(Align::Center),
                                    |ui| {
                                        ui.label(
                                            RichText::new("主机")
                                                .color(palette.color32(idx::MUTED)),
                                        );
                                    },
                                );
                                ui.label(
                                    RichText::new(format!("{host}:{port}"))
                                        .strong()
                                        .color(palette.color32(idx::TEXT)),
                                );
                            });
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.allocate_ui_with_layout(
                                    vec2(lbl_w, 20.0),
                                    Layout::left_to_right(Align::Center),
                                    |ui| {
                                        ui.label(
                                            RichText::new("算法")
                                                .color(palette.color32(idx::MUTED)),
                                        );
                                    },
                                );
                                ui.label(
                                    RichText::new(&algo).color(palette.color32(idx::TEXT)),
                                );
                            });
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.allocate_ui_with_layout(
                                    vec2(lbl_w, 20.0),
                                    Layout::left_to_right(Align::Center),
                                    |ui| {
                                        ui.label(
                                            RichText::new("指纹")
                                                .color(palette.color32(idx::MUTED)),
                                        );
                                    },
                                );
                                let fp_w = (ui.available_width() - 96.0).max(160.0);
                                ui.allocate_ui_with_layout(
                                    vec2(fp_w, 22.0),
                                    Layout::left_to_right(Align::Center),
                                    |ui| {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(&fp)
                                                    .monospace()
                                                    .size(11.0)
                                                    .color(palette.color32(idx::TEXT)),
                                            )
                                            .truncate(),
                                        );
                                    },
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if icon_text_button(
                                        ui,
                                        palette,
                                        ButtonKind::Ghost,
                                        Some(IconId::Copy),
                                        "复制指纹",
                                        vec2(84.0, 26.0),
                                    )
                                    .clicked()
                                    {
                                        ui.ctx().copy_text(fp.clone());
                                    }
                                });
                            });
                        });

                    ui.add_space(10.0);
                    ui.label(
                        RichText::new("接受后指纹将保存到 Config/known_hosts.json，之后连接不再询问。")
                            .size(12.0)
                            .color(palette.color32(idx::MUTED)),
                    );
                });

            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if icon_text_button(
                        ui,
                        palette,
                        if changed {
                            ButtonKind::Danger
                        } else {
                            ButtonKind::Primary
                        },
                        None,
                        if changed {
                            "仍要信任（覆盖旧指纹）"
                        } else {
                            "信任并连接"
                        },
                        vec2(if changed { 166.0 } else { 108.0 }, 32.0),
                    )
                    .clicked()
                    {
                        decision = Some(HostKeyDecision::TrustAndSave);
                    }
                    if icon_text_button(
                        ui,
                        palette,
                        ButtonKind::Subtle,
                        None,
                        "仅本次允许",
                        vec2(92.0, 32.0),
                    )
                    .clicked()
                    {
                        decision = Some(HostKeyDecision::AcceptOnce);
                    }
                    if icon_text_button(
                        ui,
                        palette,
                        ButtonKind::Ghost,
                        None,
                        "拒绝",
                        vec2(74.0, 32.0),
                    )
                    .clicked()
                    {
                        decision = Some(HostKeyDecision::Reject);
                    }
                });
            });
        },
    );

    if esc_closed && decision.is_none() {
        decision = Some(HostKeyDecision::Reject);
    }

    if let Some(dec) = decision
        && let Some(ch) = state.pending_host_key.take()
    {
        let _ = ch.responder.send(dec);
    }
}

fn build_saved_dto_from_tab(tab: &TerminalSessionTab, name: &str) -> Option<SavedSessionDto> {
    let clean_name = if name.trim().is_empty() {
        tab.title.clone()
    } else {
        name.trim().to_owned()
    };
    match tab.reconnect_spec.as_ref()? {
        ReconnectSpec::Ssh(cfg) => Some(SavedSessionDto {
            name: clean_name,
            kind: "ssh".into(),
            host: cfg.host.clone(),
            port: i32::from(cfg.port),
            user: cfg.username.clone(),
            auth_index: if cfg.key_file_path.is_some() { 1 } else { 0 },
            key_path: cfg
                .key_file_path
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            notes: String::new(),
            extra: Default::default(),
        }),
        ReconnectSpec::Telnet(cfg) => Some(SavedSessionDto {
            name: clean_name,
            kind: "telnet".into(),
            host: cfg.host.clone(),
            port: i32::from(cfg.port),
            user: String::new(),
            auth_index: 0,
            key_path: String::new(),
            notes: String::new(),
            extra: Default::default(),
        }),
        ReconnectSpec::Rtt(cfg) => Some(SavedSessionDto {
            name: clean_name,
            kind: "rtt".into(),
            host: cfg.device.clone(),
            port: cfg.speed_khz,
            user: cfg.serial_number.map(|n| n.to_string()).unwrap_or_default(),
            auth_index: cfg.interface,
            key_path: String::new(),
            notes: String::new(),
            extra: Default::default(),
        }),
        ReconnectSpec::LocalShell(_) => None,
    }
}

fn map_key_to_vt(key: Key, mods: Modifiers) -> Option<&'static [u8]> {
    if mods.ctrl {
        return match key {
            Key::C => Some(b"\x03"),
            Key::D => Some(b"\x04"),
            Key::L => Some(b"\x0c"),
            Key::Z => Some(b"\x1a"),
            _ => None,
        };
    }
    match key {
        Key::Enter => Some(b"\r"),
        Key::Backspace => Some(b"\x7f"),
        Key::Tab => Some(b"\t"),
        Key::Escape => Some(b"\x1b"),
        Key::ArrowUp => Some(b"\x1b[A"),
        Key::ArrowDown => Some(b"\x1b[B"),
        Key::ArrowRight => Some(b"\x1b[C"),
        Key::ArrowLeft => Some(b"\x1b[D"),
        Key::Home => Some(b"\x1b[H"),
        Key::End => Some(b"\x1b[F"),
        Key::PageUp => Some(b"\x1b[5~"),
        Key::PageDown => Some(b"\x1b[6~"),
        Key::Delete => Some(b"\x1b[3~"),
        _ => None,
    }
}
