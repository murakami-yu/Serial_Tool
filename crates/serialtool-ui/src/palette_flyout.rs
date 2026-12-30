//! Complete 6-preset × 8-accent × 6-category × 52-token real-time `PaletteFlyout`
//! matching SerialTool v1.8.5 `PaletteFlyout.xaml/.cs` (`07_palette_presets.png` & `08_palette_custom52.png`) 1:1.

use egui::{
    Align, Align2, Color32, CornerRadius, FontFamily, FontId, Id, Layout, Margin, Mesh, Order,
    Pos2, Rect, RichText, ScrollArea, Sense, Shape, Stroke, Ui, vec2,
};
use serialtool_core::config::ui_settings::{ResourceSettings, WaveCacheLifetime};

use crate::anim::{
    animate_bool_cubic, animate_directional_switch, animate_entrance, animate_hover, lerp_color,
    lerp_f32, scale_alpha,
};
use crate::icons::{IconId, paint_icon};
use crate::input;
use crate::palette::{
    ACCENT_SWATCHES, ARGBColor, PALETTE_CATEGORIES, Palette52, PalettePreset, QUICK_SWATCHES,
    TOKEN_SPECS, builtin_presets, ensure_chromatic_for_hue_pick, hsv_to_argb, idx, rgb_to_hsv,
};
use crate::performance::{PerformanceMode, PerformanceProfile};
use crate::widgets::{
    ButtonKind, borderless_icon_btn, icon_text_button, paint_checkerboard, pill_badge,
    segmented_control,
};

/// Exact v1.8.5 `FontSeg` quick presets (`12 | 默认 | 14 | 16 | 其他 ∨`).
const FONT_SIZE_PRESETS: &[(&str, &str)] = &[
    ("12", "12"),
    ("默认", ""),
    ("14", "14"),
    ("16", "16"),
];

