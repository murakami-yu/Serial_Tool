//! Complete 6-category × 52-token real-time palette matching SerialTool v1.8.5 `Appearance.cs`
//! and Section 5.5 of `Docs/Rust重构_v1.9.0详细设计规格书.md`.
//!
//! Stores non-premultiplied ARGB (`u8` channels) as single source of truth so RGB survives
//! transparent alpha round-trips (`#00RRGGBB` stays lossless on save/reload!).

use std::collections::BTreeMap;

use egui::{
    Color32, Context, CornerRadius, FontFamily, FontId, Frame, Margin, Shadow, Stroke, Style,
    TextStyle, Visuals, vec2,
};
use serialtool_core::UiSettingsFile;

use crate::performance::PerformanceProfile;

/// Named indices into `Palette52::colors` matching exact Section 5.5 / `Appearance.PaletteCategories` order.
pub mod idx {
    // 1. 视图 (7)
    pub const MAIN_BG: usize = 0;
    pub const TERMINAL_BG: usize = 1;
    pub const CHART_BG: usize = 2;
    pub const TEMPLATE_BG: usize = 3;
    pub const TOOLS_BG: usize = 4;
    pub const BAR_BG: usize = 5;
    pub const POP_BG: usize = 6;
    // 2. 控件 (14)
    pub const PANEL: usize = 7;
    pub const SUB_CARD: usize = 8;
    pub const INPUT_BG: usize = 9;
    pub const SEL_BG: usize = 10;
    pub const BUTTON_BG: usize = 11;
    pub const BORDER: usize = 12;
    pub const CONTROL_BORDER: usize = 13;
    pub const SEPARATOR: usize = 14;
    pub const FILL: usize = 15;
    pub const FILL2: usize = 16;
    pub const SEG_BG: usize = 17;
    pub const SEG_ACTIVE: usize = 18;
    pub const SW_ON: usize = 19;
    pub const SW_OFF: usize = 20;
    // 3. 文字 (8)
    pub const TEXT: usize = 21;
    pub const MUTED: usize = 22;
    pub const ACCENT: usize = 23;
    pub const ACCENT_FG: usize = 24;
    pub const TINT_TEXT: usize = 25;
    pub const TINT_BG: usize = 26;
    pub const HOVER: usize = 27;
    pub const SELECTED: usize = 28;
    // 4. 高亮 (8)
    pub const FILTER_MATCH_BG: usize = 29;
    pub const FILTER_MATCH_ROW_BG: usize = 30;
    pub const FIND_MATCH_BG: usize = 31;
    pub const FIND_CURRENT_BG: usize = 32;
    pub const FIND_CURRENT_BORDER: usize = 33;
    pub const OK_BG: usize = 34;
    pub const DANGER_BG: usize = 35;
    pub const WARN_BG: usize = 36;
    // 5. 数据 (10)
    pub const TX: usize = 37;
    pub const RX: usize = 38;
    pub const AUTO: usize = 39;
    pub const CMD: usize = 40;
    pub const TAIL: usize = 41;
    pub const OK: usize = 42;
    pub const WARN: usize = 43;
    pub const ERR: usize = 44;
    pub const WAVE_RX: usize = 45;
    pub const WAVE_TX: usize = 46;
    // 6. 终端 (5)
    pub const TERM_CONTENT_BG: usize = 47;
    pub const TERM_TEXT: usize = 48;
    pub const TERM_MUTED: usize = 49;
    pub const TERM_CURSOR: usize = 50;
    pub const TERM_TAB_STRIP_BG: usize = 51;
}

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
    pub const fn to_u32_argb(self) -> u32 {
        ((self.a as u32) << 24) | ((self.r as u32) << 16) | ((self.g as u32) << 8) | (self.b as u32)
    }

    #[must_use]
    pub const fn opaque(self) -> Self {
        Self::rgb(self.r, self.g, self.b)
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
            3 => {
                let r = u8::from_str_radix(&s[0..1], 16).ok()? * 17;
                let g = u8::from_str_radix(&s[1..2], 16).ok()? * 17;
                let b = u8::from_str_radix(&s[2..3], 16).ok()? * 17;
                Some(Self::rgb(r, g, b))
            }
            4 => {
                let a = u8::from_str_radix(&s[0..1], 16).ok()? * 17;
                let r = u8::from_str_radix(&s[1..2], 16).ok()? * 17;
                let g = u8::from_str_radix(&s[2..3], 16).ok()? * 17;
                let b = u8::from_str_radix(&s[3..4], 16).ok()? * 17;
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
    pub fn to_rgb_hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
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

/// 8 accent color rings matching `Appearance.AccentSwatches`.
pub const ACCENT_SWATCHES: &[(&str, &str)] = &[
    ("系统蓝", "#007AFF"),
    ("靛紫", "#5856D6"),
    ("紫罗兰", "#AF52DE"),
    ("玫红", "#FF2D55"),
    ("珊瑚橙", "#FF9500"),
    ("翡翠绿", "#34C759"),
    ("青碧", "#00A6D6"),
    ("石墨", "#636366"),
];

/// 8 quick swatches in Custom Palette tab matching `Appearance.QuickSwatches`.
pub const QUICK_SWATCHES: &[(&str, &str)] = &[
    ("系统蓝", "#007AFF"),
    ("天青", "#00A6D6"),
    ("紫罗兰", "#AF52DE"),
    ("玫红", "#FF2D55"),
    ("琥珀橙", "#FF9500"),
    ("翡翠绿", "#34C759"),
    ("墨黑", "#1C1C1E"),
    ("纯白", "#FFFFFF"),
];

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
    pub tooltip: &'static str,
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
    TokenSpec { index: 0, category: TokenCategory::View, json_key: "MainBg", label: "调试视图背景", tooltip: "调试主视图底层画布背景色" },
    TokenSpec { index: 1, category: TokenCategory::View, json_key: "TerminalBg", label: "终端视图背景", tooltip: "终端视图外围底色" },
    TokenSpec { index: 2, category: TokenCategory::View, json_key: "ChartBg", label: "图表视图背景", tooltip: "图表视图外围底色" },
    TokenSpec { index: 3, category: TokenCategory::View, json_key: "TemplateBg", label: "模板视图背景", tooltip: "协议模板视图外围底色" },
    TokenSpec { index: 4, category: TokenCategory::View, json_key: "ToolsBg", label: "工具视图背景", tooltip: "工具箱视图外围底色" },
    TokenSpec { index: 5, category: TokenCategory::View, json_key: "BarBg", label: "顶部 / 状态栏", tooltip: "顶部标题栏与底部状态栏背景色" },
    TokenSpec { index: 6, category: TokenCategory::View, json_key: "PopBg", label: "弹层 / 菜单底", tooltip: "下拉菜单、浮层与弹窗背景色" },
    // 2. 控件 (14)
    TokenSpec { index: 7, category: TokenCategory::Control, json_key: "Panel", label: "面板 / 卡片", tooltip: "主卡片、接收区与面板表面色" },
    TokenSpec { index: 8, category: TokenCategory::Control, json_key: "SubCard", label: "次级卡片", tooltip: "嵌套次级卡片与解析条底色" },
    TokenSpec { index: 9, category: TokenCategory::Control, json_key: "InputBg", label: "输入框底色", tooltip: "文本框与数值输入框背景色" },
    TokenSpec { index: 10, category: TokenCategory::Control, json_key: "SelBg", label: "下拉框底色", tooltip: "下拉选择框背景色" },
    TokenSpec { index: 11, category: TokenCategory::Control, json_key: "ButtonBg", label: "按钮底色", tooltip: "常规按钮背景色" },
    TokenSpec { index: 12, category: TokenCategory::Control, json_key: "Border", label: "边框", tooltip: "卡片与主容器边框色" },
    TokenSpec { index: 13, category: TokenCategory::Control, json_key: "ControlBorder", label: "控件外框", tooltip: "按钮与输入框外描边色" },
    TokenSpec { index: 14, category: TokenCategory::Control, json_key: "Separator", label: "分割 / 网格线", tooltip: "分隔线与图表辅助网格线色" },
    TokenSpec { index: 15, category: TokenCategory::Control, json_key: "Fill", label: "柔底 / 胶囊", tooltip: "次级胶囊与柔和底色" },
    TokenSpec { index: 16, category: TokenCategory::Control, json_key: "Fill2", label: "滚动条 / 悬停", tooltip: "悬停态深柔底与滚动条色" },
    TokenSpec { index: 17, category: TokenCategory::Control, json_key: "SegBg", label: "分段底槽", tooltip: "分段控制器轨道背景色" },
    TokenSpec { index: 18, category: TokenCategory::Control, json_key: "SegActive", label: "分段选中", tooltip: "分段控制器激活滑块背景色" },
    TokenSpec { index: 19, category: TokenCategory::Control, json_key: "SwOn", label: "开关开启", tooltip: "切换开关开启轨道色" },
    TokenSpec { index: 20, category: TokenCategory::Control, json_key: "SwOff", label: "开关关闭", tooltip: "切换开关关闭轨道色" },
    // 3. 文字 (8)
    TokenSpec { index: 21, category: TokenCategory::Text, json_key: "Text", label: "正文文字", tooltip: "主界面正文文字颜色" },
    TokenSpec { index: 22, category: TokenCategory::Text, json_key: "Muted", label: "次要文字", tooltip: "提示、标签与弱化说明文字颜色" },
    TokenSpec { index: 23, category: TokenCategory::Text, json_key: "Accent", label: "强调色", tooltip: "主操作按钮、聚焦框与主题强调色" },
    TokenSpec { index: 24, category: TokenCategory::Text, json_key: "AccentFg", label: "高亮按钮字", tooltip: "强调色按钮上的前景色" },
    TokenSpec { index: 25, category: TokenCategory::Text, json_key: "TintText", label: "浅底高亮字", tooltip: "浅强调底胶囊上的文字颜色" },
    TokenSpec { index: 26, category: TokenCategory::Text, json_key: "TintBg", label: "浅底胶囊底", tooltip: "浅强调底按钮与状态胶囊底色" },
    TokenSpec { index: 27, category: TokenCategory::Text, json_key: "Hover", label: "悬停高亮", tooltip: "列表与按钮鼠标悬停底色" },
    TokenSpec { index: 28, category: TokenCategory::Text, json_key: "Selected", label: "选中高亮", tooltip: "文本选区与列表选中项底色" },
    // 4. 高亮 (8)
    TokenSpec { index: 29, category: TokenCategory::Highlight, json_key: "FilterMatchBgHex", label: "筛选词高亮", tooltip: "接收区筛选命中关键词背景色" },
    TokenSpec { index: 30, category: TokenCategory::Highlight, json_key: "FilterMatchRowBgHex", label: "筛选命中行", tooltip: "「高亮全部」模式下命中整行底色" },
    TokenSpec { index: 31, category: TokenCategory::Highlight, json_key: "FindMatchBgHex", label: "查找命中底", tooltip: "Ctrl+F 非当前查找命中背景色" },
    TokenSpec { index: 32, category: TokenCategory::Highlight, json_key: "FindCurrentBgHex", label: "查找当前底", tooltip: "Ctrl+F 当前焦点查找命中背景色" },
    TokenSpec { index: 33, category: TokenCategory::Highlight, json_key: "FindCurrentBorderHex", label: "查找当前框", tooltip: "Ctrl+F 当前焦点查找命中描边色" },
    TokenSpec { index: 34, category: TokenCategory::Highlight, json_key: "OkBgHex", label: "成功浅底", tooltip: "连接成功 / 校验通过浅底色" },
    TokenSpec { index: 35, category: TokenCategory::Highlight, json_key: "DangerBgHex", label: "错误行 / 浅底", tooltip: "校验失败 / 帧错误浅底色" },
    TokenSpec { index: 36, category: TokenCategory::Highlight, json_key: "WarnBgHex", label: "警告浅底", tooltip: "提醒横幅与警告浅底色" },
    // 5. 数据 (10)
    TokenSpec { index: 37, category: TokenCategory::Data, json_key: "Tx", label: "发送行 TX", tooltip: "发送数据行文字颜色" },
    TokenSpec { index: 38, category: TokenCategory::Data, json_key: "Rx", label: "接收行 RX", tooltip: "接收数据行文字颜色" },
    TokenSpec { index: 39, category: TokenCategory::Data, json_key: "Auto", label: "自动应答", tooltip: "自动应答触发日志文字颜色" },
    TokenSpec { index: 40, category: TokenCategory::Data, json_key: "Cmd", label: "命令字节", tooltip: "协议解析命令域着色" },
    TokenSpec { index: 41, category: TokenCategory::Data, json_key: "Tail", label: "校验字节", tooltip: "协议解析校验与帧尾着色" },
    TokenSpec { index: 42, category: TokenCategory::Data, json_key: "Ok", label: "连接 / 通过", tooltip: "在线状态点与通过状态色" },
    TokenSpec { index: 43, category: TokenCategory::Data, json_key: "Warn", label: "警告色", tooltip: "警告图标与提示文字颜色" },
    TokenSpec { index: 44, category: TokenCategory::Data, json_key: "Err", label: "错误 / 断开", tooltip: "错误提示与危险操作色" },
    TokenSpec { index: 45, category: TokenCategory::Data, json_key: "WaveRxHex", label: "时序 RX 波", tooltip: "UART 逻辑分析仪 RX 通道波形色" },
    TokenSpec { index: 46, category: TokenCategory::Data, json_key: "WaveTxHex", label: "时序 TX 波", tooltip: "UART 逻辑分析仪 TX 通道波形色" },
    // 6. 终端 (5)
    TokenSpec { index: 47, category: TokenCategory::Terminal, json_key: "TermContentBg", label: "终端内容底", tooltip: "终端仿真器画布背景色（含主连接/Shell/SSH/Telnet/RTT）" },
    TokenSpec { index: 48, category: TokenCategory::Terminal, json_key: "TermText", label: "终端正文", tooltip: "终端默认正文及 ANSI 白字前景色（含主连接透传与交互会话）" },
    TokenSpec { index: 49, category: TokenCategory::Terminal, json_key: "TermMuted", label: "终端弱化字", tooltip: "终端 ANSI 弱化/时间戳文字颜色" },
    TokenSpec { index: 50, category: TokenCategory::Terminal, json_key: "TermCursorHex", label: "终端光标", tooltip: "终端活动光标颜色" },
    TokenSpec { index: 51, category: TokenCategory::Terminal, json_key: "TermTabStripBgHex", label: "终端标签栏", tooltip: "终端顶部一体化标签栏背景色" },
];

/// WCAG-calibrated 5-color dual highlight palette (cool filter under text + warm find over text).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HighlightPalette {
    pub filter_match_bg: ARGBColor,
    pub filter_match_row_bg: ARGBColor,
    pub find_match_bg: ARGBColor,
    pub find_current_bg: ARGBColor,
    pub find_current_border: ARGBColor,
}

