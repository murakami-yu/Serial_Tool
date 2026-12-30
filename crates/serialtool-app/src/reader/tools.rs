//! UI state belongs to the open file, independent of the serial device.
use super::*;
use scan::{Filter, Hits, Query, Rows};
use serialtool_ui::styled_combo;
use std::time::Duration;

#[derive(PartialEq)]
struct Plan {
    revision: (u64, bool, usize),
    filter: Filter,
    query: Query,
}
#[derive(Default)]
pub(super) struct Tools {
    pub filter_open: bool,
    pub focus_filter: bool,
    pub(super) filter: Filter,
    pub(super) paused: bool,
    pub(super) highlight: bool,
    pub(super) full: bool,
    case: bool,
    word: bool,
    regex: bool,
    plan: Option<Plan>,
    worker: Option<Worker>,
    pub pending: Option<Pending>,
    pub rows: Option<Arc<Rows>>,
    pub hits: Hits,
    pub current: Option<u64>,
    jump: Option<bool>,
    anchor: Option<u64>,
    snippets: Vec<(u64, String)>,
    snippet_base: Option<u64>,
    pub list: bool,
    list_start: u64,
    filter_error: Option<&'static str>,
    find_error: Option<&'static str>,
}
impl Tools {
    fn filtered(&self) -> bool {
        self.filter_open && !self.paused && self.filter.active()
    }
    pub(super) fn only(&self) -> bool {
        self.filtered() && !self.highlight
    }
    fn project(&self, ed: &mut Editor) {
        ed.project(if self.only() { self.rows.clone() } else { None })
    }
    pub(super) fn cancel_jump(&mut self) {
        self.jump = None;
        self.anchor = None
    }
    pub(super) fn stop(&mut self) {
        self.pending = None;
        self.jump = None;
    }
    pub(super) fn go(&mut self, ed: &mut Editor, index: u64) {
        if let Some(hit) = self.hits.get(index) {
            self.current = Some(index);
            ed.select_hit(hit);
            if !(self.list_start..self.list_start + 4).contains(&index) {
                self.list_start = index.saturating_sub(1).min(self.hits.len.saturating_sub(4))
            }
        }
    }
    pub(super) fn navigate(&mut self, ed: &mut Editor, back: bool) {
        if self.pending.is_some() {
            self.jump = Some(back);
            return;
        }
        let count = self.hits.len;
        if count == 0 {
            return;
        }
        let at = self
            .hits
            .lower(self.anchor.take().unwrap_or_else(|| ed.cursor()));
        let cur = self
            .current
            .filter(|&i| ed.hit.is_some() && ed.hit == self.hits.get(i));
        let n = if back {
            (cur.unwrap_or(at) + count - 1) % count
        } else {
            cur.map_or(at, |i| i + 1) % count
        };
        self.go(ed, n);
    }
}
impl Reader {
    pub(super) fn close_filter(&mut self) {
        self.tools.filter_open = false;
        self.clear_filter();
    }
    fn clear_filter(&mut self) {
        let t = &mut self.tools;
        t.filter = Filter::default();
        t.full = false;
        t.highlight = false;
        t.paused = false;
        t.filter_error = None;
        if let Some(e) = self.editor.as_mut() {
            e.project(None)
        }
    }
    pub(super) fn original(&mut self) {
        self.tools.highlight = true;
        if let Some(e) = self.editor.as_mut() {
            e.project(None);
            e.reveal = true;
        }
        self.focus_body = true;
    }
    pub(super) fn open_find(&mut self, preselect: bool) {
        self.find = true;
        self.focus_find = true;
        self.focus_body = false;
        if preselect && let Some(e) = &self.editor {
            let r = e.selection();
            if !r.is_empty()
                && r.end - r.start <= 8192
                && e.selection_safe()
                && let Ok(s) = e.doc().copy(r)
                && s.chars().count() <= 8192
            {
                self.tools.regex = s.contains('\n');
                self.tools.word = false;
                self.query = if self.tools.regex {
                    regex::escape(&s).replace('\n', r"\n")
                } else {
                    s
                };
            }
        }
    }
    // A single worker and a single pending request bound concurrent scans.
    // Changing a condition drops the previous receiver and signals cancellation.
    pub(super) fn sync_scan(&mut self, ctx: &Context) {
        let Some(e) = self.editor.as_mut() else {
            return;
        };
        let t = &mut self.tools;
        let active = t.filtered();
        let plan = Plan {
            revision: e.revision(),
            filter: if active {
                t.filter.clone()
            } else {
                Filter::default()
            },
            query: Query {
                text: if self.find {
                    self.query.clone()
                } else {
                    String::new()
                },
                case: t.case,
                word: t.word,
                regex: t.regex,
                scoped: active && !t.full,
            },
        };
        if t.plan.as_ref() == Some(&plan) {
            t.project(e);
            return;
        }
        let old = t.plan.replace(plan);
        let plan = t.plan.as_ref().unwrap();
        t.pending = None;
        t.jump = None;
        t.anchor = None;
        if old
            .as_ref()
            .is_none_or(|o| o.filter != plan.filter || o.revision != plan.revision)
        {
            t.rows = None;
            e.project(None);
        }
        t.snippet_base = None;
        t.hits = Hits::default();
        t.current = None;
        t.list_start = 0;
        t.find_error = None;
        t.filter_error = None;
        // A generated selection must not survive a failed or superseded
        // lookup. Keep manual selections, and keep the last hit on Esc.
        if self.find
            && let Some(previous) = e.hit.take()
        {
            let reveal = e.reveal;
            e.move_to(previous.start, false);
            e.reveal = reveal;
        }
        e.hit = None;
        if plan.query.text.is_empty() && (!active || t.rows.is_some()) {
            t.project(e);
            return;
        }
        let doc = e.doc().clone();
        let filter = plan.filter.clone();
        let query = plan.query.clone();
        let prior = t.rows.clone();
        t.pending = Self::start_job(
            &mut t.worker,
            ctx,
            Operation::Scan,
            move |cancel, progress| {
                // Coalesce typing. Never hold up the file/save worker.
                if doc.bytes.len > 256 * 1024 {
                    for _ in 0..8 {
                        file::check(cancel)?;
                        std::thread::sleep(Duration::from_millis(12))
                    }
                }
                scan::analyze(&doc, &filter, &query, prior, cancel, progress)
                    .map(|out| Some(Outcome::Analysis(out)))
            },
        );
        if t.pending.is_none() {
            t.find_error = Some("无法启动查找任务")
        }
    }
    pub(super) fn poll_scan(&mut self, ctx: &Context) {
        if self.editor.is_none() {
            return;
        }
        self.sync_scan(ctx);
        let t = &mut self.tools;
        let Some(job) = &t.pending else { return };
        let reply = match job.rx.try_recv() {
            Ok(r) => r,
            Err(crossbeam_channel::TryRecvError::Empty) => return,
            Err(_) => Err("扫描任务异常结束"),
        };
        t.pending = None;
        let ed = self.editor.as_mut().unwrap();
        match reply {
            Ok(Some(Outcome::Analysis(output))) => {
                t.rows = output.rows;
                t.project(ed);
                match output.hits {
                    Ok(hits) => {
                        t.hits = hits;
                        if let Some(back) = t.jump.take() {
                            t.navigate(ed, back)
                        } else if t.hits.len > 0 {
                            t.current = Some(t.hits.lower(ed.selection().start) % t.hits.len);
                        }
                    }
                    Err(e) => t.find_error = Some(e),
                }
            }
            Err(e) => {
                if t.filtered() {
                    t.filter_error = Some(e)
                } else {
                    t.find_error = Some(e)
                }
            }
            _ => {}
        }
        ctx.request_repaint();
    }
}

