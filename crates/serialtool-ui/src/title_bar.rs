//! Custom frameless 44px `AppTitleBar` faithfully matching `src/SerialTool.App/Controls/AppTitleBar.xaml`:
//! - Left: Exact `IcoAppS1` + `IcoAppS1Arrows` 23×23 logo + `Serial Tool` (13.5 SemiBold) + `通用串口调试工具 · v1.9.0` (11.5 Muted)
//! - Center: 6-view `WinSwitcher` segmented control WITH exact `Icons.xaml` icons (`IcoDebug`, `IcoTerminal`,
//!   `IcoWaveform`, `IcoTemplate`, `IcoTools`) + 2-char labels (active icon tinted `Accent` blue!)
//! - Right: Cross-view connection/REC pill OR `发送工具` tinted toggle (`IcoSidebarRight` + bg activity dot),
//!   Feedback (`IcoFeedback`), Update (`IcoUpdate`), Palette (`IcoPalette`) 30×30 icon buttons, thin vertical
//!   divider, and crisp 28×28 Min / Max / Close vector buttons + Win11 Snap Layouts `HTMAXBUTTON` rect reporting.

use egui::{
    Align, Color32, CornerRadius, FontFamily, FontId, Layout, Margin, Panel, Pos2, Rect, RichText,
    Sense, Stroke, Ui, ViewportCommand, vec2,
};

use crate::anim::{animate_bool_cubic, animate_hover, lerp_color};
use crate::icons::{IconId, paint_app_logo, paint_icon};
use crate::palette::{Palette52, idx};
use crate::widgets::{borderless_icon_btn, segmented_control_with_keys, status_dot};

/// Primary views (Alt+1 through Alt+6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppView {
    Debug = 0,
    Terminal = 1,
    Chart = 2,
    Template = 3,
    Tools = 4,
    Reader = 5,
}

impl AppView {
    pub const ALL: [Self; 6] = [
        Self::Debug,
        Self::Terminal,
        Self::Chart,
        Self::Template,
        Self::Tools,
        Self::Reader,
    ];

    pub const LABELS: [&'static str; 6] = ["调试", "终端", "图表", "模板", "工具", "阅读"];

    pub const NAV_ITEMS: [(Option<IconId>, &'static str); 6] = [
        (Some(IconId::Debug), "调试"),
        (Some(IconId::Terminal), "终端"),
        (Some(IconId::Waveform), "图表"),
        (Some(IconId::Template), "模板"),
        (Some(IconId::Tools), "工具"),
        (Some(IconId::Folder), "阅读"),
    ];

    #[must_use]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Terminal,
            2 => Self::Chart,
            3 => Self::Template,
            4 => Self::Tools,
            5 => Self::Reader,
            _ => Self::Debug,
        }
    }

