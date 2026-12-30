//! Independent, transient file view. A worker can only return a page or a static message.
mod file;
#[cfg(test)]
mod tests;
use super::*;
use crossbeam_channel::{Receiver, Sender, bounded};
use file::{CODECS, Document, Page};
use std::sync::Arc;

type Reply = file::Result<Option<Page>>;
type Work = Box<dyn FnOnce(&AtomicBool) -> Reply + Send>;

struct Request {
    job: Work,
    ctx: egui::Context,
    stop: Arc<AtomicBool>,
    reply: Sender<Reply>,
}

struct Worker {
    tx: Sender<Request>,
    queued: Receiver<Request>,
}
impl Worker {
    fn start() -> Option<Self> {
        let (tx, rx) = bounded::<Request>(1);
        let queued = rx.clone();
        std::thread::Builder::new()
            .name("log-reader".into())
            .spawn(move || {
                while let Ok(request) = rx.recv() {
                    if !request.stop.load(Ordering::Relaxed) {
                        let reply = (request.job)(&request.stop);
                        if request.reply.try_send(reply).is_ok() {
                            request.ctx.request_repaint();
                        }
                    }
                }
            })
            .ok()?;
        Some(Self { tx, queued })
    }
}

enum Operation {
    Open,
    Page,
    Search(Arc<std::sync::atomic::AtomicU8>),
}

struct Pending {
    rx: Receiver<Reply>,
    stop: Arc<AtomicBool>,
    status: Operation,
}
impl Drop for Pending {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[derive(Default)]
pub(crate) struct Reader {
    page: Option<Page>,
    worker: Option<Worker>,
    pending: Option<Pending>,
    message: Option<&'static str>,
    query: String,
    find: bool,
    focus_find: bool,
    jump: bool,
    focus_body: bool,
    pub(super) keep_live_selection: bool,
    pub owner: isize,
}

impl Reader {
    #[cfg(test)]
    pub(crate) fn matched_text(&self) -> Option<&str> {
        let page = self.page.as_ref()?;
        page.text.get(page.hit.clone()?)
    }
    pub fn active(&self) -> bool {
        self.page.is_some()
    }
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }
    pub fn close(&mut self) {
        self.page = None;
        self.pending = None;
        self.message = None;
        self.query.clear();
        self.find = false;
        self.focus_find = false;
        self.focus_body = false;
        self.jump = false;
    }
    pub fn escape(&mut self, ctx: &egui::Context) -> bool {
        if self.pending.take().is_some() || self.message.take().is_some() {
            ctx.request_repaint();
            return true;
        }
        if !self.active() {
            return false;
        }
        if self.find {
            self.find = false;
            self.focus_body = true;
        } else {
            self.close();
            ctx.memory_mut(|m| m.stop_text_input());
        }
        ctx.request_repaint();
        true
    }

    fn run(&mut self, ctx: &egui::Context, status: Operation, job: Work) {
        self.pending = None;
        self.message = None;
        if self.worker.is_none() {
            self.worker = Worker::start()
        }
        let Some(worker) = self.worker.as_ref() else {
            self.message = Some("无法启动阅读任务");
            return;
        };
        // A fresh reply channel per command makes old pages unobservable after cancellation.
        let _ = worker.queued.try_recv();
        let stop = Arc::new(AtomicBool::new(false));
        let (reply, rx) = bounded(1);
        if worker
            .tx
            .try_send(Request {
                job,
                ctx: ctx.clone(),
                stop: stop.clone(),
                reply,
            })
            .is_ok()
        {
            self.pending = Some(Pending { rx, stop, status });
        } else {
            self.message = Some("阅读任务不可用，请重试");
            self.worker = None;
        }
        ctx.request_repaint();
    }

    pub fn open(&mut self, ctx: &egui::Context, path: Option<Result<PathBuf, &'static str>>) {
        let owner = self.owner;
        // Opening relinquishes composer focus immediately. The live log may still
        // render while waiting for the first page, or after an unsuccessful open.
        self.keep_live_selection = !self.active();
        ctx.memory_mut(|m| m.stop_text_input());
        self.run(
            ctx,
            Operation::Open,
            Box::new(move |cancel| {
                let path = match path {
                    Some(p) => p?,
                    None => {
                        let Some(path) = serialtool_platform::pick_open_file(
                            owner,
                            "打开日志",
                            &[("日志与数据文件", "*.txt;*.log;*.md;*.dat;*.bin;*.hex")],
                            None,
                        ) else {
                            return Ok(None);
                        };
                        path
                    }
                };
                if cancel.load(Ordering::Relaxed) {
                    return Ok(None);
                }
                Document::open(&path)?.page(0, cancel).map(Some)
            }),
        );
    }

