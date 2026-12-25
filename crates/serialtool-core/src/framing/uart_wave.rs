//! Physical UART 8N1 waveform edge encoder, manual-baud re-decoder, and framing-error detector.
//!
//! 1:1 port of `SerialTool.Core/Framing/UartWaveDecoder.cs`,
//! while also preserving the Spike `UartWaveDecoder` struct used by `serialtool-ui` / `serialtool-app`.

use std::sync::OnceLock;

const EDGE_EPSILON_SEC: f64 = 1e-12;

/// Physical UART logic edge (`time_sec` in seconds, `level`: 0 = low, 1 = high/idle).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WaveEdge {
    pub time_sec: f64,
    pub level: i32,
}

impl WaveEdge {
    #[must_use]
    pub const fn new(time_sec: f64, level: i32) -> Self {
        Self { time_sec, level }
    }
}

/// Decoded UART 8N1 byte sampled at a chosen decode baud rate.
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedByte {
    pub start_sec: f64,
    pub bit_sec: f64,
    pub value: u8,
    pub framing_error: bool,
    /// 10 sampled logic levels: `[Start, D0..D7, Stop]`.
    pub bits: [u8; 10],
}

fn formatted_byte_table() -> &'static Vec<String> {
    static TABLE: OnceLock<Vec<String>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = vec![String::new(); 256 * 8];
        for b in 0..256usize {
            let hex = format!("{b:02X}");
            let ch = match b as u8 {
                32..=126 => ((b as u8) as char).to_string(),
                13 => r"\r".to_owned(),
                10 => r"\n".to_owned(),
                9 => r"\t".to_owned(),
                0 => "␀".to_owned(),
                _ => "·".to_owned(),
            };
            for flags in 0..8usize {
                let hex_mode = (flags & 1) != 0;
                let fe = (flags & 2) != 0;
                let cross = (flags & 4) != 0;
                table[(flags << 8) | b] = if hex_mode {
                    format!(
                        "{}{}{}",
                        if cross { "0x" } else { "" },
                        hex,
                        if fe { "!" } else { "" }
                    )
                } else if cross {
                    format!("'{ch}'{}", if fe { "!" } else { "" })
                } else {
                    format!("{ch}{}", if fe { "!" } else { "" })
                };
            }
        }
        table
    })
}

/// Single step-edge point in Spike UART logic waveform (`time_sec`, `level` 0.0 or 1.0).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WaveEdgePoint {
    pub time_sec: f64,
    pub level: f32,
}

/// Decoded byte annotation overlay for Spike UART 8N1 waveform display.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UartByteAnnotation {
    pub start_sec: f64,
    pub end_sec: f64,
    pub byte: u8,
    pub framing_error: bool,
}

/// UART 8N1 bit-level square wave generator and manual-baud re-decoder.
#[derive(Debug, Clone)]
pub struct UartWaveDecoder {
    baud_rate: u32,
    max_points: usize,
    pub points: Vec<WaveEdgePoint>,
    pub annotations: Vec<UartByteAnnotation>,
    last_end_sec: f64,
}

impl UartWaveDecoder {
    // ---------- C# 1:1 static physical-edge API ----------

    /// Encode bytes as 8N1 physical logic edges (`1 start=0, 8 LSB-first data, 1 stop=1`),
    /// appending to `edges` and returning the next available timestamp (seconds).
    ///
    /// # Panics
    /// Panics if `actual_baud <= 0` or `gap_bits < 0.0`.
    pub fn encode_bytes(
        data: &[u8],
        start_sec: f64,
        actual_baud: i32,
        prev_level: &mut i32,
        edges: &mut Vec<WaveEdge>,
        gap_bits: f64,
    ) -> f64 {
        assert!(actual_baud > 0, "波特率必须大于 0");
        assert!(gap_bits >= 0.0, "字节间隔不能为负");

        let bit_sec = 1.0 / f64::from(actual_baud);
        let byte_sec = 10.0 * bit_sec;
        let mut t = start_sec;

        for &b in data {
            for k in 0..10 {
                let level = if k == 0 {
                    0
                } else if k == 9 {
                    1
                } else {
                    i32::from((b >> (k - 1)) & 1)
                };
                if level != *prev_level {
                    let et = t + f64::from(k) * bit_sec;
                    if let Some(last) = edges.last()
                        && et <= last.time_sec + EDGE_EPSILON_SEC
                    {
                        edges.pop();
                    } else {
                        edges.push(WaveEdge::new(et, level));
                    }
                    *prev_level = level;
                }
            }

            if *prev_level != 1 {
                edges.push(WaveEdge::new(t + byte_sec, 1));
                *prev_level = 1;
            }

            t += byte_sec + gap_bits * bit_sec;
        }
        t
    }