    /// Background token index for this view in `Palette52`.
    #[must_use]
    pub const fn bg_token_index(self) -> usize {
        match self {
            Self::Debug | Self::Reader => idx::MAIN_BG,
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
    pub ultra_mode: bool,
    /// Vertical position of the two sets of commands, from normal (0) to Ultra (1).
    pub ultra_slide: f32,
    pub version_str: &'a str,
    pub active_view: AppView,
    pub device_number: Option<usize>,
    pub active_flyout: ActiveFlyout,
    pub is_maximized: bool,
    pub is_pinned: bool,
    pub is_connected: bool,
    pub is_connecting: bool,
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
    pub toggle_ultra: bool,
    pub next_view: Option<AppView>,
    pub toggle_right_drawer: bool,
    pub toggle_flyout: Option<ActiveFlyout>,
    pub jump_to_debug: bool,
    pub minimize: bool,
    pub toggle_pin: bool,
    pub toggle_maximize: bool,
    pub close: bool,
    /// Physical client-area rect `[left, top, right, bottom]` of the maximize button for Win11 Snap Layouts.
    pub max_button_client_rect_px: Option<[i32; 4]>,
}

/// Render the v1.8.5-faithful custom frameless title bar (`height = 44pt`).
pub fn draw_title_bar(
    ui: &mut Ui,
    palette: &Palette52,
    props: &TitleBarProps<'_>,
) -> TitleBarOutput {
    let mut out = TitleBarOutput::default();
    let bar_h = 44.0;
    let ctx = ui.ctx().clone();

    let bar_argb = palette.composited_bar_argb(if props.ultra_mode {
        idx::MAIN_BG
    } else {
        props.active_view.bg_token_index()
    });
    let bar_fill = bar_argb.to_color32();
    let sep_col = palette.composited_separator_over(bar_argb);

    Panel::top("serialtool_title_bar")
        .exact_size(bar_h)
        .frame(
            egui::Frame::new()
                .fill(bar_fill)
                .stroke(Stroke::NONE)
                .inner_margin(Margin::symmetric(12, 0)),
        )
        .show(ui, |ui| {
            let full_rect = ui.max_rect();
            // Crisp 1px bottom separator painted strictly INSIDE the titlebar rect (zero dark seam bleed)
            let sep_y = full_rect.bottom() - 0.5;
            ui.painter().line_segment(
                [
                    Pos2::new(full_rect.left() - 12.0, sep_y),
                    Pos2::new(full_rect.right() + 12.0, sep_y),
                ],
                Stroke::new(1.0, sep_col),
            );

            // Track interactive bounding rects so drag NEVER fires over any button/tab!
            let mut interactive_rects: Vec<Rect> = Vec::with_capacity(10);

            let avail_w = full_rect.width();
            let show_subtitle = avail_w >= 1190.0;
            let slide = props.ultra_slide.clamp(0., 1.);
            let offset = (bar_h * slide * ctx.pixels_per_point()).round() / ctx.pixels_per_point();
            let normal_shift = vec2(0., -offset);
            let moving = slide > 0. && slide < 1.;
            // Use child UIs so the painted positions and hit tests agree without
            // changing the height of the native drag area during the slide.
            let commands = |ui: &mut Ui, rect: Rect| {
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
                child.shrink_clip_rect(full_rect.with_max_y(sep_y));
                if moving {
                    child.disable();
                    child.set_opacity(1.);
                }
                child
            };

            // 1) Left brand stack (`IcoAppS1` + `IcoAppS1Arrows` 23×23 + title + subtitle)
            let left_rect = Rect::from_min_max(
                full_rect.min,
                Pos2::new(full_rect.center().x - 205.0, full_rect.bottom()),
            );
            ui.scope_builder(egui::UiBuilder::new().max_rect(left_rect), |ui| {
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let (icon_rect, _) = ui.allocate_exact_size(vec2(23.0, 23.0), Sense::hover());
                    paint_app_logo(
                        ui,
                        icon_rect.center(),
                        23.0,
                        palette.color32(idx::TEXT),
                        palette.color32(idx::ACCENT),
                    );
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new("Serial Tool")
                            .font(FontId::new(13.5, FontFamily::Proportional))
                            .strong()
                            .color(palette.color32(idx::TEXT)),
                    );
                    if slide >= 1. {
                        return;
                    }
                    let rest = ui.available_rect_before_wrap().translate(normal_shift);
                    let ui = &mut commands(ui, rest);
                    if show_subtitle {
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(format!("v{}", props.version_str))
                                .size(11.5)
                                .color(palette.color32(idx::MUTED)),
                        );
                    }
                    ui.add_space(5.0);
                    let ultra = ui
                        .add_sized(vec2(99., 29.), mode_button(palette, "Ultra Mode"))
                        .on_hover_text("进入多设备监控，自动连接各窗格已选择的可用串口");
                    interactive_rects.push(ultra.rect);
                    out.toggle_ultra = ultra.clicked();
                });
            });

