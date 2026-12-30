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
    bottom: bool,
    last_size: egui::Vec2,
    list_capacity: u64,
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
            if !(self.list_start..self.list_start + self.list_capacity.max(1)).contains(&index) {
                let count = self.list_capacity.max(1);
                self.list_start = index
                    .saturating_sub(count / 2)
                    .min(self.hits.len.saturating_sub(count))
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
        if self.message == Some(REVEALED_LINE) {
            self.message = None;
        }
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
        self.jump_line = None;
        self.find = true;
        self.focus_find = true;
        self.focus_body = false;
        if preselect
            && let Some(e) = &self.editor
            && e.hit.is_none()
        {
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
        Self::in_rect(ui.available_rect_before_wrap())
    }

    fn in_rect(bounds: Rect) -> Self {
        Self(bounds.right() - Self::ACTIONS - Self::WIDTH)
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
    pub(super) fn filter_ui(&mut self, ui: &mut Ui, p: &Palette52, hex: bool) {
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
        if self.message == Some(REVEALED_LINE) && (!self.tools.filtered() || !self.tools.highlight)
        {
            self.message = None;
        }
        if !self.find {
            self.scan_notice(ui, p);
        }
    }

    pub(super) fn close_find(&mut self) {
        self.find = false;
        self.tools.list = false;
        self.tools.bottom = false;
        self.tools.last_size = egui::Vec2::ZERO;
        self.focus_find = false;
        self.focus_body = true;
        self.tools.cancel_jump();
    }

    // Keep the panel on its own layer below the normal Foreground dropdowns.
    // It never reserves space in the document layout, even while scanning.
    pub(super) fn floating_find(
        &mut self,
        ctx: &Context,
        p: &Palette52,
        hex: bool,
        navigate: Option<bool>,
    ) {
        let bounds = self.area.shrink2(vec2(0., 6.));
        let left = (ModeColumn::in_rect(bounds).0 - 10.).max(bounds.left() + 4.);
        let width = (bounds.right() - left - 42.).max(256.);
        let (anchor, y) = if self.tools.bottom {
            (egui::Align2::LEFT_BOTTOM, bounds.bottom() - 12.)
        } else {
            (egui::Align2::LEFT_TOP, bounds.top())
        };
        let response = egui::Area::new(egui::Id::unique("reader-floating-find"))
            .order(egui::Order::Middle)
            .fixed_pos(egui::pos2(left, y))
            .pivot(anchor)
            .default_size(vec2(width + 20., 76.))
            .fade_in(false)
            .sense(egui::Sense::click_and_drag())
            .show(ctx, |ui| {
                egui::Frame::new()
                    .inner_margin(Margin::symmetric(9, 7))
                    .fill(p.color32(idx::PANEL))
                    .stroke(egui::Stroke::new(1., p.color32(idx::BORDER)))
                    .corner_radius(11.)
                    .shadow(ui.style().visuals.popup_shadow)
                    .show(ui, |ui| {
                        ui.set_width(width);
                        ui.spacing_mut().item_spacing = vec2(4., 5.);
                        self.find_controls(ui, p, hex, navigate);
                        self.scan_notice(ui, p);
                        if self.find && self.tools.list && self.tools.hits.len > 0 {
                            // Leave the opposite half free for the active match.
                            // Reserve the list header, frame margins and bottom scrollbar.
                            let remaining = bounds.height() * 0.5 - (ui.min_rect().height() + 67.);
                            let rows = (remaining / 24.).floor().clamp(1., 4.) as u64;
                            self.tools
                                .show_results(ui, p, self.editor.as_mut().unwrap(), rows);
                        }
                    });
            });
        self.find_rect = response.response.rect;
        if self
            .find_rect
            .contains(ctx.pointer_hover_pos().unwrap_or(egui::Pos2::ZERO))
        {
            ctx.input_mut(|i| i.smooth_scroll_delta = egui::Vec2::ZERO);
        }
    }

    fn find_controls(&mut self, ui: &mut Ui, p: &Palette52, hex: bool, mut navigate: Option<bool>) {
        let ctx = ui.ctx().clone();
        let origin = self.editor.as_ref().unwrap().selection().start;
        let mut auto = false;
        let mut close = false;
        let t = &mut self.tools;
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 221.).max(96.);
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
                    close = true;
                }

                for (back, icon, tip) in [
                    (
                        false,
                        IconId::ChevronDown,
                        format!("下一处  Enter / {}", Command::Next.hint(ui.ctx())),
                    ),
                    (
                        true,
                        IconId::ChevronUp,
                        format!("上一处  Shift+Enter / {}", Command::Previous.hint(ui.ctx())),
                    ),
                ] {
                    if borderless_icon_btn(ui, p, icon, 26., 14., &tip, false, false).clicked() {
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
                    t.current
                        .map_or_else(|| "未能确认".into(), |i| format!("第 {} 处 · 部分", i + 1))
                } else if t.hits.len == 0 {
                    "未找到".into()
                } else {
                    format!("{} / {}", t.current.map_or(0, |i| i + 1), t.hits.len)
                };
                ui.add(
                    egui::Label::new(RichText::new(&label).size(12.).color(p.color32(idx::MUTED)))
                        .truncate(),
                )
                .on_hover_text(label);
            });
        });
        ui.horizontal(|ui| {
            // Area rounds its origin to a physical pixel. Compensate here so
            // both menus still share the exact same column at fractional DPI.
            ModeColumn::in_rect(self.area).align(ui);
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
                ui.add_sized(
                    [ModeColumn::WIDTH, 26.],
                    egui::Label::new(RichText::new("全文").weak().size(12.5)),
                );
            }

            ui.separator();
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

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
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
            });
        });
        if close {
            self.close_find();
            ctx.request_repaint();
            return;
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
    }
    fn scan_notice(&mut self, ui: &mut Ui, p: &Palette52) {
        let ctx = ui.ctx().clone();
        let t = &mut self.tools;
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
    }
}
impl Tools {
    // Check the actually painted hit, not the line number. Leave the panel
    // stationary on manual scroll and move it only for navigation or resizing.
    pub(super) fn avoid_hit(&mut self, ctx: &Context, panel: Rect, hit: Rect, navigated: bool) {
        if !panel.is_positive() {
            return;
        }
        let resized = self.last_size != panel.size();
        self.last_size = panel.size();
        if (navigated || resized) && panel.expand(3.).intersects(hit) {
            self.bottom = !self.bottom;
            ctx.request_repaint();
        }
    }
    fn show_results(&mut self, ui: &mut Ui, p: &Palette52, ed: &mut Editor, rows: u64) {
        // Place only four result rows even when indices exceed 32-bit UI coordinates.
        let count = rows.min(self.hits.len);
        let max = self.hits.len - count;
        if self.list_capacity != count {
            self.list_capacity = count;
            self.list_start = self
                .current
                .unwrap_or(self.list_start)
                .saturating_sub(count / 2)
                .min(max);
        }
        self.list_start = self.list_start.min(max);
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
            if self.snippet_base != Some(self.list_start) || self.snippets.len() != count as usize {
                self.snippets.clear();
                for i in self.list_start..self.list_start + count {
                    let hit = self.hits.get(i).unwrap();
                    self.snippets.push(
                        ed.doc()
                            .row_of(hit.start)
                            .and_then(|n| ed.doc().line(n))
                            .map(|line| {
                                let col = line.column(hit.start);
                                // Start near the match even on a very long line.
                                let start = if ed.doc().hex {
                                    col.saturating_sub(3) * 3
                                } else {
                                    col.saturating_sub(9)
                                };
                                let text = if start == 0 {
                                    line.text
                                } else {
                                    format!(
                                        "…{}",
                                        line.text.chars().skip(start).take(80).collect::<String>()
                                    )
                                };
                                (line.number, text)
                            })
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
                let (number, snippet) = &self.snippets[(i - self.list_start) as usize];
                let location = if ed.doc().hex {
                    format!("{:08X}", hit.start)
                } else {
                    format!("第 {number} 行")
                };
                let text = if snippet.is_empty() {
                    "（空行）"
                } else {
                    snippet.as_str()
                };
                let mut job = egui::text::LayoutJob::simple_singleline(
                    format!("#{}   {location}   {text}", i + 1),
                    font,
                    c,
                );
                job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width() - 10.);
                let line = ui.painter().layout_job(job);
                ui.painter_at(rect).galley(
                    egui::pos2(rect.left() + 5., rect.center().y - line.size().y / 2.),
                    line,
                    c,
                );
                r.on_hover_text(format!("{location} · 偏移 {:08X} · 点击定位", hit.start));
            }
        });
        if ui.rect_contains_pointer(res.response.rect) {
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

pub(super) struct JumpLine {
    value: String,
    pub(super) focus: bool,
    error: Option<&'static str>,
}

impl Reader {
    pub(super) fn open_jump(&mut self) {
        let Some(ed) = &self.editor else { return };
        let doc = ed.doc();
        let current = doc.row_of(ed.cursor()).and_then(|r| {
            if doc.hex {
                Ok(r + 1)
            } else {
                doc.line(r).map(|l| l.number)
            }
        });
        self.jump_line = Some(JumpLine {
            value: current.map(|n| n.to_string()).unwrap_or_default(),
            focus: true,
            error: None,
        });
        self.focus_find = false;
        self.tools.focus_filter = false;
        self.focus_body = false;
    }

    pub(super) fn jump_to(&mut self, number: u64) -> Result<()> {
        let ed = self.editor.as_ref().ok_or("请先打开文件")?;
        let (row, byte) = ed.doc().line_start(number)?;
        self.tools.cancel_jump();
        if self.tools.only() && !self.tools.rows.as_ref().is_some_and(|r| r.contains(row)) {
            self.original();
            self.message = Some(REVEALED_LINE);
        }
        let ed = self.editor.as_mut().unwrap();
        ed.move_to(byte, false);
        ed.left = 0.;
        ed.top = ed.display_row(row).saturating_sub(4) as f64;
        self.jump_line = None;
        self.focus_body = true;
        Ok(())
    }

    pub(super) fn jump_ui(&mut self, ui: &mut Ui, p: &Palette52, ready: bool) {
        let Some(jump) = &mut self.jump_line else {
            return;
        };
        let doc = self.editor.as_ref().unwrap().doc();
        let max = doc.line_count;
        let mut submit = false;
        let mut cancel = false;
        ui.horizontal(|ui| {
            ui.label(RichText::new("跳转到行").strong().size(13.));
            let enter = ready
                && ui.input(|i| {
                    i.key_pressed(Key::Enter)
                        && !i.events.iter().any(|e| matches!(e, egui::Event::Ime(_)))
                });
            let focus = ready && std::mem::take(&mut jump.focus);
            let edit = field(
                ui,
                p,
                "reader_jump_line",
                &mut jump.value,
                "行号",
                132.,
                focus,
            );
            if edit.changed() {
                jump.error = None;
            }
            submit = enter && (edit.has_focus() || edit.lost_focus());
            submit |= icon_text_button(ui, p, ButtonKind::Primary, None, "跳转", vec2(52., 26.))
                .on_hover_text("Enter")
                .clicked();
            cancel = small(ui, p, "取消", false, 48.)
                .on_hover_text("Esc")
                .clicked();
            ui.weak(format!("1 – {max}"));
            if let Some(err) = jump.error {
                ui.colored_label(p.color32(idx::ERR), err);
            } else if doc.hex {
                ui.weak("每行 16 字节 · 偏移 = (行号 − 1) × 16");
            } else {
                ui.weak("按原文行号定位，软折行不另计");
            }
        });
        if cancel {
            self.jump_line = None;
            self.focus_body = true;
        } else if submit {
            ui.input_mut(|i| {
                i.events.retain(|e| {
                    !matches!(
                        e,
                        egui::Event::Key {
                            key: Key::Enter,
                            ..
                        } | egui::Event::Text(_)
                            | egui::Event::Paste(_)
                    )
                })
            });
            let value = jump.value.trim();
            let number = value
                .bytes()
                .all(|b| b.is_ascii_digit())
                .then(|| value.parse::<u64>().ok())
                .flatten();
            if let Err(e) = number
                .ok_or("请输入有效的正整数")
                .and_then(|n| self.jump_to(n))
            {
                if let Some(jump) = &mut self.jump_line {
                    jump.error = Some(e);
                    jump.focus = true;
                }
            }
            ui.ctx().request_repaint();
        }
    }
}
