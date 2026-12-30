//! Scans use immutable document snapshots. All results are offsets in the
//! original byte space. Hidden ranges are never glued together for matching.
use super::{
    document::{Document, character, hex_input},
    file::{Result, check},
};
use regex::{Regex, RegexBuilder};
use std::{
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU8, Ordering},
    },
};

const BLOCK: usize = 256 * 1024;
const MAX_RUNS: usize = 1 << 20;
const LIMIT: &str = "结果过于分散，索引达到上限，请缩小范围或细化条件";

#[derive(Default, Clone, PartialEq, Eq)]
pub(super) struct Filter {
    pub include: String,
    pub exclude: String,
}
impl Filter {
    pub fn active(&self) -> bool {
        !self.include.is_empty() || !self.exclude.is_empty()
    }
}
#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct Query {
    pub text: String,
    pub case: bool,
    pub word: bool,
    pub regex: bool,
    pub scoped: bool,
}

struct Band {
    source: Range<u64>,
    bytes: Range<u64>,
    first: u64,
}
#[derive(Default)]
pub(super) struct Rows {
    bands: Vec<Band>,
    pub len: u64,
    pub matched: u64,
    pub total: u64,
}
impl Rows {
    fn push(&mut self, source: Range<u64>, bytes: Range<u64>, keep: bool) -> Result<()> {
        self.total += 1;
        if !keep {
            return Ok(());
        }
        self.matched += 1;
        let first = self.len;
        self.len += source.end - source.start;
        if let Some(b) = self.bands.last_mut()
            && b.source.end == source.start
        {
            b.source.end = source.end;
            b.bytes.end = bytes.end;
        } else {
            if self.bands.len() >= MAX_RUNS {
                return Err(LIMIT);
            }
            self.bands.push(Band {
                source,
                bytes,
                first,
            });
        }
        Ok(())
    }
    pub fn contains(&self, row: u64) -> bool {
        self.bands
            .get(self.bands.partition_point(|b| b.source.end <= row))
            .is_some_and(|b| b.source.contains(&row))
    }
    pub fn covers(&self, r: Range<u64>) -> bool {
        r.is_empty()
            || self
                .bands
                .get(self.bands.partition_point(|b| b.bytes.end <= r.start))
                .is_some_and(|b| b.bytes.start <= r.start && b.bytes.end >= r.end)
    }
    pub fn display(&self, row: u64) -> u64 {
        self.bands
            .get(self.bands.partition_point(|b| b.source.end <= row))
            .map_or(self.len.saturating_sub(1), |b| {
                b.first + row.saturating_sub(b.source.start)
            })
    }
    pub fn source(&self, row: u64) -> (u64, u64) {
        let i = self
            .bands
            .partition_point(|b| b.first <= row)
            .saturating_sub(1);
        if let Some(b) = self.bands.get(i) {
            let r = b.source.start + (row - b.first);
            (r, b.source.end.saturating_sub(r))
        } else {
            (0, 0)
        }
    }
}