const CUSTOM_FONT_SIZES: &[u32] = &[
    9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24,
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UltraEffect {
    #[default]
    Particles,
    Slide,
    Fade,
    Zoom,
    Blinds,
}

impl UltraEffect {
    pub const ALL: [Self; 5] = [
        Self::Particles,
        Self::Slide,
        Self::Fade,
        Self::Zoom,
        Self::Blinds,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::Particles => "particles",
            Self::Slide => "slide",
            Self::Fade => "fade",
            Self::Zoom => "zoom",
            Self::Blinds => "blinds",
        }
    }

    pub fn from_key(key: Option<&str>) -> Self {
        Self::ALL
            .into_iter()
            .find(|v| Some(v.key()) == key)
            .unwrap_or_default()
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Particles => "粒子消散",
            Self::Slide => "滑入滑出",
            Self::Fade => "淡入淡出",
            Self::Zoom => "缩放过渡",
            Self::Blinds => "百叶窗",
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ResourceUsage {
    pub devices: usize,
    pub monitors: usize,
    pub waves: usize,
    pub parsers: usize,
}

/// Persistent UI state for `PaletteFlyout`.
#[derive(Debug, Clone)]
pub struct PaletteFlyoutState {
    pub ultra_effect: UltraEffect,
    pub main_tab: usize, // 0 = 外观预设, 1 = 精细调色, 2 = 资源管理, 3 = 快捷键
    pub resources: ResourceSettings,
    pub shortcuts: crate::shortcuts::Shortcuts,
    pub usage: ResourceUsage,
    pub category_idx: usize,
    pub selected_token_idx: usize,
    pub hsv_h: f64,
    pub hsv_s: f64,
    pub hsv_v: f64,
    pub alpha: u8,
    pub hex_buf: String,
    pub r_buf: String,
    pub g_buf: String,
    pub b_buf: String,
    pub custom_font_size_open: bool,
    pub session_log_dir: String,
    pub session_log_is_default: bool,
    pub session_log_active: bool,
    pub copied_log_dir_until: Option<f64>,
    pub last_session_log_section_rect: Rect,
    pub last_open_session_log_btn_rect: Rect,
    pub last_change_session_log_btn_rect: Rect,
    last_synced_token: usize,
    last_synced_argb: Option<ARGBColor>,
}

impl Default for PaletteFlyoutState {
    fn default() -> Self {
        let mut s = Self {
            ultra_effect: UltraEffect::default(),
            main_tab: 0,
            resources: Default::default(),
            shortcuts: Default::default(),
            usage: Default::default(),
            category_idx: 0,
            selected_token_idx: 0,
            hsv_h: 211.0,
            hsv_s: 1.0,
            hsv_v: 1.0,
            alpha: 255,
            hex_buf: "#F2F2F7".to_owned(),
            r_buf: "242".to_owned(),
            g_buf: "242".to_owned(),
            b_buf: "247".to_owned(),
            custom_font_size_open: false,
            session_log_dir: String::new(),
            session_log_is_default: true,
            session_log_active: false,
            copied_log_dir_until: None,
            last_session_log_section_rect: Rect::NOTHING,
            last_open_session_log_btn_rect: Rect::NOTHING,
            last_change_session_log_btn_rect: Rect::NOTHING,
            last_synced_token: usize::MAX,
            last_synced_argb: None,
        };
        s.sync_from_palette(&Palette52::default());
        s
    }
}

impl PaletteFlyoutState {
    pub fn select_token(&mut self, token_idx: usize, palette: &Palette52) {
        if token_idx < 52 {
            self.selected_token_idx = token_idx;
            if let Some(cat_pos) = PALETTE_CATEGORIES
                .iter()
                .position(|&c| c == TOKEN_SPECS[token_idx].category)
            {
                self.category_idx = cat_pos;
            }
            self.sync_from_palette(palette);
        }
    }

    pub fn sync_from_palette(&mut self, palette: &Palette52) {
        let c = palette.get(self.selected_token_idx);
        let (h, s, v) = rgb_to_hsv(c);
        if self.last_synced_token != self.selected_token_idx || s > 0.01 {
            self.hsv_h = h;
        }
        self.hsv_s = s;
        self.hsv_v = v;
        self.alpha = c.a;
        self.hex_buf = c.to_hex();
        self.r_buf = c.r.to_string();
        self.g_buf = c.g.to_string();
        self.b_buf = c.b.to_string();
        self.last_synced_token = self.selected_token_idx;
        self.last_synced_argb = Some(c);
    }

    pub fn apply_quick_swatch(&mut self, rgb_hex: &str, palette: &mut Palette52) -> bool {
        let Some(rgb) = ARGBColor::parse_hex(rgb_hex) else {
            return false;
        };
        let next = ARGBColor::argb(self.alpha, rgb.r, rgb.g, rgb.b);
        self.commit_color(next, palette);
        true
    }

    pub fn apply_rgb_inputs(&mut self, r: u8, g: u8, b: u8, palette: &mut Palette52) {
        let next = ARGBColor::argb(self.alpha, r, g, b);
        self.commit_color(next, palette);
    }

    pub fn apply_hex_input(&mut self, raw: &str, palette: &mut Palette52) -> bool {
        let Some(c) = ARGBColor::parse_hex(raw) else {
            return false;
        };
        self.commit_color(c, palette);
        true
    }

    pub fn apply_hue_drag(&mut self, hue_deg: f64, palette: &mut Palette52) {
        self.hsv_h = hue_deg.rem_euclid(360.0);
        ensure_chromatic_for_hue_pick(&mut self.hsv_s, &mut self.hsv_v);
        let next = hsv_to_argb(self.hsv_h, self.hsv_s, self.hsv_v, self.alpha);
        self.commit_color(next, palette);
    }

    pub fn apply_sv_drag(&mut self, s: f64, v: f64, palette: &mut Palette52) {
        self.hsv_s = s.clamp(0.0, 1.0);
        self.hsv_v = v.clamp(0.0, 1.0);
        let next = hsv_to_argb(self.hsv_h, self.hsv_s, self.hsv_v, self.alpha);
        self.commit_color(next, palette);
    }

    pub fn apply_alpha_drag(&mut self, alpha: u8, palette: &mut Palette52) {
        self.alpha = alpha;
        let cur = palette.get(self.selected_token_idx);
        let next = ARGBColor::argb(alpha, cur.r, cur.g, cur.b);
        self.commit_color(next, palette);
    }

    pub fn reset_selected_token(&mut self, palette: &mut Palette52) {
        palette.reset_token(self.selected_token_idx);
        self.sync_from_palette(palette);
    }

    #[must_use]
    pub fn alpha_percent_text(&self) -> String {
        format!(
            "{}%",
            ((f64::from(self.alpha) / 255.0) * 100.0).round() as u32
        )
    }

    fn commit_color(&mut self, next: ARGBColor, palette: &mut Palette52) {
        palette.set_token(self.selected_token_idx, next);
        let actual = palette.get(self.selected_token_idx);
        self.alpha = actual.a;
        let (h, s, v) = rgb_to_hsv(actual);
        if s > 0.01 {
            self.hsv_h = h;
        }
        self.hsv_s = s;
        self.hsv_v = v;
        self.hex_buf = actual.to_hex();
        self.r_buf = actual.r.to_string();
        self.g_buf = actual.g.to_string();
        self.b_buf = actual.b.to_string();
        self.last_synced_token = self.selected_token_idx;
        self.last_synced_argb = Some(actual);
    }
}

/// Events emitted by `draw_palette_flyout`.
#[derive(Debug, Clone, Default)]
pub struct PaletteFlyoutOutput {
    pub palette_changed: bool,
    pub font_family_changed: bool,
    pub perf_changed: bool,
    pub open_logs_dir: bool,
    pub open_session_log_dir: bool,
    pub change_session_log_dir: bool,
    pub close_requested: bool,
}

/// Draw the anchored 408px `PaletteFlyout` matching `PaletteFlyout.xaml` 1:1.
pub fn draw_palette_flyout(
    ctx: &egui::Context,
    palette: &mut Palette52,
    perf: &mut PerformanceProfile,
    state: &mut PaletteFlyoutState,
) -> PaletteFlyoutOutput {
    let mut out = PaletteFlyoutOutput::default();
    let cur_argb = palette.get(state.selected_token_idx);
    if state.last_synced_token != state.selected_token_idx
        || state.last_synced_argb != Some(cur_argb)
    {
        state.sync_from_palette(palette);
    }

    let screen = ctx.content_rect();
    let flyout_w = 408.0_f32.min((screen.width() - 24.0).max(320.0));
    let anchor_x = (screen.right() - flyout_w - 104.0).max(12.0);
    let anchor_y = 46.0;
    let (ent_op, ent_y) = animate_entrance(
        ctx,
        Id::NULL.with("palette_flyout_entrance"),
        true,
        -6.0,
        0.14,
        0.16,
    );

    egui::Area::new(Id::NULL.with("palette_flyout_area"))
        .order(Order::Foreground)
        .fade_in(false)
        .fixed_pos(Pos2::new(anchor_x, anchor_y + ent_y))
        .show(ctx, |ui| {
            ui.multiply_opacity(ent_op);
            // Keep flyout typography locked at 13pt regardless of global UiFontSize!
            ui.style_mut().text_styles.insert(
                egui::TextStyle::Body,
                FontId::new(13.0, FontFamily::Proportional),
            );
            ui.style_mut().text_styles.insert(
                egui::TextStyle::Button,
                FontId::new(12.0, FontFamily::Proportional),
            );

            egui::Frame::new()
                .fill(palette.color32(idx::POP_BG))
                .stroke(Stroke::new(1.0, palette.color32(idx::BORDER)))
                .corner_radius(CornerRadius::same(16))
                .inner_margin(Margin::same(14))
                .shadow(ui.style().visuals.popup_shadow)
                .show(ui, |ui| {
                    ui.set_width(flyout_w - 28.0);
                    let max_h = (screen.height() - 72.0).max(360.0);
                    ui.set_max_height(max_h);

                    // Top header with exact blue IcoPalette icon
                    ui.horizontal(|ui| {
                        let (ico_r, _) = ui.allocate_exact_size(vec2(17.0, 17.0), Sense::hover());
                        paint_icon(
                            ui,
                            ico_r.center(),
                            16.0,
                            IconId::Palette,
                            palette.color32(idx::TINT_TEXT),
                        );
                        ui.label(
                            RichText::new("设置 · 外观、资源与快捷键")
                                .size(13.5)
                                .strong()
                                .color(palette.color32(idx::TEXT)),
                        );
                        crate::widgets::help_button(ui, palette, "设置 · 外观、资源与快捷键", "更改会实时生效，无需手动保存。");
                        let badge_label = palette.match_preset().unwrap_or("自定义");
                        pill_badge(
                            ui,
                            badge_label,
                            palette.color32(idx::FILL),
                            palette.color32(idx::MUTED),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if borderless_icon_btn(
                                ui,
                                palette,
                                IconId::Xmark,
                                26.0,
                                12.5,
                                "关闭",
                                false,
                                false,
                            )
                            .clicked()
                            {
                                out.close_requested = true;
                            }
                        });
                    });

                    ui.add_space(8.0);

                    let tab_w = ((ui.available_width() - 12.0) / 4.0).floor();
                    segmented_control(
                        ui,
                        palette,
                        "palette_main_tab",
                        &["外观预设", "精细调色", "资源管理", "快捷键"],
                        &mut state.main_tab,
                        31.0,
                        tab_w,
                    );
                    ui.add_space(10.0);

                    ScrollArea::vertical()
                        .id_salt(("palette_content", state.main_tab))
                        .max_height((max_h - 122.0).max(200.0))
                        .show(ui, |ui| {
                            let (_tab_dx, tab_op, _) = animate_directional_switch(
                                ui.ctx(),
                                Id::NULL.with("palette_tab_transition"),
                                state.main_tab,
                                18.0,
                                0.18,
                                0.16,
                            );
                            ui.multiply_opacity(tab_op);
                            if state.main_tab == 0 {
                                draw_presets_tab(ui, palette, perf, state, &mut out);
                            } else if state.main_tab == 3 {
                                state.shortcuts.show(ui, palette);
                            } else if state.main_tab == 2 {
                                draw_resources_tab(ui, palette, state);
                            } else {
                                draw_custom_52_tab(ui, palette, state, &mut out);
                            }
                        });

                    // Footer actions.
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if icon_text_button(
                                ui,
                                palette,
                                ButtonKind::Ghost,
                                None,
                                if state.main_tab == 3 { "全部恢复" } else { "恢复默认" },
                                vec2(58.0, 24.0),
                            )
                            .clicked()
                            {
                                if state.main_tab == 3 {
                                    state.shortcuts.reset_all();
                                } else if state.main_tab == 2 {
                                    state.resources = ResourceSettings::default();
                                } else {
                                    palette.reset_current_theme();
                                    palette.ui_font_size.clear();
                                    palette.ui_font_family.clear();
                                    state.ultra_effect = UltraEffect::default();
                                    state.sync_from_palette(palette);
                                    out.palette_changed = true;
                                    out.font_family_changed = true;
                                }
                            }
                            if state.main_tab != 3 && icon_text_button(
                                ui,
                                palette,
                                ButtonKind::Ghost,
                                Some(IconId::Folder),
                                "打开日志目录",
                                vec2(88.0, 24.0),
                            )
                            .clicked()
                            {
                                out.open_logs_dir = true;
                            }
                        });
                    });
                });
        });

    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        out.close_requested = true;
    }

    out
}