    fn poll(&mut self, ctx: &egui::Context) {
        let Some(pending) = &self.pending else { return };
        let reply = match pending.rx.try_recv() {
            Ok(reply) => reply,
            Err(crossbeam_channel::TryRecvError::Empty) => return,
            Err(_) => Err("阅读任务已停止"),
        };
        let opening = matches!(pending.status, Operation::Open);
        self.pending = None;
        match reply {
            Ok(Some(page)) => {
                if opening {
                    self.query.clear();
                    self.find = false;
                    self.focus_find = false;
                }
                self.jump = true;
                self.focus_body = !self.find;
                self.page = Some(page);
                ctx.memory_mut(|m| m.stop_text_input());
                self.focus_find = self.find;
            }
            Err(message) => self.message = Some(message),
            Ok(None) => {}
        }
    }

    fn navigate(&mut self, ctx: &egui::Context, doc: Document, num: u64) {
        self.run(
            ctx,
            Operation::Page,
            Box::new(move |cancel| doc.page(num, cancel).map(Some)),
        );
    }
    fn search(&mut self, ctx: &egui::Context, back: bool) {
        let Some(page) = &self.page else { return };
        let (doc, num, position) = (page.doc.clone(), page.number, page.position);
        let query = self.query.clone();
        let progress = Arc::new(std::sync::atomic::AtomicU8::new(0));
        self.run(
            ctx,
            Operation::Search(progress.clone()),
            Box::new(move |cancel| {
                doc.find(num, position, &query, back, cancel, &progress)
                    .map(Some)
            }),
        );
    }