    /// Query logic level at `time_sec` (returns idle high `1` before first edge).
    #[must_use]
    pub fn level_at(edges: &[WaveEdge], time_sec: f64) -> i32 {
        if edges.is_empty() || time_sec < edges[0].time_sec {
            return 1;
        }
        let mut lo = 0usize;
        let mut hi = edges.len();
        while lo < hi {
            let mid = lo + ((hi - lo) >> 1);
            if edges[mid].time_sec <= time_sec {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        if lo == 0 { 1 } else { edges[lo - 1].level }
    }

    /// O(N) monotonic-cursor UART 8N1 sampler at `decode_baud`, flagging framing errors when stop != 1.
    ///
    /// # Panics
    /// Panics if `decode_baud <= 0`.
    #[must_use]
    pub fn decode(edges: &[WaveEdge], decode_baud: i32) -> Vec<DecodedByte> {
        assert!(decode_baud > 0, "解码波特率必须大于 0");
        if edges.is_empty() {
            return Vec::new();
        }

        let sorted = edges.windows(2).all(|w| w[1].time_sec >= w[0].time_sec);
        let mut result = Vec::with_capacity((edges.len() / 5).max(16));
        let bit_sec = 1.0 / f64::from(decode_baud);
        let mut cursor = f64::NEG_INFINITY;
        let mut sample_idx = 0usize;

        for e in edges {
            if e.level != 0 || e.time_sec < cursor {
                continue;
            }
            let t0 = e.time_sec;
            let mut bits = [0u8; 10];

            let sample = |ts: f64, idx: &mut usize| -> i32 {
                if !sorted {
                    return Self::level_at(edges, ts);
                }
                while *idx < edges.len() && edges[*idx].time_sec <= ts {
                    *idx += 1;
                }
                if *idx == 0 { 1 } else { edges[*idx - 1].level }
            };

            let b0 = sample(t0 + 0.5 * bit_sec, &mut sample_idx);
            bits[0] = b0 as u8;

            let mut val = 0u8;
            for k in 1..=8 {
                let bit = sample(t0 + (f64::from(k) + 0.5) * bit_sec, &mut sample_idx);
                bits[k as usize] = bit as u8;
                val |= ((bit as u8) & 1) << (k - 1);
            }

            let ts_stop = t0 + 9.5 * bit_sec;
            let stop = sample(ts_stop, &mut sample_idx);
            bits[9] = stop as u8;

            result.push(DecodedByte {
                start_sec: t0,
                bit_sec,
                value: val,
                framing_error: stop != 1,
                bits,
            });
            cursor = ts_stop;
        }
        result
    }

    /// Unified zero-allocation byte formatting for wave labels, crosshair, and byte stream chips.
    #[must_use]
    pub fn format_byte(b: u8, hex_mode: bool, framing_error: bool, for_crosshair: bool) -> &'static str {
        let flags = (usize::from(hex_mode))
            | (usize::from(framing_error) << 1)
            | (usize::from(for_crosshair) << 2);
        &formatted_byte_table()[(flags << 8) | usize::from(b)]
    }

    // ---------- Spike UI waveform buffer API (kept for serialtool-ui / serialtool-app) ----------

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

        if self.points.len() > self.max_points {
            let drop_n = self.points.len() - self.max_points;
            self.points.drain(..drop_n);
            if let Some(min_t) = self.points.first().map(|p| p.time_sec) {
                self.annotations.retain(|a| a.end_sec >= min_t);
            }
        }
    }

    #[must_use]
    pub fn synthetic_60k(baud_rate: u32) -> Self {
        let mut dec = Self::new(baud_rate, 60_000);
        let mut pattern = Vec::with_capacity(4096);
        for i in 0..4096u32 {
            pattern.push(if i % 2 == 0 { 0x55 } else { 0xAA });
        }
        dec.append_bytes(0.0, &pattern);
        dec
    }
}