fn draw_resources_tab(ui: &mut Ui, palette: &Palette52, state: &mut PaletteFlyoutState) {
    let usage = state.usage;
    let muted = palette.color32(idx::MUTED);
    let text = palette.color32(idx::TEXT);
    let subtitle = |s: &str| RichText::new(s).size(11.5).color(muted);
    ui.horizontal(|ui| {
        ui.label(RichText::new("已加载").size(12.0).strong().color(text));
        ui.label(subtitle(&format!(
            "{} 台设备  ·  主终端 {}  ·  波形缓存 {}  ·  解析器 {}",
            usage.devices, usage.monitors, usage.waves, usage.parsers
        )));
        crate::widgets::help_button(ui, palette, "资源管理", "设置适用于所有设备。独立终端会话、日志、自动应答和定时发送照常运行。");
    });
    ui.add_space(4.0);
    ui.separator();
    let mut choice = |name: &str, labels: &[&str], index: usize, hint: &str| {
        ui.add_space(5.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(name).size(12.5).strong().color(text));
            crate::widgets::help_button(ui, palette, name, hint);
        });
        let mut selected = index;
        let width = ((ui.available_width() - 10.0) / labels.len() as f32).floor();
        segmented_control(ui, palette, name, labels, &mut selected, 28.0, width);

        selected
    };
    let policy = &mut state.resources;
    policy.terminal_continuous = choice(
        "主连接终端",
        &["按需处理", "持续处理"],
        usize::from(policy.terminal_continuous),
        "按需模式在后台暂存最近 64 KiB。开启实时日志或时间戳后持续处理。",
    ) == 1;
    policy.wave_foreground_only = choice(
        "时序图采集",
        &["保留近期数据", "仅在时序页采集"],
        usize::from(policy.wave_foreground_only),
        "收发各保留最近 32 KiB 原始数据，查看时再生成波形。",
    ) == 1;
    policy.field_continuous = choice(
        "字段曲线",
        &["首次查看后采集", "开启解析即采集"],
        usize::from(policy.field_continuous),
        "在调试页打开帧解析后才能采集。采集开始后切页不中断。",
    ) == 1;
    let lifetimes = [
        WaveCacheLifetime::Immediate,
        WaveCacheLifetime::AfterMinute,
        WaveCacheLifetime::Keep,
    ];
    let index = lifetimes.iter().position(|&p| p == policy.wave_cache).unwrap_or(1);
    policy.wave_cache = lifetimes[choice(
        "波形缓存释放",
        &["立即", "60 秒后", "保留"],
        index,
        "离开时序页后，仅释放可重建的边沿和解码结果，保留原始数据和图表设置。",
    )];

}

