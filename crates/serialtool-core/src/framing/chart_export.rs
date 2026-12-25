//! RFC 4180 CSV exporter for decoded UART wave bytes and multi-channel field plots.
//!
//! 1:1 port of `SerialTool.Core/Framing/ChartExport.cs`.

use std::fmt::Write;

use crate::framing::tester::format_g;
use crate::framing::uart_wave::{DecodedByte, UartWaveDecoder};

/// Single field curve series snapshot for CSV export.
#[derive(Debug, Clone, PartialEq)]
pub struct FieldSeriesSnapshot {
    pub name: String,
    pub unit: String,
    pub xs: Vec<f64>,
    pub ys: Vec<f64>,
}

impl FieldSeriesSnapshot {
    #[must_use]
    pub fn new(
        name: impl Into<String>,
        unit: impl Into<String>,
        xs: Vec<f64>,
        ys: Vec<f64>,
    ) -> Self {
        Self {
            name: name.into(),
            unit: unit.into(),
            xs,
            ys,
        }
    }
}

/// CSV export helpers.
pub struct ChartExport;

impl ChartExport {
    /// Merge RX & TX decoded UART bytes chronologically into RFC 4180 CSV.
    #[must_use]
    pub fn build_wave_csv(
        rx_decoded: &[DecodedByte],
        tx_decoded: &[DecodedByte],
        decode_baud: i32,
    ) -> String {
        let total = rx_decoded.len() + tx_decoded.len();
        let mut sb = String::with_capacity((total * 48).max(128));
        sb.push_str("时间(s),时间(ms),方向,HEX,字符,帧错误(FE),解码波特率\n");
        if total == 0 {
            return sb;
        }

        let baud_str = decode_baud.to_string();
        if is_ascending_by_start_sec(rx_decoded) && is_ascending_by_start_sec(tx_decoded) {
            let mut ri = 0usize;
            let mut ti = 0usize;
            while ri < rx_decoded.len() && ti < tx_decoded.len() {
                if rx_decoded[ri].start_sec <= tx_decoded[ti].start_sec {
                    append_wave_row(&mut sb, "RX", &rx_decoded[ri], &baud_str);
                    ri += 1;
                } else {
                    append_wave_row(&mut sb, "TX", &tx_decoded[ti], &baud_str);
                    ti += 1;
                }
            }
            while ri < rx_decoded.len() {
                append_wave_row(&mut sb, "RX", &rx_decoded[ri], &baud_str);
                ri += 1;
            }
            while ti < tx_decoded.len() {
                append_wave_row(&mut sb, "TX", &tx_decoded[ti], &baud_str);
                ti += 1;
            }
            return sb;
        }

        let mut merged: Vec<(&str, &DecodedByte)> = Vec::with_capacity(total);
        for b in rx_decoded {
            merged.push(("RX", b));
        }
        for b in tx_decoded {
            merged.push(("TX", b));
        }
        merged.sort_by(|a, b| a.1.start_sec.total_cmp(&b.1.start_sec));
        for (dir, b) in merged {
            append_wave_row(&mut sb, dir, b, &baud_str);
        }
        sb
    }

    /// Merge multi-channel field series into a wide CSV table (coalescing samples within 1 µs).
    #[must_use]
    pub fn build_field_csv(series: &[FieldSeriesSnapshot]) -> String {
        let active: Vec<&FieldSeriesSnapshot> = series
            .iter()
            .filter(|s| !s.xs.is_empty() && !s.ys.is_empty())
            .collect();

        let mut sb = String::with_capacity(256);
        sb.push_str("时间(s)");
        for s in &active {
            let header = if s.unit.trim().is_empty() {
                s.name.clone()
            } else {
                format!("{} ({})", s.name, s.unit)
            };
            sb.push(',');
            sb.push_str(&Self::escape_csv(&header));
        }
        sb.push('\n');

        if active.is_empty() {
            return sb;
        }

        let mut cursors = vec![0usize; active.len()];
        const MERGE_EPS: f64 = 1e-6;

        loop {
            let mut min_t = f64::INFINITY;
            for (i, s) in active.iter().enumerate() {
                let idx = cursors[i];
                if idx < s.xs.len() && idx < s.ys.len() {
                    let t = s.xs[idx];
                    if t < min_t {
                        min_t = t;
                    }
                }
            }
            if min_t.is_infinite() {
                break;
            }

            let _ = write!(&mut sb, "{min_t:.6}");
            for (i, s) in active.iter().enumerate() {
                sb.push(',');
                let idx = cursors[i];
                if idx < s.xs.len() && idx < s.ys.len() && (s.xs[idx] - min_t).abs() <= MERGE_EPS {
                    sb.push_str(&format_g(s.ys[idx], 10));
                    cursors[i] += 1;
                }
            }
            sb.push('\n');
        }

        sb
    }

    /// RFC 4180 CSV field escaping.
    #[must_use]
    pub fn escape_csv(value: &str) -> String {
        if value.is_empty() {
            return String::new();
        }
        if !value.contains([',', '"', '\r', '\n']) {
            return value.to_owned();
        }
        format!("\"{}\"", value.replace('"', "\"\""))
    }
}

fn is_ascending_by_start_sec(list: &[DecodedByte]) -> bool {
    list.windows(2).all(|w| w[1].start_sec >= w[0].start_sec)
}

fn append_wave_row(sb: &mut String, dir: &str, b: &DecodedByte, baud_str: &str) {
    let hex_str = UartWaveDecoder::format_byte(b.value, true, false, true);
    let ascii = UartWaveDecoder::format_byte(b.value, false, false, false);
    let fe = if b.framing_error { "FE" } else { "" };
    let _ = writeln!(
        sb,
        "{:.6},{:.3},{dir},{hex_str},{},{fe},{baud_str}",
        b.start_sec,
        b.start_sec * 1000.0,
        ChartExport::escape_csv(ascii)
    );
}
