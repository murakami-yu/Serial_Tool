//! Complete 6-category × 52-token real-time palette matching SerialTool v1.8.5 `Appearance.cs`
//! and Section 5.5 of `Docs/Rust重构_v1.9.0详细设计规格书.md`.
//!
//! Stores non-premultiplied ARGB (`u8` channels) so RGB survives transparent alpha roundtrips
//! (`#00RRGGBB` stays lossless on save/reload!).

use std::collections::BTreeMap;

use egui::{
    Color32, Context, CornerRadius, FontFamily, FontId, Frame, Margin, Shadow, Stroke, Style,
    TextStyle, Visuals, vec2,
};
use serialtool_core::UiSettingsFile;

/// Non-premultiplied ARGB color matching WPF `#RRGGBB` / `#AARRGGBB` exact serialization.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ARGBColor {
    pub a: u8,
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl ARGBColor {
    #[must_use]
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { a: 255, r, g, b }
    }

    #[must_use]
    pub const fn argb(a: u8, r: u8, g: u8, b: u8) -> Self {
        Self { a, r, g, b }
    }

    #[must_use]
    pub fn parse_hex(raw: &str) -> Option<Self> {
        let s = raw.trim().strip_prefix('#')?;
        match s.len() {
            6 => {
                let r = u8::from_str_radix(&s[0..2], 16).ok()?;
                let g = u8::from_str_radix(&s[2..4], 16).ok()?;
                let b = u8::from_str_radix(&s[4..6], 16).ok()?;
                Some(Self::rgb(r, g, b))
            }
            8 => {
                let a = u8::from_str_radix(&s[0..2], 16).ok()?;
                let r = u8::from_str_radix(&s[2..4], 16).ok()?;
                let g = u8::from_str_radix(&s[4..6], 16).ok()?;
                let b = u8::from_str_radix(&s[6..8], 16).ok()?;
                Some(Self::argb(a, r, g, b))
            }
            _ => None,
        }
    }

    #[must_use]
    pub fn to_hex(self) -> String {
        if self.a == 255 {
            format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
        } else {
            format!("#{:02X}{:02X}{:02X}{:02X}", self.a, self.r, self.g, self.b)
        }
    }

    #[must_use]
    pub fn to_color32(self) -> Color32 {
        Color32::from_rgba_unmultiplied(self.r, self.g, self.b, self.a)
    }

    #[must_use]
    pub fn is_dark_luma(self) -> bool {
        let luma = 0.299 * f64::from(self.r) + 0.587 * f64::from(self.g) + 0.114 * f64::from(self.b);
        luma < 128.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenCategory {
    View,
    Control,
    Text,
    Highlight,
    Data,
    Terminal,
}

impl TokenCategory {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::View => "视图",
            Self::Control => "控件",
            Self::Text => "文字",
            Self::Highlight => "高亮",
            Self::Data => "数据",
            Self::Terminal => "终端",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct TokenSpec {
    pub index: usize,
    pub category: TokenCategory,
    pub json_key: &'static str,
    pub label: &'static str,
}

/// Ordered 6 categories matching Section 5.5 (7 + 14 + 8 + 8 + 10 + 5 = 52 tokens).
pub const PALETTE_CATEGORIES: &[TokenCategory] = &[
    TokenCategory::View,
    TokenCategory::Control,
    TokenCategory::Text,
    TokenCategory::Highlight,
    TokenCategory::Data,
    TokenCategory::Terminal,
];

/// Exact 52 token definitions matching `ui_settings.json` keys 1:1.
pub const TOKEN_SPECS: [TokenSpec; 52] = [
    // 1. 视图 (7)
    TokenSpec { index: 0, category: TokenCategory::View, json_key: "MainBg", label: "调试视图背景" },
    TokenSpec { index: 1, category: TokenCategory::View, json_key: "TerminalBg", label: "终端视图背景" },
    TokenSpec { index: 2, category: TokenCategory::View, json_key: "ChartBg", label: "图表视图背景" },
    TokenSpec { index: 3, category: TokenCategory::View, json_key: "TemplateBg", label: "模板视图背景" },
    TokenSpec { index: 4, category: TokenCategory::View, json_key: "ToolsBg", label: "工具视图背景" },
    TokenSpec { index: 5, category: TokenCategory::View, json_key: "BarBg", label: "顶部 / 状态栏" },
    TokenSpec { index: 6, category: TokenCategory::View, json_key: "PopBg", label: "弹层 / 菜单底" },
    // 2. 控件 (14)
    TokenSpec { index: 7, category: TokenCategory::Control, json_key: "Panel", label: "面板 / 卡片" },
    TokenSpec { index: 8, category: TokenCategory::Control, json_key: "SubCard", label: "次级卡片" },
    TokenSpec { index: 9, category: TokenCategory::Control, json_key: "InputBg", label: "输入框底色" },
    TokenSpec { index: 10, category: TokenCategory::Control, json_key: "SelBg", label: "下拉框底色" },
    TokenSpec { index: 11, category: TokenCategory::Control, json_key: "ButtonBg", label: "按钮底色" },
    TokenSpec { index: 12, category: TokenCategory::Control, json_key: "Border", label: "边框" },
    TokenSpec { index: 13, category: TokenCategory::Control, json_key: "ControlBorder", label: "控件外框" },
    TokenSpec { index: 14, category: TokenCategory::Control, json_key: "Separator", label: "分割 / 网格线" },
    TokenSpec { index: 15, category: TokenCategory::Control, json_key: "Fill", label: "柔底 / 胶囊" },
    TokenSpec { index: 16, category: TokenCategory::Control, json_key: "Fill2", label: "滚动条 / 悬停" },
    TokenSpec { index: 17, category: TokenCategory::Control, json_key: "SegBg", label: "分段底槽" },
    TokenSpec { index: 18, category: TokenCategory::Control, json_key: "SegActive", label: "分段选中" },
    TokenSpec { index: 19, category: TokenCategory::Control, json_key: "SwOn", label: "开关开启" },
    TokenSpec { index: 20, category: TokenCategory::Control, json_key: "SwOff", label: "开关关闭" },
    // 3. 文字 (8)
    TokenSpec { index: 21, category: TokenCategory::Text, json_key: "Text", label: "正文文字" },
    TokenSpec { index: 22, category: TokenCategory::Text, json_key: "Muted", label: "次要文字" },
    TokenSpec { index: 23, category: TokenCategory::Text, json_key: "Accent", label: "强调色" },
    TokenSpec { index: 24, category: TokenCategory::Text, json_key: "AccentFg", label: "高亮按钮字" },
    TokenSpec { index: 25, category: TokenCategory::Text, json_key: "TintText", label: "浅底高亮字" },
    TokenSpec { index: 26, category: TokenCategory::Text, json_key: "TintBg", label: "浅底胶囊底" },
    TokenSpec { index: 27, category: TokenCategory::Text, json_key: "Hover", label: "悬停高亮" },
    TokenSpec { index: 28, category: TokenCategory::Text, json_key: "Selected", label: "选中高亮" },
    // 4. 高亮 (8)
    TokenSpec { index: 29, category: TokenCategory::Highlight, json_key: "FilterMatchBgHex", label: "筛选词高亮" },
    TokenSpec { index: 30, category: TokenCategory::Highlight, json_key: "FilterMatchRowBgHex", label: "筛选命中行" },
    TokenSpec { index: 31, category: TokenCategory::Highlight, json_key: "FindMatchBgHex", label: "查找命中底" },
    TokenSpec { index: 32, category: TokenCategory::Highlight, json_key: "FindCurrentBgHex", label: "查找当前底" },
    TokenSpec { index: 33, category: TokenCategory::Highlight, json_key: "FindCurrentBorderHex", label: "查找当前框" },
    TokenSpec { index: 34, category: TokenCategory::Highlight, json_key: "OkBgHex", label: "成功浅底" },
    TokenSpec { index: 35, category: TokenCategory::Highlight, json_key: "DangerBgHex", label: "错误行 / 浅底" },
    TokenSpec { index: 36, category: TokenCategory::Highlight, json_key: "WarnBgHex", label: "警告浅底" },
    // 5. 数据 (10)
    TokenSpec { index: 37, category: TokenCategory::Data, json_key: "Tx", label: "发送行 TX" },
    TokenSpec { index: 38, category: TokenCategory::Data, json_key: "Rx", label: "接收行 RX" },
    TokenSpec { index: 39, category: TokenCategory::Data, json_key: "Auto", label: "自动应答" },
    TokenSpec { index: 40, category: TokenCategory::Data, json_key: "Cmd", label: "命令字节" },
    TokenSpec { index: 41, category: TokenCategory::Data, json_key: "Tail", label: "校验字节" },
    TokenSpec { index: 42, category: TokenCategory::Data, json_key: "Ok", label: "连接 / 通过" },
    TokenSpec { index: 43, category: TokenCategory::Data, json_key: "Warn", label: "警告色" },
    TokenSpec { index: 44, category: TokenCategory::Data, json_key: "Err", label: "错误 / 断开" },
    TokenSpec { index: 45, category: TokenCategory::Data, json_key: "WaveRxHex", label: "时序 RX 波" },
    TokenSpec { index: 46, category: TokenCategory::Data, json_key: "WaveTxHex", label: "时序 TX 波" },
    // 6. 终端 (5)
    TokenSpec { index: 47, category: TokenCategory::Terminal, json_key: "TermContentBg", label: "终端内容底" },
    TokenSpec { index: 48, category: TokenCategory::Terminal, json_key: "TermText", label: "终端正文" },
    TokenSpec { index: 49, category: TokenCategory::Terminal, json_key: "TermMuted", label: "终端弱化字" },
    TokenSpec { index: 50, category: TokenCategory::Terminal, json_key: "TermCursorHex", label: "终端光标" },
    TokenSpec { index: 51, category: TokenCategory::Terminal, json_key: "TermTabStripBgHex", label: "终端标签栏" },
];

#[derive(Debug, Clone)]
pub struct PalettePreset {
    pub name: &'static str,
    pub colors: [ARGBColor; 52],
}

/// Active 52-token editable palette state.
#[derive(Debug, Clone)]
pub struct Palette52 {
    pub active_preset: String,
    pub colors: [ARGBColor; 52],
}

impl Default for Palette52 {
    fn default() -> Self {
        let presets = builtin_presets();
        Self {
            active_preset: presets[0].name.to_string(),
            colors: presets[0].colors,
        }
    }
}

impl Palette52 {
    #[must_use]
    pub fn from_preset_name(name: &str) -> Self {
        let presets = builtin_presets();
        let chosen = presets
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(name))
            .unwrap_or(&presets[0]);
        Self {
            active_preset: chosen.name.to_string(),
            colors: chosen.colors,
        }
    }

    pub fn apply_preset(&mut self, name: &str) {
        *self = Self::from_preset_name(name);
    }

    pub fn reset_token(&mut self, index: usize) {
        let base = Self::from_preset_name(&self.active_preset);
        if index < 52 {
            self.colors[index] = base.colors[index];
        }
    }

    #[must_use]
    pub fn get(&self, index: usize) -> ARGBColor {
        self.colors[index]
    }

    #[must_use]
    pub fn color32(&self, index: usize) -> Color32 {
        self.colors[index].to_color32()
    }

    /// Rounded iOS-style primary card container (`Panel` fill + 1px `Border` + 10pt radius).
    #[must_use]
    pub fn card_frame(&self) -> Frame {
        Frame::new()
            .fill(self.color32(7)) // Panel
            .stroke(Stroke::new(1.0, self.color32(12))) // Border
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(12))
    }

    /// Rounded secondary card container (`SubCard` fill + 1px `Border` + 8pt radius).
    #[must_use]
    pub fn subcard_frame(&self) -> Frame {
        Frame::new()
            .fill(self.color32(8)) // SubCard
            .stroke(Stroke::new(1.0, self.color32(12))) // Border
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::same(8))
    }

    pub fn apply_to_ctx(&self, ctx: &Context) {
        let is_dark = self.colors[0].is_dark_luma();
        let mut v = if is_dark {
            Visuals::dark()
        } else {
            Visuals::light()
        };
        v.dark_mode = is_dark;
        v.window_fill = self.color32(6); // PopBg
        v.panel_fill = self.color32(0); // MainBg
        v.faint_bg_color = self.color32(8); // SubCard
        v.extreme_bg_color = self.color32(9); // InputBg
        v.override_text_color = Some(self.color32(21)); // Text
        v.weak_text_color = Some(self.color32(22)); // Muted
        v.hyperlink_color = self.color32(23); // Accent
        v.warn_fg_color = self.color32(43); // Warn
        v.error_fg_color = self.color32(44); // Err
        v.window_stroke = Stroke::new(1.0, self.color32(12)); // Border
        v.selection.bg_fill = self.color32(28); // Selected
        v.selection.stroke = Stroke::new(1.0, self.color32(23)); // Accent

        v.widgets.noninteractive.bg_fill = self.color32(7); // Panel
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, self.color32(12));
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, self.color32(21));

        v.widgets.inactive.bg_fill = self.color32(11); // ButtonBg
        v.widgets.inactive.weak_bg_fill = self.color32(11);
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, self.color32(13)); // ControlBorder
        v.widgets.inactive.fg_stroke = Stroke::new(1.0, self.color32(21));

        v.widgets.hovered.bg_fill = self.color32(27); // Hover
        v.widgets.hovered.weak_bg_fill = self.color32(27);
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, self.color32(23));
        v.widgets.hovered.fg_stroke = Stroke::new(1.0, self.color32(21));

        v.widgets.active.bg_fill = self.color32(23); // Accent
        v.widgets.active.weak_bg_fill = self.color32(23);
        v.widgets.active.bg_stroke = Stroke::new(1.0, self.color32(23));
        // NOTE: In egui, `Visuals::strong_text_color()` reads `widgets.active.fg_stroke.color`!
        // Keep it set to primary `Text` so `.strong()` headings stay crisp on Light & Dark cards
        // (primary accent buttons explicitly set `AccentFg` text color).
        v.widgets.active.fg_stroke = Stroke::new(1.5, self.color32(21)); // Text

        let btn_radius = CornerRadius::same(7);
        v.text_edit_bg_color = Some(self.color32(9)); // InputBg
        v.window_corner_radius = CornerRadius::same(10);
        v.menu_corner_radius = CornerRadius::same(8);
        let shadow_alpha = if is_dark { 96 } else { 28 };
        v.popup_shadow = Shadow {
            offset: [0, 4],
            blur: 12,
            spread: 0,
            color: Color32::from_black_alpha(shadow_alpha),
        };
        v.widgets.noninteractive.weak_bg_fill = self.color32(8); // SubCard
        v.widgets.noninteractive.corner_radius = CornerRadius::same(10);
        v.widgets.inactive.corner_radius = btn_radius;
        v.widgets.hovered.corner_radius = btn_radius;
        v.widgets.active.corner_radius = btn_radius;
        v.widgets.open.bg_fill = self.color32(10); // SelBg
        v.widgets.open.weak_bg_fill = self.color32(27);
        v.widgets.open.bg_stroke = Stroke::new(1.0, self.color32(23));
        v.widgets.open.fg_stroke = Stroke::new(1.0, self.color32(21));
        v.widgets.open.corner_radius = btn_radius;

        let mut style = Style {
            visuals: v,
            ..(*ctx.global_style()).clone()
        };
        let text_styles: BTreeMap<TextStyle, FontId> = [
            (TextStyle::Heading, FontId::new(16.0, FontFamily::Proportional)),
            (TextStyle::Body, FontId::new(13.0, FontFamily::Proportional)),
            (TextStyle::Button, FontId::new(12.5, FontFamily::Proportional)),
            (TextStyle::Monospace, FontId::new(13.0, FontFamily::Monospace)),
            (TextStyle::Small, FontId::new(11.5, FontFamily::Proportional)),
        ]
        .into();
        style.text_styles = text_styles;
        style.spacing.item_spacing = vec2(8.0, 6.0);
        style.spacing.button_padding = vec2(10.0, 5.0);
        style.spacing.interact_size.y = 28.0;
        style.spacing.window_margin = Margin::same(10);

        let target_theme = if is_dark {
            egui::Theme::Dark
        } else {
            egui::Theme::Light
        };
        ctx.set_style_of(target_theme, style);
        ctx.set_theme(target_theme);
    }

    /// Load from `UiSettingsFile` following Section 5.5 precedence (preset base -> explicit overrides -> legacy TxColor/RxColor).
    #[must_use]
    pub fn from_ui_settings(s: &UiSettingsFile) -> Self {
        let mut pal = Self::from_preset_name(
            s.active_preset_name.as_deref().unwrap_or("iOS 浅色"),
        );
        let opts: [&Option<String>; 52] = [
            &s.main_bg, &s.terminal_bg, &s.chart_bg, &s.template_bg, &s.tools_bg, &s.bar_bg, &s.pop_bg,
            &s.panel, &s.sub_card, &s.input_bg, &s.sel_bg, &s.button_bg, &s.border, &s.control_border,
            &s.separator, &s.fill, &s.fill2, &s.seg_bg, &s.seg_active, &s.sw_on, &s.sw_off,
            &s.text, &s.muted, &s.accent, &s.accent_fg, &s.tint_text, &s.tint_bg, &s.hover, &s.selected,
            &s.filter_match_bg_hex, &s.filter_match_row_bg_hex, &s.find_match_bg_hex,
            &s.find_current_bg_hex, &s.find_current_border_hex, &s.ok_bg_hex, &s.danger_bg_hex,
            &s.warn_bg_hex,
            &s.tx, &s.rx, &s.auto, &s.cmd, &s.tail, &s.ok, &s.warn, &s.err, &s.wave_rx_hex, &s.wave_tx_hex,
            &s.term_content_bg, &s.term_text, &s.term_muted, &s.term_cursor_hex, &s.term_tab_strip_bg_hex,
        ];
        for (i, opt) in opts.iter().enumerate() {
            if let Some(hex) = opt.as_deref()
                && let Some(c) = ARGBColor::parse_hex(hex)
            {
                pal.colors[i] = c;
            }
        }
        if s.tx.is_none()
            && let Some(hex) = s.tx_color.as_deref()
            && let Some(c) = ARGBColor::parse_hex(hex)
        {
            pal.colors[37] = c;
        }
        if s.rx.is_none()
            && let Some(hex) = s.rx_color.as_deref()
            && let Some(c) = ARGBColor::parse_hex(hex)
        {
            pal.colors[38] = c;
        }
        pal
    }
}