fn draw_presets_tab(
    ui: &mut Ui,
    palette: &mut Palette52,
    perf: &mut PerformanceProfile,
    state: &mut PaletteFlyoutState,
    out: &mut PaletteFlyoutOutput,
) {
    // 1. 6 Theme Preset Mini-Window Cards (3x2 grid with macOS traffic-light dots + 推荐/新 badges)
    ui.label(
        RichText::new("主题风格")
            .size(11.5)
            .strong()
            .color(palette.color32(idx::MUTED)),
    );
    ui.add_space(5.0);

    let presets = builtin_presets();
    let matched_name = palette.match_preset();
    let card_w = ((ui.available_width() - 14.0) / 3.0).max(96.0);
    for row in 0..2 {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 7.0;
            for col in 0..3 {
                let p = &presets[row * 3 + col];
                let selected = matched_name == Some(p.name);
                if draw_preset_mini_card(ui, palette, p, card_w, selected) {
                    palette.apply_preset(p.name);
                    state.sync_from_palette(palette);
                    out.palette_changed = true;
                }
            }
        });
        ui.add_space(4.0);
    }

    // 2. 8 Accent Color Rings
    ui.add_space(2.0);
    ui.label(
        RichText::new("强调色")
            .size(11.5)
            .strong()
            .color(palette.color32(idx::MUTED)),
    );
    ui.add_space(2.0);
    let cur_accent = palette.get(idx::ACCENT).opaque();
    ui.horizontal(|ui| {
        let step_w = (ui.available_width() / 8.0).max(28.0);
        ui.spacing_mut().item_spacing.x = 0.0;
        for &(name, hex) in ACCENT_SWATCHES {
            let c = ARGBColor::parse_hex(hex).unwrap_or(ARGBColor::rgb(0, 122, 255));
            let is_cur = c == cur_accent;
            let (rect, resp) = ui.allocate_exact_size(vec2(step_w, 30.0), Sense::click());
            let center = rect.center();
            let ring_t = animate_bool_cubic(
                ui.ctx(),
                Id::NULL.with(("palette_accent_ring", hex)),
                is_cur,
                0.18,
                0.14,
            );
            let hov_t = animate_hover(
                ui.ctx(),
                Id::NULL.with(("palette_accent_hov", hex)),
                !is_cur && resp.hovered(),
            );
            if ring_t > 0.01 {
                ui.painter().circle_stroke(
                    center,
                    lerp_f32(10.0, 12.5, ring_t),
                    Stroke::new(lerp_f32(1.0, 2.0, ring_t), scale_alpha(c.to_color32(), ring_t)),
                );
            } else if hov_t > 0.01 {
                ui.painter().circle_stroke(
                    center,
                    lerp_f32(10.5, 12.0, hov_t),
                    Stroke::new(
                        1.2,
                        scale_alpha(palette.color32(idx::CONTROL_BORDER), hov_t),
                    ),
                );
            }
            ui.painter()
                .circle_filled(center, lerp_f32(9.0, 9.4, hov_t.max(ring_t * 0.5)), c.to_color32());
            if resp.on_hover_text(format!("{name} ({hex})")).clicked() {
                palette.apply_accent(c);
                state.sync_from_palette(palette);
                out.palette_changed = true;
            }
        }
    });

    // 3. Global UI Font Size (`12 | 默认 | 14 | 16 | 其他 ∨`, matching 07_palette_presets.png)
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("界面字号")
                .size(11.5)
                .strong()
                .color(palette.color32(idx::MUTED)),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let fs = palette.effective_font_size();
            let readout = if palette.ui_font_size.trim().is_empty() {
                format!("默认 · {:.0} px", fs)
            } else {
                format!("{:.0} px", fs)
            };
            ui.label(
                RichText::new(readout)
                    .size(11.0)
                    .color(palette.color32(idx::MUTED)),
            );
        });
    });
    ui.add_space(2.0);
    let mut fs_sel = FONT_SIZE_PRESETS
        .iter()
        .position(|(_, v)| *v == palette.ui_font_size.trim())
        .unwrap_or(4);
    let fs_labels = ["12", "默认", "14", "16", "其他 ∨"];
    let seg_item_w = ((ui.available_width() - 12.0) / 5.0).max(52.0);
    if segmented_control(
        ui,
        palette,
        "palette_font_seg",
        &fs_labels,
        &mut fs_sel,
        28.0,
        seg_item_w,
    ) {
        if fs_sel < 4 {
            palette.ui_font_size = FONT_SIZE_PRESETS[fs_sel].1.to_owned();
            state.custom_font_size_open = false;
            out.palette_changed = true;
        } else {
            state.custom_font_size_open = !state.custom_font_size_open;
        }
    }
    let font_list = ui.make_persistent_id("custom_font_sizes");
    crate::widgets::Dropdown::inline(ui, font_list, state.custom_font_size_open, |ui| {
        ui.add_space(5.0);
        egui::Frame::new()
            .fill(palette.color32(idx::SUB_CARD))
            .stroke(Stroke::new(1.0, palette.color32(idx::SEPARATOR)))
            .corner_radius(CornerRadius::same(9))
            .inner_margin(Margin::same(6))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                    for &sz in CUSTOM_FONT_SIZES {
                        let s_str = sz.to_string();
                        let active = palette.effective_font_size().round() as u32 == sz;
                        let btn = egui::Button::new(
                            RichText::new(format!("{sz}")).size(11.0).color(if active {
                                palette.color32(idx::ACCENT_FG)
                            } else {
                                palette.color32(idx::TEXT)
                            }),
                        )
                        .fill(if active {
                            palette.color32(idx::ACCENT)
                        } else {
                            palette.color32(idx::FILL)
                        })
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(6))
                        .min_size(vec2(30.0, 22.0));
                        if ui.add(btn).clicked() {
                            palette.ui_font_size = if sz == 13 { String::new() } else { s_str };
                            state.custom_font_size_open = false;
                            out.palette_changed = true;
                        }
                    }
                });
            });
    });

    ui.add_space(4.0);
    // 4. Ultra Mode transition
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("Ultra Mode 切换效果")
                .size(11.5)
                .strong()
                .color(palette.color32(idx::MUTED)),
        );
        if !perf.animations_enabled() {
            ui.weak("动效已暂停");
        }
    });
    ui.add_space(2.0);
    let labels = UltraEffect::ALL.map(UltraEffect::label);
    let mut index = state.ultra_effect as usize;
    let width = ((ui.available_width() - 14.0) / labels.len() as f32).floor();
    if segmented_control(ui, palette, "ultra_effect", &labels, &mut index, 28.0, width) {
        state.ultra_effect = UltraEffect::ALL[index];
    }

    // 5. Performance Mode (`自动 | 标准 | 省电`)
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("性能")
                .size(11.5)
                .strong()
                .color(palette.color32(idx::MUTED)),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new(perf.readout_text())
                    .size(11.0)
                    .color(palette.color32(idx::MUTED)),
            );
        });
    });
    ui.add_space(2.0);
    let mut perf_idx = perf.mode() as usize;
    let p_item_w = ((ui.available_width() - 8.0) / 3.0).max(80.0);
    if segmented_control(
        ui,
        palette,
        "palette_perf_seg",
        &["自动", "标准", "省电"],
        &mut perf_idx,
        28.0,
        p_item_w,
    ) {
        let next = match perf_idx {
            1 => PerformanceMode::Standard,
            2 => PerformanceMode::LowPower,
            _ => PerformanceMode::Auto,
        };
        if perf.set_mode(next) {
            out.perf_changed = true;
            out.palette_changed = true;
        }
    }

    // 6. Session Log Directory (always visible even when left `会话日志` toggle is OFF!)
    if !state.session_log_dir.trim().is_empty() {
        ui.add_space(10.0);
        let section_resp = ui.vertical(|ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("会话日志目录")
                        .size(11.5)
                        .strong()
                        .color(palette.color32(idx::MUTED)),
                );
                if state.session_log_is_default {
                    ui.label(
                        RichText::new("(默认)")
                            .size(10.5)
                            .color(palette.color32(idx::MUTED)),
                    );
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let (txt, bg, fg) = if state.session_log_active {
                        ("已开启", palette.color32(idx::OK_BG), palette.ok_text_color())
                    } else {
                        ("未开启", palette.color32(idx::FILL), palette.color32(idx::MUTED))
                    };
                    pill_badge(ui, txt, bg, fg);
                });
            });
            ui.add_space(4.0);

            let path_full = state.session_log_dir.clone();
            palette
                .subcard_frame()
                .inner_margin(Margin::symmetric(8, 5))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let lbl = ui
                        .add(
                            egui::Label::new(
                                RichText::new(&path_full)
                                    .monospace()
                                    .size(11.0)
                                    .color(palette.color32(idx::TEXT)),
                            )
                            .truncate(),
                        )
                        .on_hover_text(&path_full);
                    if lbl.clicked() {
                        ui.ctx().copy_text(path_full.clone());
                        let now = ui.ctx().input(|i| i.time);
                        state.copied_log_dir_until = Some(now + 1.5);
                    }
                });
            ui.add_space(5.0);

            let now = ui.ctx().input(|i| i.time);
            let copied_recently = state
                .copied_log_dir_until
                .is_some_and(|until| now < until);
            if copied_recently {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(200));
            } else {
                state.copied_log_dir_until = None;
            }

            let btn_w = ((ui.available_width() - 10.0) / 3.0).max(74.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                let open_resp = icon_text_button(
                    ui,
                    palette,
                    ButtonKind::Tinted,
                    Some(IconId::Folder),
                    "打开目录",
                    vec2(btn_w, 26.0),
                )
                .on_hover_text("在资源管理器中打开会话日志存放目录");
                state.last_open_session_log_btn_rect = open_resp.rect;
                if open_resp.clicked() {
                    out.open_session_log_dir = true;
                }
                if icon_text_button(
                    ui,
                    palette,
                    ButtonKind::Subtle,
                    Some(if copied_recently {
                        IconId::Check
                    } else {
                        IconId::Copy
                    }),
                    if copied_recently { "已复制" } else { "复制路径" },
                    vec2(btn_w, 26.0),
                )
                .on_hover_text("复制会话日志完整目录路径到剪贴板")
                .clicked()
                {
                    ui.ctx().copy_text(path_full);
                    state.copied_log_dir_until = Some(now + 1.5);
                }
                let change_resp = icon_text_button(
                    ui,
                    palette,
                    ButtonKind::Subtle,
                    Some(IconId::Edit),
                    "选择目录",
                    vec2(btn_w, 26.0),
                )
                .on_hover_text("更改会话日志默认存放目录（与左侧「会话日志」卡片同步）");
                state.last_change_session_log_btn_rect = change_resp.rect;
                if change_resp.clicked() {
                    out.change_session_log_dir = true;
                }
            });
        });
        state.last_session_log_section_rect = section_resp.response.rect;
    } else {
        state.last_session_log_section_rect = Rect::NOTHING;
        state.last_open_session_log_btn_rect = Rect::NOTHING;
        state.last_change_session_log_btn_rect = Rect::NOTHING;
    }
}

