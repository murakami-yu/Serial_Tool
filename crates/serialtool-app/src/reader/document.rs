//! Sparse text anchors keep both row numbers and selections in integer space.
//! Only visible rows are converted to display strings. Soft wraps never enter the file.
use super::file::*;
use encoding_rs::Encoding;
use std::{
    fmt::Write,
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU8, Ordering},
    },
};

const STRIDE: u64 = 32768;
const WIDTH: usize = 120;

#[derive(Clone)]
pub(super) struct Document {
    pub bytes: Buffer,
    pub codec: usize,
    pub hex: bool,
    pub start: u64,
    pub rows: u64,
    pub line_count: u64,
    anchors: Arc<Vec<Anchor>>,
    pub newline: &'static str,
}
#[derive(Clone, Copy)]
struct Anchor {
    byte: u64,
    row: u64,
    logical: u64,
}
pub(super) struct Line {
    pub row: u64,
    pub number: u64,
    pub start: u64,
    pub end: u64,
    pub next: u64,
    pub text: String,
    pub stops: Vec<u64>,
    pub invalid: bool,
}
impl Line {
    pub fn column(&self, byte: u64) -> usize {
        self.stops.partition_point(|&x| x <= byte).saturating_sub(1)
    }
    pub fn at(&self, col: usize) -> u64 {
        self.stops[col.min(self.stops.len() - 1)]
    }
}

pub(super) fn character(b: &[u8], codec: usize) -> (char, usize, bool) {
    if codec < 2 && b[0] < 128 {
        return (b[0] as char, 1, false);
    }
    if codec >= 2 {
        if b.len() < 2 {
            return ('�', 1, true);
        }
        let unit = |s: &[u8]| {
            if codec == 2 {
                u16::from_le_bytes([s[0], s[1]])
            } else {
                u16::from_be_bytes([s[0], s[1]])
            }
        };
        let a = unit(b);
        if let Some(c) = char::from_u32(a as u32) {
            return (c, 2, false);
        }
        if (0xd800..=0xdbff).contains(&a) && b.len() >= 4 {
            let d = unit(&b[2..]);
            if (0xdc00..=0xdfff).contains(&d) {
                return (
                    char::from_u32(65536 + ((a as u32 - 0xd800) << 10) + d as u32 - 0xdc00)
                        .unwrap(),
                    4,
                    false,
                );
            }
        }
        return ('�', 2, true);
    }
    let n = if codec == 0 {
        match b[0] {
            0xc2..=0xdf => 2,
            0xe0..=0xef => 3,
            0xf0..=0xf4 => 4,
            _ => 1,
        }
    } else if b[0] == 0x80 {
        1
    } else if b.get(1).is_some_and(u8::is_ascii_digit) {
        4
    } else {
        2
    };
    if b.len() >= n {
        if codec == 0 {
            if let Ok(s) = std::str::from_utf8(&b[..n]) {
                return (s.chars().next().unwrap(), n, false);
            }
        } else if let Some(s) =
            CODECS[codec].decode_without_bom_handling_and_without_replacement(&b[..n])
        {
            if s.chars().count() == 1 {
                return (s.chars().next().unwrap(), n, false);
            }
        }
    }
    ('�', 1, true)
}

fn encode(s: &str, codec: usize) -> Result<Vec<u8>> {
    match codec {
        0 => Ok(s.as_bytes().to_vec()),
        1 => {
            let (bytes, _, bad) = CODECS[codec].encode(s);
            if bad || CODECS[codec].decode_without_bom_handling(&bytes).0 != s {
                return Err("当前编码无法无损表示输入，未修改文件");
            }
            Ok(bytes.into_owned())
        }
        2 => Ok(s.encode_utf16().flat_map(u16::to_le_bytes).collect()),
        _ => Ok(s.encode_utf16().flat_map(u16::to_be_bytes).collect()),
    }
}

pub(super) fn hex_input(s: &str) -> Result<Vec<u8>> {
    let mut high = None;
    let mut bytes = Vec::new();
    for c in s.chars() {
        if c.is_whitespace() {
            continue;
        }
        let d = c.to_digit(16).ok_or("HEX 只接受 0–9、A–F 和空白")? as u8;
        if let Some(a) = high.take() {
            bytes.push(a * 16 + d)
        } else {
            high = Some(d)
        }
    }
    if bytes.is_empty() || high.is_some() {
        return Err("请输入完整的十六进制字节，例如 AA 55");
    }
    Ok(bytes)
}

