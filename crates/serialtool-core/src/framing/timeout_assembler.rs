//! SSCOM-style receive timeout frame assembler.
//!
//! 1:1 port of `SerialTool.Core/Framing/RxTimeoutAssembler.cs`,
//! while also preserving the Spike monotonic-microsecond API used by `serialtool-backends`.

/// Completed frame produced by the monotonic-microsecond API.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FramingChunk {
    pub first_mono_us: u64,
    pub last_mono_us: u64,
    pub bytes: Vec<u8>,
}

/// Completed packet produced by the millisecond `feed_ms` / `flush_if_due_ms` API.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RxPacket {
    pub timestamp_ms: u64,
    pub bytes: Vec<u8>,
}

/// SSCOM-style timeout frame assembler.
#[derive(Debug, Clone)]
pub struct RxTimeoutAssembler {
    timeout_us: u64,
    max_frame_bytes: usize,
    buf: Vec<u8>,
    first_ts: u64,
    last_ts: u64,
    has_first: bool,
}

impl Default for RxTimeoutAssembler {
    fn default() -> Self {
        Self::with_max_buffer(Self::DEFAULT_MAX_BUFFER_BYTES)
    }
}

impl RxTimeoutAssembler {
    /// Default 64 KiB safety limit to prevent unbounded growth on continuous streams.
    pub const DEFAULT_MAX_BUFFER_BYTES: usize = 64 * 1024;

    /// Spike-compatible constructor with default timeout (ms) and max buffer size.
    #[must_use]
    pub fn new(timeout_ms: u32, max_frame_bytes: usize) -> Self {
        Self {
            timeout_us: u64::from(timeout_ms) * 1_000,
            max_frame_bytes: max_frame_bytes.max(1),
            buf: Vec::new(),
            first_ts: 0,
            last_ts: 0,
            has_first: false,
        }
    }

    /// Construct with explicit safety cap (mirrors C# `new RxTimeoutAssembler(maxBufferBytes)`).
    ///
    /// # Panics
    /// Panics if `max_buffer_bytes == 0`.
    #[must_use]
    pub fn with_max_buffer(max_buffer_bytes: usize) -> Self {
        assert!(max_buffer_bytes > 0, "缓冲上限必须大于 0");
        Self {
            timeout_us: 0,
            max_frame_bytes: max_buffer_bytes,
            buf: Vec::new(),
            first_ts: 0,
            last_ts: 0,
            has_first: false,
        }
    }

    pub fn set_timeout_ms(&mut self, timeout_ms: u32) {
        self.timeout_us = u64::from(timeout_ms) * 1_000;
    }

    #[must_use]
    pub fn has_pending(&self) -> bool {
        !self.buf.is_empty()
    }

    #[must_use]
    pub fn pending_bytes(&self) -> usize {
        self.buf.len()
    }

    // ---------- C# 1:1 millisecond API ----------

    /// Feed bytes at `ts_ms` with `timeout_ms` (`<= 0` passes through immediately, flushing any pending bytes).
    pub fn feed_ms(&mut self, ts_ms: u64, bytes: &[u8], timeout_ms: i32) -> Option<RxPacket> {
        if bytes.is_empty() {
            return None;
        }
        if timeout_ms <= 0 {
            if self.buf.is_empty() {
                return Some(RxPacket {
                    timestamp_ms: ts_ms,
                    bytes: bytes.to_vec(),
                });
            }
            self.append_raw(ts_ms, bytes);
            return Some(self.flush_ms_locked());
        }

        let timeout = timeout_ms as u64;
        if !self.buf.is_empty() && ts_ms.saturating_sub(self.last_ts) >= timeout {
            let prev = self.flush_ms_locked();
            self.append_raw(ts_ms, bytes);
            return Some(prev);
        }

        self.append_raw(ts_ms, bytes);
        if self.buf.len() >= self.max_frame_bytes {
            return Some(self.flush_ms_locked());
        }
        None
    }