fn draw_preset_mini_card(
    ui: &mut Ui,
    palette: &Palette52,
    preset: &PalettePreset,
    width: f32,
    selected: bool,
) -> bool {
    let h = 76.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(width, h), Sense::click());
    let sel_t = animate_bool_cubic(
        ui.ctx(),
        Id::NULL.with(("palette_preset_sel", preset.name)),
        selected,
        0.16,
        0.14,
    );
    let hov_t = animate_hover(
        ui.ctx(),
        Id::NULL.with(("palette_preset_hov", preset.name)),
        !selected && resp.hovered(),
    );
    let base_border = lerp_color(
        palette.color32(idx::BORDER),
        palette.color32(idx::CONTROL_BORDER),
        hov_t,
    );
    let border_col = lerp_color(base_border, palette.color32(idx::ACCENT), sel_t);
    let card_bg = lerp_color(
        lerp_color(palette.color32(idx::SUB_CARD), palette.color32(idx::FILL), hov_t * 0.5),
        palette.color32(idx::TINT_BG),
        sel_t,
    );
    let border_w = lerp_f32(0.9, 1.6, sel_t);

    let p_bg = preset.colors[idx::MAIN_BG].to_color32();
    let p_bar = preset.colors[idx::BAR_BG].opaque().to_color32();
    let p_panel = preset.colors[idx::PANEL].to_color32();
    let p_accent = preset.colors[idx::ACCENT].to_color32();
    let p_border = preset.colors[idx::BORDER].to_color32();
    let p_muted = preset.colors[idx::MUTED].to_color32();
    let muted_bar = Color32::from_rgba_unmultiplied(p_muted.r(), p_muted.g(), p_muted.b(), 95);

    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(11), card_bg);
    painter.rect_stroke(
        rect,
        CornerRadius::same(11),
        Stroke::new(border_w, border_col),
        egui::StrokeKind::Inside,
    );

    // Mini window preview box (46px high matching PaletteFlyout.xaml.cs!)
    let prev_rect = Rect::from_min_max(
        Pos2::new(rect.left() + 6.0, rect.top() + 6.0),
        Pos2::new(rect.right() - 6.0, rect.top() + 51.0),
    );
    painter.rect_filled(prev_rect, CornerRadius::same(7), p_bg);
    painter.rect_stroke(
        prev_rect,
        CornerRadius::same(7),
        Stroke::new(0.75, p_border),
        egui::StrokeKind::Inside,
    );

    // Mini 11px titlebar strip with macOS red / yellow / green dots
    let bar_r = Rect::from_min_max(
        Pos2::new(prev_rect.left() + 0.5, prev_rect.top() + 0.5),
        Pos2::new(prev_rect.right() - 0.5, prev_rect.top() + 11.0),
    );
    painter.rect_filled(
        bar_r,
        CornerRadius {
            nw: 6,
            ne: 6,
            sw: 0,
            se: 0,
        },
        p_bar,
    );
    let dot_y = bar_r.center().y;
    painter.circle_filled(
        Pos2::new(bar_r.left() + 6.0, dot_y),
        1.8,
        Color32::from_rgb(255, 95, 86),
    );
    painter.circle_filled(
        Pos2::new(bar_r.left() + 11.5, dot_y),
        1.8,
        Color32::from_rgb(255, 189, 46),
    );
    painter.circle_filled(
        Pos2::new(bar_r.left() + 17.0, dot_y),
        1.8,
        Color32::from_rgb(39, 201, 63),
    );

    // Mini sidebar card + main card
    let side_r = Rect::from_min_max(
        Pos2::new(prev_rect.left() + 4.0, bar_r.bottom() + 4.0),
        Pos2::new(prev_rect.left() + 28.0, prev_rect.bottom() - 4.0),
    );
    painter.rect_filled(side_r, CornerRadius::same(3), p_panel);
    painter.rect_filled(
        Rect::from_min_size(Pos2::new(side_r.left() + 3.0, side_r.top() + 4.0), vec2(15.0, 3.0)),
        CornerRadius::same(1),
        p_accent,
    );
    painter.rect_filled(
        Rect::from_min_size(Pos2::new(side_r.left() + 3.0, side_r.top() + 10.0), vec2(12.0, 2.5)),
        CornerRadius::same(1),
        muted_bar,
    );
    painter.rect_filled(
        Rect::from_min_size(Pos2::new(side_r.left() + 3.0, side_r.top() + 15.0), vec2(14.0, 2.5)),
        CornerRadius::same(1),
        muted_bar,
    );

    let body_r = Rect::from_min_max(
        Pos2::new(side_r.right() + 3.5, bar_r.bottom() + 4.0),
        Pos2::new(prev_rect.right() - 4.0, prev_rect.bottom() - 4.0),
    );
    painter.rect_filled(body_r, CornerRadius::same(3), p_panel);
    painter.rect_filled(
        Rect::from_min_size(
            Pos2::new(body_r.left() + 4.0, body_r.top() + 4.0),
            vec2((body_r.width() * 0.45).max(16.0), 3.0),
        ),
        CornerRadius::same(1),
        p_accent,
    );
    painter.rect_filled(
        Rect::from_min_size(
            Pos2::new(body_r.left() + 4.0, body_r.top() + 10.0),
            vec2((body_r.width() - 12.0).max(16.0), 2.5),
        ),
        CornerRadius::same(1),
        muted_bar,
    );
    painter.rect_filled(
        Rect::from_min_size(
            Pos2::new(body_r.left() + 4.0, body_r.top() + 15.0),
            vec2((body_r.width() - 20.0).max(14.0), 2.5),
        ),
        CornerRadius::same(1),
        muted_bar,
    );

    // Preset name + optional badge (`推荐` / `新`) centered in bottom footer
    let badge = match preset.name {
        "iOS 浅色" => Some("推荐"),
        "iOS 深色" => Some("新"),
        _ => None,
    };
    let name_font = FontId::new(11.5, FontFamily::Proportional);
    let badge_font = FontId::new(9.5, FontFamily::Proportional);
    let name_col = palette.color32(idx::TEXT);
    let name_w = ui.fonts_mut(|f| {
        f.layout_no_wrap(preset.name.to_owned(), name_font.clone(), name_col)
            .size()
            .x
    });
    let footer_y = rect.bottom() - 12.5;
    if let Some(b_txt) = badge {
        let bw = ui.fonts_mut(|f| {
            f.layout_no_wrap(b_txt.to_owned(), badge_font.clone(), name_col)
                .size()
                .x
        }) + 8.0;
        let total_w = name_w + 4.0 + bw;
        let start_x = rect.center().x - total_w * 0.5;
        painter.text(
            Pos2::new(start_x, footer_y),
            Align2::LEFT_CENTER,
            preset.name,
            name_font,
            name_col,
        );
        let br = Rect::from_center_size(Pos2::new(start_x + name_w + 4.0 + bw * 0.5, footer_y), vec2(bw, 14.0));
        painter.rect_filled(br, CornerRadius::same(4), palette.color32(idx::TINT_BG));
        painter.text(
            br.center(),
            Align2::CENTER_CENTER,
            b_txt,
            badge_font,
            palette.color32(idx::TINT_TEXT),
        );
    } else {
        painter.text(
            Pos2::new(rect.center().x, footer_y),
            Align2::CENTER_CENTER,
            preset.name,
            name_font,
            name_col,
        );
    }

    resp.clicked()
}

