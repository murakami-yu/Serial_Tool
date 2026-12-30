use super::*;
use document::Line;
use egui::{Event, ImeEvent, Modifiers};

#[derive(Clone)]
struct Revision {
    doc: Document,
    id: u64,
    anchor: u64,
    cursor: u64,
}
pub(super) struct Editor {
    pub origin: Origin,
    now: Revision,
    saved: u64,
    sequence: u64,
    undo: Vec<Revision>,
    redo: Vec<Revision>,
    pub hit: Option<Range<u64>>,
    pub high: Option<u8>,
    pub preedit: String,
    pub top: f64,
    pub left: f32,
    pub reveal: bool,
    cache: Option<(u64, Vec<Line>)>,
    pub wheel_anchor: Option<f32>,
}
impl Editor {
    pub fn new(origin: Origin, doc: Document) -> Self {
        let start = doc.start;
        Self {
            origin,
            now: Revision {
                doc,
                id: 0,
                anchor: start,
                cursor: start,
            },
            saved: 0,
            sequence: 0,
            undo: vec![],
            redo: vec![],
            hit: None,
            high: None,
            preedit: String::new(),
            top: 0.,
            left: 0.,
            reveal: false,
            cache: None,
            wheel_anchor: None,
        }
    }
    pub fn doc(&self) -> &Document {
        &self.now.doc
    }
    pub fn cursor(&self) -> u64 {
        self.now.cursor
    }
    pub fn selection(&self) -> Range<u64> {
        self.now.cursor.min(self.now.anchor)..self.now.cursor.max(self.now.anchor)
    }
    pub fn dirty(&self) -> bool {
        self.now.id != self.saved || self.high.is_some()
    }
    pub fn saved(&mut self, origin: Origin) {
        self.saved = self.now.id;
        self.now.doc.bytes = origin.buffer();
        self.origin = origin
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty() || self.high.is_some()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    pub fn undo(&mut self, redo: bool) {
        if self.high.take().is_some() {
            return;
        }
        let (from, to) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        if let Some(prev) = from.pop() {
            to.push(std::mem::replace(&mut self.now, prev));
            self.changed()
        }
    }
    fn changed(&mut self) {
        self.cache = None;
        self.hit = None;
        self.high = None;
        self.preedit.clear();
        self.reveal = true;
    }
    pub fn set_view(&mut self, doc: Document) -> Result<()> {
        let start = self.doc().line(self.top as u64)?.start;
        let target = doc.row_of(start)?;
        let cursor = doc.snap(self.cursor())?;
        let anchor = doc.snap(self.now.anchor)?;
        self.now.doc = doc;
        self.now.cursor = cursor;
        self.now.anchor = anchor;
        self.top = target as f64;
        self.left = 0.;
        self.changed();
        self.reveal = false;
        Ok(())
    }
    pub fn move_to(&mut self, pos: u64, extend: bool) {
        self.now.cursor = pos.clamp(self.doc().start, self.doc().bytes.len);
        if !extend {
            self.now.anchor = self.cursor()
        }
        self.hit = None;
        self.high = None;
        self.preedit.clear();
        self.reveal = true;
    }
    pub fn select_hit(&mut self, range: Range<u64>) {
        self.move_to(range.start, false);
        self.move_to(range.end, true);
        self.hit = Some(range);
    }
    pub fn select_all(&mut self) {
        self.move_to(self.doc().start, false);
        self.move_to(self.doc().bytes.len, true);
        self.reveal = false;
    }
    pub fn edit(&mut self, data: Vec<u8>, overwrite: bool) -> Result<()> {
        let mut r = self.selection();
        if r.is_empty() && overwrite {
            r.end = (r.start + data.len() as u64).min(self.doc().bytes.len)
        }
        if r.is_empty() && data.is_empty() {
            return Ok(());
        }
        let end = r.start + data.len() as u64;
        let doc = self
            .doc()
            .replace(r, data, &AtomicBool::new(false), &AtomicU8::new(0))?;
        self.commit(doc, end);
        Ok(())
    }
    pub fn commit(&mut self, doc: Document, end: u64) {
        self.sequence += 1;
        self.redo.clear();
        // Keep snapshots bounded even when anchors span gigabytes.
        let depth =
            (128u64 * 1024 * 1024 * 1024 / self.doc().bytes.len.max(1)).clamp(4, 128) as usize;
        if self.undo.len() >= depth {
            self.undo.drain(..=self.undo.len() - depth);
        }
        self.undo.push(std::mem::replace(
            &mut self.now,
            Revision {
                doc,
                id: self.sequence,
                anchor: end,
                cursor: end,
            },
        ));
        self.changed();
    }
    pub fn input(&mut self, text: &str, paste: bool) -> Result<()> {
        if text.is_empty() {
            return Ok(());
        }
        if self.doc().hex && !paste && text.len() == 1 {
            let Some(d) = text.chars().next().and_then(|c| c.to_digit(16)) else {
                return Err("HEX 输入需要十六进制数字");
            };
            if let Some(h) = self.high.take() {
                return self.edit(vec![h * 16 + d as u8], true);
            }
            self.high = Some(d as u8);
            return Ok(());
        }
        let data = self.doc().insert_data(text)?;
        self.edit(data, self.doc().hex)
    }
    fn delete(&mut self, right: bool) -> Result<()> {
        if self.high.take().is_some() {
            return Ok(());
        }
        if self.selection().is_empty() {
            self.move_to(self.doc().step(self.cursor(), right)?, true)
        }
        self.edit(vec![], false)
    }
    pub fn key(&mut self, key: Key, m: Modifiers, visible: u64) -> Result<()> {
        let ctrl = m.command || m.ctrl;
        let c = self.cursor();
        let doc = self.doc();
        if ctrl {
            match key {
                Key::A => {
                    self.select_all();
                    return Ok(());
                }
                Key::Z | Key::Y => {
                    self.undo(key == Key::Y || m.shift);
                    return Ok(());
                }
                _ => {}
            }
        }
        let next = match key {
            Key::ArrowLeft | Key::ArrowRight => {
                let right = key == Key::ArrowRight;
                let s = self.selection();
                if !s.is_empty() && !m.shift {
                    if right { s.end } else { s.start }
                } else {
                    doc.step(c, right)?
                }
            }
            Key::Home if ctrl => doc.start,
            Key::End if ctrl => doc.bytes.len,
            Key::Home => doc.line(doc.row_of(c)?)?.start,
            Key::End => doc.line(doc.row_of(c)?)?.end,
            Key::PageDown | Key::PageUp | Key::ArrowUp | Key::ArrowDown => {
                let row = doc.row_of(c)?;
                let by = if matches!(key, Key::PageDown | Key::PageUp) {
                    visible.max(1)
                } else {
                    1
                };
                let target = if matches!(key, Key::ArrowUp | Key::PageUp) {
                    row.saturating_sub(by)
                } else {
                    (row + by).min(doc.rows - 1)
                };
                let col = doc.line(row)?.column(c);
                let line = doc.line(target)?;
                let n = line.at(col);
                if n == line.end
                    && line.end == line.next
                    && line.next < doc.bytes.len
                    && target != row
                {
                    line.at(line.stops.len().saturating_sub(2))
                } else {
                    n
                }
            }
            Key::Backspace => return self.delete(false),
            Key::Delete => return self.delete(true),
            Key::Enter if !doc.hex => return self.input("\n", false),
            Key::Tab if !doc.hex => return self.input("\t", false),
            _ => return Ok(()),
        };
        self.move_to(next, m.shift);
        Ok(())
    }
    pub fn visible(&mut self, start: u64, n: usize) -> Result<&[Line]> {
        if !self.cache.as_ref().is_some_and(|(first, lines)| {
            *first <= start
                && *first + lines.len() as u64 >= (start + n as u64).min(self.doc().rows)
        }) {
            let first = start.saturating_sub(20);
            self.cache = Some((first, self.doc().lines(first, n + 48)?));
        }
        let (first, lines) = self.cache.as_ref().unwrap();
        let i = (start - first) as usize;
        Ok(&lines[i..lines.len().min(i + n)])
    }
    pub fn event(&mut self, event: Event, visible: u64) -> Result<()> {
        match event {
            Event::Text(text) if self.preedit.is_empty() => self.input(&text, false)?,
            Event::Paste(text) => self.input(&text, true)?,
            Event::Ime(ImeEvent::Preedit { text, .. }) if !self.doc().hex => self.preedit = text,
            Event::Ime(ImeEvent::Commit(text)) if !self.doc().hex => {
                self.preedit.clear();
                self.input(&text, false)?
            }
            Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } if self.preedit.is_empty() && !modifiers.alt => self.key(key, modifiers, visible)?,
            _ => {}
        }
        Ok(())
    }
}