struct Split {
    body: usize,
    total: usize,
    eol: Option<&'static str>,
}
fn split(b: &[u8], codec: usize) -> Split {
    let mut i = 0;
    let mut cols = 0;
    while i < b.len() {
        if codec < 2 && cols < WIDTH {
            let limit = b.len().min(i + WIDTH - cols);
            let sub = &b[i..limit];
            if sub.is_ascii() {
                let skip = memchr::memchr2(b'\n', b'\r', sub).unwrap_or(sub.len());
                i += skip;
                cols += skip;
                if i == b.len() {
                    break;
                }
            }
        }
        let (c, n, _) = character(&b[i..], codec);
        if c == '\r' || c == '\n' {
            let crlf = c == '\r' && i + n < b.len() && character(&b[i + n..], codec).0 == '\n';
            return Split {
                body: i,
                total: i + n + if crlf { n } else { 0 },
                eol: Some(if crlf {
                    "\r\n"
                } else if c == '\r' {
                    "\r"
                } else {
                    "\n"
                }),
            };
        }
        if cols == WIDTH {
            break;
        }
        cols += 1;
        i += n;
    }
    Split {
        body: i,
        total: i,
        eol: None,
    }
}

impl Document {
    pub fn new(
        bytes: Buffer,
        codec: usize,
        hex: bool,
        cancel: &AtomicBool,
        progress: &AtomicU8,
    ) -> Result<Self> {
        let mut doc = Self {
            bytes,
            codec,
            hex,
            start: 0,
            rows: 1,
            line_count: 1,
            anchors: Arc::default(),
            newline: "\r\n",
        };
        if hex {
            doc.rows = doc.bytes.len.div_ceil(16).max(1);
            doc.line_count = doc.rows
        } else {
            doc.start = Encoding::for_bom(&doc.bytes.read(0..doc.bytes.len.min(3))?)
                .map_or(0, |(_, n)| n as u64);
            doc.index(None, cancel, progress)?;
        }
        Ok(doc)
    }
    // Re-index the changed interval plus its neighbors. The unchanged suffix
    // starts on an existing character boundary and can be shifted as a unit.
    fn index(
        &mut self,
        edit: Option<(&Document, Range<u64>)>,
        cancel: &AtomicBool,
        progress: &AtomicU8,
    ) -> Result<()> {
        let mut anchors = Vec::new();
        let (mut at, mut row, mut logical, limit, tail) = if let Some((old, range)) = &edit {
            let i = old
                .anchors
                .partition_point(|a| a.byte < range.start)
                .saturating_sub(1);
            let j = old.anchors.partition_point(|a| a.byte <= range.end + 4);
            anchors.extend_from_slice(&old.anchors[..i]);
            let base = old.anchors[i];
            (
                base.byte,
                base.row,
                base.logical,
                old.anchors.get(j).map_or(self.bytes.len, |a| {
                    self.bytes.len - (old.bytes.len - a.byte)
                }),
                j,
            )
        } else {
            (self.start, 0, 1, self.bytes.len, 0)
        };
        let mut eol = None;
        let mut ended = true;
        while at < limit {
            check(cancel)?;
            progress.store(
                (at.saturating_mul(100) / self.bytes.len.max(1)) as u8,
                Ordering::Relaxed,
            );
            anchors.push(Anchor {
                byte: at,
                row,
                logical,
            });
            let buf = self.bytes.read(at..limit.min(at + STRIDE + 1024))?;
            let mut i = 0;
            while i < buf.len() && i < STRIDE as usize {
                let s = split(&buf[i..], self.codec);
                if eol.is_none() {
                    eol = s.eol
                }
                ended = s.eol.is_some();
                logical += u64::from(ended);
                i += s.total;
                row += 1;
            }
            at += i as u64;
        }
        if edit.is_none() {
            self.newline = eol.unwrap_or("\r\n")
        }
        if let Some((old, _)) = edit
            && let Some(first) = old.anchors.get(tail)
        {
            anchors.extend(old.anchors[tail..].iter().map(|a| Anchor {
                byte: at + (a.byte - first.byte),
                row: row + (a.row - first.row),
                logical: logical + (a.logical - first.logical),
            }));
            self.rows = row + (old.rows - first.row);
            self.line_count = logical + (old.line_count - first.logical);
        } else {
            self.rows = row + u64::from(ended);
            self.line_count = logical;
        }
        if anchors.is_empty() {
            anchors.push(Anchor {
                byte: self.start,
                row: 0,
                logical: 1,
            })
        }
        self.anchors = Arc::new(anchors);
        Ok(())
    }
    pub fn replace(
        &self,
        range: Range<u64>,
        data: Vec<u8>,
        cancel: &AtomicBool,
        progress: &AtomicU8,
    ) -> Result<Self> {
        if range.start < self.start || range.start > range.end || range.end > self.bytes.len {
            return Err("无效的编辑范围");
        }
        let mut next = self.clone();
        next.bytes = self.bytes.replace(range.clone(), data);
        if self.hex {
            next.rows = next.bytes.len.div_ceil(16).max(1);
            next.line_count = next.rows
        } else {
            next.index(Some((self, range)), cancel, progress)?
        }
        Ok(next)
    }
    pub fn insert_data(&self, value: &str) -> Result<Vec<u8>> {
        if self.hex {
            return hex_input(value);
        }
        let s = value
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .replace('\n', self.newline);
        encode(&s, self.codec)
    }
    /// A logical line can span many anchors. Start just before the *first*
    /// anchor with this number, then decode at most one indexed chunk.
    pub fn line_start(&self, number: u64) -> Result<(u64, u64)> {
        if !(1..=self.line_count).contains(&number) {
            return Err("行号超出范围");
        }
        if self.hex {
            return Ok((number - 1, (number - 1) * 16));
        }
        if number == 1 {
            return Ok((0, self.start));
        }
        let j = self.anchors.partition_point(|a| a.logical < number) - 1;
        let a = self.anchors[j];
        let buf = self.chunk(j)?;
        let (mut i, mut row, mut n) = (0, a.row, a.logical);
        while i < buf.len() {
            let s = split(&buf[i..], self.codec);
            i += s.total;
            row += 1;
            n += u64::from(s.eol.is_some());
            if n == number {
                return Ok((row, a.byte + i as u64));
            }
        }
        Err("无法定位该行，请重新打开文件")
    }
    pub fn row_of(&self, byte: u64) -> Result<u64> {
        if self.hex {
            return Ok((byte / 16).min(self.rows - 1));
        }
        let j = self
            .anchors
            .partition_point(|a| a.byte <= byte)
            .saturating_sub(1);
        let a = self.anchors[j];
        let buf = self.chunk(j)?;
        let mut i = 0;
        let mut row = a.row;
        while i < buf.len() {
            let s = split(&buf[i..], self.codec);
            i += s.total;
            if a.byte + i as u64 > byte {
                break;
            }
            row += 1;
        }
        Ok(row.min(self.rows - 1))
    }
    fn chunk(&self, j: usize) -> Result<Vec<u8>> {
        self.bytes
            .read(self.anchors[j].byte..self.anchors.get(j + 1).map_or(self.bytes.len, |a| a.byte))
    }
    pub fn lines(&self, first: u64, n: usize) -> Result<Vec<Line>> {
        let mut out = Vec::new();
        if first >= self.rows {
            return Ok(out);
        }
        if self.hex {
            let base = first * 16;
            let bytes = self
                .bytes
                .read(base..self.bytes.len.min(base + n as u64 * 16))?;
            for (i, b) in bytes.chunks(16).enumerate() {
                let start = base + i as u64 * 16;
                let end = start + b.len() as u64;
                let mut text = String::new();
                for byte in b {
                    let _ = write!(text, "{byte:02X} ");
                }
                for _ in b.len()..16 {
                    text.push_str("   ")
                }
                text.push(' ');
                text.extend(b.iter().map(|&c| {
                    if (32..=126).contains(&c) {
                        c as char
                    } else {
                        '.'
                    }
                }));
                out.push(Line {
                    row: first + i as u64,
                    number: first + i as u64 + 1,
                    start,
                    end,
                    next: end,
                    text,
                    stops: (start..=end).collect(),
                    invalid: false,
                })
            }
            if bytes.is_empty() {
                out.push(Line::empty(0, 0, 1))
            }
            return Ok(out);
        }
        let mut j = self
            .anchors
            .partition_point(|a| a.row <= first)
            .saturating_sub(1);
        let mut logical = self.anchors[j].logical;
        while let Some(a) = self.anchors.get(j) {
            let b = self.chunk(j)?;
            let mut i = 0;
            let mut row = a.row;
            while i < b.len() {
                let split = split(&b[i..], self.codec);
                if row >= first {
                    let base = a.byte + i as u64;
                    let mut line = Line::empty(base, row, logical);
                    let mut k = i;
                    while k < i + split.body {
                        let (c, len, bad) = character(&b[k..], self.codec);
                        line.text.push(if c.is_control() && c != '\t' {
                            '�'
                        } else {
                            c
                        });
                        k += len;
                        line.stops.push(a.byte + k as u64);
                        line.invalid |= bad;
                    }
                    line.end = base + split.body as u64;
                    line.next = base + split.total as u64;
                    out.push(line);
                    if out.len() == n {
                        return Ok(out);
                    }
                }
                logical += u64::from(split.eol.is_some());
                i += split.total;
                row += 1;
            }
            j += 1;
        }
        if first + (out.len() as u64) < self.rows {
            out.push(Line::empty(self.bytes.len, self.rows - 1, logical))
        }
        Ok(out)
    }
    pub fn line(&self, row: u64) -> Result<Line> {
        self.lines(row.min(self.rows - 1), 1)?
            .pop()
            .ok_or("无法定位文件行")
    }
    pub fn snap(&self, offset: u64) -> Result<u64> {
        let byte = offset.clamp(self.start, self.bytes.len);
        if self.hex {
            return Ok(byte);
        }
        let l = self.line(self.row_of(byte)?)?;
        Ok(l.at(l.column(byte)))
    }
    pub fn step(&self, byte: u64, right: bool) -> Result<u64> {
        if self.hex {
            return Ok(if right {
                (byte + 1).min(self.bytes.len)
            } else {
                byte.saturating_sub(1)
            });
        }
        if !right {
            return self.snap(byte.saturating_sub(1));
        }
        let line = self.line(self.row_of(byte)?)?;
        Ok(line
            .stops
            .get(line.column(byte) + 1)
            .copied()
            .unwrap_or(line.next))
    }

