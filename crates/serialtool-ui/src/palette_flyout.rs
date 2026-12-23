//! Complete 6-preset × 8-accent × 6-category × 52-token real-time `PaletteFlyout`
//! matching SerialTool v1.8.5 `PaletteFlyout.xaml/.cs` and Section 5.5.
//!
//! Features:
//! - Fixed 13pt internal typography so changing global app font size (9..24pt) never breaks layout.
//! - Tab 1 ("外观预设"): 6 mini-window theme preview cards, 8 accent color rings, global UI font family
//!   & font size controls (9..24pt), and 3-tier Performance Mode (`自动 / 标准 / 省电`) with live
//!   hardware detection readout.
//! - Tab 2 ("精细调色"): 6 category tabs (7/14/8/8/10/5 = 52 tokens), scrollable 2-column token grid,
//!   single-token reset, 8 quick swatches preserving current Alpha, 2D HSV SV square, Rainbow Hue bar
//!   (with low-saturation chromatic lift), Checkerboard Alpha slider + % readout, `#RRGGBB`/`#AARRGGBB`
//!   HEX box and R/G/B inputs preserving current Alpha.

use egui::{
    Align, Align2, Color32, CornerRadius, FontFamily, FontId, Id, Layout, Margin, Mesh, Order,
    Pos2, Rect, RichText, ScrollArea, Sense, Shape, Stroke, Ui, vec2,
};

use crate::palette::{
    ACCENT_SWATCHES, ARGBColor, PALETTE_CATEGORIES, Palette52, PalettePreset, QUICK_SWATCHES,
    TOKEN_SPECS, builtin_presets, ensure_chromatic_for_hue_pick, hsv_to_argb, idx, rgb_to_hsv,
};
use crate::performance::{PerformanceMode, PerformanceProfile};
use crate::widgets::{
    VectorIcon, icon_button, paint_checkerboard, pill_badge, segmented_control,
};

/// Font size quick presets matching v1.8.5 `FontSeg` (`11 / 13 / 15 / 17` + custom 9..24).
const FONT_SIZE_PRESETS: &[(&str, &str)] = &[
    ("小 11", "11"),
    ("默认 13", ""),
    ("大 15", "15"),
    ("特大 17", "17"),
];

const CUSTOM_FONT_SIZES: &[u32] = &[
    9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24,
];

/// Persistent UI state for `PaletteFlyout`.
#[derive(Debug, Clone)]
pub struct PaletteFlyoutState {
    pub main_tab: usize, // 0 = 外观预设, 1 = 精细调色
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
    last_synced_token: usize,
    last_synced_argb: Option<ARGBColor>,
}

