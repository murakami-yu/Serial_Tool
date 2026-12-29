//! Keep byte timing while the chart is hidden. Allocate edge buffers only for a visible lane.
use std::collections::VecDeque;

use serialtool_core::framing::{UartWaveDecoder, WaveEdge};

const HISTORY_BYTES: usize = 32 * 1024;
const GAP_BITS: f64 = 0.5;

struct Span {
    start: f64,
    baud: i32,
    len: u32,
}

impl Span {
    fn time_at(&self, offset: usize) -> f64 {
        self.start + (10.0 + GAP_BITS) * offset as f64 / f64::from(self.baud)
    }
}

#[derive(Default)]
pub(super) struct WaveHistory {
    bytes: VecDeque<u8>,
    // Adjacent packets at the same rate share a span. Each span owns at least one byte.
    spans: VecDeque<Span>,
    next: f64,
    pending: usize,
    rendered_limit: usize,
}

impl WaveHistory {
    pub(super) fn record(&mut self, now: f64, data: &[u8], actual_baud: i32) {
        if data.is_empty() {
            return;
        }
        let baud = actual_baud.clamp(50, 12_000_000);
        let skip = data.len().saturating_sub(HISTORY_BYTES);
        let mut span = Span {
            start: now.max(self.next),
            baud,
            len: (data.len() - skip) as u32,
        };
        let contiguous = span.start == self.next;
        self.next = span.time_at(data.len());
        span.start = span.time_at(skip);
        let tail = &data[skip..];
        let mut excess = (self.bytes.len() + tail.len()).saturating_sub(HISTORY_BYTES);
        self.bytes.drain(..excess);
        while excess > 0 {
            let front = self.spans.front_mut().expect("each byte has timing");
            if excess < front.len as usize {
                front.start = front.time_at(excess);
                front.len -= excess as u32;
                break;
            }
            excess -= front.len as usize;
            self.spans.pop_front();
        }
        if contiguous
            && let Some(prev) = self.spans.back_mut()
            && prev.baud == baud
        {
            prev.len += span.len;
        } else {
            self.spans.push_back(span);
        }
        self.bytes.extend(tail);
        self.pending = (self.pending + tail.len()).min(self.bytes.len());
    }

    pub(super) fn expand(&mut self, edges: &mut Vec<WaveEdge>, limit: usize) -> bool {
        if self.bytes.is_empty() || (self.pending == 0 && self.rendered_limit == limit) {
            return false;
        }
        // 8N1 always has at least the start and stop edges. No earlier byte can
        // contribute to the visible tail when this many new bytes have arrived.
        let max_bytes = limit.div_ceil(2);
        if self.rendered_limit != limit || self.pending >= max_bytes {
            self.pending = self.bytes.len().min(max_bytes);
            edges.clear();
        }
        let first = self.bytes.len() - self.pending;
        let data = self.bytes.make_contiguous();
        let mut start = data.len();
        let mut spans = 0;
        for span in self.spans.iter().rev() {
            start -= span.len as usize;
            spans += 1;
            if start <= first {
                break;
            }
        }
        let mut prev_level = 1;
        for span in self.spans.range(self.spans.len() - spans..) {
            let end = start + span.len as usize;
            let offset = first.saturating_sub(start);
            UartWaveDecoder::encode_bytes(
                &data[start + offset..end],
                span.time_at(offset),
                span.baud,
                &mut prev_level,
                edges,
                GAP_BITS,
            );
            start = end;
        }
        edges.drain(..edges.len().saturating_sub(limit));
        self.pending = 0;
        self.rendered_limit = limit;
        true
    }

    pub(super) fn invalidate(&mut self) {
        self.rendered_limit = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_replay_matches_full_encoding_with_gaps_rate_changes_and_large_packets() {
        let mut raw = WaveHistory::default();
        let mut edges = Vec::new();
        let mut expected = Vec::new();
        let mut next: f64 = 0.0;
        let mut prev = 1;
        for (i, (len, baud, now)) in [
            (17, 9_600, 0.0),
            (42_000, 115_200, 0.2),
            (12_345, 57_600, 0.3),
            (1_000, 38_400, 3.0),
            (34, 38_400, 3.1),
            (128, 9_600, 3.2),
        ]
        .into_iter()
        .enumerate()
        {
            let bytes: Vec<_> = (0..len).map(|n| if i == 1 { 0 } else { n as u8 }).collect();
            next = UartWaveDecoder::encode_bytes(
                &bytes,
                f64::max(now, next),
                baud,
                &mut prev,
                &mut expected,
                GAP_BITS,
            );
            raw.record(now, &bytes, baud);
            assert!(raw.bytes.len() <= HISTORY_BYTES);
            assert!(raw.spans.len() <= raw.bytes.len());
            if i == 3 {
                continue;
            }
            for limit in [60_000, 20_000, 60_000] {
                assert!(raw.expand(&mut edges, limit));
                assert!(!raw.expand(&mut edges, limit));
                let tail = &expected[expected.len().saturating_sub(limit)..];
                assert_eq!(edges.len(), tail.len());
                for (actual, wanted) in edges.iter().zip(tail) {
                    assert_eq!(actual.level, wanted.level);
                    assert!((actual.time_sec - wanted.time_sec).abs() < 1e-8);
                }
            }
        }
    }
}
