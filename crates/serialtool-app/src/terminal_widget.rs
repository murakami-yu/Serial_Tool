//! Embedded VT100/xterm terminal widget backed by `alacritty_terminal 0.26` + Win32 `ConPtySession`,
//! with full `egui 0.38` `ImeEvent` (`Preedit` / `Commit` / `DeleteSurrounding`) support and
//! anchor freezing during composition.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use alacritty_terminal::event::{Event as TermEvent, EventListener};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::term::Config as TermConfig;
use alacritty_terminal::vte::ansi;
use bytes::Bytes;
use crossbeam_channel::{Receiver, bounded};
use egui::{
    Color32, Event, FontFamily, FontId, ImeEvent, Key, Modifiers, Pos2, Rect, Sense, Stroke, Ui,
    Vec2, output::IMEOutput,
};
use serialtool_ui::{Palette52, TERMINAL_FONT_FAMILY};

#[cfg(windows)]
use serialtool_platform::windows::conpty::{ConPtyEvent, ConPtySession, preferred_shell_command};

const MAX_INBOX_BYTES: usize = 4 * 1024 * 1024;
const MAX_PUMP_BYTES_PER_FRAME: usize = 64 * 1024;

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

#[derive(Debug, Clone)]
pub struct ImeLogEntry {
    pub elapsed_ms: u128,
    pub detail: String,
}

/// Interactive ConPTY + `alacritty_terminal` + `egui 0.38` IME widget for Spike testing.
pub struct SpikeTerminalWidget {
    term: alacritty_terminal::Term<DummyListener>,
    parser: ansi::Processor,
    cols: u16,
    rows: u16,
    font_size: f32,
    inbox: VecDeque<Bytes>,
    inbox_bytes: usize,
    pub dropped_display_bytes: u64,
    pub total_rx_bytes: u64,

    // IME state (frozen anchor during active preedit)
    pub preedit_text: String,
    pub preedit_active_range: Option<std::ops::Range<usize>>,
    pub frozen_ime_rect: Option<Rect>,
    pub use_fallback_input_bar: bool,
    pub fallback_input_buf: String,
    pub ime_log: VecDeque<ImeLogEntry>,
    started_at: Instant,

    #[cfg(windows)]
    pty: Option<ConPtySession>,
    #[cfg(windows)]
    pty_rx: Option<Receiver<ConPtyEvent>>,
    pub shell_status: String,
    pub shell_command: String,
}

impl Default for SpikeTerminalWidget {
    fn default() -> Self {
        Self::new()
    }
}

impl SpikeTerminalWidget {
    #[must_use]
    pub fn new() -> Self {
        let cols = 100u16;
        let rows = 28u16;
        let cfg = TermConfig {
            scrolling_history: 5000,
            ..TermConfig::default()
        };
        let dims = TermDims {
            cols: cols as usize,
            lines: rows as usize,
        };
        let term = alacritty_terminal::Term::new(cfg, &dims, DummyListener);
        #[cfg(windows)]
        let shell_command = preferred_shell_command();
        #[cfg(not(windows))]
        let shell_command = String::new();

        Self {
            term,
            parser: ansi::Processor::new(),
            cols,
            rows,
            font_size: 14.0,
            inbox: VecDeque::new(),
            inbox_bytes: 0,
            dropped_display_bytes: 0,
            total_rx_bytes: 0,
            preedit_text: String::new(),
            preedit_active_range: None,
            frozen_ime_rect: None,
            use_fallback_input_bar: false,
            fallback_input_buf: String::new(),
            ime_log: VecDeque::with_capacity(64),
            started_at: Instant::now(),
            #[cfg(windows)]
            pty: None,
            #[cfg(windows)]
            pty_rx: None,
            shell_status: "未启动".into(),
            shell_command,
        }
    }

    pub fn start_shell(&mut self) {
        #[cfg(windows)]
        {
            self.stop_shell();
            let (tx, rx) = bounded::<ConPtyEvent>(4096);
            match ConPtySession::spawn(self.shell_command.clone(), self.cols, self.rows, None, tx) {
                Ok(session) => {
                    self.shell_status = format!("运行中 (PID {})", session.pid);
                    self.pty = Some(session);
                    self.pty_rx = Some(rx);
                }
                Err(err) => {
                    self.shell_status = format!("启动失败: {err}");
                }
            }
        }
    }