impl Default for PaletteFlyoutState {
    fn default() -> Self {
        let mut s = Self {
            main_tab: 0,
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
        // Preserve hue when color is neutral/black if staying on the same token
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

    /// Apply a quick swatch (`#RRGGBB`) while preserving the current token's Alpha channel.
    pub fn apply_quick_swatch(&mut self, rgb_hex: &str, palette: &mut Palette52) -> bool {
        let Some(rgb) = ARGBColor::parse_hex(rgb_hex) else {
            return false;
        };
        let next = ARGBColor::argb(self.alpha, rgb.r, rgb.g, rgb.b);
        self.commit_color(next, palette);
        true
    }

    /// Apply R/G/B edits while preserving the current token's Alpha channel.
    pub fn apply_rgb_inputs(&mut self, r: u8, g: u8, b: u8, palette: &mut Palette52) {
        let next = ARGBColor::argb(self.alpha, r, g, b);
        self.commit_color(next, palette);
    }

    /// Apply a `#RRGGBB` (opaque) or `#AARRGGBB` (explicit alpha) string to the selected token.
    pub fn apply_hex_input(&mut self, raw: &str, palette: &mut Palette52) -> bool {
        let Some(c) = ARGBColor::parse_hex(raw) else {
            return false;
        };
        self.commit_color(c, palette);
        true
    }

    /// Drag hue slider to `hue_deg` (`0..360`), automatically lifting S/V on near-gray/black colors.
    pub fn apply_hue_drag(&mut self, hue_deg: f64, palette: &mut Palette52) {
        self.hsv_h = hue_deg.rem_euclid(360.0);
        ensure_chromatic_for_hue_pick(&mut self.hsv_s, &mut self.hsv_v);
        let next = hsv_to_argb(self.hsv_h, self.hsv_s, self.hsv_v, self.alpha);
        self.commit_color(next, palette);
    }

    /// Drag saturation/value square.
    pub fn apply_sv_drag(&mut self, s: f64, v: f64, palette: &mut Palette52) {
        self.hsv_s = s.clamp(0.0, 1.0);
        self.hsv_v = v.clamp(0.0, 1.0);
        let next = hsv_to_argb(self.hsv_h, self.hsv_s, self.hsv_v, self.alpha);
        self.commit_color(next, palette);
    }

    /// Drag alpha slider (`0..=255`).
    pub fn apply_alpha_drag(&mut self, alpha: u8, palette: &mut Palette52) {
        self.alpha = alpha;
        let cur = palette.get(self.selected_token_idx);
        let next = ARGBColor::argb(alpha, cur.r, cur.g, cur.b);
        self.commit_color(next, palette);
    }

    /// Reset currently selected token to its base preset default.
    pub fn reset_selected_token(&mut self, palette: &mut Palette52) {
        palette.reset_token(self.selected_token_idx);
        self.sync_from_palette(palette);
    }

    #[must_use]
    pub fn alpha_percent_text(&self) -> String {
        format!("{}%", ((f64::from(self.alpha) / 255.0) * 100.0).round() as u32)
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
    pub close_requested: bool,
}

/// Draw the anchored `PaletteFlyout` popup near the top-right title bar.
pub fn draw_palette_flyout(
    ctx: &egui::Context,
    palette: &mut Palette52,
    perf: &mut PerformanceProfile,
    state: &mut PaletteFlyoutState,
) -> PaletteFlyoutOutput {
    let mut out = PaletteFlyoutOutput::default();
    let cur_argb = palette.get(state.selected_token_idx);
    if state.last_synced_token != state.selected_token_idx || state.last_synced_argb != Some(cur_argb)
    {
        state.sync_from_palette(palette);
    }

    let screen = ctx.content_rect();
    let flyout_w = 412.0_f32.min((screen.width() - 24.0).max(320.0));
    let anchor_x = (screen.right() - flyout_w - 14.0).max(12.0);
    let anchor_y = 46.0;

    egui::Area::new(Id::NULL.with("palette_flyout_area"))
        .order(Order::Foreground)
        .fade_in(false)
        .fixed_pos(Pos2::new(anchor_x, anchor_y))
        .show(ctx, |ui| {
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
                    let max_h = (screen.height() - 78.0).max(360.0);
                    ui.set_max_height(max_h);

                    // Top header
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("外观与实时配色")
                                .size(13.5)
                                .strong()
                                .color(palette.color32(idx::TEXT)),
                        );
                        let badge_label = palette.match_preset().unwrap_or("自定义");
                        pill_badge(
                            ui,
                            badge_label,
                            palette.color32(idx::FILL),
                            palette.color32(idx::MUTED),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if icon_button(ui, palette, VectorIcon::Close, "关闭", false, false)
                                .clicked()
                            {
                                out.close_requested = true;
                            }
                        });
                    });

                    ui.add_space(6.0);

                    // Main tab switcher: 外观预设 | 精细调色
                    let tab_w = ((ui.available_width() - 10.0) * 0.5).max(120.0);
                    segmented_control(
                        ui,
                        palette,
                        "palette_main_tab",
                        &["外观预设", "精细调色"],
                        &mut state.main_tab,
                        28.0,
                        tab_w,
                    );
                    ui.add_space(10.0);

                    ScrollArea::vertical()
                        .max_height((max_h - 122.0).max(200.0))
                        .show(ui, |ui| {
                            if state.main_tab == 0 {
                                draw_presets_tab(ui, palette, perf, state, &mut out);
                            } else {
                                draw_custom_52_tab(ui, palette, state, &mut out);
                            }
                        });

                    // Footer divider + actions
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("所有更改实时生效")
                                .size(11.0)
                                .color(palette.color32(idx::MUTED)),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("恢复默认")
                                            .size(11.5)
                                            .color(palette.color32(idx::MUTED)),
                                    )
                                    .fill(Color32::TRANSPARENT)
                                    .stroke(Stroke::NONE),
                                )
                                .clicked()
                            {
                                palette.reset_current_theme();
                                palette.ui_font_size.clear();
                                palette.ui_font_family.clear();
                                state.sync_from_palette(palette);
                                out.palette_changed = true;
                                out.font_family_changed = true;
                            }
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("打开日志目录")
                                            .size(11.5)
                                            .color(palette.color32(idx::MUTED)),
                                    )
                                    .fill(Color32::TRANSPARENT)
                                    .stroke(Stroke::NONE),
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