#[derive(Debug, Clone, Copy)]
pub struct Derived12Tokens {
    pub filter_match_bg: ARGBColor,
    pub filter_match_row_bg: ARGBColor,
    pub find_match_bg: ARGBColor,
    pub find_current_bg: ARGBColor,
    pub find_current_border: ARGBColor,
    pub ok_bg: ARGBColor,
    pub danger_bg: ARGBColor,
    pub warn_bg: ARGBColor,
    pub term_cursor: ARGBColor,
    pub term_tab_strip_bg: ARGBColor,
    pub wave_rx: ARGBColor,
    pub wave_tx: ARGBColor,
}

#[derive(Debug, Clone)]
pub struct PalettePreset {
    pub name: &'static str,
    pub badge: &'static str,
    pub colors: [ARGBColor; 52],
}

/// Active 52-token editable palette + font preferences.
#[derive(Debug, Clone)]
pub struct Palette52 {
    pub active_preset: String,
    pub colors: [ARGBColor; 52],
    pub ui_font_family: String,
    pub ui_font_size: String,
}

impl Default for Palette52 {
    fn default() -> Self {
        let presets = builtin_presets();
        Self {
            active_preset: presets[0].name.to_string(),
            colors: presets[0].colors,
            ui_font_family: String::new(),
            ui_font_size: String::new(),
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
            ui_font_family: String::new(),
            ui_font_size: String::new(),
        }
    }

    #[must_use]
    pub fn base_preset(&self) -> PalettePreset {
        let presets = builtin_presets();
        presets
            .into_iter()
            .find(|p| p.name.eq_ignore_ascii_case(&self.active_preset))
            .unwrap_or_else(|| builtin_presets().remove(0))
    }

    pub fn apply_preset(&mut self, name: &str) {
        let next = Self::from_preset_name(name);
        self.active_preset = next.active_preset;
        self.colors = next.colors;
    }

    pub fn reset_current_theme(&mut self) {
        let name = self.active_preset.clone();
        self.apply_preset(&name);
    }