// Runs handle dense byte and zero-width matches without an allocation per hit.
struct Run {
    index: u64,
    start: u64,
    len: u64,
    step: u64,
}
#[derive(Default)]
pub(super) struct Hits {
    runs: Vec<Run>,
    pub len: u64,
    pub incomplete: bool,
}
impl Hits {
    fn push(&mut self, start: u64, end: u64) -> Result<()> {
        let len = end - start;
        if let Some(r) = self.runs.last_mut()
            && r.len == len
        {
            let count = self.len - r.index;
            if count == 1 {
                r.step = start - r.start;
            }
            if start - r.start == count * r.step {
                self.len += 1;
                return Ok(());
            }
        }
        if self.runs.len() >= MAX_RUNS {
            return Err(LIMIT);
        }
        self.runs.push(Run {
            index: self.len,
            start,
            len,
            step: 0,
        });
        self.len += 1;
        Ok(())
    }
    pub fn get(&self, index: u64) -> Option<Range<u64>> {
        if index >= self.len {
            return None;
        }
        let r = &self.runs[self.runs.partition_point(|r| r.index <= index) - 1];
        let at = r.start + (index - r.index) * r.step;
        Some(at..at + r.len)
    }
    pub fn lower(&self, pos: u64) -> u64 {
        let i = self.runs.partition_point(|r| r.start < pos);
        if i == 0 {
            return 0;
        }
        let r = &self.runs[i - 1];
        let end = self.runs.get(i).map_or(self.len, |r| r.index);
        if r.step == 0 {
            end
        } else {
            (r.index + (pos - r.start).div_ceil(r.step)).min(end)
        }
    }
    pub fn visible(&self, range: Range<u64>) -> impl Iterator<Item = Range<u64>> + '_ {
        let start = self.lower(range.start).saturating_sub(1);
        (start..self.len)
            .map_while(|i| self.get(i))
            .take_while(move |m| m.start < range.end)
            .filter(move |m| m.end > range.start || m.start >= range.start)
    }
}

pub(super) struct Output {
    pub rows: Option<Arc<Rows>>,
    pub hits: Result<Hits>,
}
struct Progress<'a> {
    stop: &'a AtomicBool,
    value: &'a AtomicU8,
    len: u64,
    base: u8,
    scale: u8,
}
impl Progress<'_> {
    fn tick(&self, at: u64) -> Result<()> {
        check(self.stop)?;
        self.value.store(
            self.base + (at.saturating_mul(self.scale as u64) / self.len.max(1)) as u8,
            Ordering::Relaxed,
        );
        Ok(())
    }
}
pub(super) fn analyze(
    doc: &Document,
    filter: &Filter,
    query: &Query,
    previous: Option<Arc<Rows>>,
    stop: &AtomicBool,
    value: &AtomicU8,
) -> Result<Output> {
    if filter
        .include
        .len()
        .max(filter.exclude.len())
        .max(query.text.len())
        > 32768
    {
        return Err("条件过长，单项最多 32 KiB");
    }
    let mut p = Progress {
        stop,
        value,
        len: doc.bytes.len,
        base: 0,
        scale: 100,
    };
    let rows = if filter.active() {
        if let Some(cached) = previous {
            Some(cached)
        } else {
            if !query.text.is_empty() {
                p.scale = 50;
            }
            let rows = if doc.hex {
                filter_hex(doc, filter, &p)?
            } else {
                filter_text(doc, filter, &p)?
            };
            p.base = p.scale;
            p.scale = 100 - p.scale;
            Some(Arc::new(rows))
        }
    } else {
        None
    };
    let within = rows.as_deref().filter(|_| query.scoped);
    let hits = if query.text.is_empty() {
        Ok(Hits::default())
    } else if doc.hex {
        find_hex(doc, query, within, &p)
    } else {
        find_text(doc, query, within, &p)
    };
    check(stop)?;
    Ok(Output { rows, hits })
}

