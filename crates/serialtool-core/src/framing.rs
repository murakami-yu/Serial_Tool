//! Timeout framing, auto-reply matching, and 60,000-point UART 8N1 waveform decoding.

use crate::line_ending::parse_hex;

/// Completed frame produced by [`RxTimeoutAssembler`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FramingChunk {
    pub first_mono_us: u64,
    pub last_mono_us: u64,
    pub bytes: Vec<u8>,
}

/// SSCOM-style monotonic timeout frame assembler.
///
/// Guarantees:
/// 1. When a new chunk arrives after `timeout_us` has elapsed since the previous chunk,
///    the previous frame is flushed BEFORE appending the new bytes.
/// 2. When the bus goes silent after the last packet, calling [`Self::poll_flush`] on a
///    background timer flushes the pending frame once `now_mono_us - last_mono_us >= timeout_us`.
#[derive(Debug, Clone)]
pub struct RxTimeoutAssembler {
    timeout_us: u64,
    max_frame_bytes: usize,
    buf: Vec<u8>,
    first_mono_us: u64,
    last_mono_us: u64,
}

impl RxTimeoutAssembler {
    #[must_use]
    pub fn new(timeout_ms: u32, max_frame_bytes: usize) -> Self {
        Self {
            timeout_us: u64::from(timeout_ms) * 1_000,
            max_frame_bytes: max_frame_bytes.max(64),
            buf: Vec::new(),
            first_mono_us: 0,
            last_mono_us: 0,
        }
    }

    pub fn set_timeout_ms(&mut self, timeout_ms: u32) {
        self.timeout_us = u64::from(timeout_ms) * 1_000;
    }

    /// Push incoming bytes with monotonic arrival timestamp; returns any completed frames.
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

        if !self.buf.is_empty() && mono_us.saturating_sub(self.last_mono_us) >= self.timeout_us {
            ready.push(self.take_frame());
        }

        if self.buf.is_empty() {
            self.first_mono_us = mono_us;
        }
        self.last_mono_us = mono_us;
        self.buf.extend_from_slice(data);

        if self.buf.len() >= self.max_frame_bytes {
            ready.push(self.take_frame());
        }

        ready
    }

    /// Poll during bus silence: flushes pending frame when timeout has expired.
    pub fn poll_flush(&mut self, now_mono_us: u64) -> Option<FramingChunk> {
        if self.buf.is_empty() {
            return None;
        }
        if self.timeout_us == 0
            || now_mono_us.saturating_sub(self.last_mono_us) >= self.timeout_us
        {
            Some(self.take_frame())
        } else {
            None
        }
    }

    /// Next monotonic deadline (in microseconds) when the pending buffer should flush.
    #[must_use]
    pub fn next_deadline_us(&self) -> Option<u64> {
        if self.buf.is_empty() {
            None
        } else {
            Some(self.last_mono_us.saturating_add(self.timeout_us))
        }
    }

    /// Reset incomplete state (e.g., on disconnect or hardware gap).
    pub fn reset(&mut self) {
        self.buf.clear();
        self.first_mono_us = 0;
        self.last_mono_us = 0;
    }

    fn take_frame(&mut self) -> FramingChunk {
        FramingChunk {
            first_mono_us: self.first_mono_us,
            last_mono_us: self.last_mono_us,
            bytes: std::mem::take(&mut self.buf),
        }
    }
}

/// Simple auto-reply rule for Spike verification (full template/cmd matching arrives in M0).
#[derive(Debug, Clone)]
pub struct AutoReplyRule {
    pub name: String,
    pub enabled: bool,
    pub match_bytes: Vec<u8>,
    pub reply_bytes: Vec<u8>,
    pub delay_ms: u32,
    pub once: bool,
}

impl AutoReplyRule {
    pub fn from_hex(
        name: impl Into<String>,
        match_hex: &str,
        reply_hex: &str,
        delay_ms: u32,
        once: bool,
    ) -> Result<Self, crate::line_ending::HexParseError> {
        Ok(Self {
            name: name.into(),
            enabled: true,
            match_bytes: parse_hex(match_hex)?,
            reply_bytes: parse_hex(reply_hex)?,
            delay_ms,
            once,
        })
    }

    #[must_use]
    pub fn matches(&self, frame: &[u8]) -> bool {
        if !self.enabled || self.reply_bytes.is_empty() {
            return false;
        }
        if self.match_bytes.is_empty() {
            return true;
        }
        frame
            .windows(self.match_bytes.len())
            .any(|w| w == self.match_bytes.as_slice())
    }
}

/// Single step-edge point in UART logic waveform (`time_sec`, `level` 0.0 or 1.0).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WaveEdgePoint {
    pub time_sec: f64,
    pub level: f32,
}