    /// Returns the matching preset name if all 52 tokens equal that preset exactly, else `None` ("自定义").
    #[must_use]
    pub fn match_preset(&self) -> Option<&'static str> {
        for preset in builtin_presets() {
            if preset.colors == self.colors {
                return Some(preset.name);
            }
        }
        None
    }

    #[must_use]
    pub fn is_dark_theme(&self) -> bool {
        self.colors[idx::MAIN_BG].is_dark_luma()
    }

    #[must_use]
    pub fn effective_font_size(&self) -> f32 {
        self.ui_font_size
            .trim()
            .parse::<f32>()
            .ok()
            .filter(|s| (6.0..=72.0).contains(s))
            .unwrap_or(13.0)
    }

    /// Single-token edit matching `Appearance.SetTokenHex` semantics:
    /// - `Border` automatically updates derived `ControlBorder` and `Separator`;
    /// - `Accent` invokes `apply_accent` to keep Tint/Hover/Selected/Tx/Filter highlights harmonious.
    pub fn set_token(&mut self, index: usize, color: ARGBColor) {
        if index >= 52 {
            return;
        }
        if index == idx::ACCENT {
            self.apply_accent(color);
            return;
        }
        self.colors[index] = color;
        if index == idx::BORDER {
            let base = self.base_preset();
            if color == base.colors[idx::BORDER] {
                self.colors[idx::CONTROL_BORDER] = base.colors[idx::CONTROL_BORDER];
                self.colors[idx::SEPARATOR] = base.colors[idx::SEPARATOR];
            } else {
                let dark = self.is_dark_theme();
                self.colors[idx::CONTROL_BORDER] = compute_derived_control_border(color, dark);
                self.colors[idx::SEPARATOR] = compute_derived_separator(color, dark);
            }
        }
    }

    /// Set single token directly without cascading (used by batch restore and exact single-token reset).
    pub fn set_token_raw(&mut self, index: usize, color: ARGBColor) {
        if index < 52 {
            self.colors[index] = color;
        }
    }

    /// Accent ring switch matching `Appearance.ApplyAccent` verbatim.
    pub fn apply_accent(&mut self, accent: ARGBColor) {
        let c = accent.opaque();
        let dark = self.is_dark_theme();
        let tint_text = if dark { lighten(c, 0.32) } else { c };
        let tint_bg = ARGBColor::argb(if dark { 0x3A } else { 0x20 }, c.r, c.g, c.b);
        let tx = if dark { lighten(c, 0.28) } else { c };
        let panel = self.colors[idx::PANEL];
        let fill = self.colors[idx::FILL];
        let text = self.colors[idx::TEXT];
        let warn = self.colors[idx::WARN];
        let is_hc = is_high_contrast_theme(Some(&self.active_preset), panel, text);
        let hl = compute_highlight_palette(panel, fill, text, c, warn, dark, is_hc);

        self.colors[idx::ACCENT] = c;
        self.colors[idx::TINT_TEXT] = tint_text;
        self.colors[idx::TINT_BG] = tint_bg;
        self.colors[idx::TX] = tx;
        self.colors[idx::HOVER] = ARGBColor::argb(if dark { 0x18 } else { 0x14 }, c.r, c.g, c.b);
        self.colors[idx::SELECTED] = ARGBColor::argb(if dark { 0x47 } else { 0x26 }, c.r, c.g, c.b);
        self.colors[idx::FILTER_MATCH_BG] = hl.filter_match_bg;
        self.colors[idx::FILTER_MATCH_ROW_BG] = hl.filter_match_row_bg;
    }

    /// Reset a single token to the current base preset's exact default color.
    pub fn reset_token(&mut self, index: usize) {
        if index >= 52 {
            return;
        }
        let base = self.base_preset();
        self.colors[index] = base.colors[index];
        if index == idx::BORDER {
            self.colors[idx::CONTROL_BORDER] = base.colors[idx::CONTROL_BORDER];
            self.colors[idx::SEPARATOR] = base.colors[idx::SEPARATOR];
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

    /// Composite semi-transparent `BarBg` (e.g. `#E0F9F9FB` in `iOS 浅色`) over the active view's
    /// opaque background (`MainBg` / `TerminalBg` / etc.), matching WPF's window compositing 1:1
    /// and preventing dark OpenGL framebuffer bleed (`Image #6`).
    #[must_use]
    pub fn composited_bar_argb(&self, view_bg_token_idx: usize) -> ARGBColor {
        let bg = self
            .colors
            .get(view_bg_token_idx)
            .copied()
            .unwrap_or(self.colors[idx::MAIN_BG])
            .opaque();
        blend_over(self.colors[idx::BAR_BG], bg).opaque()
    }

    /// Opaque `Color32` for top titlebar / bottom status bar composited over `view_bg_token_idx`.
    #[must_use]
    pub fn composited_bar_bg(&self, view_bg_token_idx: usize) -> Color32 {
        self.composited_bar_argb(view_bg_token_idx).to_color32()
    }

    /// Composite `Separator` cleanly over an opaque surface color so 1px hairlines match WPF exactly.
    #[must_use]
    pub fn composited_separator_over(&self, surface: ARGBColor) -> Color32 {
        blend_over(self.colors[idx::SEPARATOR], surface.opaque())
            .opaque()
            .to_color32()
    }

    /// Readable foreground on `OkBg` (calibrated to >= 4.8:1 over `OkBg` blended on `Panel`).
    #[must_use]
    pub fn ok_text_color(&self) -> Color32 {
        let comp = blend_over(self.colors[idx::OK_BG], self.colors[idx::PANEL].opaque());
        ensure_contrast_color(self.colors[idx::OK], comp, 4.8).to_color32()
    }

    /// Readable foreground on `WarnBg`.
    #[must_use]
    pub fn warn_text_color(&self) -> Color32 {
        let comp = blend_over(self.colors[idx::WARN_BG], self.colors[idx::PANEL].opaque());
        ensure_contrast_color(self.colors[idx::WARN], comp, 4.8).to_color32()
    }

    /// Resolve translucent selection tokens against the field before choosing the glyph color.
    fn input_selection(&self) -> (ARGBColor, ARGBColor) {
        let field = blend_over(self.get(idx::INPUT_BG), self.get(idx::PANEL).opaque());
        let mut fill = blend_over(self.get(idx::SELECTED), field);
        let text = self.get(idx::TEXT).opaque();
        if contrast_ratio(fill, field) < 1.55 {
            let accent = self.get(idx::ACCENT).opaque();
            fill = mix_rgb(fill, accent, 0.24);
            if contrast_ratio(fill, field) < 1.55 {
                fill = ensure_contrast_color(fill, field, 1.55);
            }
        }
        let black = ARGBColor::rgb(0, 0, 0);
        let white = ARGBColor::rgb(255, 255, 255);
        let ink = if contrast_ratio(text, fill) >= 4.5 {
            text
        } else if contrast_ratio(black, fill) > contrast_ratio(white, fill) {
            black
        } else {
            white
        };
        (fill, ink)
    }

    /// Rounded iOS-style primary card container (`Panel` fill + 0.75px `Border` + 14pt radius matching `DesignSystem.xaml`).
    #[must_use]
    pub fn card_frame(&self) -> Frame {
        Frame::new()
            .fill(self.color32(idx::PANEL))
            .stroke(Stroke::new(0.85, self.color32(idx::BORDER)))
            .corner_radius(CornerRadius::same(14))
            .inner_margin(Margin::same(10))
    }

    /// Rounded secondary card container (`SubCard` fill + 1px `Separator` + 10pt radius matching `SubCardBorder`).
    #[must_use]
    pub fn subcard_frame(&self) -> Frame {
        Frame::new()
            .fill(self.color32(idx::SUB_CARD))
            .stroke(Stroke::new(1.0, self.color32(idx::SEPARATOR)))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(8))
    }

    /// Apply all palette colors, global font size, and performance-profile shadow policy to `egui::Context`.
    pub fn apply_to_ctx(&self, ctx: &Context) {
        self.apply_to_ctx_with_perf(ctx, None);
    }

    pub fn apply_to_ctx_with_perf(&self, ctx: &Context, perf: Option<&PerformanceProfile>) {
        let is_dark = self.is_dark_theme();
        let shadows_enabled = perf.map_or(true, PerformanceProfile::shadows_enabled);
        let base_fs = self.effective_font_size();

        let mut v = if is_dark {
            Visuals::dark()
        } else {
            Visuals::light()
        };
        v.dark_mode = is_dark;
        // Render each glyph at a consistent pixel phase, especially in hex dumps.
        v.text_options.subpixel_binning = false;
        if !is_dark {
            v.text_options.color_transfer_function =
                egui::epaint::FontColorTransferFunction::Gamma(0.88);
        }
        v.window_fill = self.color32(idx::POP_BG);
        v.panel_fill = self.color32(idx::MAIN_BG);
        v.faint_bg_color = self.color32(idx::SUB_CARD);
        v.extreme_bg_color = self.color32(idx::INPUT_BG);
        v.override_text_color = Some(self.color32(idx::TEXT));
        v.weak_text_color = Some(self.color32(idx::MUTED));
        v.hyperlink_color = self.color32(idx::ACCENT);
        v.warn_fg_color = self.color32(idx::WARN);
        v.error_fg_color = self.color32(idx::ERR);
        v.window_stroke = Stroke::new(1.0, self.color32(idx::BORDER));
        let (selection, selected_text) = self.input_selection();
        v.selection.bg_fill = selection.to_color32();
        v.selection.stroke = Stroke::new(1.0, selected_text.to_color32());
        v.text_cursor.stroke = Stroke::new(1.4, self.color32(idx::ACCENT));

        v.widgets.noninteractive.bg_fill = self.color32(idx::PANEL);
        v.widgets.noninteractive.weak_bg_fill = self.color32(idx::SUB_CARD);
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, self.color32(idx::BORDER));
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, self.color32(idx::TEXT));

        v.widgets.inactive.bg_fill = self.color32(idx::BUTTON_BG);
        v.widgets.inactive.weak_bg_fill = self.color32(idx::BUTTON_BG);
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, self.color32(idx::CONTROL_BORDER));
        v.widgets.inactive.fg_stroke = Stroke::new(1.0, self.color32(idx::TEXT));

        v.widgets.hovered.bg_fill = self.color32(idx::HOVER);
        v.widgets.hovered.weak_bg_fill = self.color32(idx::HOVER);
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, self.color32(idx::ACCENT));
        v.widgets.hovered.fg_stroke = Stroke::new(1.0, self.color32(idx::TEXT));

        v.widgets.active.bg_fill = self.color32(idx::ACCENT);
        v.widgets.active.weak_bg_fill = self.color32(idx::ACCENT);
        v.widgets.active.bg_stroke = Stroke::new(1.0, self.color32(idx::ACCENT));
        // NOTE: egui's `Visuals::strong_text_color()` reads `widgets.active.fg_stroke.color`!
        v.widgets.active.fg_stroke = Stroke::new(1.5, self.color32(idx::TEXT));

        let btn_radius = CornerRadius::same(8);
        v.text_edit_bg_color = Some(self.color32(idx::INPUT_BG));
        v.window_corner_radius = CornerRadius::same(12);
        v.menu_corner_radius = CornerRadius::same(10);
        v.popup_shadow = if shadows_enabled {
            let shadow_alpha = if is_dark { 96 } else { 32 };
            Shadow {
                offset: [0, 4],
                blur: 14,
                spread: 0,
                color: Color32::from_black_alpha(shadow_alpha),
            }
        } else {
            Shadow::NONE
        };
        v.window_shadow = v.popup_shadow;

        v.widgets.noninteractive.corner_radius = CornerRadius::same(10);
        v.widgets.inactive.corner_radius = btn_radius;
        v.widgets.hovered.corner_radius = btn_radius;
        v.widgets.active.corner_radius = btn_radius;
        v.widgets.open.bg_fill = self.color32(idx::SEL_BG);
        v.widgets.open.weak_bg_fill = self.color32(idx::HOVER);
        v.widgets.open.bg_stroke = Stroke::new(1.0, self.color32(idx::ACCENT));
        v.widgets.open.fg_stroke = Stroke::new(1.0, self.color32(idx::TEXT));
        v.widgets.open.corner_radius = btn_radius;

        let mut style = Style {
            visuals: v,
            ..(*ctx.global_style()).clone()
        };
        let text_styles: BTreeMap<TextStyle, FontId> = [
            (
                TextStyle::Heading,
                FontId::new((base_fs + 3.0).min(28.0), FontFamily::Proportional),
            ),
            (
                TextStyle::Body,
                FontId::new(base_fs, FontFamily::Proportional),
            ),
            (
                TextStyle::Button,
                FontId::new((base_fs - 0.5).max(9.0), FontFamily::Proportional),
            ),
            (
                TextStyle::Monospace,
                FontId::new(base_fs, FontFamily::Monospace),
            ),
            (
                TextStyle::Small,
                FontId::new((base_fs - 1.5).max(8.5), FontFamily::Proportional),
            ),
        ]
        .into();
        style.text_styles = text_styles;
        crate::input::install(ctx, &mut style, base_fs);
        style.spacing.item_spacing = vec2(7.0, 5.0);
        style.spacing.button_padding = vec2(9.0, 4.0);
        style.spacing.interact_size.y = (base_fs + 15.0).clamp(24.0, 36.0);
        style.spacing.window_margin = Margin::same(10);
        // Zero-width-allocation floating thin scrollbar matching WPF's 6px non-reflowing ScrollViewer:
        // prevents cards/borders from jumping horizontally whenever a collapsible section toggles scrolling!
        let mut scroll = egui::style::ScrollStyle::floating();
        scroll.floating = true;
        scroll.bar_width = 5.0;
        scroll.floating_width = 4.0;
        scroll.floating_allocated_width = 0.0;
        scroll.bar_inner_margin = 0.0;
        scroll.bar_outer_margin = 1.0;
        style.spacing.scroll = scroll;

        let target_theme = if is_dark {
            egui::Theme::Dark
        } else {
            egui::Theme::Light
        };
        ctx.set_style_of(target_theme, style);
        ctx.set_theme(target_theme);
    }

    /// Restore from `UiSettingsFile` following exact `Appearance.RestoreBatch` & Section 5.5 rules:
    /// 1. Establish base from `ActivePresetName`.
    /// 2. Apply explicit base tokens (preferring `Tx`/`Rx`, falling back to legacy `TxColor`/`RxColor`).
    /// 3. Derive missing 12 highlight/terminal/wave tokens from the restored base colors.
    /// 4. Overlay any explicitly saved 12 tokens without clobbering user choices.
    /// 5. If `ToolsBg` is absent and `TemplateBg` was explicitly customized, inherit `TemplateBg`.
    #[must_use]
    pub fn from_ui_settings(s: &UiSettingsFile) -> Self {
        let mut pal =
            Self::from_preset_name(s.active_preset_name.as_deref().unwrap_or("iOS 浅色"));
        let pre_template_bg = pal.colors[idx::TEMPLATE_BG];

        // Apply base (non-12-derived) tokens first
        let base_opts: [(usize, &Option<String>); 40] = [
            (idx::MAIN_BG, &s.main_bg),
            (idx::TERMINAL_BG, &s.terminal_bg),
            (idx::CHART_BG, &s.chart_bg),
            (idx::TEMPLATE_BG, &s.template_bg),
            (idx::TOOLS_BG, &s.tools_bg),
            (idx::BAR_BG, &s.bar_bg),
            (idx::POP_BG, &s.pop_bg),
            (idx::PANEL, &s.panel),
            (idx::SUB_CARD, &s.sub_card),
            (idx::INPUT_BG, &s.input_bg),
            (idx::SEL_BG, &s.sel_bg),
            (idx::BUTTON_BG, &s.button_bg),
            (idx::BORDER, &s.border),
            (idx::CONTROL_BORDER, &s.control_border),
            (idx::SEPARATOR, &s.separator),
            (idx::FILL, &s.fill),
            (idx::FILL2, &s.fill2),
            (idx::SEG_BG, &s.seg_bg),
            (idx::SEG_ACTIVE, &s.seg_active),
            (idx::SW_ON, &s.sw_on),
            (idx::SW_OFF, &s.sw_off),
            (idx::TEXT, &s.text),
            (idx::MUTED, &s.muted),
            (idx::ACCENT, &s.accent),
            (idx::ACCENT_FG, &s.accent_fg),
            (idx::TINT_TEXT, &s.tint_text),
            (idx::TINT_BG, &s.tint_bg),
            (idx::HOVER, &s.hover),
            (idx::SELECTED, &s.selected),
            (idx::TX, &s.tx),
            (idx::RX, &s.rx),
            (idx::AUTO, &s.auto),
            (idx::CMD, &s.cmd),
            (idx::TAIL, &s.tail),
            (idx::OK, &s.ok),
            (idx::WARN, &s.warn),
            (idx::ERR, &s.err),
            (idx::TERM_CONTENT_BG, &s.term_content_bg),
            (idx::TERM_TEXT, &s.term_text),
            (idx::TERM_MUTED, &s.term_muted),
        ];

        for (i, opt) in base_opts {
            if let Some(hex) = opt.as_deref()
                && let Some(c) = ARGBColor::parse_hex(hex)
            {
                pal.colors[i] = c;
            }
        }

        // Legacy TxColor / RxColor aliases when new keys absent
        if s.tx.is_none()
            && let Some(hex) = s.tx_color.as_deref()
            && let Some(c) = ARGBColor::parse_hex(hex)
        {
            pal.colors[idx::TX] = c;
        }
        if s.rx.is_none()
            && let Some(hex) = s.rx_color.as_deref()
            && let Some(c) = ARGBColor::parse_hex(hex)
        {
            pal.colors[idx::RX] = c;
        }

        // Legacy ControlBorder / Separator derivation when Border customized without explicit derived borders
        if s.border.is_some() {
            let dark = pal.is_dark_theme();
            if s.control_border.is_none() {
                pal.colors[idx::CONTROL_BORDER] =
                    compute_derived_control_border(pal.colors[idx::BORDER], dark);
            }
            if s.separator.is_none() {
                pal.colors[idx::SEPARATOR] =
                    compute_derived_separator(pal.colors[idx::BORDER], dark);
            }
        }

        // Legacy ToolsBg fallback to customized TemplateBg
        if s.tools_bg.is_none() && pal.colors[idx::TEMPLATE_BG] != pre_template_bg {
            pal.colors[idx::TOOLS_BG] = pal.colors[idx::TEMPLATE_BG];
        }

        // Compute derived defaults for the 12 newer tokens from the restored base colors
        let derived = pal.compute_current_derived_12();
        pal.colors[idx::FILTER_MATCH_BG] = derived.filter_match_bg;
        pal.colors[idx::FILTER_MATCH_ROW_BG] = derived.filter_match_row_bg;
        pal.colors[idx::FIND_MATCH_BG] = derived.find_match_bg;
        pal.colors[idx::FIND_CURRENT_BG] = derived.find_current_bg;
        pal.colors[idx::FIND_CURRENT_BORDER] = derived.find_current_border;
        pal.colors[idx::OK_BG] = derived.ok_bg;
        pal.colors[idx::DANGER_BG] = derived.danger_bg;
        pal.colors[idx::WARN_BG] = derived.warn_bg;
        pal.colors[idx::TERM_CURSOR] = derived.term_cursor;
        pal.colors[idx::TERM_TAB_STRIP_BG] = derived.term_tab_strip_bg;
        pal.colors[idx::WAVE_RX] = derived.wave_rx;
        pal.colors[idx::WAVE_TX] = derived.wave_tx;

        // Overlay explicit saved 12 tokens (never overwritten by derived values)
        let derived_opts: [(usize, &Option<String>); 12] = [
            (idx::FILTER_MATCH_BG, &s.filter_match_bg_hex),
            (idx::FILTER_MATCH_ROW_BG, &s.filter_match_row_bg_hex),
            (idx::FIND_MATCH_BG, &s.find_match_bg_hex),
            (idx::FIND_CURRENT_BG, &s.find_current_bg_hex),
            (idx::FIND_CURRENT_BORDER, &s.find_current_border_hex),
            (idx::OK_BG, &s.ok_bg_hex),
            (idx::DANGER_BG, &s.danger_bg_hex),
            (idx::WARN_BG, &s.warn_bg_hex),
            (idx::TERM_CURSOR, &s.term_cursor_hex),
            (idx::TERM_TAB_STRIP_BG, &s.term_tab_strip_bg_hex),
            (idx::WAVE_RX, &s.wave_rx_hex),
            (idx::WAVE_TX, &s.wave_tx_hex),
        ];
        for (i, opt) in derived_opts {
            if let Some(hex) = opt.as_deref()
                && let Some(c) = ARGBColor::parse_hex(hex)
            {
                pal.colors[i] = c;
            }
        }

        pal.ui_font_family = s.ui_font_family.clone().unwrap_or_default();
        pal.ui_font_size = s.ui_font_size.clone().unwrap_or_default();
        pal
    }

    /// Write all 52 non-premultiplied ARGB tokens + legacy `TxColor`/`RxColor` aliases + font prefs into `UiSettingsFile`.
    pub fn write_to_ui_settings(&self, s: &mut UiSettingsFile) {
        s.active_preset_name = Some(self.active_preset.clone());
        let h = |i: usize| Some(self.colors[i].to_hex());
        s.main_bg = h(idx::MAIN_BG);
        s.terminal_bg = h(idx::TERMINAL_BG);
        s.chart_bg = h(idx::CHART_BG);
        s.template_bg = h(idx::TEMPLATE_BG);
        s.tools_bg = h(idx::TOOLS_BG);
        s.bar_bg = h(idx::BAR_BG);
        s.pop_bg = h(idx::POP_BG);
        s.panel = h(idx::PANEL);
        s.sub_card = h(idx::SUB_CARD);
        s.input_bg = h(idx::INPUT_BG);
        s.sel_bg = h(idx::SEL_BG);
        s.button_bg = h(idx::BUTTON_BG);
        s.border = h(idx::BORDER);
        s.control_border = h(idx::CONTROL_BORDER);
        s.separator = h(idx::SEPARATOR);
        s.fill = h(idx::FILL);
        s.fill2 = h(idx::FILL2);
        s.seg_bg = h(idx::SEG_BG);
        s.seg_active = h(idx::SEG_ACTIVE);
        s.sw_on = h(idx::SW_ON);
        s.sw_off = h(idx::SW_OFF);
        s.text = h(idx::TEXT);
        s.muted = h(idx::MUTED);
        s.accent = h(idx::ACCENT);
        s.accent_fg = h(idx::ACCENT_FG);
        s.tint_text = h(idx::TINT_TEXT);
        s.tint_bg = h(idx::TINT_BG);
        s.hover = h(idx::HOVER);
        s.selected = h(idx::SELECTED);
        s.filter_match_bg_hex = h(idx::FILTER_MATCH_BG);
        s.filter_match_row_bg_hex = h(idx::FILTER_MATCH_ROW_BG);
        s.find_match_bg_hex = h(idx::FIND_MATCH_BG);
        s.find_current_bg_hex = h(idx::FIND_CURRENT_BG);
        s.find_current_border_hex = h(idx::FIND_CURRENT_BORDER);
        s.ok_bg_hex = h(idx::OK_BG);
        s.danger_bg_hex = h(idx::DANGER_BG);
        s.warn_bg_hex = h(idx::WARN_BG);
        s.tx = h(idx::TX);
        s.rx = h(idx::RX);
        s.tx_color = h(idx::TX);
        s.rx_color = h(idx::RX);
        s.auto = h(idx::AUTO);
        s.cmd = h(idx::CMD);
        s.tail = h(idx::TAIL);
        s.ok = h(idx::OK);
        s.warn = h(idx::WARN);
        s.err = h(idx::ERR);
        s.wave_rx_hex = h(idx::WAVE_RX);
        s.wave_tx_hex = h(idx::WAVE_TX);
        s.term_content_bg = h(idx::TERM_CONTENT_BG);
        s.term_text = h(idx::TERM_TEXT);
        s.term_muted = h(idx::TERM_MUTED);
        s.term_cursor_hex = h(idx::TERM_CURSOR);
        s.term_tab_strip_bg_hex = h(idx::TERM_TAB_STRIP_BG);
        s.ui_font_family = Some(self.ui_font_family.clone());
        s.ui_font_size = Some(self.ui_font_size.clone());
    }

    #[must_use]
    pub fn compute_current_derived_12(&self) -> Derived12Tokens {
        compute_derived_12_core(
            Some(&self.active_preset),
            self.colors[idx::MAIN_BG],
            self.colors[idx::PANEL],
            self.colors[idx::FILL],
            self.colors[idx::TEXT],
            self.colors[idx::ACCENT],
            self.colors[idx::WARN],
            self.colors[idx::OK],
            self.colors[idx::ERR],
            self.colors[idx::TX],
            self.colors[idx::TERM_CONTENT_BG],
            self.colors[idx::TERM_TEXT],
        )
    }
}