pub(super) fn combo(
    ui: &mut Ui,
    p: &Palette52,
    id: &'static str,
    options: &[&str],
    selected: &mut usize,
    w: f32,
    open: &mut bool,
) -> bool {
    let key = ui.make_persistent_id(id).with("styled_combo_open");
    let changed = styled_combo(
        ui,
        p,
        id,
        options[*selected],
        "",
        options,
        selected,
        w,
        28.,
        true,
    );
    *open |= ui
        .ctx()
        .data_mut(|d| d.get_temp::<bool>(key).unwrap_or(false));
    changed
}
fn small(ui: &mut Ui, p: &Palette52, label: &str, on: bool, w: f32) -> egui::Response {
    icon_text_button(
        ui,
        p,
        if on {
            ButtonKind::Tinted
        } else {
            ButtonKind::Ghost
        },
        None,
        label,
        vec2(w, 26.),
    )
}
fn field(
    ui: &mut Ui,
    p: &Palette52,
    id: &'static str,
    value: &mut String,
    hint: &str,
    width: f32,
    focus: bool,
) -> egui::Response {
    let mut out = serialtool_ui::input::data_line(ui, value)
        .id_salt(id)
        .char_limit(8192)
        .hint_text(RichText::new(hint).size(12.).color(p.color32(idx::MUTED)))
        .min_size(vec2(width, 26.))
        .desired_width(width)
        .align(egui::Align2::LEFT_CENTER)
        .show(ui);
    if focus {
        out.response.request_focus();
        out.state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::select_all_str(value)));
        out.state.store(ui.ctx(), out.response.id)
    }
    (*out.response).clone()
}
// Keep the two menus in a single column. Measure from the trailing
// toolbar edge so text controls, theme fonts and HEX never shift it.
#[derive(Clone, Copy)]
struct ModeColumn(f32);