fn filter_hex(doc: &Document, filter: &Filter, p: &Progress) -> Result<Rows> {
    let parse = |s: &str| {
        if s.is_empty() {
            Ok(None)
        } else {
            hex_input(s).map(Some)
        }
    };
    let inc = parse(&filter.include)?;
    let exc = parse(&filter.exclude)?;
    let margin = inc
        .as_ref()
        .map_or(0, Vec::len)
        .max(exc.as_ref().map_or(0, Vec::len))
        .saturating_sub(1) as u64;
    let inc = inc.as_deref().map(memchr::memmem::Finder::new);
    let exc = exc.as_deref().map(memchr::memmem::Finder::new);
    let len = doc.bytes.len;
    let mut out = Rows::default();
    for first in (0..doc.rows).step_by(BLOCK / 16) {
        let end = (first + BLOCK as u64 / 16).min(doc.rows);
        p.tick(first * 16)?;
        let base = (first * 16).saturating_sub(margin);
        let data = doc.bytes.read(base..len.min(end * 16 + margin))?;
        // Mark rows touched by any occurrence, including an overlapping
        // sequence straddling the start or the end of this block.
        let mark = |f: Option<&memchr::memmem::Finder<'_>>, default: bool| -> Result<Vec<bool>> {
            let mut marked = vec![false; (end - first) as usize];
            let Some(f) = f else {
                marked.fill(default);
                return Ok(marked);
            };
            let n = f.needle().len() as u64;
            let mut at = 0;
            let mut next = first;
            while let Some(i) = f.find(&data[at..]) {
                check(p.stop)?;
                at += i;
                let start = base + at as u64;
                let last = end.min((start + n).div_ceil(16));
                for r in next.max(start / 16)..last {
                    marked[(r - first) as usize] = true;
                }
                next = next.max(last);
                if next >= end {
                    break;
                }
                // Ignore starts which could reach only already marked rows.
                at = (at + 1).max((next * 16 + 1).saturating_sub(n + base) as usize);
                if at >= data.len() {
                    break;
                }
            }
            Ok(marked)
        };
        let yes = mark(inc.as_ref(), true)?;
        let no = mark(exc.as_ref(), false)?;
        for (i, (yes, no)) in yes.into_iter().zip(no).enumerate() {
            let row = first + i as u64;
            out.push(row..row + 1, row * 16..len.min((row + 1) * 16), yes && !no)?;
        }
    }
    Ok(out)
}

fn compile(pattern: &str, case: bool) -> Result<Regex> {
    RegexBuilder::new(pattern)
        .multi_line(true)
        .case_insensitive(!case)
        .size_limit(4 << 20)
        .dfa_size_limit(2 << 20)
        .build()
        .map_err(|_| "正则表达式无效或过于复杂，请检查括号、转义和重复次数")
}
fn filter_text(doc: &Document, filter: &Filter, p: &Progress) -> Result<Rows> {
    let literal = |s: &str| {
        if s.is_empty() {
            Ok(None)
        } else {
            compile(&regex::escape(s), false).map(Some)
        }
    };
    let inc = literal(&filter.include)?;
    let exc = literal(&filter.exclude)?;
    let carry = 4 * filter.include.len().max(filter.exclude.len()) + 4;
    let mut out = Rows::default();
    let mut text = String::new();
    let (mut yes, mut no) = (inc.is_none(), false);
    let (mut first, mut start) = (0, doc.start);
    doc.fragments(p.stop, |row, at, b, end, last| {
        if row % 1024 == 0 {
            p.tick(at)?
        }
        if !no && (!yes || exc.is_some()) {
            if doc.codec < 2 && b.is_ascii() {
                text.push_str(std::str::from_utf8(b).unwrap());
            } else {
                let mut i = 0;
                while i < b.len() {
                    let (c, n, _) = character(&b[i..], doc.codec);
                    text.push(c);
                    i += n;
                }
            }
            if last || text.len() >= BLOCK {
                yes |= inc.as_ref().is_some_and(|r| r.is_match(&text));
                no |= exc.as_ref().is_some_and(|r| r.is_match(&text));
                if !last {
                    let cut = text.floor_char_boundary(text.len().saturating_sub(carry));
                    text.drain(..cut);
                }
            }
        }
        if last {
            out.push(first..row + 1, start..end, yes && !no)?;
            first = row + 1;
            start = end;
            text.clear();
            (yes, no) = (inc.is_none(), false);
        }
        Ok(())
    })?;
    Ok(out)
}

fn find_hex(doc: &Document, q: &Query, rows: Option<&Rows>, p: &Progress) -> Result<Hits> {
    let bytes = hex_input(&q.text)?;
    let f = memchr::memmem::Finder::new(&bytes);
    let mut hits = Hits::default();
    let len = doc.bytes.len;
    for at in (0..len).step_by(BLOCK) {
        p.tick(at)?;
        let end = len.min(at + BLOCK as u64);
        let data = doc.bytes.read(at..len.min(end + bytes.len() as u64 - 1))?;
        let mut i = 0;
        while let Some(n) = f.find(&data[i..]) {
            i += n;
            let pos = at + i as u64;
            let next = pos + bytes.len() as u64;
            if rows.is_none_or(|r| r.covers(pos..next)) {
                hits.push(pos, next)?
            }
            i += 1;
        }
    }
    Ok(hits)
}