/// Decoded byte annotation overlay for UART 8N1 waveform display.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UartByteAnnotation {
    pub start_sec: f64,
    pub end_sec: f64,
    pub byte: u8,
    pub framing_error: bool,
}

/// UART 8N1 bit-level square wave generator and manual-baud re-decoder (60,000-point budget).
#[derive(Debug, Clone)]
pub struct UartWaveDecoder {
    baud_rate: u32,
    max_points: usize,
    pub points: Vec<WaveEdgePoint>,
    pub annotations: Vec<UartByteAnnotation>,
    last_end_sec: f64,
}

impl UartWaveDecoder {
    #[must_use]
    pub fn new(baud_rate: u32, max_points: usize) -> Self {
        Self {
            baud_rate: baud_rate.max(50),
            max_points: max_points.max(1024),
            points: Vec::with_capacity(max_points.min(65_536)),
            annotations: Vec::with_capacity(max_points / 12),
            last_end_sec: 0.0,
        }
    }

    #[must_use]
    pub fn baud_rate(&self) -> u32 {
        self.baud_rate
    }

    pub fn clear(&mut self) {
        self.points.clear();
        self.annotations.clear();
        self.last_end_sec = 0.0;
    }

    /// Encode raw bytes as 8N1 UART bit-level edges (1 start=0, 8 LSB-first data bits, 1 stop=1).
    pub fn append_bytes(&mut self, start_sec: f64, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let bit_dur = 1.0 / f64::from(self.baud_rate);
        let mut t = start_sec.max(self.last_end_sec);

        if self.points.is_empty() {
            self.points.push(WaveEdgePoint {
                time_sec: (t - bit_dur).max(0.0),
                level: 1.0,
            });
        }

        let mut prev_level = self.points.last().map_or(1.0, |p| p.level);
        if (prev_level - 1.0).abs() > f32::EPSILON {
            self.points.push(WaveEdgePoint {
                time_sec: t,
                level: 1.0,
            });
            prev_level = 1.0;
        }

        for &b in bytes {
            let byte_start = t;
            // 10 bits: start(0), d0..d7, stop(1)
            for bit_idx in 0..10u8 {
                let level = match bit_idx {
                    0 => 0.0,
                    9 => 1.0,
                    n => {
                        if ((b >> (n - 1)) & 1) != 0 {
                            1.0
                        } else {
                            0.0
                        }
                    }
                };
                if (level - prev_level).abs() > f32::EPSILON {
                    self.points.push(WaveEdgePoint {
                        time_sec: t,
                        level: prev_level,
                    });
                    self.points.push(WaveEdgePoint { time_sec: t, level });
                    prev_level = level;
                }
                t += bit_dur;
            }
            self.annotations.push(UartByteAnnotation {
                start_sec: byte_start,
                end_sec: t,
                byte: b,
                framing_error: false,
            });
        }

        self.points.push(WaveEdgePoint {
            time_sec: t,
            level: 1.0,
        });
        self.last_end_sec = t;

        // Trim oldest points cleanly if over budget
        if self.points.len() > self.max_points {
            let drop_n = self.points.len() - self.max_points;
            self.points.drain(..drop_n);
            if let Some(min_t) = self.points.first().map(|p| p.time_sec) {
                self.annotations.retain(|a| a.end_sec >= min_t);
            }
        }
    }

    /// Generate a deterministic 60,000-point synthetic waveform for Spike benchmarking.
    #[must_use]
    pub fn synthetic_60k(baud_rate: u32) -> Self {
        let mut dec = Self::new(baud_rate, 60_000);
        // Alternating bit pattern 0x55/0xAA produces ~18 edges/byte -> ~3,400 bytes fills 60,000 points.
        let mut pattern = Vec::with_capacity(4096);
        for i in 0..4096u32 {
            pattern.push(if i % 2 == 0 { 0x55 } else { 0xAA });
        }
        dec.append_bytes(0.0, &pattern);
        dec
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeout_assembler_flushes_on_silence_after_last_packet() {
        let mut asm = RxTimeoutAssembler::new(20, 4096);
        assert!(asm.push(1_000, b"AB").is_empty());
        assert!(asm.push(10_000, b"CD").is_empty());
        assert!(asm.poll_flush(25_000).is_none());
        let frame = asm.poll_flush(30_000).expect("must flush after 20ms silence");
        assert_eq!(frame.bytes, b"ABCD");
        assert_eq!(frame.first_mono_us, 1_000);
        assert_eq!(frame.last_mono_us, 10_000);
        assert!(asm.poll_flush(60_000).is_none());
    }

    #[test]
    fn synthetic_waveform_reaches_60k_points_bounded() {
        let w = UartWaveDecoder::synthetic_60k(115_200);
        assert_eq!(w.points.len(), 60_000);
        assert!(!w.annotations.is_empty());
    }
}
