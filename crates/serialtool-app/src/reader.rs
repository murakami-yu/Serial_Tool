//! One app-wide, local-only document. The device model never owns file content.
mod document;
mod editor;
mod file;
mod scan;
#[cfg(test)]
mod tests;
mod tools;
mod view;
use crossbeam_channel::{Receiver, Sender, bounded};
use document::Document;
use editor::Editor;
use egui::{Align, Context, Key, Layout, Margin, Rect, RichText, Ui, vec2};
use file::{CODECS, FILTER, Origin, Result};
use serialtool_ui::shortcuts::Command;
use serialtool_ui::{
    ButtonKind, IconId, Palette52, borderless_icon_btn, icon_text_button, idx, segmented_control,
    tinted_button,
};
use std::{
    ops::Range,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU8, Ordering},
    },
};

const REVEALED_LINE: &str = "已切到高亮全部以显示目标行，过滤条件已保留";

type Reply = Result<Option<Outcome>>;
enum Outcome {
    Open(Origin, Document),
    View(Document),
    Analysis(scan::Output),
    Saved(Origin),
    Copy(String, bool),
    Paste(Document, u64),
}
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

#[derive(PartialEq)]
enum Operation {
    Open,
    View,
    Scan,
    Save,
    Copy,
    Paste,
}
struct Pending {
    rx: Receiver<Reply>,
    stop: Arc<AtomicBool>,
    status: Operation,
    progress: Arc<AtomicU8>,
}
impl Drop for Pending {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed)
    }
}
enum Intent {
    Open(Origin, Document),
    Close,
    Lock,
    Exit,
    Update,
}
#[derive(PartialEq, Debug)]
pub(crate) enum Action {
    Read,
    Debug,
    Exit,
    Update,
}