fn draw_custom_52_tab(
    ui: &mut Ui,
    palette: &mut Palette52,
    state: &mut PaletteFlyoutState,
    out: &mut PaletteFlyoutOutput,
) {
    // 1. 6-category segmented selector
    let cat_labels: [&str; 6] = ["视图", "控件", "文字", "高亮", "数据", "终端"];
    let cat_item_w = ((ui.available_width() - 14.0) / 6.0).max(46.0);
    let prev_cat = state.category_idx;
    if segmented_control(
        ui,
        palette,
        "palette_cat_seg",
        &cat_labels,
        &mut state.category_idx,
        26.0,
        cat_item_w,
    ) && prev_cat != state.category_idx
    {
        let cat = PALETTE_CATEGORIES[state.category_idx];
        if let Some(first) = TOKEN_SPECS.iter().find(|t| t.category == cat) {
            state.select_token(first.index, palette);
        }
    }

    ui.add_space(7.0);

    // 2. Scrollable 2-column token chips with circular color dots (matching 08_palette_custom52.png!)
    let active_cat = PALETTE_CATEGORIES[state.category_idx];
    let items: Vec<_> = TOKEN_SPECS
        .iter()
        .filter(|t| t.category == active_cat)
        .collect();
    let chip_w = ((ui.available_width() - 10.0) * 0.5).max(120.0);

    ScrollArea::vertical()
        .id_salt("palette_token_chips_scroll")
        .max_height(136.0)
        .show(ui, |ui| {
            for pair in items.chunks(2) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    for spec in pair {
                        let sel = state.selected_token_idx == spec.index;
                        let col = palette.get(spec.index);
                        let (rect, resp) =
                            ui.allocate_exact_size(vec2(chip_w, 29.0), Sense::click());
                        let bg = if sel {
                            palette.color32(idx::TINT_BG)
                        } else if resp.hovered() {
                            palette.color32(idx::FILL)
                        } else {
                            palette.color32(idx::SUB_CARD)
                        };
                        let border = if sel {
                            palette.color32(idx::ACCENT)
                        } else {
                            palette.color32(idx::SEPARATOR)
                        };
                        ui.painter().rect_filled(rect, CornerRadius::same(9), bg);
                        ui.painter().rect_stroke(
                            rect,
                            CornerRadius::same(9),
                            Stroke::new(if sel { 1.35 } else { 0.85 }, border),
                            egui::StrokeKind::Inside,
                        );
                        // Circular swatch dot
                        let dot_c = Pos2::new(rect.left() + 14.0, rect.center().y);
                        ui.painter()
                            .circle_filled(dot_c, 6.2, Color32::from_gray(225));
                        ui.painter().circle_filled(dot_c, 6.2, col.to_color32());
                        ui.painter().circle_stroke(
                            dot_c,
                            6.2,
                            Stroke::new(0.8, Color32::from_rgba_unmultiplied(128, 128, 128, 80)),
                        );
                        ui.painter().text(
                            Pos2::new(dot_c.x + 12.0, rect.center().y),
                            Align2::LEFT_CENTER,
                            spec.label,
                            FontId::new(12.0, FontFamily::Proportional),
                            if sel {
                                palette.color32(idx::TINT_TEXT)
                            } else {
                                palette.color32(idx::TEXT)
                            },
                        );
                        if resp
                            .on_hover_text(format!("{}\n{}", spec.label, spec.tooltip))
                            .clicked()
                        {
                            state.select_token(spec.index, palette);
                        }
                    }
                });
                ui.add_space(5.0);
            }
        });

    ui.add_space(6.0);

    // 3. Active token header (circular preview dot + bold label + ghost 单项默认)
    let spec = &TOKEN_SPECS[state.selected_token_idx];
    let cur = palette.get(state.selected_token_idx);
    ui.horizontal(|ui| {
        let (dot_r, _) = ui.allocate_exact_size(vec2(15.0, 15.0), Sense::hover());
        ui.painter()
            .circle_filled(dot_r.center(), 7.0, Color32::from_gray(225));
        ui.painter()
            .circle_filled(dot_r.center(), 7.0, cur.to_color32());
        ui.painter().circle_stroke(
            dot_r.center(),
            7.0,
            Stroke::new(0.8, Color32::from_rgba_unmultiplied(128, 128, 128, 85)),
        );
        ui.label(
            RichText::new(spec.label)
                .size(12.5)
                .strong()
                .color(palette.color32(idx::TEXT)),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if icon_text_button(
                ui,
                palette,
                ButtonKind::Ghost,
                None,
                "单项默认",
                vec2(58.0, 22.0),
            )
            .clicked()
            {
                state.reset_selected_token(palette);
                out.palette_changed = true;
            }
        });
    });

    ui.add_space(5.0);

    // 4. 8 Quick Swatches (preserve current Alpha!)
    ui.horizontal(|ui| {
        let step_w = (ui.available_width() / 8.0).max(28.0);
        ui.spacing_mut().item_spacing.x = 0.0;
        for &(name, hex) in QUICK_SWATCHES {
            let c = ARGBColor::parse_hex(hex).unwrap_or(ARGBColor::rgb(0, 122, 255));
            let (rect, resp) = ui.allocate_exact_size(vec2(step_w, 24.0), Sense::click());
            if resp.hovered() {
                ui.painter().circle_stroke(
                    rect.center(),
                    10.5,
                    Stroke::new(1.3, palette.color32(idx::ACCENT)),
                );
            }
            ui.painter().circle_filled(rect.center(), 8.5, c.to_color32());
            ui.painter().circle_stroke(
                rect.center(),
                8.5,
                Stroke::new(0.7, Color32::from_rgba_unmultiplied(128, 128, 128, 70)),
            );
            if resp
                .on_hover_text(format!("{name} ({hex}) · 保留当前透明度"))
                .clicked()
                && state.apply_quick_swatch(hex, palette)
            {
                out.palette_changed = true;
            }
        }
    });

    ui.add_space(7.0);

    // 5. 2D HSV Saturation-Value Square
    let sv_size = vec2(ui.available_width().max(200.0), 114.0);
    let (sv_rect, sv_resp) = ui.allocate_exact_size(sv_size, Sense::click_and_drag());
    paint_sv_square(
        ui.painter(),
        sv_rect,
        state.hsv_h,
        state.hsv_s,
        state.hsv_v,
        palette.color32(idx::CONTROL_BORDER),
    );
    if (sv_resp.clicked() || sv_resp.dragged())
        && let Some(pos) = sv_resp.interact_pointer_pos()
    {
        let s = f64::from(((pos.x - sv_rect.left()) / sv_rect.width().max(1.0)).clamp(0.0, 1.0));
        let v =
            f64::from((1.0 - (pos.y - sv_rect.top()) / sv_rect.height().max(1.0)).clamp(0.0, 1.0));
        state.apply_sv_drag(s, v, palette);
        out.palette_changed = true;
    }

    ui.add_space(7.0);

    // 6. Rainbow Hue Bar
    let hue_size = vec2(ui.available_width().max(200.0), 16.0);
    let (hue_rect, hue_resp) = ui.allocate_exact_size(hue_size, Sense::click_and_drag());
    paint_hue_bar(ui.painter(), hue_rect, state.hsv_h);
    if (hue_resp.clicked() || hue_resp.dragged())
        && let Some(pos) = hue_resp.interact_pointer_pos()
    {
        let frac = ((pos.x - hue_rect.left()) / hue_rect.width().max(1.0)).clamp(0.0, 1.0);
        state.apply_hue_drag(f64::from(frac) * 359.9, palette);
        out.palette_changed = true;
    }

    ui.add_space(6.0);

    // 7. Checkerboard Alpha Slider + % Readout
    ui.horizontal(|ui| {
        let bar_w = (ui.available_width() - 44.0).max(160.0);
        let (a_rect, a_resp) = ui.allocate_exact_size(vec2(bar_w, 16.0), Sense::click_and_drag());
        paint_alpha_bar(
            ui.painter(),
            a_rect,
            cur.opaque(),
            state.alpha,
            palette.color32(idx::CONTROL_BORDER),
        );
        if (a_resp.clicked() || a_resp.dragged())
            && let Some(pos) = a_resp.interact_pointer_pos()
        {
            let frac = ((pos.x - a_rect.left()) / a_rect.width().max(1.0)).clamp(0.0, 1.0);
            let alpha = (frac * 255.0).round().clamp(0.0, 255.0) as u8;
            state.apply_alpha_drag(alpha, palette);
            out.palette_changed = true;
        }
        ui.label(
            RichText::new(state.alpha_percent_text())
                .monospace()
                .size(11.0)
                .color(palette.color32(idx::MUTED)),
        );
    });

    ui.add_space(7.0);

    // 8. HEX (#RRGGBB / #AARRGGBB) + R / G / B centered inputs with centered sublabels
    let total_w = ui.available_width();
    let hex_w = (total_w * 0.37).max(112.0);
    let rgb_w = ((total_w - hex_w - 18.0) / 3.0).max(52.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.vertical(|ui| {
            ui.set_width(hex_w);
            let ed = ui.add(
                input::centered_value(ui, &mut state.hex_buf)
                    .desired_width(hex_w)
                    .char_limit(9),
            );
            if ed.changed() {
                let raw = state.hex_buf.clone();
                if state.apply_hex_input(&raw, palette) {
                    out.palette_changed = true;
                }
            }
            ui.centered_and_justified(|ui| {
                ui.label(
                    RichText::new("HEX")
                        .size(10.0)
                        .color(palette.color32(idx::MUTED)),
                );
            });
        });

        let mut rgb_changed = false;
        for (label, buf) in [
            ("R", &mut state.r_buf),
            ("G", &mut state.g_buf),
            ("B", &mut state.b_buf),
        ] {
            ui.vertical(|ui| {
                ui.set_width(rgb_w);
                let ed = ui.add(
                    input::centered_value(ui, buf)
                        .desired_width(rgb_w)
                        .char_limit(3),
                );
                if ed.changed() {
                    rgb_changed = true;
                }
                ui.centered_and_justified(|ui| {
                    ui.label(
                        RichText::new(label)
                            .size(10.0)
                            .color(palette.color32(idx::MUTED)),
                    );
                });
            });
        }
        if rgb_changed
            && let (Ok(r), Ok(g), Ok(b)) = (
                state.r_buf.trim().parse::<u8>(),
                state.g_buf.trim().parse::<u8>(),
                state.b_buf.trim().parse::<u8>(),
            )
        {
            state.apply_rgb_inputs(r, g, b, palette);
            out.palette_changed = true;
        }
    });
}

