//! Custom frameless v1.8.5 `AppTitleBar` with:
//! - Left: S1 dual-flow vector icon + `Serial Tool` + `v1.9.0` subtitle (auto-hides subtitle on narrow widths)
//! - Center: 5-view segmented pill switcher (`调试 / 终端 / 图表 / 模板 / 工具`, `Alt+1..5`)
//! - Right: Cross-view connection/REC badge, `发送工具` drawer toggle (in Debug view),
//!   Feedback / Update / Palette buttons + Min / Max / Close buttons
//! - Non-overlapping empty-area window drag (`ViewportCommand::StartDrag`) & exact maximize button
//!   physical rect reporting for Windows 11 Snap Layouts (`HTMAXBUTTON`).

use egui::{
    Align, Color32, CornerRadius, FontFamily, FontId, Layout, Margin, Panel, Pos2, Rect, RichText,
    Sense, Stroke, Ui, ViewportCommand, vec2,
};

use crate::palette::{Palette52, idx};
use crate::widgets::{
    VectorIcon, draw_app_s1_icon, icon_button, paint_vector_icon, segmented_control, status_dot,
};

/// Five primary views of Serial Tool v1.9.0 (`Alt+1..5`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppView {
    Debug = 0,
    Terminal = 1,
    Chart = 2,
    Template = 3,
    Tools = 4,
}

impl AppView {
    pub const ALL: [Self; 5] = [
        Self::Debug,
        Self::Terminal,
        Self::Chart,
        Self::Template,
        Self::Tools,
    ];

    pub const LABELS: [&'static str; 5] = ["调试", "终端", "图表", "模板", "工具"];

    #[must_use]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Terminal,
            2 => Self::Chart,
            3 => Self::Template,
            4 => Self::Tools,
            _ => Self::Debug,
        }
    }

    /// Background token index for this view in `Palette52`.
    #[must_use]
    pub const fn bg_token_index(self) -> usize {
        match self {
            Self::Debug => idx::MAIN_BG,
            Self::Terminal => idx::TERMINAL_BG,
            Self::Chart => idx::CHART_BG,
            Self::Template => idx::TEMPLATE_BG,
            Self::Tools => idx::TOOLS_BG,
        }
    }
}

/// Active flyout popover (mutually exclusive — opening one closes any other).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveFlyout {
    None,
    Palette,
    Support,
    Update,
}

/// Snapshot of state rendered in the title bar.
#[derive(Debug, Clone)]
pub struct TitleBarProps<'a> {
    pub version_str: &'a str,
    pub active_view: AppView,
    pub active_flyout: ActiveFlyout,
    pub is_maximized: bool,
    pub is_connected: bool,
    pub is_logging: bool,
    pub main_link_badge: &'a str,
    pub show_right_drawer: bool,
    pub has_bg_activity: bool,
    pub has_unread_crash: bool,
    pub has_update_available: bool,
}

/// User actions emitted by `draw_title_bar`.
#[derive(Debug, Clone, Default)]
pub struct TitleBarOutput {
    pub next_view: Option<AppView>,
    pub toggle_right_drawer: bool,
    pub toggle_flyout: Option<ActiveFlyout>,
    pub jump_to_debug: bool,
    pub minimize: bool,
    pub toggle_maximize: bool,
    pub close: bool,
    /// Physical client-area rect `[left, top, right, bottom]` of the maximize button for Win11 Snap Layouts.
    pub max_button_client_rect_px: Option<[i32; 4]>,
}