fn p(hex: &str) -> ARGBColor {
    ARGBColor::parse_hex(hex).expect("valid builtin preset hex")
}

/// All 6 built-in presets ported verbatim from `Appearance.cs`.
#[must_use]
pub fn builtin_presets() -> Vec<PalettePreset> {
    vec![
        make_preset(
            "iOS 浅色",
            [
                "#F2F2F7", "#F2F2F7", "#F2F2F7", "#F2F2F7", "#F2F2F7", "#E0F9F9FB", "#FFFFFF",
                "#FFFFFF", "#F7F7FA", "#FFFFFF", "#FFFFFF", "#EFEFF4", "#243C3C43", "#333C3C43",
                "#1A3C3C43", "#1C767680", "#2E767680", "#1F767680", "#FFFFFF", "#34C759", "#D1D1D6",
                "#1C1C1E", "#6C6C70", "#007AFF", "#FFFFFF", "#007AFF", "#1F007AFF", "#12007AFF", "#26007AFF",
                "#2E007AFF", "#10007AFF", "#42F4B317", "#5AEE8900", "#C96900", "#2028A745", "#1EFF3B30", "#22E08200",
                "#007AFF", "#1C1C1E", "#FF2D55", "#AF52DE", "#D97706", "#28A745", "#E08200", "#FF3B30", "#007AFF", "#E08200",
                "#16161A", "#D6D9E0", "#8E8E93", "#D6D9E0", "#333337",
            ],
        ),
        make_preset(
            "iOS 深色",
            [
                "#111114", "#111114", "#111114", "#111114", "#111114", "#E01C1C1F", "#222226",
                "#1C1C1F", "#242428", "#252529", "#252529", "#2C2C30", "#1CFFFFFF", "#2EFFFFFF",
                "#14FFFFFF", "#3D787880", "#57787880", "#3D767680", "#3A3A3E", "#30D158", "#39393D",
                "#F5F5F7", "#98989F", "#0A84FF", "#FFFFFF", "#66B8FF", "#380A84FF", "#10FFFFFF", "#470A84FF",
                "#420A84FF", "#180A84FF", "#42F4B317", "#66FF9F0A", "#FFB340", "#2430D158", "#24FF5449", "#24FF9F0A",
                "#5AC8FA", "#F2F2F7", "#FF5C8D", "#C878FF", "#FFB340", "#30D158", "#FF9F0A", "#FF5449", "#5AC8FA", "#FF9F0A",
                "#0E0E11", "#E2E5EC", "#8E8E93", "#E2E5EC", "#252529",
            ],
        ),
        make_preset(
            "经典浅色",
            [
                "#F4F4F4", "#F4F4F4", "#F4F4F4", "#F4F4F4", "#F4F4F4", "#F6F6F6", "#FFFFFF",
                "#FFFFFF", "#F7F7F7", "#FFFFFF", "#FFFFFF", "#F0F0F0", "#D4D4D4", "#BCBCBC",
                "#E5E5E5", "#ECECEE", "#E0E2E6", "#E6E7EA", "#FFFFFF", "#34C759", "#CCCCCC",
                "#1E1E1E", "#5A5A5A", "#0078D7", "#FFFFFF", "#0078D7", "#210078D7", "#E8F2FC", "#CFE4FA",
                "#2E0078D7", "#100078D7", "#42F4B317", "#5AEE8900", "#C96900", "#202E7D32", "#1EC62828", "#22C87A00",
                "#0078D7", "#1E1E1E", "#AD1457", "#8E24AA", "#B35900", "#2E7D32", "#C87A00", "#C62828", "#0078D7", "#C87A00",
                "#1E1E1E", "#D4D4D4", "#8A8A8A", "#D4D4D4", "#2D2D30",
            ],
        ),
        make_preset(
            "深色夜间",
            [
                "#232326", "#232326", "#232326", "#232326", "#232326", "#2A2A2E", "#2E2E33",
                "#2D2D30", "#26262A", "#252529", "#252529", "#3E3E42", "#424248", "#56565E",
                "#38383E", "#3A3A40", "#484850", "#36363C", "#4E4E56", "#30D158", "#4A4A52",
                "#E8E8E8", "#A0A0A8", "#0A84FF", "#FFFFFF", "#58A6FF", "#380A84FF", "#38414C", "#264F78",
                "#420A84FF", "#180A84FF", "#42F4B317", "#66E5A50A", "#E5A50A", "#244EC97A", "#24F14C4C", "#24E5A50A",
                "#58A6FF", "#E8E8E8", "#F48FB1", "#C586C0", "#CE9178", "#4EC97A", "#E5A50A", "#F14C4C", "#58A6FF", "#E5A50A",
                "#1E1E1E", "#DCDCDC", "#909098", "#DCDCDC", "#2A2A2E",
            ],
        ),
        make_preset(
            "护眼绿",
            [
                "#E6F2E6", "#E6F2E6", "#E6F2E6", "#E6F2E6", "#E6F2E6", "#EDF7ED", "#F4FBF4",
                "#F4FBF4", "#EBF6EB", "#F8FDF8", "#F8FDF8", "#DCECDC", "#B2D4B5", "#8EBC93",
                "#D0E6D2", "#DFEFDF", "#CFE5D0", "#D8EAD9", "#F7FDF7", "#28A745", "#B8D4BA",
                "#1C361E", "#537356", "#28A745", "#FFFFFF", "#1F883D", "#2428A745", "#D5ECD6", "#BEE0C0",
                "#2E28A745", "#1228A745", "#42F4B317", "#5AC27D00", "#9A5B00", "#201E7B3C", "#1EC92A2A", "#22C27D00",
                "#1F6FB2", "#1C361E", "#A4336B", "#7B3FA0", "#9A5B00", "#1E7B3C", "#C27D00", "#C92A2A", "#1F6FB2", "#C27D00",
                "#1E1E1E", "#D8E2D8", "#8CA08E", "#D8E2D8", "#2B3A2C",
            ],
        ),
        make_preset(
            "高对比",
            [
                "#000000", "#000000", "#000000", "#000000", "#000000", "#000000", "#0A0A0A",
                "#0A0A0A", "#121212", "#000000", "#000000", "#1A1A1A", "#FFFFFF", "#FFFFFF",
                "#666666", "#1F1F1F", "#333333", "#1A1A1A", "#005A9E", "#30D158", "#444444",
                "#FFFFFF", "#D0D0D0", "#0A95FF", "#FFFFFF", "#66C2FF", "#520A95FF", "#1F3A52", "#005A9E",
                "#520A95FF", "#280A95FF", "#66FFD700", "#99FF9F0A", "#FFFFFF", "#333FF23F", "#33FF5C5C", "#33FFD700",
                "#4FC3FF", "#FFFFFF", "#FF8AD8", "#FF7BFF", "#FFB86B", "#3FF23F", "#FFD700", "#FF5C5C", "#4FC3FF", "#FFD700",
                "#000000", "#FFFFFF", "#C8C8C8", "#FFFFFF", "#1A1A1A",
            ],
        ),
    ]
}

fn make_preset(name: &'static str, hexes: [&str; 52]) -> PalettePreset {
    let mut colors = [ARGBColor::rgb(0, 0, 0); 52];
    for (i, h) in hexes.iter().enumerate() {
        colors[i] = p(h);
    }
    PalettePreset { name, colors }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn exactly_52_unique_tokens_with_exact_category_counts() {
        assert_eq!(TOKEN_SPECS.len(), 52);
        let keys: HashSet<&str> = TOKEN_SPECS.iter().map(|t| t.json_key).collect();
        assert_eq!(keys.len(), 52);

        let counts: Vec<usize> = PALETTE_CATEGORIES
            .iter()
            .map(|&cat| TOKEN_SPECS.iter().filter(|t| t.category == cat).count())
            .collect();
        assert_eq!(counts, vec![7, 14, 8, 8, 10, 5]);
        assert_eq!(builtin_presets().len(), 6);
    }

    #[test]
    fn transparent_argb_preserves_original_rgb_losslessly() {
        let c = ARGBColor::parse_hex("#0012AB34").unwrap();
        assert_eq!(c, ARGBColor::argb(0x00, 0x12, 0xAB, 0x34));
        assert_eq!(c.to_hex(), "#0012AB34");
    }
}