            // 2) Right commands stack (measured right-to-left)
            let right_area_rect = Rect::from_min_max(
                Pos2::new(full_rect.center().x + 200.0, full_rect.top()),
                full_rect.max,
            );
            ui.scope_builder(egui::UiBuilder::new().max_rect(right_area_rect), |ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;

                    // Window control buttons (Rightmost: Close, Max/Restore, Min)
                    let close_resp = borderless_icon_btn(
                        ui,
                        palette,
                        IconId::Xmark,
                        28.0,
                        12.5,
                        "关闭",
                        false,
                        true,
                    );
                    interactive_rects.push(close_resp.rect);
                    if close_resp.clicked() {
                        out.close = true;
                    }

                    let max_icon = if props.is_maximized {
                        IconId::WinRestore
                    } else {
                        IconId::WinMax
                    };
                    let max_resp = borderless_icon_btn(
                        ui,
                        palette,
                        max_icon,
                        28.0,
                        12.5,
                        "最大化 / 还原",
                        false,
                        false,
                    );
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

                    let min_resp = borderless_icon_btn(
                        ui,
                        palette,
                        IconId::WinMin,
                        28.0,
                        12.5,
                        "最小化",
                        false,
                        false,
                    );
                    interactive_rects.push(min_resp.rect);
                    if min_resp.clicked() {
                        out.minimize = true;
                    }

                    // Thin vertical divider matching AppTitleBar.xaml
                    let (div_rect, _) = ui.allocate_exact_size(vec2(10.0, 18.0), Sense::hover());
                    ui.painter().line_segment(
                        [
                            Pos2::new(div_rect.center().x, div_rect.top() + 1.0),
                            Pos2::new(div_rect.center().x, div_rect.bottom() - 1.0),
                        ],
                        Stroke::new(1.0, palette.color32(idx::SEPARATOR)),
                    );

                    // Keep the pin next to the window controls in both modes.
                    let pin = borderless_icon_btn(
                        ui,
                        palette,
                        if props.is_pinned {
                            IconId::Pinned
                        } else {
                            IconId::Pin
                        },
                        30.0,
                        16.0,
                        if props.is_pinned {
                            "取消窗口置顶"
                        } else {
                            "窗口置顶"
                        },
                        props.is_pinned,
                        false,
                    );
                    pin.widget_info(|| {
                        egui::WidgetInfo::selected(egui::Role::Button, true, props.is_pinned, "窗口置顶")
                    });
                    interactive_rects.push(pin.rect);
                    out.toggle_pin = pin.clicked();

                    // Palette button (30×30)
                    let pal_resp = borderless_icon_btn(
                        ui,
                        palette,
                        IconId::Palette,
                        30.0,
                        15.5,
                        "设置 · 外观、资源与快捷键",
                        props.active_flyout == ActiveFlyout::Palette,
                        false,
                    );
                    interactive_rects.push(pal_resp.rect);
                    if pal_resp.clicked() {
                        out.toggle_flyout = Some(ActiveFlyout::Palette);
                    }

                    // All four global actions stay in place while the view commands slide.
                    if ui.available_width() < 102.0 {
                        ui.spacing_mut().item_spacing.x = 1.0;
                    }
                    // Update button (30×30 + blue dot if update available)
                    let upd_resp = borderless_icon_btn(
                        ui,
                        palette,
                        IconId::Update,
                        30.0,
                        15.5,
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

                    // Feedback / Support button (30×30 + warn dot if unread crash)
                    let fb_resp = borderless_icon_btn(
                        ui,
                        palette,
                        IconId::Feedback,
                        30.0,
                        15.0,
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

                    if slide >= 1. {
                        return;
                    }
                    let rest = ui.available_rect_before_wrap().translate(normal_shift);
                    let ui = &mut commands(ui, rest);
                    // Debug view: right drawer toggle ("发送工具")
                    if props.active_view == AppView::Debug {
                        if ui.available_width() >= 36.0 {
                            ui.add_space(4.0);
                        }
                        let active = props.show_right_drawer;
                        let show_tools_text = ui.available_width() >= 88.0;
                        let desired_w = if show_tools_text { 88.0 } else { 32.0 };
                        let (r, resp) =
                            ui.allocate_exact_size(vec2(desired_w, 30.0), Sense::click());
                        let hov_t = animate_hover(
                            ui.ctx(),
                            resp.id.with("tb_tools_hov"),
                            resp.hovered(),
                        );
                        let act_t = animate_bool_cubic(
                            ui.ctx(),
                            resp.id.with("tb_tools_act"),
                            active,
                            0.16,
                            0.14,
                        );
                        let fg = lerp_color(
                            lerp_color(palette.color32(idx::MUTED), palette.color32(idx::TEXT), hov_t),
                            palette.color32(idx::TINT_TEXT),
                            act_t,
                        );
                        let fill = lerp_color(
                            lerp_color(Color32::TRANSPARENT, palette.color32(idx::FILL), hov_t),
                            palette.color32(idx::TINT_BG),
                            act_t,
                        );
                        if fill != Color32::TRANSPARENT {
                            ui.painter().rect_filled(r, CornerRadius::same(9), fill);
                        }
                        if show_tools_text {
                            paint_icon(
                                ui,
                                Pos2::new(r.left() + 17.0, r.center().y),
                                15.0,
                                IconId::SidebarRight,
                                fg,
                            );
                            ui.painter().text(
                                Pos2::new(r.left() + 29.0, r.center().y),
                                egui::Align2::LEFT_CENTER,
                                "发送工具",
                                FontId::new(12.0, FontFamily::Proportional),
                                fg,
                            );
                        } else {
                            paint_icon(ui, r.center(), 15.0, IconId::SidebarRight, fg);
                        }
                        if !active && props.has_bg_activity {
                            ui.painter().circle_filled(
                                Pos2::new(r.right() - 4.0, r.top() + 4.0),
                                3.8,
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
                    } else if props.is_connected || props.is_connecting || props.is_logging {
                        // Cross-view active connection / connecting / REC pill
                        ui.add_space(4.0);
                        let resp = draw_cross_view_pill(ui, palette, props);
                        interactive_rects.push(resp.rect);
                        if resp.clicked() {
                            out.jump_to_debug = true;
                        }
                    }
                });
            });

            // 3) Center 6-view segmented pill switcher WITH exact icons (`WinSwitcher` in AppTitleBar.xaml!)
            if slide < 1. {
                let seg_rect = Rect::from_center_size(full_rect.center() + normal_shift, vec2(396., 32.));
                interactive_rects.push(seg_rect);
                commands(ui, seg_rect).with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let mut idx_sel = props.active_view as usize;
                    let mut items = AppView::NAV_ITEMS;
                    let debug_label;
                    if let Some(number) = props.device_number {
                        debug_label = format!("调试 {number}");
                        items[0].1 = &debug_label;
                    }
                    use crate::shortcuts::Command;
                    let changed = segmented_control_with_keys(
                        ui,
                        palette,
                        "main_view_switcher",
                        &items,
                        &mut idx_sel,
                        31.0,
                        62.0,
                        true,
                        &[
                            Command::Debug, Command::Terminal, Command::Chart,
                            Command::Template, Command::Tools, Command::Reader,
                        ],
                    );
                    if changed {
                        out.next_view = Some(AppView::from_index(idx_sel));
                    }
                });
            }
            if slide > 0. {
                let center = full_rect.center() + vec2(0., bar_h - offset);
                let rect = Rect::from_center_size(center, vec2(132., 29.));
                let exit = commands(ui, rect)
                    .place(rect, mode_button(palette, "退出 Ultra Mode"))
                    .on_hover_text("返回之前的界面，保持设备连接");
                interactive_rects.push(exit.rect);
                out.toggle_ultra |= exit.clicked();
            }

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

