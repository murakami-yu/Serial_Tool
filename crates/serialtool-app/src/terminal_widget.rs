//! Embedded VT100/xterm terminal widget backed by `alacritty_terminal 0.26` + Win32 `ConPtySession`,
//! with reactive UI wakeup (`ctx.request_repaint()`), full ANSI 16/256/RGB colors, scrollback,
//! and `egui 0.38` `ImeEvent` (`Preedit` / `Commit` / `DeleteSurrounding`) with anchor freezing.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use alacritty_terminal::event::{Event as TermEvent, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::term::Config as TermConfig;
use alacritty_terminal::term::cell::Flags as CellFlags;
use alacritty_terminal::vte::ansi::{self, Color as AnsiColor, NamedColor};
use bytes::Bytes;
use crossbeam_channel::{Receiver, bounded};
use egui::{
    Color32, Context, CornerRadius, Event, FontFamily, FontId, ImeEvent, Key, Modifiers, Pos2,
    Rect, RichText, Sense, Stroke, TextFormat, Ui, Vec2, output::IMEOutput, text::LayoutJob,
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

/// Interactive ConPTY + `alacritty_terminal` + `egui 0.38` IME widget.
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
    auto_started_once: bool,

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
            auto_started_once: false,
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

    /// Auto-start PowerShell the first time the user opens the Terminal tab.
    pub fn ensure_started(&mut self, ctx: &Context) {
        if !self.auto_started_once {
            self.auto_started_once = true;
            self.start_shell(ctx);
        }
    }

    #[must_use]
    pub fn is_shell_running(&self) -> bool {
        #[cfg(windows)]
        {
            self.pty.as_ref().is_some_and(ConPtySession::is_open)
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    pub fn start_shell(&mut self, ctx: &Context) {
        #[cfg(windows)]
        {
            self.stop_shell();
            // Clear screen buffer for a fresh session
            self.parser.advance(&mut self.term, b"\x1b[2J\x1b[H");
            let (tx, rx) = bounded::<ConPtyEvent>(4096);
            let wake_ctx = ctx.clone();
            let wakeup: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
                wake_ctx.request_repaint();
            });
            match ConPtySession::spawn_with_wakeup(
                self.shell_command.clone(),
                self.cols,
                self.rows,
                None,
                tx,
                Some(wakeup),
            ) {
                Ok(session) => {
                    self.shell_status = format!("运行中 (PID {})", session.pid);
                    self.pty = Some(session);
                    self.pty_rx = Some(rx);
                    ctx.request_repaint();
                }
                Err(err) => {
                    self.shell_status = format!("启动失败: {err}");
                }
            }
        }
        #[cfg(not(windows))]
        let _ = ctx;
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
    /// Returns `true` if data was processed or more remains (caller should request repaint).
    pub fn pump_frame(&mut self) -> bool {
        let mut got_any = false;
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
            if !pending_chunks.is_empty() {
                got_any = true;
            }
            for bytes in pending_chunks {
                self.enqueue_display_bytes(bytes);
            }
            if let Some(reason) = exited {
                self.shell_status = reason;
                self.pty = None;
                self.pty_rx = None;
                got_any = true;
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
            got_any = true;
        }
        got_any || !self.inbox.is_empty()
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
        let ctx = ui.ctx().clone();
        self.ensure_started(&ctx);

        // Toolbar card
        palette.card_frame().show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                let running = self.is_shell_running();
                let dot_color = if running {
                    palette.color32(42) // Ok
                } else {
                    palette.color32(22) // Muted
                };
                ui.label(RichText::new("●").color(dot_color));
                ui.label(RichText::new(format!("本地终端: {}", self.shell_status)).strong());
                if ui.button("重启 PowerShell").clicked() {
                    self.start_shell(&ctx);
                }
                if running && ui.button("停止").clicked() {
                    self.stop_shell();
                }
                if ui.button("清屏").clicked() {
                    self.parser.advance(&mut self.term, b"\x1b[2J\x1b[H");
                }
                ui.separator();
                ui.checkbox(&mut self.use_fallback_input_bar, "底部 IME 兜底输入条");
                ui.separator();
                ui.label(
                    RichText::new(format!(
                        "{:.0}pt · {}×{} · RX {} B · 丢弃 {} B",
                        self.font_size,
                        self.cols,
                        self.rows,
                        self.total_rx_bytes,
                        self.dropped_display_bytes
                    ))
                    .color(palette.color32(22)),
                );
            });
        });

        ui.add_space(6.0);

        let font_id = FontId::new(self.font_size, FontFamily::Name(TERMINAL_FONT_FAMILY.into()));
        let ppp = ui.ctx().pixels_per_point();
        let raw_cell_w = ui.fonts_mut(|f| f.glyph_width(&font_id, 'W')).max(7.0);
        let raw_cell_h = ui.fonts_mut(|f| f.row_height(&font_id)).max(15.0);
        let cell_w = (raw_cell_w * ppp).round() / ppp;
        let cell_h = (raw_cell_h * ppp).round() / ppp;

        let bottom_reserve = if self.use_fallback_input_bar {
            86.0
        } else {
            46.0
        };
        let avail = ui.available_size();
        let canvas_h = (avail.y - bottom_reserve).max(200.0);
        let (rect, response) = ui.allocate_exact_size(
            Vec2::new(avail.x.max(240.0), canvas_h),
            Sense::click_and_drag(),
        );
        if response.clicked() {
            response.request_focus();
        }

        // Resize terminal grid when viewport changes
        let pad = 8.0;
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

        // Ctrl+Wheel zoom or normal scrollback wheel
        if response.hovered() {
            let (ctrl, scroll_y) = ui.input(|i| (i.modifiers.ctrl, i.smooth_scroll_delta.y));
            if ctrl && scroll_y.abs() > 0.1 {
                let step = if scroll_y > 0.0 { 1.0 } else { -1.0 };
                self.font_size = (self.font_size + step).clamp(9.0, 28.0);
            } else if !ctrl && scroll_y.abs() > 1.0 {
                let delta_lines = (scroll_y / 16.0).round() as i32;
                if delta_lines != 0 {
                    self.term.scroll_display(Scroll::Delta(delta_lines));
                }
            }
        }

        // Paint terminal background, focus border, ANSI-colored rows, and cursor
        let term_bg = palette.color32(47); // TermContentBg
        let term_fg = palette.color32(48); // TermText
        let cursor_col = palette.color32(50); // TermCursorHex
        let border_col = if response.has_focus() {
            palette.color32(23) // Accent focus ring
        } else {
            palette.color32(12) // Border
        };

        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::same(8), term_bg);
        painter.rect_stroke(
            rect,
            CornerRadius::same(8),
            Stroke::new(if response.has_focus() { 1.5 } else { 1.0 }, border_col),
            egui::StrokeKind::Inside,
        );

        let content = self.term.renderable_content();
        let display_offset = content.display_offset as i32;
        let cursor_point = content.cursor.point;

        // Collect rows with per-cell foreground/background colors
        let row_count = self.rows as usize;
        let mut row_jobs: Vec<LayoutJob> = (0..row_count).map(|_| LayoutJob::default()).collect();
        let mut row_has_text = vec![false; row_count];

        // Buffer per-row runs to minimize LayoutJob sections
        let mut cur_row_idx: Option<usize> = None;
        let mut run_text = String::new();
        let mut run_fg = term_fg;
        let mut run_bg = Color32::TRANSPARENT;

        let flush_run = |row_idx: usize,
                         text: &mut String,
                         fg: Color32,
                         bg: Color32,
                         jobs: &mut [LayoutJob],
                         has_text: &mut [bool],
                         fid: &FontId| {
            if !text.is_empty() && row_idx < jobs.len() {
                if !text.trim().is_empty() || bg != Color32::TRANSPARENT {
                    has_text[row_idx] = true;
                }
                let fmt = TextFormat {
                    font_id: fid.clone(),
                    color: fg,
                    background: bg,
                    ..Default::default()
                };
                jobs[row_idx].append(text, 0.0, fmt);
                text.clear();
            }
        };

        for indexed in content.display_iter {
            let visual_row = indexed.point.line.0 + display_offset;
            if visual_row < 0 || (visual_row as usize) >= row_count {
                continue;
            }
            let r = visual_row as usize;
            if indexed.cell.flags.contains(CellFlags::WIDE_CHAR_SPACER) {
                continue;
            }

            let inverse = indexed.cell.flags.contains(CellFlags::INVERSE);
            let mut fg = resolve_ansi_color(indexed.cell.fg, term_fg, term_bg, true);
            let mut bg = resolve_ansi_color(indexed.cell.bg, term_fg, term_bg, false);
            if inverse {
                std::mem::swap(&mut fg, &mut bg);
            }
            let bg_paint = if bg == term_bg { Color32::TRANSPARENT } else { bg };

            if cur_row_idx != Some(r) || fg != run_fg || bg_paint != run_bg {
                if let Some(prev_r) = cur_row_idx {
                    flush_run(
                        prev_r,
                        &mut run_text,
                        run_fg,
                        run_bg,
                        &mut row_jobs,
                        &mut row_has_text,
                        &font_id,
                    );
                }
                cur_row_idx = Some(r);
                run_fg = fg;
                run_bg = bg_paint;
            }
            run_text.push(indexed.cell.c);
        }
        if let Some(prev_r) = cur_row_idx {
            flush_run(
                prev_r,
                &mut run_text,
                run_fg,
                run_bg,
                &mut row_jobs,
                &mut row_has_text,
                &font_id,
            );
        }

        for (r, job) in row_jobs.into_iter().enumerate() {
            if !row_has_text[r] {
                continue;
            }
            let y = rect.top() + pad + r as f32 * cell_h;
            let galley = painter.layout_job(job);
            painter.galley(Pos2::new(rect.left() + pad, y), galley, term_fg);
        }

        // Cursor rect (for painting and IME candidate anchor)
        let cur_row = (cursor_point.line.0 + display_offset).max(0) as f32;
        let cur_col = cursor_point.column.0 as f32;
        let cursor_rect = Rect::from_min_size(
            Pos2::new(
                rect.left() + pad + cur_col * cell_w,
                rect.top() + pad + cur_row * cell_h,
            ),
            Vec2::new(cell_w, cell_h),
        );
        if response.has_focus() {
            painter.rect_filled(
                Rect::from_min_size(cursor_rect.min, Vec2::new(2.5, cell_h)),
                0.0,
                cursor_col,
            );
        } else {
            painter.rect_stroke(
                cursor_rect,
                0.0,
                Stroke::new(1.0, cursor_col),
                egui::StrokeKind::Inside,
            );
        }

        // Handle keyboard & egui 0.38 ImeEvent when focused (and not using fallback bar)
        if response.has_focus() && !self.use_fallback_input_bar {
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
                                self.log_ime("Preedit(清空)");
                            } else {
                                if self.frozen_ime_rect.is_none() {
                                    self.frozen_ime_rect = Some(cursor_rect);
                                }
                                self.preedit_text = text.clone();
                                self.preedit_active_range = active_range_chars.clone();
                                self.log_ime(format!(
                                    "Preedit({text:?}, range={active_range_chars:?})"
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
                painter.rect_filled(box_rect, 3.0, palette.color32(23)); // Accent
                painter.galley(
                    Pos2::new(box_rect.left() + 4.0, box_rect.top() + 1.0),
                    galley,
                    palette.color32(24), // AccentFg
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
            self.preedit_text.clear();
            self.preedit_active_range = None;
            self.frozen_ime_rect = None;
        }

        // Optional fallback floating IME input bar
        if self.use_fallback_input_bar {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label("兜底中文输入:");
                let edit = ui.add(
                    egui::TextEdit::singleline(&mut self.fallback_input_buf)
                        .desired_width((ui.available_width() - 110.0).max(160.0))
                        .hint_text("输入中文或命令后按回车发送至终端"),
                );
                let submit = ui.button("发送").clicked()
                    || (edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)));
                if submit && !self.fallback_input_buf.is_empty() {
                    let s = std::mem::take(&mut self.fallback_input_buf);
                    self.write_to_pty(s.as_bytes());
                    self.write_to_pty(b"\r");
                    edit.request_focus();
                }
            });
        }

        // Legible IME diagnostic bar
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            let focus_hint = if response.has_focus() {
                "终端已聚焦（可直接打字 / 切中文输入法）"
            } else {
                "点击上方黑色终端区域获取焦点后即可输入"
            };
            ui.label(RichText::new(focus_hint).color(palette.color32(22)));
            if !self.ime_log.is_empty() {
                ui.separator();
                ui.label(RichText::new("最近 IME:").color(palette.color32(22)));
                for entry in self.ime_log.iter().rev().take(3) {
                    ui.monospace(format!("[{}ms] {}", entry.elapsed_ms, entry.detail));
                }
            }
        });
    }
}