fn draw_presets_tab(
    ui: &mut Ui,
    palette: &mut Palette52,
    perf: &mut PerformanceProfile,
    state: &mut PaletteFlyoutState,
    out: &mut PaletteFlyoutOutput,
) {
    // 1. 6 Theme Preset Mini-Window Cards (3x2 grid)
    ui.label(
        RichText::new("主题风格")
            .size(11.5)
            .strong()
            .color(palette.color32(idx::MUTED)),
    );
    ui.add_space(4.0);

    let presets = builtin_presets();
    let matched_name = palette.match_preset();
    let card_w = ((ui.available_width() - 12.0) / 3.0).max(96.0);
    for row in 0..2 {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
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
        ui.add_space(6.0);
    }

    // 2. 8 Accent Color Rings
    ui.add_space(4.0);
    ui.label(
        RichText::new("强调色")
            .size(11.5)
            .strong()
            .color(palette.color32(idx::MUTED)),
    );
    ui.add_space(4.0);
    let cur_accent = palette.get(idx::ACCENT).opaque();
    ui.horizontal(|ui| {
        let step_w = (ui.available_width() / 8.0).max(28.0);
        ui.spacing_mut().item_spacing.x = 0.0;
        for &(name, hex) in ACCENT_SWATCHES {
            let c = ARGBColor::parse_hex(hex).unwrap_or(ARGBColor::rgb(0, 122, 255));
            let is_cur = c == cur_accent;
            let (rect, resp) = ui.allocate_exact_size(vec2(step_w, 28.0), Sense::click());
            let center = rect.center();
            if is_cur {
                ui.painter()
                    .circle_stroke(center, 11.5, Stroke::new(2.0, c.to_color32()));
            } else if resp.hovered() {
                ui.painter().circle_stroke(
                    center,
                    11.0,
                    Stroke::new(1.2, palette.color32(idx::CONTROL_BORDER)),
                );
            }
            ui.painter().circle_filled(center, 8.5, c.to_color32());
            if resp.on_hover_text(format!("{name} ({hex})")).clicked() {
                palette.apply_accent(c);
                state.sync_from_palette(palette);
                out.palette_changed = true;
            }
        }
    });

    // 3. Global UI Font Size (Presets + 9..24pt selector) & Font Family
    ui.add_space(8.0);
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
    ui.add_space(4.0);
    let mut fs_sel = FONT_SIZE_PRESETS
        .iter()
        .position(|(_, v)| *v == palette.ui_font_size.trim())
        .unwrap_or(4);
    let fs_labels = ["小 11", "默认 13", "大 15", "特大 17", "其他 v"];
    let seg_item_w = ((ui.available_width() - 16.0) / 5.0).max(52.0);
    if segmented_control(
        ui,
        palette,
        "palette_font_seg",
        &fs_labels,
        &mut fs_sel,
        26.0,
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
    if state.custom_font_size_open {
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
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
                    out.palette_changed = true;
                }
            }
        });
    }

    // Optional UI Font Family
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("界面字体")
                .size(11.5)
                .strong()
                .color(palette.color32(idx::MUTED)),
        );
        let prev = palette.ui_font_family.clone();
        let ed = ui.add(
            egui::TextEdit::singleline(&mut palette.ui_font_family)
                .hint_text("默认（跟随系统：微软雅黑 / Segoe UI）")
                .desired_width(ui.available_width() - 48.0),
        );
        if ed.lost_focus() && palette.ui_font_family != prev {
            out.font_family_changed = true;
            out.palette_changed = true;
        }
        if !palette.ui_font_family.is_empty() && ui.small_button("默认").clicked() {
            palette.ui_font_family.clear();
            out.font_family_changed = true;
            out.palette_changed = true;
        }
    });

    // 4. Performance Mode (自动 / 标准 / 省电)
    ui.add_space(10.0);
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
    ui.add_space(4.0);
    let mut perf_idx = perf.mode() as usize;
    let p_item_w = ((ui.available_width() - 12.0) / 3.0).max(80.0);
    if segmented_control(
        ui,
        palette,
        "palette_perf_seg",
        &["自动", "标准", "省电"],
        &mut perf_idx,
        26.0,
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
}