impl ModeColumn {
    const WIDTH: f32 = 106.;
    const ACTIONS: f32 = 356.;

    fn new(ui: &Ui) -> Self {
        let right = ui.available_rect_before_wrap().right();
        Self(right - Self::ACTIONS - Self::WIDTH)
    }

    fn remaining(self, ui: &Ui) -> f32 {
        self.0 - ui.cursor().left()
    }

    fn align(self, ui: &mut Ui) {
        // Absorb the fractional rounding of labels, inputs and buttons.
        ui.add_space(self.remaining(ui));
    }
}

impl Reader {
    pub(super) fn tools_ui(
        &mut self,
        ui: &mut Ui,
        p: &Palette52,
        hex: bool,
        mut navigate: Option<bool>,
    ) {
        let ctx = ui.ctx().clone();
        let mut auto = false;
        let origin = self.editor.as_ref().unwrap().selection().start;
        let column = ModeColumn::new(ui);
        if self.tools.filter_open {
            let mut clear = false;
            let mut original = false;
            let mut close = false;
            let t = &mut self.tools;
            ui.push_id("filter-bar", |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.;
                    let label = ui.label(RichText::new("包含").size(12.5));
                    let gap = ui.spacing().item_spacing.x;
                    let w = ((column.remaining(ui) - label.rect.width() - 4. * gap) * 0.5).max(40.);
                    let include = field(
                        ui,
                        p,
                        "include",
                        &mut t.filter.include,
                        if hex { "AA 55" } else { "关键词，如 RX" },
                        w,
                        std::mem::take(&mut t.focus_filter),
                    );
                    ui.label(RichText::new("排除").size(12.5));
                    let exclude = field(
                        ui,
                        p,
                        "exclude",
                        &mut t.filter.exclude,
                        if hex { "00 FF" } else { "不显示这些行" },
                        (column.remaining(ui) - 2. * gap).max(40.),
                        false,
                    );
                    if include.changed() || exclude.changed() {
                        t.paused = false;
                        self.message = None
                    }
                    column.align(ui);
                    let mut mode = usize::from(t.highlight);
                    if combo(
                        ui,
                        p,
                        "filter-display",
                        &["仅看匹配", "高亮全部"],
                        &mut mode,
                        ModeColumn::WIDTH,
                        &mut self.popup,
                    ) {
                        t.highlight = mode == 1;
                        if !t.highlight {
                            t.full = false;
                        }
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        close = borderless_icon_btn(
                            ui,
                            p,
                            IconId::Xmark,
                            26.,
                            12.,
                            "关闭并清除过滤",
                            false,
                            false,
                        )
                        .clicked();
                        clear = small(ui, p, "清空", false, 44.)
                            .on_hover_text("清空两个条件，恢复完整文档")
                            .clicked();
                        ui.add_enabled_ui(t.filter.active(), |ui| {
                            if small(ui, p, if t.paused { "恢复" } else { "暂停" }, t.paused, 44.)
                                .clicked()
                            {
                                t.paused = !t.paused
                            }
                        });
                        if t.only() {
                            original = small(ui, p, "定位原文", true, 70.)
                                .on_hover_text("保留条件，在完整文档中查看或编辑")
                                .clicked()
                        }
                        let status = if t.paused {
                            "已暂停".into()
                        } else if let Some(rows) = &t.rows {
                            if rows.matched == 0 {
                                format!("未匹配 / {}", rows.total)
                            } else {
                                format!("{} / {} 行", rows.matched, rows.total)
                            }
                        } else if t.pending.is_some() {
                            "过滤中".into()
                        } else {
                            String::new()
                        };
                        ui.add(
                            egui::Label::new(
                                RichText::new(&status)
                                    .size(12.)
                                    .color(p.color32(idx::MUTED)),
                            )
                            .truncate(),
                        )
                        .on_hover_text(status);
                    });
                })
            });
            if close {
                self.close_filter();
                self.focus_body = true
            } else if clear {
                self.clear_filter();
                self.tools.focus_filter = true
            } else if original {
                self.original()
            }
        }
        if self.find {
            let t = &mut self.tools;
            ui.push_id("find-bar", |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.;
                    let gap = ui.spacing().item_spacing.x;
                    let options = if hex { 0. } else { 3. * (36. + gap) };
                    let width = (column.remaining(ui) - options - 24. - 3. * gap).max(60.);
                    let focus = std::mem::take(&mut self.focus_find);
                    let response = field(
                        ui,
                        p,
                        "query",
                        &mut self.query,
                        if hex {
                            "查找字节，如 AA 55 或 AA55"
                        } else {
                            "查找文本或正则表达式"
                        },
                        width,
                        focus,
                    );
                    if focus {
                        self.focus_body = false;
                        if !self.query.is_empty() && self.editor.as_ref().unwrap().hit.is_none() {
                            auto = true;
                        }
                    }
                    if response.changed() {
                        auto = true;
                        self.message = None;
                    }
                    if (response.lost_focus() || ui.memory(|m| m.has_focus(response.id)))
                        && ui.input(|i| i.key_pressed(Key::Enter))
                    {
                        let back = ui.input(|i| {
                            i.modifiers.shift
                                || i.events.iter().any(|e| {
                                    matches!(e,egui::Event::Key{
                            key:Key::Enter, pressed:true, modifiers, ..
                          } if modifiers.shift)
                                })
                        });
                        navigate = Some(back);
                        response.request_focus();
                        self.focus_body = false;
                    }
                    if borderless_icon_btn(
                        ui,
                        p,
                        IconId::XmarkCircle,
                        24.,
                        13.,
                        "清空查找",
                        false,
                        false,
                    )
                    .clicked()
                    {
                        self.query.clear();
                        t.list = false;
                        self.focus_find = true;
                        if let Some(e) = self.editor.as_mut()
                            && e.hit.is_some()
                        {
                            e.move_to(e.cursor(), false)
                        }
                    }
                    if !hex {
                        let options = [
                            (&mut t.case, "Aa", "区分大小写"),
                            (&mut t.word, "全词", "匹配 Unicode 单词边界"),
                            (
                                &mut t.regex,
                                ".*",
                                r"正则表达式，\n 匹配换行。超长匹配无法确认时会提示。",
                            ),
                        ];
                        for (flag, label, hint) in options {
                            if small(ui, p, label, *flag, 36.)
                                .on_hover_text(hint)
                                .clicked()
                            {
                                *flag = !*flag;
                                auto = true;
                            }
                        }
                    }
                    column.align(ui);
                    if t.filtered() {
                        let mut mode = usize::from(!t.full);
                        if combo(
                            ui,
                            p,
                            "find-scope",
                            &["全文", "过滤结果"],
                            &mut mode,
                            ModeColumn::WIDTH,
                            &mut self.popup,
                        ) {
                            t.full = mode == 0;
                            if t.full {
                                t.highlight = true
                            }
                            auto = true;
                        }
                    } else {
                        ui.weak("全文");
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if borderless_icon_btn(
                            ui,
                            p,
                            IconId::Xmark,
                            26.,
                            12.,
                            "关闭查找  Esc",
                            false,
                            false,
                        )
                        .clicked()
                        {
                            self.find = false;
                            t.list = false;
                            self.focus_body = true;
                        }
                        let list_label = if t.hits.incomplete {
                            "查看结果"
                        } else {
                            "查找全部"
                        };
                        if small(ui, p, list_label, t.list, 72.)
                            .on_hover_text("展开结果列表，点击即可跳转")
                            .clicked()
                        {
                            t.list = !t.list
                        }
                        for (back, icon, tip) in [
                            (false, IconId::ChevronDown, "下一处  Enter / F3"),
                            (true, IconId::ChevronUp, "上一处  Shift+Enter / Shift+F3"),
                        ] {
                            if borderless_icon_btn(ui, p, icon, 26., 14., tip, false, false)
                                .clicked()
                            {
                                navigate = Some(back)
                            }
                        }
                        let label = if self.query.is_empty()
                            || t.find_error.is_some()
                            || t.filter_error.is_some()
                        {
                            String::new()
                        } else if t.pending.is_some() {
                            "查找中".into()
                        } else if t.hits.incomplete {
                            t.current.map_or_else(
                                || "未能确认".into(),
                                |i| format!("第 {} 处 · 部分", i + 1),
                            )
                        } else if t.hits.len == 0 {
                            "未找到".into()
                        } else {
                            format!("{} / {}", t.current.map_or(0, |i| i + 1), t.hits.len)
                        };
                        ui.add(
                            egui::Label::new(
                                RichText::new(&label).size(12.).color(p.color32(idx::MUTED)),
                            )
                            .truncate(),
                        )
                        .on_hover_text(label);
                    });
                });
            });
        }
        self.sync_scan(&ctx);
        let t = &mut self.tools;
        if let Some(back) = navigate.or_else(|| auto.then_some(false)) {
            let ed = self.editor.as_mut().unwrap();
            if auto {
                t.current = None;
                ed.hit = None;
                t.anchor = Some(origin)
            }
            t.navigate(ed, back);
            ctx.request_repaint();
        }
        if let Some(error) = t.filter_error.or(t.find_error) {
            ui.colored_label(p.color32(idx::ERR), error);
        } else if self.find && t.hits.incomplete {
            ui.colored_label(
                p.color32(idx::ERR),
                "正则可能跨越 2 MiB 扫描范围，结果可能不完整。请添加长度限制或缩小范围。",
            );
        }
        if let Some(task) = t.pending.as_ref() {
            let percent = task.progress.load(Ordering::Relaxed);
            ctx.request_repaint_after(Duration::from_millis(100));
            if self.editor.as_ref().unwrap().doc().bytes.len > 256 * 1024 {
                let mut stop = false;
                ui.horizontal(|ui| {
                    ui.colored_label(p.color32(idx::ACCENT), format!("正在扫描文档  {percent}%"));
                    stop = small(ui, p, "取消", false, 46.).clicked();
                });
                if stop {
                    t.stop();
                    t.find_error = Some("已取消扫描，修改条件后重试");
                }
            }
        }
        if self.find && t.list && t.hits.len > 0 {
            t.show_results(ui, p, self.editor.as_mut().unwrap());
        }
    }
}
impl Tools {
    fn show_results(&mut self, ui: &mut Ui, p: &Palette52, ed: &mut Editor) {
        // Place only four result rows even when indices exceed 32-bit UI coordinates.
        let count = 4u64.min(self.hits.len);
        let max = self.hits.len - count;
        let mut jump = None;
        let frame = egui::Frame::new()
            .fill(p.color32(idx::SUB_CARD))
            .inner_margin(Margin::symmetric(8, 4))
            .corner_radius(8.);
        let res = frame.show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(5., 2.);
            ui.horizontal(|ui| {
                let heading = if self.hits.incomplete {
                    "部分结果"
                } else {
                    "全部命中"
                };
                ui.label(RichText::new(heading).size(12.5).strong());
                ui.label(
                    RichText::new(if self.hits.incomplete {
                        format!("{} – {}", self.list_start + 1, self.list_start + count)
                    } else {
                        format!(
                            "{} – {} / {}",
                            self.list_start + 1,
                            self.list_start + count,
                            self.hits.len
                        )
                    })
                    .size(12.)
                    .weak(),
                );
                ui.label(RichText::new("点击定位 · 滚轮浏览").size(12.).weak());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if small(ui, p, "收起", false, 44.).clicked() {
                        self.list = false
                    }
                    if borderless_icon_btn(
                        ui,
                        p,
                        IconId::ChevronDown,
                        24.,
                        13.,
                        "向下浏览",
                        false,
                        false,
                    )
                    .clicked()
                    {
                        self.list_start = (self.list_start + count).min(max)
                    }
                    if borderless_icon_btn(
                        ui,
                        p,
                        IconId::ChevronUp,
                        24.,
                        13.,
                        "向上浏览",
                        false,
                        false,
                    )
                    .clicked()
                    {
                        self.list_start = self.list_start.saturating_sub(count)
                    }
                    if small(ui, p, "末项", false, 44.).clicked() {
                        self.list_start = max
                    }
                    if small(ui, p, "首项", false, 44.).clicked() {
                        self.list_start = 0
                    }
                });
            });
            if self.snippet_base != Some(self.list_start) {
                self.snippets.clear();
                for i in self.list_start..self.list_start + count {
                    let hit = self.hits.get(i).unwrap();
                    self.snippets.push(
                        ed.doc()
                            .row_of(hit.start)
                            .and_then(|n| ed.doc().line(n))
                            .map(|line| (line.number, line.text))
                            .unwrap_or_default(),
                    );
                }
                self.snippet_base = Some(self.list_start);
            }
            for i in self.list_start..self.list_start + count {
                let hit = self.hits.get(i).unwrap();
                let (rect, r) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 22.), egui::Sense::click());
                if r.clicked() {
                    jump = Some(i)
                }
                let selected = self.current == Some(i);
                if selected || r.hovered() {
                    ui.painter().rect_filled(
                        rect,
                        5.,
                        p.color32(if selected { idx::TINT_BG } else { idx::HOVER }),
                    );
                }
                let c = p.color32(if selected { idx::TINT_TEXT } else { idx::TEXT });
                let font = egui::FontId::monospace(12.);
                let draw = |x: f32, text: String| {
                    ui.painter_at(rect).text(
                        egui::pos2(rect.left() + x, rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        text,
                        font.clone(),
                        c,
                    );
                };
                draw(8., format!("#{}", i + 1));
                draw(109., format!("{:08X}", hit.start));
                let (number, snippet) = &self.snippets[(i - self.list_start) as usize];
                if !ed.doc().hex {
                    draw(224., format!("第 {} 行", number));
                }
                draw(if ed.doc().hex { 224. } else { 350. }, snippet.clone());
            }
        });
        if res.response.hovered() {
            let dy = ui.input(|i| {
                i.events
                    .iter()
                    .filter_map(|e| {
                        if let egui::Event::MouseWheel { delta, .. } = e {
                            Some(delta.y)
                        } else {
                            None
                        }
                    })
                    .sum::<f32>()
            });
            if dy != 0. {
                self.list_start = if dy > 0. {
                    self.list_start.saturating_sub(3)
                } else {
                    (self.list_start + 3).min(max)
                };
                ui.ctx().request_repaint();
            }
        }
        if let Some(i) = jump {
            self.go(ed, i);
            ui.ctx().request_repaint()
        }
    }
}