    /// Flush pending packet if idle `>= timeout_ms`, `timeout_ms <= 0`, or buffer reached safety cap.
    pub fn flush_if_due_ms(&mut self, now_ms: u64, timeout_ms: i32) -> Option<RxPacket> {
        if self.buf.is_empty() {
            return None;
        }
        if timeout_ms <= 0
            || self.buf.len() >= self.max_frame_bytes
            || now_ms.saturating_sub(self.last_ts) >= timeout_ms as u64
        {
            Some(self.flush_ms_locked())
        } else {
            None
        }
    }

    /// Unconditionally flush all pending bytes.
    pub fn flush_all(&mut self) -> Option<RxPacket> {
        if self.buf.is_empty() {
            None
        } else {
            Some(self.flush_ms_locked())
        }
    }

    /// Discard pending bytes without emitting.
    pub fn clear(&mut self) {
        self.buf.clear();
        self.first_ts = 0;
        self.last_ts = 0;
        self.has_first = false;
    }

    fn append_raw(&mut self, ts: u64, bytes: &[u8]) {
        if !self.has_first {
            self.first_ts = ts;
            self.has_first = true;
        }
        self.last_ts = ts;
        self.buf.extend_from_slice(bytes);
    }

    fn flush_ms_locked(&mut self) -> RxPacket {
        let ts = if self.has_first {
            self.first_ts
        } else {
            self.last_ts
        };
        self.has_first = false;
        self.first_ts = 0;
        self.last_ts = 0;
        RxPacket {
            timestamp_ms: ts,
            bytes: std::mem::take(&mut self.buf),
        }
    }

    // ---------- Spike monotonic-microsecond API (kept for serialtool-backends) ----------

    /// Push incoming bytes with monotonic microsecond timestamp; returns completed frames.
    pub fn push(&mut self, mono_us: u64, data: &[u8]) -> Vec<FramingChunk> {
        let mut ready = Vec::new();
        if data.is_empty() {
            return ready;
        }
        if self.timeout_us == 0 {
            ready.push(FramingChunk {
                first_mono_us: mono_us,
                last_mono_us: mono_us,
                bytes: data.to_vec(),
            });
            return ready;
        }
        if !self.buf.is_empty() && mono_us.saturating_sub(self.last_ts) >= self.timeout_us {
            ready.push(self.take_frame());
        }
        if !self.has_first {
            self.first_ts = mono_us;
            self.has_first = true;
        }
        self.last_ts = mono_us;
        self.buf.extend_from_slice(data);
        if self.buf.len() >= self.max_frame_bytes {
            ready.push(self.take_frame());
        }
        ready
    }

    /// Poll during bus silence: flushes pending frame when monotonic timeout has expired.
    pub fn poll_flush(&mut self, now_mono_us: u64) -> Option<FramingChunk> {
        if self.buf.is_empty() {
            return None;
        }
        if self.timeout_us == 0 || now_mono_us.saturating_sub(self.last_ts) >= self.timeout_us {
            Some(self.take_frame())
        } else {
            None
        }
    }

    /// Next monotonic deadline (microseconds) when the pending buffer should flush.
    #[must_use]
    pub fn next_deadline_us(&self) -> Option<u64> {
        if self.buf.is_empty() {
            None
        } else {
            Some(self.last_ts.saturating_add(self.timeout_us))
        }
    }

    /// Alias of [`Self::clear`] for Spike callers.
    pub fn reset(&mut self) {
        self.clear();
    }

    fn take_frame(&mut self) -> FramingChunk {
        let chunk = FramingChunk {
            first_mono_us: self.first_ts,
            last_mono_us: self.last_ts,
            bytes: std::mem::take(&mut self.buf),
        };
        self.has_first = false;
        self.first_ts = 0;
        self.last_ts = 0;
        chunk
    }
}