fn paint_sv_square(
    painter: &egui::Painter,
    rect: Rect,
    hue: f64,
    sat: f64,
    val: f64,
    border: Color32,
) {
    let cols = 20usize;
    let rows = 14usize;
    let mut mesh = Mesh::default();
    for r in 0..=rows {
        let v = 1.0 - (r as f64 / rows as f64);
        let y = egui::lerp(rect.top()..=rect.bottom(), r as f32 / rows as f32);
        for c in 0..=cols {
            let s = c as f64 / cols as f64;
            let x = egui::lerp(rect.left()..=rect.right(), c as f32 / cols as f32);
            let col = hsv_to_argb(hue, s, v, 255).to_color32();
            mesh.colored_vertex(Pos2::new(x, y), col);
        }
    }
    let stride = (cols + 1) as u32;
    for r in 0..rows as u32 {
        for c in 0..cols as u32 {
            let i0 = r * stride + c;
            let i1 = i0 + 1;
            let i2 = (r + 1) * stride + c;
            let i3 = i2 + 1;
            mesh.add_triangle(i0, i1, i3);
            mesh.add_triangle(i0, i3, i2);
        }
    }
    painter.add(Shape::mesh(mesh));
    painter.rect_stroke(
        rect,
        CornerRadius::same(8),
        Stroke::new(0.9, border),
        egui::StrokeKind::Inside,
    );

    let tx = egui::lerp(rect.left()..=rect.right(), sat as f32);
    let ty = egui::lerp(rect.top()..=rect.bottom(), (1.0 - val) as f32);
    let thumb_col = hsv_to_argb(hue, sat, val, 255).to_color32();
    painter.circle_filled(Pos2::new(tx, ty), 6.8, thumb_col);
    painter.circle_stroke(Pos2::new(tx, ty), 6.8, Stroke::new(2.2, Color32::WHITE));
    painter.circle_stroke(
        Pos2::new(tx, ty),
        8.2,
        Stroke::new(1.0, Color32::from_black_alpha(105)),
    );
}