fn draw_preset_mini_card(
    ui: &mut Ui,
    palette: &Palette52,
    preset: &PalettePreset,
    width: f32,
    selected: bool,
) -> bool {
    let h = 68.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(width, h), Sense::click());
    let border_col = if selected {
        palette.color32(idx::ACCENT)
    } else if resp.hovered() {
        palette.color32(idx::CONTROL_BORDER)
    } else {
        palette.color32(idx::BORDER)
    };
    let p_bg = preset.colors[idx::MAIN_BG].to_color32();
    let p_bar = preset.colors[idx::BAR_BG].opaque().to_color32();
    let p_panel = preset.colors[idx::PANEL].to_color32();
    let p_accent = preset.colors[idx::ACCENT].to_color32();
    let p_text = preset.colors[idx::TEXT].to_color32();

    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(10), palette.color32(idx::SUB_CARD));
    painter.rect_stroke(
        rect,
        CornerRadius::same(10),
        Stroke::new(if selected { 1.8 } else { 1.0 }, border_col),
        egui::StrokeKind::Inside,
    );

    // Mini window preview box
    let prev_rect = Rect::from_min_max(
        Pos2::new(rect.left() + 5.0, rect.top() + 5.0),
        Pos2::new(rect.right() - 5.0, rect.bottom() - 23.0),
    );
    painter.rect_filled(prev_rect, CornerRadius::same(6), p_bg);
    // Mini titlebar
    let bar_r = Rect::from_min_max(
        prev_rect.min,
        Pos2::new(prev_rect.right(), prev_rect.top() + 9.0),
    );
    painter.rect_filled(bar_r, CornerRadius::same(4), p_bar);
    // Mini sidebar + main panel
    let side_r = Rect::from_min_max(
        Pos2::new(prev_rect.left() + 3.0, bar_r.bottom() + 3.0),
        Pos2::new(prev_rect.left() + prev_rect.width() * 0.32, prev_rect.bottom() - 3.0),
    );
    painter.rect_filled(side_r, CornerRadius::same(3), p_panel);
    let body_r = Rect::from_min_max(
        Pos2::new(side_r.right() + 3.0, bar_r.bottom() + 3.0),
        Pos2::new(prev_rect.right() - 3.0, prev_rect.bottom() - 3.0),
    );
    painter.rect_filled(body_r, CornerRadius::same(3), p_panel);
    // Mini accent pill & text line
    let pill_r = Rect::from_min_size(
        Pos2::new(body_r.left() + 4.0, body_r.top() + 4.0),
        vec2((body_r.width() * 0.45).max(12.0), 5.0),
    );
    painter.rect_filled(pill_r, CornerRadius::same(2), p_accent);
    let line_r = Rect::from_min_size(
        Pos2::new(body_r.left() + 4.0, pill_r.bottom() + 4.0),
        vec2((body_r.width() * 0.72).max(16.0), 3.0),
    );
    painter.rect_filled(
        line_r,
        CornerRadius::same(1),
        Color32::from_rgba_unmultiplied(p_text.r(), p_text.g(), p_text.b(), 120),
    );

    // Preset name footer
    painter.text(
        Pos2::new(rect.center().x, rect.bottom() - 11.5),
        Align2::CENTER_CENTER,
        preset.name,
        FontId::new(11.5, FontFamily::Proportional),
        if selected {
            palette.color32(idx::TINT_TEXT)
        } else {
            palette.color32(idx::TEXT)
        },
    );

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
    let cat_item_w = ((ui.available_width() - 18.0) / 6.0).max(46.0);
    let prev_cat = state.category_idx;
    if segmented_control(
        ui,
        palette,
        "palette_cat_seg",
        &cat_labels,
        &mut state.category_idx,
        25.0,
        cat_item_w,
    ) && prev_cat != state.category_idx
    {
        let cat = PALETTE_CATEGORIES[state.category_idx];
        if let Some(first) = TOKEN_SPECS.iter().find(|t| t.category == cat) {
            state.select_token(first.index, palette);
        }
    }

    ui.add_space(6.0);

    // 2. Scrollable 2-column token chips for active category
    let active_cat = PALETTE_CATEGORIES[state.category_idx];
    let items: Vec<_> = TOKEN_SPECS
        .iter()
        .filter(|t| t.category == active_cat)
        .collect();
    let chip_w = ((ui.available_width() - 14.0) * 0.5).max(120.0);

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
                            ui.allocate_exact_size(vec2(chip_w, 27.0), Sense::click());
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
                        ui.painter().rect_filled(rect, CornerRadius::same(7), bg);
                        ui.painter().rect_stroke(
                            rect,
                            CornerRadius::same(7),
                            Stroke::new(if sel { 1.3 } else { 0.8 }, border),
                            egui::StrokeKind::Inside,
                        );
                        // Checkerboard + swatch circle
                        let sw = Rect::from_center_size(
                            Pos2::new(rect.left() + 13.0, rect.center().y),
                            vec2(14.0, 14.0),
                        );
                        paint_checkerboard(ui.painter(), sw, 4.0);
                        ui.painter()
                            .rect_filled(sw, CornerRadius::same(4), col.to_color32());
                        ui.painter().rect_stroke(
                            sw,
                            CornerRadius::same(4),
                            Stroke::new(0.8, palette.color32(idx::CONTROL_BORDER)),
                            egui::StrokeKind::Inside,
                        );
                        ui.painter().text(
                            Pos2::new(sw.right() + 7.0, rect.center().y),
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
                            .on_hover_text(format!("{} ({})\n{}", spec.label, spec.json_key, spec.tooltip))
                            .clicked()
                        {
                            state.select_token(spec.index, palette);
                        }
                    }
                });
                ui.add_space(4.0);
            }
        });

    ui.add_space(6.0);

    // 3. Active token header + single-token reset
    let spec = &TOKEN_SPECS[state.selected_token_idx];
    let cur = palette.get(state.selected_token_idx);
    ui.horizontal(|ui| {
        let (dot_r, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
        paint_checkerboard(ui.painter(), dot_r, 4.0);
        ui.painter()
            .rect_filled(dot_r, CornerRadius::same(4), cur.to_color32());
        ui.painter().rect_stroke(
            dot_r,
            CornerRadius::same(4),
            Stroke::new(0.9, palette.color32(idx::CONTROL_BORDER)),
            egui::StrokeKind::Inside,
        );
        ui.label(
            RichText::new(spec.label)
                .size(12.5)
                .strong()
                .color(palette.color32(idx::TEXT)),
        );
        ui.label(
            RichText::new(spec.json_key)
                .size(10.5)
                .monospace()
                .color(palette.color32(idx::MUTED)),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui
                .add(
                    egui::Button::new(
                        RichText::new("单项默认")
                            .size(11.5)
                            .color(palette.color32(idx::MUTED)),
                    )
                    .fill(palette.color32(idx::FILL))
                    .stroke(Stroke::NONE)
                    .corner_radius(CornerRadius::same(6)),
                )
                .clicked()
            {
                state.reset_selected_token(palette);
                out.palette_changed = true;
            }
        });
    });

    ui.add_space(6.0);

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
            ui.painter().circle_filled(rect.center(), 8.0, c.to_color32());
            ui.painter().circle_stroke(
                rect.center(),
                8.0,
                Stroke::new(0.7, palette.color32(idx::CONTROL_BORDER)),
            );
            if resp.on_hover_text(format!("{name} ({hex}) · 保留当前透明度")).clicked()
                && state.apply_quick_swatch(hex, palette)
            {
                out.palette_changed = true;
            }
        }
    });

    ui.add_space(6.0);

    // 5. 2D HSV Saturation-Value Square
    let sv_size = vec2(ui.available_width().max(200.0), 108.0);
    let (sv_rect, sv_resp) = ui.allocate_exact_size(sv_size, Sense::click_and_drag());
    paint_sv_square(ui.painter(), sv_rect, state.hsv_h, state.hsv_s, state.hsv_v, palette.color32(idx::CONTROL_BORDER));
    if (sv_resp.clicked() || sv_resp.dragged())
        && let Some(pos) = sv_resp.interact_pointer_pos()
    {
        let s = f64::from(((pos.x - sv_rect.left()) / sv_rect.width().max(1.0)).clamp(0.0, 1.0));
        let v = f64::from((1.0 - (pos.y - sv_rect.top()) / sv_rect.height().max(1.0)).clamp(0.0, 1.0));
        state.apply_sv_drag(s, v, palette);
        out.palette_changed = true;
    }

    ui.add_space(6.0);

    // 6. Rainbow Hue Bar (with chromatic lift on low-saturation colors!)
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

    ui.add_space(6.0);

    // 8. HEX (#RRGGBB / #AARRGGBB) + R / G / B inputs
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            let ed = ui.add(
                egui::TextEdit::singleline(&mut state.hex_buf)
                    .desired_width(114.0)
                    .char_limit(9)
                    .font(FontId::new(11.5, FontFamily::Monospace)),
            );
            if ed.changed() {
                let raw = state.hex_buf.clone();
                if state.apply_hex_input(&raw, palette) {
                    out.palette_changed = true;
                }
            }
            ui.label(RichText::new("HEX").size(10.0).color(palette.color32(idx::MUTED)));
        });

        let mut rgb_changed = false;
        for (label, buf) in [
            ("R", &mut state.r_buf),
            ("G", &mut state.g_buf),
            ("B", &mut state.b_buf),
        ] {
            ui.vertical(|ui| {
                let ed = ui.add(
                    egui::TextEdit::singleline(buf)
                        .desired_width(54.0)
                        .char_limit(3)
                        .font(FontId::new(11.5, FontFamily::Monospace)),
                );
                if ed.changed() {
                    rgb_changed = true;
                }
                ui.label(
                    RichText::new(label)
                        .size(10.0)
                        .color(palette.color32(idx::MUTED)),
                );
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
        CornerRadius::same(6),
        Stroke::new(1.0, border),
        egui::StrokeKind::Inside,
    );

    // Thumb circle
    let tx = egui::lerp(rect.left()..=rect.right(), sat as f32);
    let ty = egui::lerp(rect.top()..=rect.bottom(), (1.0 - val) as f32);
    let thumb_col = hsv_to_argb(hue, sat, val, 255).to_color32();
    painter.circle_filled(Pos2::new(tx, ty), 6.5, thumb_col);
    painter.circle_stroke(Pos2::new(tx, ty), 6.5, Stroke::new(2.0, Color32::WHITE));
    painter.circle_stroke(
        Pos2::new(tx, ty),
        7.8,
        Stroke::new(1.0, Color32::from_black_alpha(110)),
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
    painter.circle_filled(Pos2::new(tx, rect.center().y), 6.5, thumb_col);
    painter.circle_stroke(Pos2::new(tx, rect.center().y), 6.5, Stroke::new(2.0, Color32::WHITE));
    painter.circle_stroke(
        Pos2::new(tx, rect.center().y),
        7.8,
        Stroke::new(1.0, Color32::from_black_alpha(110)),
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
    painter.rect_stroke(bar, CornerRadius::same(5), Stroke::new(0.8, border), egui::StrokeKind::Inside);

    let tx = egui::lerp(bar.left()..=bar.right(), f32::from(alpha) / 255.0);
    let cur = ARGBColor::argb(alpha, opaque_rgb.r, opaque_rgb.g, opaque_rgb.b).to_color32();
    painter.circle_filled(Pos2::new(tx, bar.center().y), 6.5, cur);
    painter.circle_stroke(Pos2::new(tx, bar.center().y), 6.5, Stroke::new(2.0, Color32::WHITE));
    painter.circle_stroke(
        Pos2::new(tx, bar.center().y),
        7.8,
        Stroke::new(1.0, Color32::from_black_alpha(110)),
    );
}