// ---------- Color math, WCAG contrast & HSV helpers (1:1 with Appearance.cs & QuickColorPopover.cs) ----------

#[must_use]
pub fn blend_over(fg: ARGBColor, opaque_bg: ARGBColor) -> ARGBColor {
    if fg.a == 255 {
        return fg.opaque();
    }
    let a = f64::from(fg.a) / 255.0;
    let inv = 1.0 - a;
    ARGBColor::rgb(
        (f64::from(fg.r) * a + f64::from(opaque_bg.r) * inv)
            .round()
            .clamp(0.0, 255.0) as u8,
        (f64::from(fg.g) * a + f64::from(opaque_bg.g) * inv)
            .round()
            .clamp(0.0, 255.0) as u8,
        (f64::from(fg.b) * a + f64::from(opaque_bg.b) * inv)
            .round()
            .clamp(0.0, 255.0) as u8,
    )
}

#[must_use]
pub fn relative_luminance(c: ARGBColor) -> f64 {
    fn linear(ch: u8) -> f64 {
        let s = f64::from(ch) / 255.0;
        if s <= 0.03928 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    }
    0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
}

#[must_use]
pub fn contrast_ratio(a: ARGBColor, b: ARGBColor) -> f64 {
    let l1 = relative_luminance(a);
    let l2 = relative_luminance(b);
    if l1 > l2 {
        (l1 + 0.05) / (l2 + 0.05)
    } else {
        (l2 + 0.05) / (l1 + 0.05)
    }
}