// A bounded pattern needs its longest match plus one UTF-8 scalar for
// assertions. For unbounded patterns we can still prove that no earlier
// start can reach the far side of a byte the pattern cannot consume (e.g.
// LF for .*, or a space for a run of digits). Keep a hard memory bound.
const MAX_LOOKAHEAD: usize = 2 << 20;
enum Lookahead {
    Fixed(usize),
    Variable([bool; 128]),
}
impl Lookahead {
    fn new(expr: &str, q: &Query) -> Self {
        if !q.regex {
            return Self::Fixed(q.text.len() * 4 + 16);
        }
        let Ok(hir) = regex_syntax::ParserBuilder::new()
            .multi_line(true)
            .case_insensitive(!q.case)
            .build()
            .parse(expr)
        else {
            // The compiled matcher is authoritative. On analysis failure
            // never infer a boundary that could make a partial scan exact.
            return Self::Variable([true; 128]);
        };
        if let Some(n) = hir
            .properties()
            .maximum_len()
            .filter(|&n| n <= MAX_LOOKAHEAD)
        {
            return Self::Fixed(n + 4);
        }
        let mut allowed = [false; 128];
        let mut stack = vec![&hir];
        while let Some(h) = stack.pop() {
            use regex_syntax::hir::{Class, HirKind};
            match h.kind() {
                HirKind::Literal(bytes) => {
                    for &b in bytes.0.iter().filter(|b| b.is_ascii()) {
                        allowed[b as usize] = true;
                    }
                }
                HirKind::Class(Class::Bytes(c)) => {
                    for r in c.ranges() {
                        for b in r.start()..=r.end().min(127) {
                            allowed[b as usize] = true;
                        }
                    }
                }
                HirKind::Class(Class::Unicode(c)) => {
                    for r in c.ranges() {
                        for b in r.start() as usize..=(r.end() as usize).min(127) {
                            allowed[b] = true;
                        }
                    }
                }
                _ => stack.extend(h.kind().subs()),
            }
        }
        Self::Variable(allowed)
    }
}