    pub fn stop_shell(&mut self) {
        #[cfg(windows)]
        {
            if let Some(pty) = self.pty.take() {
                let _ = pty.dispose_for_exit_blocking(Duration::from_millis(1500));
            }
            self.pty_rx = None;
            self.shell_status = "已停止".into();
        }
    }

    pub fn dispose_for_exit(&mut self) {
        #[cfg(windows)]
        {
            if let Some(pty) = self.pty.take() {
                let _ = pty.dispose_for_exit_blocking(Duration::from_millis(1500));
            }
            self.pty_rx = None;
        }
    }

    pub fn enqueue_display_bytes(&mut self, data: Bytes) {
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

    /// Drain ConPTY channel into bounded inbox and pump at most 64 KiB into `alacritty_terminal`.
    /// Returns `true` if more buffered data remains (caller should request repaint).
    pub fn pump_frame(&mut self) -> bool {
        #[cfg(windows)]
        {
            let mut pending_chunks = Vec::new();
            let mut exited = None;
            if let Some(ref rx) = self.pty_rx {
                while let Ok(ev) = rx.try_recv() {
                    match ev {
                        ConPtyEvent::Data(bytes) => pending_chunks.push(bytes),
                        ConPtyEvent::Exited(reason) => exited = Some(reason),
                    }
                }
            }
            for bytes in pending_chunks {
                self.enqueue_display_bytes(bytes);
            }
            if let Some(reason) = exited {
                self.shell_status = reason;
                self.pty = None;
                self.pty_rx = None;
            }
        }

        let mut consumed = 0usize;
        while consumed < MAX_PUMP_BYTES_PER_FRAME {
            let Some(chunk) = self.inbox.pop_front() else {
                break;
            };
            self.inbox_bytes = self.inbox_bytes.saturating_sub(chunk.len());
            consumed += chunk.len();
            self.parser.advance(&mut self.term, &chunk);
        }
        !self.inbox.is_empty()
    }

    pub fn write_to_pty(&mut self, bytes: &[u8]) {
        #[cfg(windows)]
        if let Some(ref pty) = self.pty {
            let _ = pty.write(bytes);
        }
        #[cfg(not(windows))]
        let _ = bytes;
    }

    fn log_ime(&mut self, detail: impl Into<String>) {
        if self.ime_log.len() >= 48 {
            self.ime_log.pop_front();
        }
        self.ime_log.push_back(ImeLogEntry {
            elapsed_ms: self.started_at.elapsed().as_millis(),
            detail: detail.into(),
        });
    }

    pub fn ui(&mut self, ui: &mut Ui, palette: &Palette52) {
        ui.horizontal(|ui| {
            ui.label(format!("Shell: {}", self.shell_status));
            if ui.button("启动/重启 PowerShell").clicked() {
                self.start_shell();
            }
            if ui.button("停止 Shell").clicked() {
                self.stop_shell();
            }
            ui.separator();
            ui.checkbox(&mut self.use_fallback_input_bar, "启用底部 IME 兜底输入条");
            ui.label(format!(
                "字号 {:.1}pt | 网格 {}×{} | RX {} B | 显示丢弃 {} B",
                self.font_size, self.cols, self.rows, self.total_rx_bytes, self.dropped_display_bytes
            ));
        });

        let font_id = FontId::new(self.font_size, FontFamily::Name(TERMINAL_FONT_FAMILY.into()));
        let ppp = ui.ctx().pixels_per_point();
        let raw_cell_w = ui.fonts_mut(|f| f.glyph_width(&font_id, 'W')).max(6.0);
        let raw_cell_h = ui.fonts_mut(|f| f.row_height(&font_id)).max(12.0);
        let cell_w = (raw_cell_w * ppp).round() / ppp;
        let cell_h = (raw_cell_h * ppp).round() / ppp;

        let avail = ui.available_size();
        let canvas_h = (avail.y - if self.use_fallback_input_bar { 120.0 } else { 88.0 }).max(180.0);
        let (rect, response) = ui.allocate_exact_size(
            Vec2::new(avail.x.max(240.0), canvas_h),
            Sense::click_and_drag(),
        );
        if response.clicked() {
            response.request_focus();
        }

        // Resize terminal grid if viewport size changed
        let pad = 6.0;
        let new_cols = (((rect.width() - pad * 2.0) / cell_w).floor() as u16).clamp(20, 300);
        let new_rows = (((rect.height() - pad * 2.0) / cell_h).floor() as u16).clamp(4, 120);
        if new_cols != self.cols || new_rows != self.rows {
            self.cols = new_cols;
            self.rows = new_rows;
            self.term.resize(TermDims {
                cols: new_cols as usize,
                lines: new_rows as usize,
            });
            #[cfg(windows)]
            if let Some(ref pty) = self.pty {
                pty.resize(new_cols, new_rows);
            }
        }

        // Ctrl+Wheel zoom (quantized to 0.5pt to protect glyph atlas)
        if response.hovered() {
            let (ctrl, scroll_y) = ui.input(|i| (i.modifiers.ctrl, i.smooth_scroll_delta.y));
            if ctrl && scroll_y.abs() > 0.1 {
                let step = if scroll_y > 0.0 { 1.0 } else { -1.0 };
                self.font_size = (self.font_size + step).clamp(9.0, 28.0);
            }
        }

        // Paint terminal background and visible rows
        let term_bg = palette.color32(47); // TermContentBg
        let term_fg = palette.color32(48); // TermText
        let cursor_col = palette.color32(50); // TermCursorHex

        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 4.0, term_bg);

        let content = self.term.renderable_content();
        let cursor_point = content.cursor.point;
        let mut lines_text: Vec<String> = vec![String::new(); self.rows as usize];

        for indexed in content.display_iter {
            let line_idx = indexed.point.line.0;
            if line_idx >= 0 && (line_idx as usize) < lines_text.len() {
                let c = indexed.cell.c;
                if !indexed
                    .cell
                    .flags
                    .contains(alacritty_terminal::term::cell::Flags::WIDE_CHAR_SPACER)
                {
                    lines_text[line_idx as usize].push(c);
                }
            }
        }

        for (row_idx, line) in lines_text.iter().enumerate() {
            let trimmed = line.trim_end();
            if !trimmed.is_empty() {
                let y = rect.top() + pad + row_idx as f32 * cell_h;
                painter.text(
                    Pos2::new(rect.left() + pad, y),
                    egui::Align2::LEFT_TOP,
                    trimmed,
                    font_id.clone(),
                    term_fg,
                );
            }
        }

        // Cursor rect (for both painting and IME candidate anchor)
        let cur_row = cursor_point.line.0.max(0) as f32;
        let cur_col = cursor_point.column.0 as f32;
        let cursor_rect = Rect::from_min_size(
            Pos2::new(rect.left() + pad + cur_col * cell_w, rect.top() + pad + cur_row * cell_h),
            Vec2::new(cell_w, cell_h),
        );
        painter.rect_filled(
            Rect::from_min_size(cursor_rect.min, Vec2::new(2.0, cell_h)),
            0.0,
            cursor_col,
        );

        // Handle keyboard & egui 0.38 ImeEvent when focused (and not using fallback bar)
        if response.has_focus() && !self.use_fallback_input_bar {
            // Freeze IME anchor while preedit is non-empty so rapid TUI redraws never bounce the candidate box!
            let ime_anchor = if !self.preedit_text.is_empty() {
                *self.frozen_ime_rect.get_or_insert(cursor_rect)
            } else {
                self.frozen_ime_rect = None;
                cursor_rect
            };
            ui.ctx().output_mut(|o| {
                o.ime = Some(IMEOutput {
                    rect,
                    cursor_rect: ime_anchor,
                    purpose: Default::default(),
                    should_interrupt_composition: false,
                });
            });

            let events = ui.input(|i| i.events.clone());
            for ev in events {
                match ev {
                    Event::Ime(ime_ev) => match ime_ev {
                        ImeEvent::Preedit {
                            text,
                            active_range_chars,
                        } => {
                            if text.is_empty() {
                                self.preedit_text.clear();
                                self.preedit_active_range = None;
                                self.frozen_ime_rect = None;
                                self.log_ime("Preedit(empty/cleared)");
                            } else {
                                if self.frozen_ime_rect.is_none() {
                                    self.frozen_ime_rect = Some(cursor_rect);
                                }
                                self.preedit_text = text.clone();
                                self.preedit_active_range = active_range_chars.clone();
                                self.log_ime(format!(
                                    "Preedit(text={text:?}, range={active_range_chars:?})"
                                ));
                            }
                        }
                        ImeEvent::Commit(committed) => {
                            self.preedit_text.clear();
                            self.preedit_active_range = None;
                            self.frozen_ime_rect = None;
                            self.log_ime(format!("Commit({committed:?})"));
                            if !committed.is_empty() {
                                self.write_to_pty(committed.as_bytes());
                            }
                        }
                        ImeEvent::DeleteSurrounding {
                            before_chars,
                            after_chars,
                        } => {
                            self.log_ime(format!(
                                "DeleteSurrounding(before={before_chars}, after={after_chars})"
                            ));
                            // Only handle within local preedit if active; never send destructive burst blindly
                            for _ in 0..before_chars {
                                self.preedit_text.pop();
                            }
                        }
                        _ => {}
                    },
                    Event::Text(txt) if self.preedit_text.is_empty() => {
                        self.write_to_pty(txt.as_bytes());
                    }
                    Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } if self.preedit_text.is_empty() => {
                        if let Some(seq) = map_key_to_vt(key, modifiers) {
                            self.write_to_pty(seq);
                        }
                    }
                    _ => {}
                }
            }

            // Inline preedit bar directly over frozen cursor anchor
            if !self.preedit_text.is_empty() {
                let anchor = self.frozen_ime_rect.unwrap_or(cursor_rect);
                let galley = painter.layout_no_wrap(
                    self.preedit_text.clone(),
                    font_id.clone(),
                    Color32::WHITE,
                );
                let box_rect = Rect::from_min_size(
                    anchor.min,
                    Vec2::new(galley.size().x + 8.0, cell_h + 2.0),
                );
                painter.rect_filled(box_rect, 2.0, Color32::from_rgb(35, 85, 165));
                painter.galley(
                    Pos2::new(box_rect.left() + 4.0, box_rect.top() + 1.0),
                    galley,
                    Color32::WHITE,
                );
                painter.line_segment(
                    [
                        Pos2::new(box_rect.left() + 2.0, box_rect.bottom() - 1.0),
                        Pos2::new(box_rect.right() - 2.0, box_rect.bottom() - 1.0),
                    ],
                    Stroke::new(1.5, Color32::YELLOW),
                );
            }
        } else if !self.preedit_text.is_empty() {
            // Lost focus: clear stale preedit cleanly
            self.preedit_text.clear();
            self.preedit_active_range = None;
            self.frozen_ime_rect = None;
        }

        // Optional fallback floating IME input bar
        if self.use_fallback_input_bar {
            ui.horizontal(|ui| {
                ui.label("兜底中文输入:");
                let edit = ui.text_edit_singleline(&mut self.fallback_input_buf);
                let submit = ui.button("发送至终端").clicked()
                    || (edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)));
                if submit && !self.fallback_input_buf.is_empty() {
                    let s = std::mem::take(&mut self.fallback_input_buf);
                    self.write_to_pty(s.as_bytes());
                    self.write_to_pty(b"\r");
                }
            });
        }

        // Recent IME diagnostic log strip
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            ui.small("IME 事件日志:");
            for entry in self.ime_log.iter().rev().take(4) {
                ui.small(format!("[{}ms] {}", entry.elapsed_ms, entry.detail));
            }
        });
    }
}

fn map_key_to_vt(key: Key, mods: Modifiers) -> Option<&'static [u8]> {
    if mods.ctrl && key == Key::C {
        return Some(b"\x03");
    }
    if mods.ctrl && key == Key::D {
        return Some(b"\x04");
    }
    if mods.ctrl && key == Key::L {
        return Some(b"\x0c");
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