#[must_use]
pub fn darken(c: ARGBColor, factor: f64) -> ARGBColor {
    ARGBColor::rgb(
        (f64::from(c.r) * (1.0 - factor)).round().clamp(0.0, 255.0) as u8,
        (f64::from(c.g) * (1.0 - factor)).round().clamp(0.0, 255.0) as u8,
        (f64::from(c.b) * (1.0 - factor)).round().clamp(0.0, 255.0) as u8,
    )
}

#[must_use]
pub fn lighten(c: ARGBColor, factor: f64) -> ARGBColor {
    ARGBColor::rgb(
        (f64::from(c.r) + (255.0 - f64::from(c.r)) * factor)
            .round()
            .clamp(0.0, 255.0) as u8,
        (f64::from(c.g) + (255.0 - f64::from(c.g)) * factor)
            .round()
            .clamp(0.0, 255.0) as u8,
        (f64::from(c.b) + (255.0 - f64::from(c.b)) * factor)
            .round()
            .clamp(0.0, 255.0) as u8,
    )
}

#[must_use]
fn mix_rgb(a: ARGBColor, b: ARGBColor, factor: f64) -> ARGBColor {
    ARGBColor::rgb(
        (f64::from(a.r) + (f64::from(b.r) - f64::from(a.r)) * factor)
            .round()
            .clamp(0.0, 255.0) as u8,
        (f64::from(a.g) + (f64::from(b.g) - f64::from(a.g)) * factor)
            .round()
            .clamp(0.0, 255.0) as u8,
        (f64::from(a.b) + (f64::from(b.b) - f64::from(a.b)) * factor)
            .round()
            .clamp(0.0, 255.0) as u8,
    )
}