/// Render the v1.8.5-faithful custom frameless title bar (`height = 42pt`).
pub fn draw_title_bar(
    ui: &mut Ui,
    palette: &Palette52,
    props: &TitleBarProps<'_>,
) -> TitleBarOutput {
    let mut out = TitleBarOutput::default();
    let bar_h = 42.0;
    let ctx = ui.ctx().clone();

    Panel::top("serialtool_title_bar")
        .exact_size(bar_h)
        .frame(
            egui::Frame::new()
                .fill(palette.color32(idx::BAR_BG))
                .stroke(Stroke::NONE)
                .inner_margin(Margin::symmetric(12, 0)),
        )
        .show(ui, |ui| {
            let full_rect = ui.max_rect();
            // Crisp 1px bottom separator line matching AppTitleBar.xaml
            ui.painter().line_segment(
                [
                    Pos2::new(full_rect.left() - 12.0, full_rect.bottom()),
                    Pos2::new(full_rect.right() + 12.0, full_rect.bottom()),
                ],
                Stroke::new(1.0, palette.color32(idx::SEPARATOR)),
            );

            // Track interactive bounding rects so drag NEVER fires over any button/tab!
            let mut interactive_rects: Vec<Rect> = Vec::with_capacity(8);

            let avail_w = full_rect.width();
            let show_subtitle = avail_w >= 1060.0;
            let show_tools_text = avail_w >= 980.0;

            // 1) Left brand stack
            let left_rect = Rect::from_min_max(
                full_rect.min,
                Pos2::new((full_rect.left() + 300.0).min(full_rect.center().x - 165.0), full_rect.bottom()),
            );
            ui.scope_builder(egui::UiBuilder::new().max_rect(left_rect), |ui| {
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let (icon_rect, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
                    draw_app_s1_icon(
                        ui.painter(),
                        icon_rect,
                        palette.color32(idx::TEXT),
                        palette.color32(idx::ACCENT),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("Serial Tool")
                            .font(FontId::new(13.5, FontFamily::Proportional))
                            .strong()
                            .color(palette.color32(idx::TEXT)),
                    );
                    if show_subtitle {
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(format!("通用串口调试工具 · v{}", props.version_str))
                                .size(11.5)
                                .color(palette.color32(idx::MUTED)),
                        );
                    }
                });
            });

            // 2) Right commands stack (measured right-to-left)
            let right_area_rect = Rect::from_min_max(
                Pos2::new(full_rect.center().x + 150.0, full_rect.top()),
                full_rect.max,
            );
            ui.scope_builder(egui::UiBuilder::new().max_rect(right_area_rect), |ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;

                    // Window control buttons (Rightmost: Close, Max/Restore, Min)
                    let close_resp =
                        icon_button(ui, palette, VectorIcon::Close, "关闭", false, true);
                    interactive_rects.push(close_resp.rect);
                    if close_resp.clicked() {
                        out.close = true;
                    }

                    let max_icon = if props.is_maximized {
                        VectorIcon::Restore
                    } else {
                        VectorIcon::Maximize
                    };
                    let max_resp =
                        icon_button(ui, palette, max_icon, "最大化 / 还原", false, false);
                    interactive_rects.push(max_resp.rect);
                    let ppp = ctx.pixels_per_point();
                    out.max_button_client_rect_px = Some([
                        (max_resp.rect.left() * ppp).round() as i32,
                        (max_resp.rect.top() * ppp).round() as i32,
                        (max_resp.rect.right() * ppp).round() as i32,
                        (max_resp.rect.bottom() * ppp).round() as i32,
                    ]);
                    if max_resp.clicked() {
                        out.toggle_maximize = true;
                    }

                    let min_resp =
                        icon_button(ui, palette, VectorIcon::Minimize, "最小化", false, false);
                    interactive_rects.push(min_resp.rect);
                    if min_resp.clicked() {
                        out.minimize = true;
                    }

                    // Thin vertical divider
                    let (div_rect, _) = ui.allocate_exact_size(vec2(9.0, 18.0), Sense::hover());
                    ui.painter().line_segment(
                        [
                            Pos2::new(div_rect.center().x, div_rect.top() + 1.0),
                            Pos2::new(div_rect.center().x, div_rect.bottom() - 1.0),
                        ],
                        Stroke::new(1.0, palette.color32(idx::SEPARATOR)),
                    );

                    // Palette button
                    let pal_resp = icon_button(
                        ui,
                        palette,
                        VectorIcon::Palette,
                        "外观与实时配色",
                        props.active_flyout == ActiveFlyout::Palette,
                        false,
                    );
                    interactive_rects.push(pal_resp.rect);
                    if pal_resp.clicked() {
                        out.toggle_flyout = Some(ActiveFlyout::Palette);
                    }

                    // Update button (+ blue dot if update available)
                    let upd_resp = icon_button(
                        ui,
                        palette,
                        VectorIcon::Update,
                        "版本与在线更新",
                        props.active_flyout == ActiveFlyout::Update,
                        false,
                    );
                    if props.has_update_available {
                        ui.painter().circle_filled(
                            Pos2::new(upd_resp.rect.right() - 5.0, upd_resp.rect.top() + 5.0),
                            3.5,
                            palette.color32(idx::ACCENT),
                        );
                    }
                    interactive_rects.push(upd_resp.rect);
                    if upd_resp.clicked() {
                        out.toggle_flyout = Some(ActiveFlyout::Update);
                    }

                    // Feedback / Support button (+ warn dot if unread crash)
                    let fb_resp = icon_button(
                        ui,
                        palette,
                        VectorIcon::Feedback,
                        "反馈与诊断日志",
                        props.active_flyout == ActiveFlyout::Support,
                        false,
                    );
                    if props.has_unread_crash {
                        ui.painter().circle_filled(
                            Pos2::new(fb_resp.rect.right() - 5.0, fb_resp.rect.top() + 5.0),
                            3.5,
                            palette.color32(idx::WARN),
                        );
                    }
                    interactive_rects.push(fb_resp.rect);
                    if fb_resp.clicked() {
                        out.toggle_flyout = Some(ActiveFlyout::Support);
                    }

                    // Debug view: right drawer toggle ("发送工具")
                    if props.active_view == AppView::Debug {
                        ui.add_space(3.0);
                        let active = props.show_right_drawer;
                        let bg = if active {
                            palette.color32(idx::TINT_BG)
                        } else {
                            Color32::TRANSPARENT
                        };
                        let fg = if active {
                            palette.color32(idx::TINT_TEXT)
                        } else {
                            palette.color32(idx::MUTED)
                        };
                        let desired_w = if show_tools_text { 86.0 } else { 30.0 };
                        let (r, resp) =
                            ui.allocate_exact_size(vec2(desired_w, 28.0), Sense::click());
                        let fill = if active {
                            bg
                        } else if resp.hovered() {
                            palette.color32(idx::FILL)
                        } else {
                            Color32::TRANSPARENT
                        };
                        if fill != Color32::TRANSPARENT {
                            ui.painter().rect_filled(r, CornerRadius::same(8), fill);
                        }
                        let icon_r = Rect::from_min_size(
                            Pos2::new(r.left() + 6.0, r.center().y - 9.0),
                            vec2(18.0, 18.0),
                        );
                        paint_vector_icon(ui.painter(), icon_r, VectorIcon::SidebarRight, fg);
                        if show_tools_text {
                            ui.painter().text(
                                Pos2::new(icon_r.right() + 4.0, r.center().y),
                                egui::Align2::LEFT_CENTER,
                                "发送工具",
                                FontId::new(12.0, FontFamily::Proportional),
                                fg,
                            );
                        }
                        if !active && props.has_bg_activity {
                            ui.painter().circle_filled(
                                Pos2::new(r.right() - 3.0, r.top() + 3.0),
                                4.0,
                                palette.color32(idx::ACCENT),
                            );
                        }
                        interactive_rects.push(r);
                        if resp
                            .on_hover_text("显示 / 收起右侧「多帧发送 / 自动应答」面板")
                            .clicked()
                        {
                            out.toggle_right_drawer = true;
                        }
                    } else if props.is_connected || props.is_logging {
                        // Cross-view active connection / REC pill (clicking jumps back to Debug view)
                        ui.add_space(4.0);
                        let resp = draw_cross_view_pill(ui, palette, props);
                        interactive_rects.push(resp.rect);
                        if resp.clicked() {
                            out.jump_to_debug = true;
                        }
                    }
                });
            });

            // 3) Center 5-view segmented pill switcher
            let seg_w = 344.0_f32;
            let center_x = full_rect.center().x;
            let seg_rect = Rect::from_center_size(Pos2::new(center_x, full_rect.center().y), vec2(seg_w, 30.0));
            interactive_rects.push(seg_rect);
            ui.scope_builder(egui::UiBuilder::new().max_rect(seg_rect), |ui| {
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let mut idx_sel = props.active_view as usize;
                    if segmented_control(
                        ui,
                        palette,
                        "main_view_switcher",
                        &AppView::LABELS,
                        &mut idx_sel,
                        30.0,
                        64.0,
                    ) {
                        out.next_view = Some(AppView::from_index(idx_sel));
                    }
                });
            });

            // 4) Safe empty-space titlebar drag & double-click maximize
            if let Some(pos) = ui.input(|i| i.pointer.interact_pos())
                && full_rect.contains(pos)
                && !interactive_rects.iter().any(|r| r.contains(pos))
            {
                let double_clicked = ui.input(|i| {
                    i.pointer
                        .button_double_clicked(egui::PointerButton::Primary)
                });
                let primary_pressed =
                    ui.input(|i| i.pointer.button_pressed(egui::PointerButton::Primary));
                if double_clicked {
                    out.toggle_maximize = true;
                } else if primary_pressed {
                    ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                }
            }
        });

    out
}

fn draw_cross_view_pill(ui: &mut Ui, palette: &Palette52, props: &TitleBarProps<'_>) -> egui::Response {
    let mut text = String::new();
    if props.is_connected && !props.main_link_badge.is_empty() {
        text.push_str(props.main_link_badge);
    }
    if props.is_logging {
        if !text.is_empty() {
            text.push_str(" · ");
        }
        text.push_str("REC");
    }
    if text.is_empty() {
        text.push_str("已连接");
    }
    let resp = egui::Frame::new()
        .fill(palette.color32(idx::FILL))
        .stroke(Stroke::new(1.0, palette.color32(idx::SEPARATOR)))
        .corner_radius(CornerRadius::same(13))
        .inner_margin(Margin::symmetric(9, 4))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                if props.is_connected {
                    status_dot(ui, palette.color32(idx::OK), 7.0);
                }
                if props.is_logging {
                    status_dot(ui, palette.color32(idx::ERR), 7.0);
                }
                ui.label(
                    RichText::new(text)
                        .size(11.5)
                        .color(palette.color32(idx::TEXT)),
                );
            });
        })
        .response
        .interact(Sense::click());
    resp.on_hover_text("点击切回「调试」主视图查看连接与日志状态")
}