fn mode_button(palette: &Palette52, label: &'static str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(label).size(13.).strong().color(palette.color32(idx::TINT_TEXT)))
        .fill(palette.color32(idx::TINT_BG))
        .stroke(Stroke::NONE)
        .corner_radius(8)
}

fn draw_cross_view_pill(
    ui: &mut Ui,
    palette: &Palette52,
    props: &TitleBarProps<'_>,
) -> egui::Response {
    let mut text = String::new();
    if props.is_connected && !props.main_link_badge.is_empty() {
        text.push_str(props.main_link_badge);
    } else if props.is_connecting {
        if props.main_link_badge.is_empty() {
            text.push_str("连接中...");
        } else {
            text.push_str(&format!("连接中 · {}", props.main_link_badge));
        }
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
                } else if props.is_connecting {
                    status_dot(ui, palette.color32(idx::WARN), 7.0);
                }
                if props.is_logging {
                    status_dot(ui, palette.color32(idx::ERR), 7.0);
                }
                ui.add(
                    egui::Label::new(
                        RichText::new(text)
                            .size(11.5)
                            .color(palette.color32(idx::TEXT)),
                    )
                    .truncate(),
                );
            });
        })
        .response
        .interact(Sense::click());
    resp.on_hover_text("点击切回「调试」主视图查看连接与日志状态")
}