/// Resolve ANSI 16/256/RGB color, preserving v1.8.5's rule that default foreground & ANSI white
/// follow `TermText` while semantic colors (red/green/yellow/blue/magenta/cyan) stay vivid.
fn resolve_ansi_color(color: AnsiColor, term_fg: Color32, term_bg: Color32, is_fg: bool) -> Color32 {
    match color {
        AnsiColor::Spec(rgb) => Color32::from_rgb(rgb.r, rgb.g, rgb.b),
        AnsiColor::Named(named) => match named {
            NamedColor::Foreground | NamedColor::BrightForeground | NamedColor::DimForeground => {
                term_fg
            }
            NamedColor::Background => term_bg,
            NamedColor::White | NamedColor::BrightWhite | NamedColor::DimWhite if is_fg => term_fg,
            NamedColor::White => Color32::from_rgb(0xD6, 0xD9, 0xE0),
            NamedColor::BrightWhite => Color32::from_rgb(0xFF, 0xFF, 0xFF),
            NamedColor::DimWhite => Color32::from_rgb(0xA0, 0xA4, 0xAC),
            NamedColor::Black => Color32::from_rgb(0x1E, 0x1E, 0x22),
            NamedColor::BrightBlack | NamedColor::DimBlack => Color32::from_rgb(0x6E, 0x72, 0x7A),
            NamedColor::Red | NamedColor::DimRed => Color32::from_rgb(0xE0, 0x56, 0x56),
            NamedColor::BrightRed => Color32::from_rgb(0xFF, 0x6B, 0x6B),
            NamedColor::Green | NamedColor::DimGreen => Color32::from_rgb(0x4E, 0xC9, 0x7A),
            NamedColor::BrightGreen => Color32::from_rgb(0x6C, 0xE8, 0x96),
            NamedColor::Yellow | NamedColor::DimYellow => Color32::from_rgb(0xE5, 0xB5, 0x3A),
            NamedColor::BrightYellow => Color32::from_rgb(0xFF, 0xD1, 0x5C),
            NamedColor::Blue | NamedColor::DimBlue => Color32::from_rgb(0x4B, 0x9A, 0xF5),
            NamedColor::BrightBlue => Color32::from_rgb(0x73, 0xB8, 0xFF),
            NamedColor::Magenta | NamedColor::DimMagenta => Color32::from_rgb(0xC6, 0x78, 0xDD),
            NamedColor::BrightMagenta => Color32::from_rgb(0xDF, 0x9B, 0xF5),
            NamedColor::Cyan | NamedColor::DimCyan => Color32::from_rgb(0x46, 0xC2, 0xCB),
            NamedColor::BrightCyan => Color32::from_rgb(0x70, 0xE2, 0xEB),
            NamedColor::Cursor => term_fg,
        },
        AnsiColor::Indexed(idx) => xterm_256_color(idx),
    }
}