// A decoded window has a byte map back to the immutable snapshot. Collapse all
// line endings to LF here only, never when saving. Keep context on both sides
// for anchors, word boundaries, and matches that cross an index chunk.
#[derive(Default)]
struct Window {
    text: String,
    offsets: Vec<u64>,
    cursor: usize,
    last_end: Option<u64>,
    barrier: usize,
}
impl Window {
    fn append(&mut self, at: u64, data: &[u8], codec: usize, ahead: &Lookahead) {
        let old = self.text.len();
        self.decode(at, data, codec);
        if let Lookahead::Variable(allowed) = ahead
            && let Some(i) = self.text.as_bytes()[old..]
                .iter()
                .rposition(|&b| b.is_ascii() && !allowed[b as usize])
        {
            self.barrier = old + i;
        }
    }
    fn decode(&mut self, at: u64, data: &[u8], codec: usize) {
        self.offsets.pop();
        if codec < 2 && data.is_ascii() && !data.contains(&b'\r') {
            self.text.push_str(std::str::from_utf8(data).unwrap());
            self.offsets.extend(at..=at + data.len() as u64);
            return;
        }
        let mut i = 0;
        while i < data.len() {
            let (mut c, n, _) = character(&data[i..], codec);
            let start = at + i as u64;
            i += n;
            if c == '\r' {
                if i < data.len() && character(&data[i..], codec).0 == '\n' {
                    i += n
                }
                c = '\n';
            }
            self.text.push(c);
            self.offsets.resize(self.text.len(), start);
        }
        self.offsets.push(at + data.len() as u64);
    }
    fn scan(
        &mut self,
        pattern: &Regex,
        rows: Option<&Rows>,
        hits: &mut Hits,
        p: &Progress,
        last: bool,
        uncertain: bool,
    ) -> Result<()> {
        let end = if last {
            self.text.len()
        } else {
            self.text.floor_char_boundary(BLOCK)
        };
        let start = self.cursor.min(self.text.len());
        let mut cursor = start;
        let text = &self.text;
        let map = &self.offsets;
        let mut search = |lo: usize, hi: usize, continues: bool| -> Result<()> {
            let mut from = cursor.max(lo);
            if from > end || from > hi {
                return Ok(());
            }
            // A missing terminator beyond this window could otherwise be
            // silently reported as zero matches. Filtered bands that actually
            // end in the window do not need any further lookahead.
            hits.incomplete |= uncertain && continues && from < end;
            while let Some(m) = pattern.find_at(&text[..hi], from) {
                check(p.stop)?;
                if m.start() >= end && (!last || m.start() > end) {
                    break;
                }
                if m.end() == text.len() && !last {
                    return Err("正则匹配触及扫描边界，无法确认完整结果。请缩短匹配范围。");
                }
                // A trailing zero-width match belongs to the following row.
                if m.start() == hi && map[hi] < p.len {
                    break;
                }
                let a = map[m.start()];
                let b = map[m.end()];
                if !m.is_empty() || self.last_end != Some(a) {
                    hits.push(a, b)?;
                    self.last_end = Some(b);
                }
                from = m.end();
                if m.is_empty() {
                    if from == hi {
                        break;
                    }
                    from += text[from..].chars().next().unwrap().len_utf8();
                }
                cursor = from;
            }
            Ok(())
        };
        if let Some(rows) = rows {
            let i = rows.bands.partition_point(|b| b.bytes.end < map[start]);
            for band in &rows.bands[i..] {
                if band.bytes.start > map[end] {
                    break;
                }
                let lo = map.partition_point(|&x| x < band.bytes.start);
                let hi = map.partition_point(|&x| x < band.bytes.end).min(text.len());
                search(lo, hi, band.bytes.end > *map.last().unwrap())?;
            }
        } else {
            search(0, text.len(), true)?
        }
        if !last {
            let cut = self.text.floor_char_boundary(end - 1);
            self.cursor = cursor.max(end) - cut;
            self.barrier = self.barrier.saturating_sub(cut);
            self.text.drain(..cut);
            self.offsets.drain(..cut);
        }
        Ok(())
    }
}
fn find_text(doc: &Document, q: &Query, rows: Option<&Rows>, p: &Progress) -> Result<Hits> {
    let needle = q.text.replace("\r\n", "\n").replace('\r', "\n");
    let mut expression = if q.regex {
        needle
    } else {
        regex::escape(&needle)
    };
    if q.word {
        expression = format!(r"\b(?:{expression})\b")
    }
    let re = compile(&expression, q.case)?;
    let mut hits = Hits::default();
    let mut win = Window::default();
    let ahead = Lookahead::new(&expression, q);
    doc.chunks(|at, b| {
        p.tick(at)?;
        win.append(at, b, doc.codec, &ahead);
        if at + b.len() as u64 == doc.bytes.len {
            return Ok(());
        }
        loop {
            let uncertain = match ahead {
                Lookahead::Fixed(n) if win.text.len() > BLOCK + n => false,
                Lookahead::Variable(_) if win.barrier >= BLOCK => false,
                Lookahead::Variable(_) if win.text.len() > BLOCK + MAX_LOOKAHEAD => true,
                _ => break,
            };
            win.scan(&re, rows, &mut hits, p, false, uncertain)?;
        }
        Ok(())
    })?;
    win.scan(&re, rows, &mut hits, p, true, false)?;
    Ok(hits)
}