#[must_use]
pub fn compute_derived_control_border(border: ARGBColor, is_dark: bool) -> ARGBColor {
    if border.a < 255 {
        ARGBColor::argb(border.a.saturating_add(18), border.r, border.g, border.b)
    } else if is_dark {
        lighten(border, 0.16)
    } else {
        darken(border, 0.14)
    }
}

#[must_use]
pub fn compute_derived_separator(border: ARGBColor, is_dark: bool) -> ARGBColor {
    if border.a < 255 {
        ARGBColor::argb(border.a.saturating_sub(10).max(14), border.r, border.g, border.b)
    } else if is_dark {
        darken(border, 0.18)
    } else {
        lighten(border, 0.42)
    }
}

#[must_use]
pub fn compute_default_term_tab_strip_bg(term_bg: ARGBColor) -> ARGBColor {
    let dark = term_bg.is_dark_luma();
    let mut strip = if dark {
        lighten(term_bg, 0.125)
    } else {
        darken(term_bg, 0.085)
    };
    if dark && strip.r < 34 && strip.g < 34 && strip.b < 34 {
        strip = ARGBColor::rgb(0x24, 0x24, 0x24);
    }
    strip
}

#[must_use]
pub fn ensure_contrast_color(fg: ARGBColor, opaque_bg: ARGBColor, min_ratio: f64) -> ARGBColor {
    let solid = fg.opaque();
    if contrast_ratio(solid, opaque_bg) >= min_ratio {
        return solid;
    }
    let light_bg = relative_luminance(opaque_bg) > 0.42;
    let anchor = if light_bg {
        ARGBColor::rgb(0, 0, 0)
    } else {
        ARGBColor::rgb(255, 255, 255)
    };
    let mut lo = 0.0;
    let mut hi = 1.0;
    let mut best = anchor;
    for _ in 0..14 {
        let mid = (lo + hi) * 0.5;
        let cand = mix_rgb(solid, anchor, mid);
        if contrast_ratio(cand, opaque_bg) >= min_ratio {
            best = cand;
            hi = mid;
        } else {
            lo = mid;
        }
    }
    best
}

/// High-contrast solid badge pair (e.g. terminal tab `MAIN`/`SSH`/`TELNET`/`PS`/`RTT`).
#[must_use]
pub fn pick_high_contrast_badge_colors(raw_bg: ARGBColor, min_ratio: f64) -> (ARGBColor, ARGBColor) {
    let dark_fg = ARGBColor::rgb(0x11, 0x18, 0x27);
    let white_fg = ARGBColor::rgb(255, 255, 255);
    let solid_bg = raw_bg.opaque();
    let fg = if relative_luminance(solid_bg) > 0.25 {
        dark_fg
    } else {
        white_fg
    };
    if contrast_ratio(fg, solid_bg) >= min_ratio {
        return (solid_bg, fg);
    }
    let adjusted = ensure_contrast_color(solid_bg, fg, min_ratio);
    (adjusted, fg)
}

#[must_use]
fn is_high_contrast_theme(
    active_preset_name: Option<&str>,
    panel_bg: ARGBColor,
    text_color: ARGBColor,
) -> bool {
    if active_preset_name.is_some_and(|n| n.eq_ignore_ascii_case("高对比")) {
        return true;
    }
    let opaque_panel = panel_bg.opaque();
    contrast_ratio(blend_over(text_color, opaque_panel), opaque_panel) >= 19.0
        && relative_luminance(opaque_panel) < 0.01
}

/// Exact port of `Appearance.ComputeHighlightPalette` ensuring WCAG >= 4.5:1 (>= 7.0:1 for High Contrast)
/// across Panel, Fill, Filter, Row-Filter, and Dual Filter+Find overlap.
#[must_use]
pub fn compute_highlight_palette(
    panel: ARGBColor,
    fill: ARGBColor,
    text: ARGBColor,
    accent: ARGBColor,
    warn: ARGBColor,
    is_dark: bool,
    is_high_contrast: bool,
) -> HighlightPalette {
    let opaque_panel = panel.opaque();
    let opaque_fill = blend_over(fill, opaque_panel);
    let opaque_text = blend_over(text, opaque_panel);
    let opaque_accent = accent.opaque();
    let opaque_warn = warn.opaque();

    let min_text_ratio = if is_high_contrast { 7.0 } else { 4.6 };

    let filter_rgb = if is_dark {
        darken(opaque_accent, 0.18)
    } else {
        opaque_accent
    };
    let filter_desired_a = if is_high_contrast {
        0x50
    } else if is_dark {
        0x4A
    } else {
        0x2E
    };
    let row_desired_a = if is_high_contrast {
        0x24
    } else if is_dark {
        0x1E
    } else {
        0x10
    };
    let filter_match_bg = clamp_under_text_alpha(
        filter_rgb,
        filter_desired_a,
        0x0A,
        opaque_text,
        opaque_panel,
        min_text_ratio,
    );
    let filter_match_row_bg = clamp_under_text_alpha(
        filter_rgb,
        row_desired_a,
        0x06,
        opaque_text,
        opaque_panel,
        min_text_ratio,
    );

    let filter_over_panel = blend_over(filter_match_bg, opaque_panel);
    let filter_over_row = blend_over(filter_match_bg, blend_over(filter_match_row_bg, opaque_panel));

    let warm_gold = ARGBColor::rgb(255, 206, 36);
    let warm_orange = ARGBColor::rgb(255, 146, 0);
    let find_other_rgb = if is_high_contrast {
        ARGBColor::rgb(255, 214, 0)
    } else if is_dark {
        mix_rgb(opaque_warn, warm_gold, 0.40)
    } else {
        mix_rgb(opaque_warn, warm_gold, 0.65)
    };
    let find_current_rgb = if is_high_contrast {
        ARGBColor::rgb(255, 162, 0)
    } else if is_dark {
        mix_rgb(opaque_warn, warm_orange, 0.35)
    } else {
        mix_rgb(opaque_warn, warm_orange, 0.45)
    };

    let find_current_desired_a = if is_high_contrast {
        0x44
    } else if is_dark {
        0x4A
    } else {
        0x5A
    };
    let find_other_desired_a = if is_high_contrast {
        0x30
    } else if is_dark {
        0x34
    } else {
        0x42
    };

    let find_current_bg = clamp_over_text_alpha(
        find_current_rgb,
        find_current_desired_a,
        0x0C,
        opaque_text,
        opaque_panel,
        opaque_fill,
        filter_over_panel,
        filter_over_row,
        min_text_ratio,
    );

    let other_max_a = find_other_desired_a.min(find_current_bg.a.saturating_sub(14).max(0x0C));
    let find_match_bg = clamp_over_text_alpha(
        find_other_rgb,
        other_max_a,
        0x0A,
        opaque_text,
        opaque_panel,
        opaque_fill,
        filter_over_panel,
        filter_over_row,
        min_text_ratio,
    );

    let border_base = if is_high_contrast {
        ARGBColor::rgb(255, 215, 0)
    } else if is_dark {
        mix_rgb(opaque_warn, ARGBColor::rgb(255, 179, 25), 0.40)
    } else {
        mix_rgb(opaque_warn, ARGBColor::rgb(214, 98, 0), 0.50)
    };
    let border_min_ratio = if is_high_contrast {
        9.0
    } else if is_dark {
        6.5
    } else {
        3.8
    };
    let find_current_border = ensure_contrast_color(border_base, opaque_panel, border_min_ratio);

    HighlightPalette {
        filter_match_bg,
        filter_match_row_bg,
        find_match_bg,
        find_current_bg,
        find_current_border,
    }
}