    pub(super) fn prepare(&mut self, ctx: &egui::Context) {
        self.poll(ctx);
        if self.active() && ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, Key::F)) {
            self.find = true;
            self.focus_find = true;
        }
    }

    pub(super) fn notice(&mut self, ui: &mut Ui, p: &Palette52) {
        let message = self.message.map(str::to_owned).or_else(|| {
            self.pending.as_ref().map(|p| match &p.status {
                Operation::Open => "正在打开".into(),
                Operation::Page => "读取中".into(),
                Operation::Search(progress) => {
                    ui.ctx().request_repaint_after(Duration::from_millis(150));
                    format!("查找中  {}%", progress.load(Ordering::Relaxed))
                }
            })
        });
        if let Some(message) = message {
            ui.horizontal(|ui| {
                ui.add_space(8.);
                let busy = self.busy();
                if ui
                    .small_button(if busy { "取消" } else { "关闭" })
                    .clicked()
                {
                    self.pending = None;
                    self.message = None;
                }
                ui.add(
                    egui::Label::new(RichText::new(&message).size(12.).color(p.color32(if busy {
                        idx::MUTED
                    } else {
                        idx::ERR
                    })))
                    .truncate(),
                )
                .on_hover_text(message);
            });
        }
    }

    pub(super) fn draw(&mut self, ui: &mut Ui, p: &Palette52) -> Rect {
        let ctx = ui.ctx().clone();
        let page = self.page.as_ref().unwrap();
        let doc = page.doc.clone();
        let num = page.number;
        let total = doc.count();
        let mut next = doc.clone();
        let mut go = None;
        let mut open = false;
        let mut exit = false;
        let mut search = None;
        let width = ui.available_width();
        let padding = Margin::symmetric(10, 6);
        let changed = egui::Frame::new()
            .inner_margin(padding)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = vec2(5., 3.);
                ui.horizontal(|ui| {
                    pill_badge(
                        ui,
                        "只读",
                        p.color32(idx::TINT_BG),
                        p.color32(idx::TINT_TEXT),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        exit = tinted_button(ui, p, "返回实时", vec2(72., 25.)).clicked();
                        open = if width > 540. {
                            icon_text_button(
                                ui,
                                p,
                                ButtonKind::Ghost,
                                Some(IconId::Folder),
                                "更换文件",
                                vec2(78., 25.),
                            )
                            .clicked()
                        } else {
                            borderless_icon_btn(
                                ui,
                                p,
                                IconId::Folder,
                                24.,
                                14.,
                                "更换文件",
                                false,
                                false,
                            )
                            .clicked()
                        };
                        if borderless_icon_btn(
                            ui,
                            p,
                            IconId::Search,
                            24.,
                            14.,
                            "查找 (Ctrl+F)",
                            self.find,
                            false,
                        )
                        .clicked()
                        {
                            self.find = !self.find;
                            self.focus_find = self.find;
                        }
                        let name = format!("{}   ·   {} B", doc.name, doc.len);
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            ui.add(
                                egui::Label::new(RichText::new(&name).strong().size(13.))
                                    .truncate(),
                            )
                            .on_hover_text(name);
                        });
                    });
                });
                ui.horizontal_wrapped(|ui| {
                    let mut fmt = usize::from(doc.hex);
                    if segmented_control(ui, p, "file_view", &["文本", "HEX"], &mut fmt, 24., 42.)
                    {
                        next.hex = fmt == 1;
                    }
                    if !doc.hex {
                        egui::ComboBox::from_id_salt("file_codec")
                            .width(85.)
                            .selected_text(CODECS[doc.codec].name())
                            .show_ui(ui, |ui| {
                                for (i, c) in CODECS.iter().enumerate() {
                                    ui.selectable_value(&mut next.codec, i, c.name());
                                }
                            });
                        if page.invalid {
                            ui.colored_label(p.color32(idx::ERR), "含无效字符")
                                .on_hover_text("请切换编码或查看原始字节");
                        }
                    }
                    if doc.hex {
                        ui.label(
                            RichText::new(if width > 440. {
                                "原始字节   ·   偏移 / HEX / ASCII"
                            } else {
                                "原始字节"
                            })
                            .size(12.)
                            .color(p.color32(idx::MUTED)),
                        );
                    } else if width > 370. {
                        ui.label(
                            RichText::new("文件原文")
                                .size(12.)
                                .color(p.color32(idx::MUTED)),
                        );
                    }
                });
                if self.find {
                    ui.horizontal(|ui| {
                        let r = ui.add(
                            egui::TextEdit::singleline(&mut self.query)
                                .desired_width((ui.available_width() - 93.).max(40.))
                                .char_limit(256)
                                .hint_text(if doc.hex {
                                    "查找字节，如 AA 55"
                                } else {
                                    "查找原文，区分大小写"
                                }),
                        );
                        if self.focus_find {
                            r.request_focus();
                            self.focus_find = false;
                        }
                        if r.changed() {
                            self.pending = None;
                            self.message = None;
                        }
                        if (r.lost_focus() || r.has_focus())
                            && ui.input(|i| i.key_pressed(Key::Enter))
                        {
                            search = Some(ui.input(|i| i.modifiers.shift));
                            r.request_focus();
                        }
                        if arrow(ui, p, true, "上一处") {
                            search = Some(true)
                        }
                        if arrow(ui, p, false, "下一处") {
                            search = Some(false)
                        }
                        if borderless_icon_btn(
                            ui,
                            p,
                            IconId::Xmark,
                            22.,
                            12.,
                            "关闭查找",
                            false,
                            false,
                        )
                        .clicked()
                        {
                            self.find = false;
                        }
                        r.changed()
                    })
                    .inner
                } else {
                    false
                }
            })
            .inner;
        if changed {
            if let Some(page) = self.page.as_mut() {
                page.position = None;
                page.hit = None;
            }
        }
        ui.separator();
        self.notice(ui, p);
        let body_h = (ui.available_height() - 32.).max(18.);
        let page = self.page.as_ref().unwrap();
        let mut scroll = (if doc.hex {
            ScrollArea::both()
        } else {
            ScrollArea::vertical()
        })
        .id_salt("file_scroll")
        .auto_shrink([false, false])
        .max_height(body_h)
        .min_scrolled_height(14.);
        let jump = std::mem::take(&mut self.jump);
        if jump {
            scroll = scroll.scroll_offset(egui::Vec2::ZERO);
        }
        let inner = scroll
            .show(ui, |ui| {
                let mut value = page.text.as_str();
                if value.is_empty() {
                    ui.centered_and_justified(|ui| ui.weak("文件为空"));
                    return;
                }
                let mut layout = |ui: &Ui, t: &dyn egui::TextBuffer, w: f32| {
                    let mut job = egui::text::LayoutJob::default();
                    let mut fmt = egui::TextFormat::simple(
                        FontId::monospace(p.effective_font_size()),
                        p.color32(idx::TEXT),
                    );
                    fmt.line_height = Some(p.effective_font_size() + 6.);
                    let s = t.as_str();
                    if let Some(hit) = page.hit.clone() {
                        job.append(&s[..hit.start], 0., fmt.clone());
                        let mut mark = fmt.clone();
                        mark.background = p.color32(idx::FIND_CURRENT_BG);
                        job.append(&s[hit.clone()], 0., mark);
                        job.append(&s[hit.end..], 0., fmt);
                    } else {
                        job.append(s, 0., fmt);
                    }
                    job.wrap.max_width = if doc.hex { f32::INFINITY } else { w.max(10.) };
                    job.wrap.break_anywhere = true;
                    ui.painter().layout_job(job)
                };
                let ed = egui::TextEdit::multiline(&mut value)
                    .desired_width(ui.available_width())
                    .desired_rows(1)
                    .frame(egui::Frame::new().inner_margin(Margin::symmetric(12, 7)))
                    .cursor_at_end(false)
                    .return_key(None)
                    .layouter(&mut layout)
                    .show(ui);
                if self.focus_body {
                    ed.response.request_focus();
                    self.focus_body = false;
                }
                if jump {
                    let idx = page
                        .hit
                        .as_ref()
                        .map_or(0, |r| page.text[..r.start].chars().count());
                    let cursor = egui::text::CCursor::new(idx);
                    let mut state = ed.state;
                    state
                        .cursor
                        .set_char_range(Some(egui::text::CCursorRange::one(cursor)));
                    state.store(&ctx, ed.response.id);
                    if page.hit.is_some() {
                        ui.scroll_to_rect(
                            ed.galley
                                .pos_from_cursor(cursor)
                                .translate(ed.galley_pos.to_vec2()),
                            Some(Align::Center),
                        );
                    }
                }
                ed.response.context_menu(|ui| {
                    if ui.button("全选本页").clicked() {
                        let mut state =
                            egui::TextEdit::load_state(&ctx, ed.response.id).unwrap_or_default();
                        state.cursor.set_char_range(Some(
                            egui::text::CCursorRange::select_all_str(&page.text),
                        ));
                        state.store(&ctx, ed.response.id);
                        ed.response.request_focus();
                        ui.close();
                    }
                    if ui.button("复制本页").clicked() {
                        ctx.copy_text(page.text.clone());
                        ui.close();
                    }
                });
            })
            .inner_rect;
        ui.separator();
        ui.horizontal(|ui| {
            ui.add_space(9.);
            ui.spacing_mut().item_spacing.x = 4.;
            let compact = width < 340.;
            ui.add_enabled_ui(num > 0, |ui| {
                if ui
                    .small_button(if compact { "|<" } else { "首页" })
                    .on_hover_text("首页")
                    .clicked()
                {
                    go = Some(0)
                }
                if ui
                    .small_button(if compact { "<" } else { "上一页" })
                    .on_hover_text("上一页")
                    .clicked()
                {
                    go = Some(num.saturating_sub(1))
                }
            });
            ui.label(RichText::new(format!("{} / {}", num + 1, total)).size(12.));
            ui.add_enabled_ui(num + 1 < total, |ui| {
                if ui
                    .small_button(if compact { ">" } else { "下一页" })
                    .on_hover_text("下一页")
                    .clicked()
                {
                    go = Some(num + 1)
                }
                if ui
                    .small_button(if compact { ">|" } else { "末页" })
                    .on_hover_text("末页")
                    .clicked()
                {
                    go = Some(total - 1)
                }
            });
            if width > 445. {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_space(9.);
                    ui.label(
                        RichText::new("阅读期间实时会话保持运行")
                            .size(12.)
                            .color(p.color32(idx::MUTED)),
                    );
                });
            }
        });
        if exit {
            self.close();
            ctx.memory_mut(|m| m.stop_text_input());
            ctx.request_repaint();
        } else if open {
            self.open(&ctx, None);
        } else if doc.hex != next.hex || doc.codec != next.codec {
            let offset = num * doc.stride() / next.stride();
            self.navigate(&ctx, next, offset);
        } else if let Some(n) = go {
            self.navigate(&ctx, doc, n);
        } else if let Some(back) = search {
            self.search(&ctx, back);
        }
        inner
    }
}

fn arrow(ui: &mut Ui, p: &Palette52, back: bool, title: &str) -> bool {
    borderless_icon_btn(
        ui,
        p,
        if back {
            IconId::ChevronUp
        } else {
            IconId::ChevronDown
        },
        22.,
        12.,
        title,
        false,
        false,
    )
    .clicked()
}
