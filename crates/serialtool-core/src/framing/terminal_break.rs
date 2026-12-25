//! Main-connection terminal view frame-break synchronization state machine.
//!
//! 1:1 port of `SerialTool.Core/Framing/TerminalFrameBreakTracker.cs`.

use crate::framing::timeout_assembler::RxTimeoutAssembler;

/// Line-break decision on raw byte arrival.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TerminalBreakDecision {
    pub break_before: bool,
    pub break_after: bool,
}

/// Synchronizes terminal `\r\n` injection with timeout framing and protocol frame emission.
#[derive(Debug, Clone)]
pub struct TerminalFrameBreakTracker {
    max_buffer_bytes: usize,
    pending_timeout_break: bool,
    has_unbroken_bytes: bool,
    buffered_bytes: usize,
    last_rx_ms: u64,
}

impl Default for TerminalFrameBreakTracker {
    fn default() -> Self {
        Self::new(RxTimeoutAssembler::DEFAULT_MAX_BUFFER_BYTES)
    }
}

impl TerminalFrameBreakTracker {
    /// Construct tracker with explicit safety cap.
    ///
    /// # Panics
    /// Panics if `max_buffer_bytes == 0`.
    #[must_use]
    pub fn new(max_buffer_bytes: usize) -> Self {
        assert!(max_buffer_bytes > 0, "缓冲上限必须大于 0");
        Self {
            max_buffer_bytes,
            pending_timeout_break: false,
            has_unbroken_bytes: false,
            buffered_bytes: 0,
            last_rx_ms: 0,
        }
    }

    #[must_use]
    pub const fn has_pending_timeout_break(&self) -> bool {
        self.pending_timeout_break
    }

    #[must_use]
    pub const fn has_unbroken_line(&self) -> bool {
        self.has_unbroken_bytes
    }

    #[must_use]
    pub const fn last_rx_ms(&self) -> u64 {
        self.last_rx_ms
    }

    #[must_use]
    pub const fn buffered_bytes(&self) -> usize {
        self.buffered_bytes
    }

    /// Advance state when raw bytes arrive under timeout-framing mode.
    pub fn on_data_received(
        &mut self,
        ts_ms: u64,
        bytes: &[u8],
        timeout_ms: i32,
        enabled: bool,
    ) -> TerminalBreakDecision {
        if !enabled {
            self.reset();
            return TerminalBreakDecision::default();
        }
        if bytes.is_empty() {
            return TerminalBreakDecision::default();
        }
        if timeout_ms <= 0 {
            self.reset();
            return TerminalBreakDecision::default();
        }

        let mut break_before = false;
        if self.buffered_bytes > 0 && ts_ms.saturating_sub(self.last_rx_ms) >= timeout_ms as u64 {
            break_before = self.pending_timeout_break;
            self.buffered_bytes = 0;
            self.pending_timeout_break = false;
            self.has_unbroken_bytes = false;
        }

        self.last_rx_ms = ts_ms;
        self.buffered_bytes += bytes.len();

        let need_break = *bytes.last().unwrap() != b'\n';
        self.pending_timeout_break = need_break;
        self.has_unbroken_bytes = need_break;

        let mut break_after = false;
        if self.buffered_bytes >= self.max_buffer_bytes {
            break_after = self.pending_timeout_break;
            self.buffered_bytes = 0;
            self.pending_timeout_break = false;
            self.has_unbroken_bytes = false;
        }

        TerminalBreakDecision {
            break_before,
            break_after,
        }
    }

    /// Poll whether an idle timeout has elapsed and a trailing `\r\n` should be emitted.
    pub fn flush_if_due(&mut self, now_ms: u64, timeout_ms: i32, enabled: bool) -> bool {
        if !enabled {
            self.reset();
            return false;
        }
        if self.buffered_bytes == 0 {
            return false;
        }
        if timeout_ms <= 0 {
            self.reset();
            return false;
        }
        if self.buffered_bytes >= self.max_buffer_bytes
            || now_ms.saturating_sub(self.last_rx_ms) >= timeout_ms as u64
        {
            let emit = self.pending_timeout_break;
            self.buffered_bytes = 0;
            self.pending_timeout_break = false;
            self.has_unbroken_bytes = false;
            return emit;
        }
        false
    }

    /// Record raw bytes passed through to terminal while protocol framing is enabled.
    pub fn on_raw_bytes_for_parser(&mut self, bytes: &[u8], enabled: bool) {
        if !enabled {
            self.reset();
            return;
        }
        self.pending_timeout_break = false;
        self.buffered_bytes = 0;
        if let Some(&last) = bytes.last() {
            self.has_unbroken_bytes = last != b'\n';
        }
    }

    /// Notify that a protocol frame was emitted; returns `true` if `\r\n` should be appended.
    pub fn on_frame_emitted(&mut self, frame_raw: &[u8], enabled: bool) -> bool {
        if !enabled {
            self.reset();
            return false;
        }
        self.pending_timeout_break = false;
        self.buffered_bytes = 0;
        let Some(&last) = frame_raw.last() else {
            return false;
        };
        if last == b'\n' {
            self.has_unbroken_bytes = false;
            return false;
        }
        if !self.has_unbroken_bytes {
            return false;
        }
        self.has_unbroken_bytes = false;
        true
    }

    /// Flush any pending break before disconnect/mode switch.
    pub fn flush_all(&mut self, enabled: bool) -> bool {
        if !enabled {
            self.reset();
            return false;
        }
        let emit = self.pending_timeout_break;
        self.reset();
        emit
    }

    /// Reset all pending state without emitting a break.
    pub fn reset(&mut self) {
        self.pending_timeout_break = false;
        self.has_unbroken_bytes = false;
        self.buffered_bytes = 0;
        self.last_rx_ms = 0;
    }
}