fn clamp_under_text_alpha(
    rgb: ARGBColor,
    desired_alpha: u8,
    min_alpha: u8,
    opaque_text: ARGBColor,
    opaque_bg: ARGBColor,
    min_ratio: f64,
) -> ARGBColor {
    let base_ratio = contrast_ratio(opaque_text, opaque_bg);
    let target = if base_ratio < min_ratio {
        (base_ratio * 0.92).max(1.0)
    } else {
        min_ratio
    };
    for a in (min_alpha..=desired_alpha).rev() {
        let cand = ARGBColor::argb(a, rgb.r, rgb.g, rgb.b);
        if contrast_ratio(opaque_text, blend_over(cand, opaque_bg)) >= target {
            return cand;
        }
    }
    ARGBColor::argb(min_alpha, rgb.r, rgb.g, rgb.b)
}

#[allow(clippy::too_many_arguments)]
fn clamp_over_text_alpha(
    rgb: ARGBColor,
    desired_alpha: u8,
    min_alpha: u8,
    opaque_text: ARGBColor,
    bg_panel: ARGBColor,
    bg_fill: ARGBColor,
    bg_filter: ARGBColor,
    bg_row_filter: ARGBColor,
    min_ratio: f64,
) -> ARGBColor {
    let eff = |fg: ARGBColor, bg: ARGBColor| {
        let cr = contrast_ratio(fg, bg);
        if cr < min_ratio {
            (cr * 0.90).max(1.0)
        } else {
            min_ratio
        }
    };
    let t_panel = eff(opaque_text, bg_panel);
    let t_fill = eff(opaque_text, bg_fill);
    let t_filter = eff(opaque_text, bg_filter);
    let t_row = eff(opaque_text, bg_row_filter);

    for a in (min_alpha..=desired_alpha).rev() {
        let cand = ARGBColor::argb(a, rgb.r, rgb.g, rgb.b);
        let blended_text = blend_over(cand, opaque_text);
        if contrast_ratio(blended_text, blend_over(cand, bg_panel)) >= t_panel
            && contrast_ratio(blended_text, blend_over(cand, bg_fill)) >= t_fill
            && contrast_ratio(blended_text, blend_over(cand, bg_filter)) >= t_filter
            && contrast_ratio(blended_text, blend_over(cand, bg_row_filter)) >= t_row
        {
            return cand;
        }
    }
    ARGBColor::argb(min_alpha, rgb.r, rgb.g, rgb.b)
}

#[allow(clippy::too_many_arguments)]
fn compute_derived_12_core(
    preset_name: Option<&str>,
    main_bg: ARGBColor,
    panel: ARGBColor,
    fill: ARGBColor,
    text: ARGBColor,
    accent: ARGBColor,
    warn: ARGBColor,
    ok: ARGBColor,
    err: ARGBColor,
    tx: ARGBColor,
    term_content_bg: ARGBColor,
    term_text: ARGBColor,
) -> Derived12Tokens {
    let dark = main_bg.is_dark_luma();
    let is_hc = is_high_contrast_theme(preset_name, panel, text);
    let hl = compute_highlight_palette(panel, fill, text, accent, warn, dark, is_hc);
    Derived12Tokens {
        filter_match_bg: hl.filter_match_bg,
        filter_match_row_bg: hl.filter_match_row_bg,
        find_match_bg: hl.find_match_bg,
        find_current_bg: hl.find_current_bg,
        find_current_border: hl.find_current_border,
        ok_bg: ARGBColor::argb(if dark { 0x34 } else { 0x20 }, ok.r, ok.g, ok.b),
        danger_bg: ARGBColor::argb(if dark { 0x34 } else { 0x1E }, err.r, err.g, err.b),
        warn_bg: ARGBColor::argb(if dark { 0x32 } else { 0x22 }, warn.r, warn.g, warn.b),
        term_cursor: term_text,
        term_tab_strip_bg: compute_default_term_tab_strip_bg(term_content_bg),
        wave_rx: tx,
        wave_tx: warn,
    }
}

/// Convert RGB to HSV (`h` in `[0, 360)`, `s` in `[0, 1]`, `v` in `[0, 1]`).
#[must_use]
pub fn rgb_to_hsv(c: ARGBColor) -> (f64, f64, f64) {
    let r = f64::from(c.r) / 255.0;
    let g = f64::from(c.g) / 255.0;
    let b = f64::from(c.b) / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d < 1e-6 {
        0.0
    } else if (max - r).abs() < 1e-6 {
        60.0 * (((g - b) / d).rem_euclid(6.0))
    } else if (max - g).abs() < 1e-6 {
        60.0 * (((b - r) / d) + 2.0)
    } else {
        60.0 * (((r - g) / d) + 4.0)
    };
    let s = if max < 1e-6 { 0.0 } else { d / max };
    (h, s, max)
}