fn xterm_256_color(idx: u8) -> Color32 {
    match idx {
        0 => Color32::from_rgb(0x1E, 0x1E, 0x22),
        1 => Color32::from_rgb(0xE0, 0x56, 0x56),
        2 => Color32::from_rgb(0x4E, 0xC9, 0x7A),
        3 => Color32::from_rgb(0xE5, 0xB5, 0x3A),
        4 => Color32::from_rgb(0x4B, 0x9A, 0xF5),
        5 => Color32::from_rgb(0xC6, 0x78, 0xDD),
        6 => Color32::from_rgb(0x46, 0xC2, 0xCB),
        7 => Color32::from_rgb(0xD6, 0xD9, 0xE0),
        8 => Color32::from_rgb(0x6E, 0x72, 0x7A),
        9 => Color32::from_rgb(0xFF, 0x6B, 0x6B),
        10 => Color32::from_rgb(0x6C, 0xE8, 0x96),
        11 => Color32::from_rgb(0xFF, 0xD1, 0x5C),
        12 => Color32::from_rgb(0x73, 0xB8, 0xFF),
        13 => Color32::from_rgb(0xDF, 0x9B, 0xF5),
        14 => Color32::from_rgb(0x70, 0xE2, 0xEB),
        15 => Color32::from_rgb(0xFF, 0xFF, 0xFF),
        16..=231 => {
            let n = idx - 16;
            let r = n / 36;
            let g = (n % 36) / 6;
            let b = n % 6;
            let cv = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
            Color32::from_rgb(cv(r), cv(g), cv(b))
        }
        232..=255 => {
            let gray = 8 + (idx - 232) * 10;
            Color32::from_rgb(gray, gray, gray)
        }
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