pub(crate) struct Reader {
    pub owner: isize,
    pub area: Rect,
    pub find_rect: Rect,
    editor: Option<Editor>,
    worker: Option<Worker>,
    pending: Option<Pending>,
    prompt: Option<Intent>,
    after_save: Option<Intent>,
    pub message: Option<&'static str>,
    action: Option<Action>,
    tools: tools::Tools,
    query: String,
    popup: bool,
    find: bool,
    jump_line: Option<tools::JumpLine>,
    focus_find: bool,
    focus_body: bool,
}
impl Default for Reader {
    fn default() -> Self {
        Self {
            owner: 0,
            area: Rect::NOTHING,
            find_rect: Rect::NOTHING,
            editor: None,
            worker: None,
            pending: None,
            prompt: None,
            after_save: None,
            message: None,
            action: None,
            tools: tools::Tools::default(),
            popup: false,
            query: String::new(),
            find: false,
            jump_line: None,
            focus_find: false,
            focus_body: false,
        }
    }
}
impl Reader {
    pub fn file_busy(&self) -> bool {
        self.pending.is_some()
    }
    #[cfg(test)]
    pub fn busy(&self) -> bool {
        self.pending.is_some() || self.tools.pending.is_some()
    }
    pub fn dropdown_open(&self) -> bool {
        self.popup
    }
    pub fn modal(&self) -> bool {
        self.prompt.is_some()
    }
    pub fn dirty(&self) -> bool {
        self.editor.as_ref().is_some_and(Editor::dirty)
    }
    fn saving(&self) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|p| p.status == Operation::Save)
    }
    pub fn guard_close(&mut self, ctx: &Context, update: bool) -> bool {
        if self.saving() {
            return true;
        }
        if !self.dirty() {
            return false;
        }
        self.pending = None;
        self.prompt = Some(if update { Intent::Update } else { Intent::Exit });
        ctx.request_repaint();
        true
    }
    pub fn take_action(&mut self) -> Option<Action> {
        self.action.take()
    }
    fn run(
        &mut self,
        ctx: &Context,
        status: Operation,
        job: impl FnOnce(&AtomicBool, &AtomicU8) -> Reply + Send + 'static,
    ) {
        if self.saving() {
            return;
        }
        self.pending = None;
        self.message = None;
        self.pending = Self::start_job(&mut self.worker, ctx, status, job);
        if self.pending.is_none() {
            self.message = Some("无法启动文件任务")
        }
    }
    fn start_job(
        worker: &mut Option<Worker>,
        ctx: &Context,
        status: Operation,
        job: impl FnOnce(&AtomicBool, &AtomicU8) -> Reply + Send + 'static,
    ) -> Option<Pending> {
        if worker.is_none() {
            *worker = Worker::start()
        }
        let w = worker.as_ref()?;
        let _ = w.queued.try_recv();
        let stop = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(AtomicU8::new(0));
        let prog = progress.clone();
        let (reply, rx) = bounded(1);
        if w.tx
            .try_send(Request {
                job: Box::new(move |c| job(c, &prog)),
                ctx: ctx.clone(),
                stop: stop.clone(),
                reply,
            })
            .is_err()
        {
            *worker = None;
            return None;
        }
        ctx.request_repaint();
        Some(Pending {
            rx,
            stop,
            status,
            progress,
        })
    }
    pub fn open(&mut self, ctx: &Context, path: Option<Result<PathBuf>>) {
        if self.modal() || self.saving() {
            return;
        }
        let owner = self.owner;
        self.run(ctx, Operation::Open, move |cancel, progress| {
            let path = match path {
                Some(p) => p?,
                None => {
                    let Some(p) =
                        serialtool_platform::pick_open_file(owner, "打开日志", FILTER, None)
                    else {
                        return Ok(None);
                    };
                    p
                }
            };
            file::check(cancel)?;
            let origin = Origin::open(&path)?;
            let (codec, hex) = origin.detect()?;
            let doc = Document::new(origin.buffer(), codec, hex, cancel, progress)?;
            Ok(Some(Outcome::Open(origin, doc)))
        });
    }
    fn save(&mut self, ctx: &Context, as_new: bool, chosen: Option<PathBuf>) {
        let Some(ed) = &self.editor else { return };
        if !ed.editing {
            self.after_save = None;
            return;
        }
        if ed.high.is_some() {
            self.message = Some("请补全 HEX 字节，或按 Esc 取消该半字节");
            self.action = Some(Action::Read);
            ctx.request_repaint();
            self.after_save = None;
            return;
        }
        let owner = self.owner;
        let origin = ed.origin.clone();
        let bytes = ed.doc().bytes.clone();
        self.run(ctx, Operation::Save, move |_, _| {
            let path = if let Some(p) = chosen {
                p
            } else if as_new {
                let Some(p) = serialtool_platform::pick_save_file(
                    owner,
                    "日志另存为",
                    &origin.name(),
                    origin
                        .path
                        .extension()
                        .and_then(|s| s.to_str())
                        .unwrap_or("txt"),
                    FILTER,
                    origin.path.parent(),
                ) else {
                    return Ok(None);
                };
                p
            } else {
                origin.path.clone()
            };
            Ok(Some(Outcome::Saved(origin.save(&bytes, &path)?)))
        })
    }
    fn change_view(&mut self, ctx: &Context, hex: bool, codec: usize) {
        let Some(ed) = &self.editor else { return };
        if ed.high.is_some() {
            self.message = Some("请补全 HEX 字节，或按 Esc 取消");
            return;
        }
        let bytes = ed.doc().bytes.clone();
        self.run(ctx, Operation::View, move |cancel, progress| {
            Ok(Some(Outcome::View(Document::new(
                bytes, codec, hex, cancel, progress,
            )?)))
        })
    }
    fn paste_large(&mut self, ctx: &Context, text: String) {
        let Some(ed) = &self.editor else { return };
        if !ed.editable() {
            return;
        }
        let doc = ed.doc().clone();
        let mut range = ed.selection();
        self.run(ctx, Operation::Paste, move |cancel, progress| {
            let data = doc.insert_data(&text)?;
            file::check(cancel)?;
            let end = range.start + data.len() as u64;
            if doc.hex && range.is_empty() {
                range.end = end.min(doc.bytes.len)
            }
            let updated = doc.replace(range, data, cancel, progress)?;
            Ok(Some(Outcome::Paste(updated, end)))
        });
    }
    fn copy(&mut self, ctx: &Context, cut: bool) {
        let Some(ed) = &mut self.editor else { return };
        if cut && !ed.editable() {
            return;
        }
        if !ed.selection_safe() {
            self.message = Some("选区包含隐藏行，请定位原文后复制");
            return;
        }
        let r = ed.selection();
        if r.is_empty() {
            return;
        }
        let doc = ed.doc().clone();
        if r.end - r.start > 1024 * 1024 {
            self.run(ctx, Operation::Copy, move |_, _| {
                Ok(Some(Outcome::Copy(doc.copy(r)?, cut)))
            });
        } else {
            let res = doc.copy(r).and_then(|s| {
                ctx.copy_text(s);
                if cut {
                    ed.edit(vec![], false)?
                }
                Ok(())
            });
            if let Err(e) = res {
                self.message = Some(e)
            }
        }
    }
    fn request(&mut self, ctx: &Context, intent: Intent) {
        if self.saving() {
            return;
        }
        self.pending = None;
        if self.dirty() {
            self.prompt = Some(intent);
            ctx.request_repaint()
        } else {
            self.complete(ctx, intent)
        }
    }
    fn complete(&mut self, ctx: &Context, intent: Intent) {
        self.message = None;
        self.jump_line = None;
        if !matches!(intent, Intent::Lock) {
            self.tools = tools::Tools::default();
            self.popup = false;
        }
        match intent {
            Intent::Lock => {
                if let Some(e) = &mut self.editor {
                    e.lock()
                }
                self.focus_body = true;
            }
            Intent::Open(origin, doc) => {
                self.editor = Some(Editor::new(origin, doc));
                self.find = false;
                self.query.clear();
                self.focus_find = false;
                self.focus_body = true;
                self.action = Some(Action::Read);
                ctx.memory_mut(|m| m.stop_text_input());
            }
            Intent::Close => {
                self.editor = None;
                self.find = false;
                self.query.clear();
                self.focus_find = false;
                self.focus_body = false;
            }
            Intent::Exit => {
                self.editor = None;
                self.action = Some(Action::Exit)
            }
            Intent::Update => {
                self.editor = None;
                self.action = Some(Action::Update)
            }
        }
        ctx.request_repaint();
    }
    fn decide(&mut self, ctx: &Context, choice: usize) {
        let Some(intent) = self.prompt.take() else {
            return;
        };
        match choice {
            0 => {
                self.after_save = Some(intent);
                self.save(ctx, false, None);
            }
            1 => self.complete(ctx, intent),
            _ => {
                self.focus_body = true;
            }
        }
        ctx.request_repaint();
    }
    pub fn confirm(&mut self, ui: &mut Ui, p: &Palette52) {
        if self.prompt.is_none() {
            return;
        }
        let mut choice = None;
        let result =
            egui::Modal::new(egui::Id::NULL.with("document-confirm")).show(ui.ctx(), |ui| {
                ui.set_max_width(395.);
                ui.strong(if matches!(self.prompt, Some(Intent::Lock)) {
                    "切回只读前保存修改？"
                } else {
                    "保存文档修改？"
                });
                if let Some(ed) = &self.editor {
                    ui.add(egui::Label::new(ed.origin.name()).truncate());
                }
                ui.label("放弃后将丢失尚未保存的修改。");
                ui.add_space(7.);
                ui.horizontal(|ui| {
                    for (i, label) in ["保存", "放弃修改", "取消"].iter().enumerate() {
                        let kind = [ButtonKind::Primary, ButtonKind::Subtle, ButtonKind::Ghost][i];
                        if icon_text_button(ui, p, kind, None, label, vec2(72., 28.)).clicked() {
                            choice = Some(i)
                        }
                    }
                });
            });
        if result.should_close() {
            choice = Some(2)
        }
        if let Some(i) = choice {
            self.decide(ui.ctx(), i)
        }
    }
    pub fn escape(&mut self, ctx: &Context) {
        if self.modal() {
            self.decide(ctx, 2);
            return;
        }
        if self.saving() || self.popup {
            return;
        }
        if self.jump_line.take().is_some() {
            self.focus_find = self.find;
            self.focus_body = !self.find;
            ctx.request_repaint();
            return;
        }
        if self.find && self.pending.is_none() {
            if self.tools.list && self.tools.hits.len > 0 {
                self.tools.list = false;
                self.focus_find = true;
                self.focus_body = false;
            } else {
                self.close_find();
            }
            ctx.request_repaint();
            return;
        }
        if self.pending.take().is_some() || self.message.take().is_some() {
            ctx.request_repaint();
            return;
        }
        if let Some(ed) = &mut self.editor
            && ed.high.take().is_some()
        {
            return;
        }
        if self.tools.filter_open {
            self.close_filter();
            self.focus_body = true
        } else {
            self.action = Some(Action::Debug)
        }
        ctx.request_repaint();
    }
    pub fn poll(&mut self, ctx: &Context) {
        if self.pending.is_none() && !self.modal() {
            self.poll_scan(ctx);
        }
        let Some(p) = &self.pending else { return };
        let result = match p.rx.try_recv() {
            Ok(v) => v,
            Err(crossbeam_channel::TryRecvError::Empty) => return,
            Err(_) => Err("文件任务异常结束"),
        };
        let saving = self.saving();
        self.pending = None;
        self.focus_body = !self.find;
        match result {
            Ok(Some(Outcome::Open(o, d))) => self.request(ctx, Intent::Open(o, d)),
            Ok(Some(Outcome::Paste(doc, end))) => {
                if let Some(ed) = &mut self.editor {
                    ed.commit(doc, end)
                }
                self.focus_body = true;
            }
            Ok(Some(Outcome::View(doc))) => {
                self.jump_line = None;
                if let Some(ed) = &mut self.editor {
                    if let Err(e) = ed.set_view(doc) {
                        self.message = Some(e)
                    }
                    self.focus_body = true;
                }
            }
            Ok(Some(Outcome::Analysis(_))) => unreachable!(),
            Ok(Some(Outcome::Copy(text, cut))) => {
                ctx.copy_text(text);
                if cut
                    && let Some(ed) = &mut self.editor
                    && let Err(e) = ed.edit(vec![], false)
                {
                    self.message = Some(e)
                }
            }
            Ok(Some(Outcome::Saved(origin))) => {
                if let Some(ed) = &mut self.editor {
                    ed.saved(origin)
                }
                self.message = Some("已保存");
                if let Some(intent) = self.after_save.take() {
                    // A replacement may be a second opening of the same file.
                    // Reload after saving so a stale preview cannot replace the edits.
                    if let Intent::Open(o, _) = intent {
                        self.open(ctx, Some(Ok(o.path)))
                    } else {
                        self.complete(ctx, intent)
                    }
                }
            }
            Ok(None) => {
                self.after_save = None;
            }
            Err(e) => {
                self.message = Some(e);
                self.after_save = None;
                if saving {
                    self.action = Some(Action::Read)
                }
            }
        }
        ctx.request_repaint();
    }
}

#[cfg(test)]
impl Reader {
    pub(crate) fn allow_edits(&mut self) {
        self.editor.as_mut().unwrap().enable()
    }
    pub(crate) fn selection_text(&self) -> Option<String> {
        let ed = self.editor.as_ref()?;
        ed.doc().copy(ed.selection()).ok()
    }
    pub(crate) fn current(&self) -> Option<(u64, u64, String)> {
        self.editor
            .as_ref()
            .map(|e| (e.cursor(), e.top as u64, self.query.clone()))
    }
}