/// Convert HSV (`h` in `[0, 360)`, `s, v` in `[0, 1]`) + explicit alpha to `ARGBColor`.
#[must_use]
pub fn hsv_to_argb(h: f64, s: f64, v: f64, alpha: u8) -> ARGBColor {
    let h = h.rem_euclid(360.0);
    let s = s.clamp(0.0, 1.0);
    let v = v.clamp(0.0, 1.0);
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;
    let (r1, g1, b1) = if h < 60.0 {
        (c, x, 0.0)
    } else if h < 120.0 {
        (x, c, 0.0)
    } else if h < 180.0 {
        (0.0, c, x)
    } else if h < 240.0 {
        (0.0, x, c)
    } else if h < 300.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    ARGBColor::argb(
        alpha,
        ((r1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((g1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((b1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
    )
}

/// Exact port of `QuickColorPopover.EnsureChromaticForHuePick`:
/// when dragging the rainbow Hue slider on a near-gray or black color (e.g. `#D6D9E0` with S=4.5%
/// or pure black with S=0, V=0), lift S >= 0.72 and V >= 0.70 so the chosen hue becomes vivid,
/// while leaving already chromatic colors untouched!
pub fn ensure_chromatic_for_hue_pick(s: &mut f64, v: &mut f64) {
    if *s < 0.18 {
        *s = 0.72;
    }
    if *v < 0.20 {
        *v = 0.70;
    }
}

/// Exact port of `TerminalView.DeriveAnsiBrightWhite`:
/// harmonizes ANSI bright white (`97`) with `TermText` while preserving its alpha channel
/// and avoiding white-on-light-background invisibility.
#[must_use]
pub fn derive_ansi_bright_white(term_fg: ARGBColor, term_bg: ARGBColor) -> ARGBColor {
    let dark_bg = term_bg.is_dark_luma();
    if dark_bg {
        let boosted = lighten(term_fg.opaque(), 0.25);
        ARGBColor::argb(term_fg.a, boosted.r, boosted.g, boosted.b)
    } else {
        // On light backgrounds, bright white stays readable dark (do not wash out to pale white)
        let deepened = darken(term_fg.opaque(), 0.15);
        ARGBColor::argb(term_fg.a, deepened.r, deepened.g, deepened.b)
    }
}

fn p(hex: &str) -> ARGBColor {
    ARGBColor::parse_hex(hex).expect("valid builtin preset hex")
}

/// All 6 built-in presets ported verbatim from `Appearance.cs` with dynamically derived 12 tokens.
#[must_use]
pub fn builtin_presets() -> Vec<PalettePreset> {
    vec![
        build_preset(
            "iOS 浅色",
            "推荐",
            "#F2F2F7", "#F2F2F7", "#F2F2F7", "#F2F2F7", "#F2F2F7", "#E0F9F9FB", "#FFFFFF",
            "#FFFFFF", "#F7F7FA", "#FFFFFF", "#FFFFFF", "#EFEFF4", "#243C3C43", "#333C3C43",
            "#1A3C3C43", "#1C767680", "#2E767680", "#1F767680", "#FFFFFF", "#34C759", "#D1D1D6",
            "#1C1C1E", "#6C6C70", "#007AFF", "#FFFFFF", "#007AFF", "#1F007AFF", "#12007AFF", "#26007AFF",
            "#007AFF", "#1C1C1E", "#FF2D55", "#AF52DE", "#D97706", "#28A745", "#E08200", "#FF3B30",
            "#16161A", "#D6D9E0", "#8E8E93",
        ),
        build_preset(
            "iOS 深色",
            "新",
            "#111114", "#111114", "#111114", "#111114", "#111114", "#E01C1C1F", "#222226",
            "#1C1C1F", "#242428", "#252529", "#252529", "#2C2C30", "#1CFFFFFF", "#2EFFFFFF",
            "#14FFFFFF", "#3D787880", "#57787880", "#3D767680", "#3A3A3E", "#30D158", "#39393D",
            "#F5F5F7", "#98989F", "#0A84FF", "#FFFFFF", "#66B8FF", "#380A84FF", "#10FFFFFF", "#470A84FF",
            "#5AC8FA", "#F2F2F7", "#FF5C8D", "#C878FF", "#FFB340", "#30D158", "#FF9F0A", "#FF5449",
            "#0E0E11", "#E2E5EC", "#8E8E93",
        ),
        build_preset(
            "经典浅色",
            "",
            "#F4F4F4", "#F4F4F4", "#F4F4F4", "#F4F4F4", "#F4F4F4", "#F6F6F6", "#FFFFFF",
            "#FFFFFF", "#F7F7F7", "#FFFFFF", "#FFFFFF", "#F0F0F0", "#D4D4D4", "#BCBCBC",
            "#E5E5E5", "#ECECEE", "#E0E2E6", "#E6E7EA", "#FFFFFF", "#34C759", "#CCCCCC",
            "#1E1E1E", "#5A5A5A", "#0078D7", "#FFFFFF", "#0078D7", "#210078D7", "#E8F2FC", "#CFE4FA",
            "#0078D7", "#1E1E1E", "#AD1457", "#8E24AA", "#B35900", "#2E7D32", "#C87A00", "#C62828",
            "#1E1E1E", "#D4D4D4", "#8A8A8A",
        ),
        build_preset(
            "深色夜间",
            "",
            "#232326", "#232326", "#232326", "#232326", "#232326", "#2A2A2E", "#2E2E33",
            "#2D2D30", "#26262A", "#252529", "#252529", "#3E3E42", "#424248", "#56565E",
            "#38383E", "#3A3A40", "#484850", "#36363C", "#4E4E56", "#30D158", "#4A4A52",
            "#E8E8E8", "#A0A0A8", "#0A84FF", "#FFFFFF", "#58A6FF", "#380A84FF", "#38414C", "#264F78",
            "#58A6FF", "#E8E8E8", "#F48FB1", "#C586C0", "#CE9178", "#4EC97A", "#E5A50A", "#F14C4C",
            "#1E1E1E", "#DCDCDC", "#909098",
        ),
        build_preset(
            "护眼绿",
            "",
            "#E6F2E6", "#E6F2E6", "#E6F2E6", "#E6F2E6", "#E6F2E6", "#EDF7ED", "#F4FBF4",
            "#F4FBF4", "#EBF6EB", "#F8FDF8", "#F8FDF8", "#DCECDC", "#B2D4B5", "#8EBC93",
            "#D0E6D2", "#DFEFDF", "#CFE5D0", "#D8EAD9", "#F7FDF7", "#28A745", "#B8D4BA",
            "#1C361E", "#537356", "#28A745", "#FFFFFF", "#1F883D", "#2428A745", "#D5ECD6", "#BEE0C0",
            "#1F6FB2", "#1C361E", "#A4336B", "#7B3FA0", "#9A5B00", "#1E7B3C", "#C27D00", "#C92A2A",
            "#1E1E1E", "#D8E2D8", "#8CA08E",
        ),
        build_preset(
            "高对比",
            "",
            "#000000", "#000000", "#000000", "#000000", "#000000", "#000000", "#0A0A0A",
            "#0A0A0A", "#121212", "#000000", "#000000", "#1A1A1A", "#FFFFFF", "#FFFFFF",
            "#666666", "#1F1F1F", "#333333", "#1A1A1A", "#005A9E", "#30D158", "#444444",
            "#FFFFFF", "#D0D0D0", "#0A95FF", "#FFFFFF", "#66C2FF", "#520A95FF", "#1F3A52", "#005A9E",
            "#4FC3FF", "#FFFFFF", "#FF8AD8", "#FF7BFF", "#FFB86B", "#3FF23F", "#FFD700", "#FF5C5C",
            "#000000", "#FFFFFF", "#C8C8C8",
        ),
    ]
}

#[allow(clippy::too_many_arguments)]
fn build_preset(
    name: &'static str,
    badge: &'static str,
    main_bg: &str, terminal_bg: &str, chart_bg: &str, template_bg: &str, tools_bg: &str, bar_bg: &str, pop_bg: &str,
    panel: &str, sub_card: &str, input_bg: &str, sel_bg: &str, button_bg: &str, border: &str, control_border: &str,
    separator: &str, fill: &str, fill2: &str, seg_bg: &str, seg_active: &str, sw_on: &str, sw_off: &str,
    text: &str, muted: &str, accent: &str, accent_fg: &str, tint_text: &str, tint_bg: &str, hover: &str, selected: &str,
    tx: &str, rx: &str, auto: &str, cmd: &str, tail: &str, ok: &str, warn: &str, err: &str,
    term_content_bg: &str, term_text: &str, term_muted: &str,
) -> PalettePreset {
    let d = compute_derived_12_core(
        Some(name),
        p(main_bg), p(panel), p(fill), p(text), p(accent),
        p(warn), p(ok), p(err), p(tx), p(term_content_bg), p(term_text),
    );
    let colors = [
        p(main_bg), p(terminal_bg), p(chart_bg), p(template_bg), p(tools_bg), p(bar_bg), p(pop_bg),
        p(panel), p(sub_card), p(input_bg), p(sel_bg), p(button_bg), p(border), p(control_border),
        p(separator), p(fill), p(fill2), p(seg_bg), p(seg_active), p(sw_on), p(sw_off),
        p(text), p(muted), p(accent), p(accent_fg), p(tint_text), p(tint_bg), p(hover), p(selected),
        d.filter_match_bg, d.filter_match_row_bg, d.find_match_bg, d.find_current_bg,
        d.find_current_border, d.ok_bg, d.danger_bg, d.warn_bg,
        p(tx), p(rx), p(auto), p(cmd), p(tail), p(ok), p(warn), p(err), d.wave_rx, d.wave_tx,
        p(term_content_bg), p(term_text), p(term_muted), d.term_cursor, d.term_tab_strip_bg,
    ];
    PalettePreset { name, badge, colors }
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

    #[test]
    fn selection_stands_out_and_keeps_text_readable_in_every_theme() {
        for preset in builtin_presets() {
            let mut p = Palette52::from_preset_name(preset.name);
            let field = p.get(idx::INPUT_BG);
            for selected in [p.get(idx::SELECTED), field, p.get(idx::TEXT)] {
                p.set_token_raw(idx::SELECTED, selected);
                let (fill, ink) = p.input_selection();
                assert!(contrast_ratio(field, fill) >= 1.55, "{}", preset.name);
                assert!(contrast_ratio(ink, fill) >= 4.5, "{}", preset.name);
                assert_eq!(p.get(idx::SELECTED), selected);
            }
        }
    }
}