    pub fn copy(&self, r: Range<u64>) -> Result<String> {
        // The OS clipboard accepts a single string. Reject oversized transfers
        // explicitly, never truncate or delete a cut whose copy failed.
        if r.end - r.start > 128 * 1024 * 1024 {
            return Err("剪贴板单次最多复制 128 MiB 源数据，请缩小选区或使用另存为");
        }
        let data = self.bytes.read(r)?;
        if self.hex {
            let mut s = String::with_capacity(data.len() * 3);
            for b in data {
                if !s.is_empty() {
                    s.push(' ')
                }
                let _ = write!(s, "{b:02X}");
            }
            return Ok(s);
        }
        let text = CODECS[self.codec]
            .decode_without_bom_handling_and_without_replacement(&data)
            .ok_or("选区含无效字符，请改用 HEX 复制")?;
        if text.contains('\0') {
            return Err("选区含零字节，请改用 HEX 复制");
        }
        Ok(text.replace("\r\n", "\n").replace('\r', "\n"))
    }
    // Each anchor is on both a character and a visual row boundary. In
    // particular a CRLF or surrogate pair can never straddle these chunks.
    pub(super) fn chunks(&self, mut f: impl FnMut(u64, &[u8]) -> Result<()>) -> Result<()> {
        for (j, a) in self.anchors.iter().enumerate() {
            f(a.byte, &self.chunk(j)?)?;
        }
        Ok(())
    }
    pub(super) fn fragments(
        &self,
        cancel: &AtomicBool,
        mut visit: impl FnMut(u64, u64, &[u8], u64, bool) -> Result<()>,
    ) -> Result<()> {
        let mut row = 0;
        self.chunks(|at, data| {
            check(cancel)?;
            let mut i = 0;
            while i < data.len() {
                let s = split(&data[i..], self.codec);
                let end = at + (i + s.total) as u64;
                visit(
                    row,
                    at + i as u64,
                    &data[i..i + s.body],
                    end,
                    s.eol.is_some() || end == self.bytes.len,
                )?;
                i += s.total;
                row += 1;
            }
            Ok(())
        })?;
        if row < self.rows {
            visit(row, self.bytes.len, &[], self.bytes.len, true)?;
        }
        Ok(())
    }
}
impl Line {
    fn empty(start: u64, row: u64, number: u64) -> Self {
        Self {
            row,
            number,
            start,
            end: start,
            next: start,
            text: String::new(),
            stops: vec![start],
            invalid: false,
        }
    }
}