fn paint_hue_bar(painter: &egui::Painter, rect: Rect, hue: f64) {
    let steps = 36usize;
    let mut mesh = Mesh::default();
    for i in 0..=steps {
        let frac = i as f32 / steps as f32;
        let x = egui::lerp(rect.left()..=rect.right(), frac);
        let col = hsv_to_argb(f64::from(frac) * 360.0, 1.0, 1.0, 255).to_color32();
        mesh.colored_vertex(Pos2::new(x, rect.top() + 2.0), col);
        mesh.colored_vertex(Pos2::new(x, rect.bottom() - 2.0), col);
    }
    for i in 0..steps as u32 {
        let a = i * 2;
        mesh.add_triangle(a, a + 1, a + 3);
        mesh.add_triangle(a, a + 3, a + 2);
    }
    painter.add(Shape::mesh(mesh));
    let tx = egui::lerp(
        rect.left()..=rect.right(),
        (hue.rem_euclid(360.0) / 360.0) as f32,
    );
    let thumb_col = hsv_to_argb(hue, 1.0, 1.0, 255).to_color32();
    painter.circle_filled(Pos2::new(tx, rect.center().y), 6.8, thumb_col);
    painter.circle_stroke(
        Pos2::new(tx, rect.center().y),
        6.8,
        Stroke::new(2.2, Color32::WHITE),
    );
    painter.circle_stroke(
        Pos2::new(tx, rect.center().y),
        8.2,
        Stroke::new(1.0, Color32::from_black_alpha(105)),
    );
}

fn paint_alpha_bar(
    painter: &egui::Painter,
    rect: Rect,
    opaque_rgb: ARGBColor,
    alpha: u8,
    border: Color32,
) {
    let bar = Rect::from_min_max(
        Pos2::new(rect.left(), rect.top() + 2.0),
        Pos2::new(rect.right(), rect.bottom() - 2.0),
    );
    paint_checkerboard(painter, bar, 4.0);
    let mut mesh = Mesh::default();
    let left_col = Color32::from_rgba_unmultiplied(opaque_rgb.r, opaque_rgb.g, opaque_rgb.b, 0);
    let right_col = Color32::from_rgba_unmultiplied(opaque_rgb.r, opaque_rgb.g, opaque_rgb.b, 255);
    mesh.colored_vertex(bar.left_top(), left_col);
    mesh.colored_vertex(bar.left_bottom(), left_col);
    mesh.colored_vertex(bar.right_top(), right_col);
    mesh.colored_vertex(bar.right_bottom(), right_col);
    mesh.add_triangle(0, 1, 3);
    mesh.add_triangle(0, 3, 2);
    painter.add(Shape::mesh(mesh));
    painter.rect_stroke(
        bar,
        CornerRadius::same(6),
        Stroke::new(0.8, border),
        egui::StrokeKind::Inside,
    );

    let tx = egui::lerp(bar.left()..=bar.right(), f32::from(alpha) / 255.0);
    let cur = ARGBColor::argb(alpha, opaque_rgb.r, opaque_rgb.g, opaque_rgb.b).to_color32();
    painter.circle_filled(Pos2::new(tx, bar.center().y), 6.8, cur);
    painter.circle_stroke(
        Pos2::new(tx, bar.center().y),
        6.8,
        Stroke::new(2.2, Color32::WHITE),
    );
    painter.circle_stroke(
        Pos2::new(tx, bar.center().y),
        8.2,
        Stroke::new(1.0, Color32::from_black_alpha(105)),
    );
}
