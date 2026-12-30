//! Exact 58-icon single-stroke vector engine ported verbatim from `Themes/Icons.xaml`.
//!
//! Every icon uses the exact 24×24 `StreamGeometry` SVG path from SerialTool v1.8.5,
//! rasterized at native HiDPI (`pixels_per_point`) via `tiny-skia` into cached white-alpha
//! `egui::TextureHandle`s and tinted dynamically at draw time so icons stay razor-sharp
//! across 100%–200% DPI and instantaneously follow all 52 live palette tokens.

use std::collections::HashMap;
use std::f32::consts::PI;
use std::sync::{Arc, Mutex};

use egui::{Color32, ColorImage, Context, Pos2, Rect, TextureHandle, TextureOptions, Ui};
use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Stroke, Transform,
};

/// All 58 exact vector icons from `src/SerialTool.App/Themes/Icons.xaml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IconId {
    // App logo
    AppS1,
    AppS1Arrows,
    // 5-view switcher
    Debug,
    Terminal,
    Waveform,
    Template,
    Tools,
    // Titlebar / sidebar / window controls
    SidebarLeft,
    SidebarLeftPaneFill,
    SidebarRight,
    Palette,
    Pin,
    Pinned,
    WinMin,
    WinMax,
    WinRestore,
    Xmark,
    XmarkCircle,
    // Arrows / checks / grips
    ChevronDown,
    ChevronUp,
    ChevronLeft,
    ChevronRight,
    Check,
    Grip,
    GripH,
    // Connection / hardware / rxcfg / parse / log
    Plug,
    PlugOff,
    Power,
    Refresh,
    Swap,
    Cpu,
    Sliders,
    Layers,
    Edit,
    Log,
    Folder,
    FolderEmpty,
    // Rx / Tx / Multi-frame / Chart / Terminal
    Filter,
    Trash,
    Eraser,
    PaperPlane,
    ArrowUp,
    Repeat,
    Plus,
    Play,
    Copy,
    Paste,
    SelectAll,
    Info,
    Question,
    Search,
    ZoomIn,
    ZoomOut,
    Fit,
    Lock,
    Export,
    Save,
    Clock,
    History,
    Follow,
    Globe,
    Telnet,
    Warn,
    Gear,
    // Update
    Update,
    Download,
    CheckCircle,
    External,
    // Support / diagnostics
    Feedback,
    Shield,
    Server,
    // Toolkit 7 nav icons
    ToolEncode,
    ToolChecksum,
    ToolBits,
    ToolFloat,
    ToolTime,
    ToolProtocol,
    ToolHardware,
}

impl IconId {
    /// Complete list of all icons for self-test verification.
    pub const ALL: &'static [Self] = &[
        Self::AppS1,
        Self::AppS1Arrows,
        Self::Debug,
        Self::Terminal,
        Self::Waveform,
        Self::Template,
        Self::Tools,
        Self::SidebarLeft,
        Self::SidebarLeftPaneFill,
        Self::SidebarRight,
        Self::Palette,
        Self::Pin,
        Self::Pinned,
        Self::WinMin,
        Self::WinMax,
        Self::WinRestore,
        Self::Xmark,
        Self::XmarkCircle,
        Self::ChevronDown,
        Self::ChevronUp,
        Self::ChevronLeft,
        Self::ChevronRight,
        Self::Check,
        Self::Grip,
        Self::GripH,
        Self::Plug,
        Self::PlugOff,
        Self::Power,
        Self::Refresh,
        Self::Swap,
        Self::Cpu,
        Self::Sliders,
        Self::Layers,
        Self::Edit,
        Self::Log,
        Self::Folder,
        Self::FolderEmpty,
        Self::Filter,
        Self::Trash,
        Self::Eraser,
        Self::PaperPlane,
        Self::ArrowUp,
        Self::Repeat,
        Self::Plus,
        Self::Play,
        Self::Copy,
        Self::Paste,
        Self::SelectAll,
        Self::Info,
        Self::Question,
        Self::Search,
        Self::ZoomIn,
        Self::ZoomOut,
        Self::Fit,
        Self::Lock,
        Self::Export,
        Self::Save,
        Self::Clock,
        Self::History,
        Self::Follow,
        Self::Globe,
        Self::Telnet,
        Self::Warn,
        Self::Gear,
        Self::Update,
        Self::Download,
        Self::CheckCircle,
        Self::External,
        Self::Feedback,
        Self::Shield,
        Self::Server,
        Self::ToolEncode,
        Self::ToolChecksum,
        Self::ToolBits,
        Self::ToolFloat,
        Self::ToolTime,
        Self::ToolProtocol,
        Self::ToolHardware,
    ];

    #[must_use]
    pub const fn is_filled(self) -> bool {
        matches!(self, Self::SidebarLeftPaneFill)
    }

    /// Exact SVG `StreamGeometry` path string verbatim from `src/SerialTool.App/Themes/Icons.xaml`.
    #[must_use]
    pub const fn svg_path(self) -> &'static str {
        match self {
            Self::AppS1 => "M17.8,5.6 H10.4 A3.2,3.2 0 0 0 10.4,12 H13.6 A3.2,3.2 0 0 1 13.6,18.4 H6.2",
            Self::AppS1Arrows => "M15.5,3.3 L18.1,5.6 L15.5,7.9 M8.5,16.1 L5.9,18.4 L8.5,20.7",
            Self::Debug => "M7,4 H17 A3.5,3.5 0 0 1 20.5,7.5 V16.5 A3.5,3.5 0 0 1 17,20 H7 A3.5,3.5 0 0 1 3.5,16.5 V7.5 A3.5,3.5 0 0 1 7,4 Z M9.5,4 V20 M9.5,13.5 H20.5",
            Self::Terminal => "M6.5,4.5 H17.5 A3.5,3.5 0 0 1 21,8 V16 A3.5,3.5 0 0 1 17.5,19.5 H6.5 A3.5,3.5 0 0 1 3,16 V8 A3.5,3.5 0 0 1 6.5,4.5 Z M7.5,10 L10.3,12.3 L7.5,14.6 M12.5,14.6 H16.5",
            Self::Waveform => "M2.5,12 H6 L8.2,5.5 L11.8,18.5 L14.3,9 L16.1,12 H21.5",
            Self::Template => "M7.5,3.5 H16.5 A4,4 0 0 1 20.5,7.5 V16.5 A4,4 0 0 1 16.5,20.5 H7.5 A4,4 0 0 1 3.5,16.5 V7.5 A4,4 0 0 1 7.5,3.5 Z M9.5,8.5 C8.5,8.5 8,9 8,10 V11 C8,11.6 7.6,12 7,12 C7.6,12 8,12.4 8,13 V14 C8,15 8.5,15.5 9.5,15.5 M14.5,8.5 C15.5,8.5 16,9 16,10 V11 C16,11.6 16.4,12 17,12 C16.4,12 16,12.4 16,13 V14 C16,15 15.5,15.5 14.5,15.5",
            Self::Tools => "M17.2,3.8 L14.5,6.5 L17.5,9.5 L20.2,6.8 A5,5 0 0 1 13.5,13.1 L6.7,19.9 A1.84,1.84 0 0 1 4.1,17.3 L10.9,10.5 A5,5 0 0 1 17.2,3.8 Z",
            Self::SidebarLeft => "M6,4 H18 A2.5,2.5 0 0 1 20.5,6.5 V17.5 A2.5,2.5 0 0 1 18,20 H6 A2.5,2.5 0 0 1 3.5,17.5 V6.5 A2.5,2.5 0 0 1 6,4 Z M9,4 V20",
            Self::SidebarLeftPaneFill => "M6,4 H9 V20 H6 A2.5,2.5 0 0 1 3.5,17.5 V6.5 A2.5,2.5 0 0 1 6,4 Z",
            Self::SidebarRight => "M6.5,4 H17.5 A3.5,3.5 0 0 1 21,7.5 V16.5 A3.5,3.5 0 0 1 17.5,20 H6.5 A3.5,3.5 0 0 1 3,16.5 V7.5 A3.5,3.5 0 0 1 6.5,4 Z M15,4 V20 M17.5,8.5 H18.5 M17.5,12 H18.5",
            Self::Palette => "M12,3 A9,9 0 1 0 12,21 H13.2 A2.3,2.3 0 0 0 14.8,17.1 A2.2,2.2 0 0 1 16.4,13.4 H18 A3,3 0 0 0 21,10.4 A7.5,7.5 0 0 0 12,3 Z M7.8,11 H7.82 M10.2,7.5 H10.22 M14.5,7.5 H14.52",
            Self::Pin => "M14,3 L21,10 M15,4 L9,9 H5 L4,10 L14,20 L15,19 V15 L20,9 M9,15 L3,21",
            Self::Pinned => "M6.5,3 H17.5 M8,3 L7.5,10 L5,13 V15 H19 V13 L16.5,10 L16,3 M12,15 V22",
            Self::WinMin => "M5,12 H19",
            Self::WinMax => "M8,5 H16 A3,3 0 0 1 19,8 V16 A3,3 0 0 1 16,19 H8 A3,3 0 0 1 5,16 V8 A3,3 0 0 1 8,5 Z",
            Self::WinRestore => "M9,7.5 H15.5 A2,2 0 0 1 17.5,9.5 V16 A2,2 0 0 1 15.5,18 H9 A2,2 0 0 1 7,16 V9.5 A2,2 0 0 1 9,7.5 Z M10,7.5 V6.5 A2,2 0 0 1 12,4.5 H17.5 A2,2 0 0 1 19.5,6.5 V12 A2,2 0 0 1 17.5,14",
            Self::Xmark => "M6.5,6.5 L17.5,17.5 M17.5,6.5 L6.5,17.5",
            Self::XmarkCircle => "M12,3.5 A8.5,8.5 0 1 0 12,20.5 A8.5,8.5 0 1 0 12,3.5 Z M9.5,9.5 L14.5,14.5 M14.5,9.5 L9.5,14.5",
            Self::ChevronDown => "M7,9.5 L12,14.5 L17,9.5",
            Self::ChevronUp => "M7,14.5 L12,9.5 L17,14.5",
            Self::ChevronLeft => "M14.5,6.5 L9,12 L14.5,17.5",
            Self::ChevronRight => "M9.5,6.5 L15,12 L9.5,17.5",
            Self::Check => "M5.5,12.5 L9.7,16.7 L18.5,7.5",
            Self::Grip => "M9.5,7 H9.52 M14.5,7 H14.52 M9.5,12 H9.52 M14.5,12 H14.52 M9.5,17 H9.52 M14.5,17 H14.52",
            Self::GripH => "M7,9.5 H7.02 M12,9.5 H12.02 M17,9.5 H17.02 M7,14.5 H7.02 M12,14.5 H12.02 M17,14.5 H17.02",
            Self::Plug => "M9,4 V8 M15,4 V8 M6.5,8 H17.5 V11 A5.5,5.5 0 0 1 6.5,11 V8 Z M12,16.5 V20",
            Self::PlugOff => "M18.2,5.8 L20.8,3.2 M12,7 L17,12 L18.2,10.8 A3.54,3.54 0 0 0 13.2,5.8 L12,7 Z M13.5,8.5 L11.7,10.3 M15.5,10.5 L13.7,12.3 M5.8,18.2 L3.2,20.8 M12,17 L7,12 L5.8,13.2 A3.54,3.54 0 0 0 10.8,18.2 L12,17 Z",
            Self::Power => "M12,3.5 V11.5 M7.2,6.6 A7.5,7.5 0 1 0 16.8,6.6",
            Self::Refresh => "M19,12 A7,7 0 1 1 16.9,7 M19,4.5 V9 H14.5",
            Self::Swap => "M4.5,9 H18.5 L15.5,6 M19.5,15 H5.5 L8.5,18",
            Self::Cpu => "M9,6.5 H15 A2.5,2.5 0 0 1 17.5,9 V15 A2.5,2.5 0 0 1 15,17.5 H9 A2.5,2.5 0 0 1 6.5,15 V9 A2.5,2.5 0 0 1 9,6.5 Z M10.5,9.5 H13.5 A1,1 0 0 1 14.5,10.5 V13.5 A1,1 0 0 1 13.5,14.5 H10.5 A1,1 0 0 1 9.5,13.5 V10.5 A1,1 0 0 1 10.5,9.5 Z M9.5,3.5 V6.5 M14.5,3.5 V6.5 M9.5,17.5 V20.5 M14.5,17.5 V20.5 M3.5,9.5 H6.5 M3.5,14.5 H6.5 M17.5,9.5 H20.5 M17.5,14.5 H20.5",
            Self::Sliders => "M4,7.5 H7.2 M11.8,7.5 H20 M4,16.5 H12.2 M16.8,16.5 H20 M9.5,5.2 A2.3,2.3 0 1 0 9.5,9.8 A2.3,2.3 0 1 0 9.5,5.2 Z M14.5,14.2 A2.3,2.3 0 1 0 14.5,18.8 A2.3,2.3 0 1 0 14.5,14.2 Z",
            Self::Layers => "M12,4 L3.5,8.5 L12,13 L20.5,8.5 L12,4 Z M3.5,12.5 L12,17 L20.5,12.5 M3.5,16.5 L12,21 L20.5,16.5",
            Self::Edit => "M16.2,4.3 A2.1,2.1 0 0 1 19.2,7.3 L8.5,18 L4.3,19.2 L5.5,15 L16.2,4.3 Z",
            Self::Log => "M7,3.5 H14 L18.5,8 V19.5 A2,2 0 0 1 16.5,21.5 H7 A2,2 0 0 1 5,19.5 V5.5 A2,2 0 0 1 7,3.5 Z M14,3.5 V8 H18.5 M9,12 H15 M9,15.8 H13",
            Self::Folder => "M3.5,7.5 A2,2 0 0 1 5.5,5.5 H9.7 L11.7,7.7 H18.5 A2,2 0 0 1 20.5,9.7 V17.7 A2,2 0 0 1 18.5,19.7 H5.5 A2,2 0 0 1 3.5,17.7 V7.5 Z",
            Self::FolderEmpty => "M11.6,9.4 V4.6 A1.1,1.1 0 0 1 12.7,3.5 H15.5 L17.5,5.5 V9.4 M3,19.2 V9.2 A1.8,1.8 0 0 1 4.8,7.4 H8.4 L10,9.4 H17.2 A1.8,1.8 0 0 1 19,11.2 V12.6 M3.2,19.3 L5.2,13.7 A1.6,1.6 0 0 1 6.8,12.6 H19.7 A1.3,1.3 0 0 1 20.95,14.25 L19.3,19.5 A1.8,1.8 0 0 1 17.6,20.8 H4.8 A1.7,1.7 0 0 1 3.2,19.3 Z",
            Self::Filter => "M4.5,7 H19.5 M7.5,12 H16.5 M10.5,17 H13.5",
            Self::Trash => "M4.5,7 H19.5 M9.5,7 V5 A1.5,1.5 0 0 1 11,3.5 H13 A1.5,1.5 0 0 1 14.5,5 V7 M6.8,7 L7.7,18.8 A2,2 0 0 0 9.7,20.5 H14.3 A2,2 0 0 0 16.3,18.8 L17.2,7 M10,11 V16.5 M14,11 V16.5",
            Self::Eraser => "M7.9,19.5 H20.5 M3.5,15.1 L13.4,5.2 L19.2,11 L10.7,19.5 H7.9 L3.5,15.1 Z M8.5,10.1 L14.3,15.9",
            Self::PaperPlane => "M20.6,4.4 L3.5,11.1 C2.88,11.34 2.92,12.22 3.56,12.41 L8.8,14.03 L10.48,19.29 C10.68,19.91 11.54,19.95 11.8,19.35 L21.08,5.15 C21.24,4.82 20.94,4.27 20.6,4.4 Z M8.8,14.03 L20.1,4.9",
            Self::ArrowUp => "M12,18.5 V5.5 M6.5,11 L12,5.5 L17.5,11",
            Self::Repeat => "M17,4.5 L20,7.5 L17,10.5 M4.5,11.5 V10 A2.5,2.5 0 0 1 7,7.5 H20 M7,19.5 L4,16.5 L7,13.5 M19.5,12.5 V14 A2.5,2.5 0 0 1 17,16.5 H4",
            Self::Plus => "M12,5 V19 M5,12 H19",
            Self::Play => "M8.5,6.3 L18,12 L8.5,17.7 Z",
            Self::Copy => "M11,8.5 H17 A2.5,2.5 0 0 1 19.5,11 V17 A2.5,2.5 0 0 1 17,19.5 H11 A2.5,2.5 0 0 1 8.5,17 V11 A2.5,2.5 0 0 1 11,8.5 Z M15.5,8.5 V6.5 A2,2 0 0 0 13.5,4.5 H6.5 A2,2 0 0 0 4.5,6.5 V13.5 A2,2 0 0 0 6.5,15.5 H8.5",
            Self::Paste => "M9,4.5 H15 A1.5,1.5 0 0 1 16.5,6 V7.5 H7.5 V6 A1.5,1.5 0 0 1 9,4.5 Z M7.5,6.5 H6 A2,2 0 0 0 4,8.5 V18.5 A2,2 0 0 0 6,20.5 H18 A2,2 0 0 0 20,18.5 V8.5 A2,2 0 0 0 18,6.5 H16.5 M9,12.5 H15 M9,16 H13",
            Self::SelectAll => "M4.5,8.5 V6.5 A2,2 0 0 1 6.5,4.5 H8.5 M15.5,4.5 H17.5 A2,2 0 0 1 19.5,6.5 V8.5 M19.5,15.5 V17.5 A2,2 0 0 1 17.5,19.5 H15.5 M8.5,19.5 H6.5 A2,2 0 0 1 4.5,17.5 V15.5 M8.5,10 H15.5 M8.5,14 H13.5",
            Self::Info => "M12,3.5 A8.5,8.5 0 1 0 12,20.5 A8.5,8.5 0 1 0 12,3.5 Z M12,11 V16 M12,8 H12.02",
            Self::Question => "M12,3.5 A8.5,8.5 0 1 0 12,20.5 A8.5,8.5 0 1 0 12,3.5 Z M9.6,9.5 C9.6,6.5 14.6,6.5 14.6,9.5 C14.6,11.7 12,11.4 12,13.4 M12,16 H12.02",
            Self::Search => "M10.5,4 A6.5,6.5 0 1 0 10.5,17 A6.5,6.5 0 1 0 10.5,4 Z M15.5,15.5 L20,20",
            Self::ZoomIn => "M10.5,4 A6.5,6.5 0 1 0 10.5,17 A6.5,6.5 0 1 0 10.5,4 Z M15.5,15.5 L20,20 M8,10.5 H13 M10.5,8 V13",
            Self::ZoomOut => "M10.5,4 A6.5,6.5 0 1 0 10.5,17 A6.5,6.5 0 1 0 10.5,4 Z M15.5,15.5 L20,20 M8,10.5 H13",
            Self::Fit => "M15,4.5 H19.5 V9 M19.5,4.5 L14,10 M9,19.5 H4.5 V15 M4.5,19.5 L10,14",
            Self::Lock => "M8,10.5 H16 A2.5,2.5 0 0 1 18.5,13 V17.5 A2.5,2.5 0 0 1 16,20 H8 A2.5,2.5 0 0 1 5.5,17.5 V13 A2.5,2.5 0 0 1 8,10.5 Z M8.5,10.5 V7.8 A3.5,3.5 0 0 1 15.5,7.8 V10.5",
            Self::Export => "M12,14.5 V4 M8,7.8 L12,3.8 L16,7.8 M5.5,12 V18 A2,2 0 0 0 7.5,20 H16.5 A2,2 0 0 0 18.5,18 V12",
            Self::Save => "M6,4 H15.5 L19.5,8 V18.5 A1.5,1.5 0 0 1 18,20 H6 A1.5,1.5 0 0 1 4.5,18.5 V5.5 A1.5,1.5 0 0 1 6,4 Z M8.5,4 V9 H14.5 V4 M8,20 V13.5 H16 V20",
            Self::Clock => "M12,3.5 A8.5,8.5 0 1 0 12,20.5 A8.5,8.5 0 1 0 12,3.5 Z M12,7.5 V12 L15.2,14",
            Self::History => "M5,12 A7,7 0 1 0 7.1,7.1 M5,4.5 V9 H9.5 M12,8.5 V12.3 L14.8,14",
            Self::Follow => "M12,4.5 V15.5 M7.5,11.5 L12,16 L16.5,11.5 M5.5,19.5 H18.5",
            Self::Globe => "M12,3.5 A8.5,8.5 0 1 0 12,20.5 A8.5,8.5 0 1 0 12,3.5 Z M12,3.5 A4,8.5 0 1 0 12,20.5 A4,8.5 0 1 0 12,3.5 Z M3.8,9.5 H20.2 M3.8,14.5 H20.2",
            Self::Telnet => "M4.5,6.5 A2.5,2.5 0 0 1 7,4 H17 A2.5,2.5 0 0 1 19.5,6.5 V13.5 A2.5,2.5 0 0 1 17,16 H11.2 L7,19.5 V16 H7 A2.5,2.5 0 0 1 4.5,13.5 V6.5 Z M8.5,9.2 H15.5 M8.5,12.4 H13",
            Self::Warn => "M10.6,4.4 L2.9,17.8 A1.6,1.6 0 0 0 4.3,20.2 H19.7 A1.6,1.6 0 0 0 21.1,17.8 L13.4,4.4 A1.6,1.6 0 0 0 10.6,4.4 Z M12,9.5 V13.7 M12,16.8 H12.02",
            Self::Gear => "M12,9 A3,3 0 1 0 12,15 A3,3 0 1 0 12,9 Z M12,4.5 V6.5 M12,17.5 V19.5 M4.5,12 H6.5 M17.5,12 H19.5 M6.7,6.7 L8.1,8.1 M15.9,15.9 L17.3,17.3 M17.3,6.7 L15.9,8.1 M8.1,15.9 L6.7,17.3",
            Self::Update => "M12,16.2 V7.8 M8.6,11.2 L12,7.8 L15.4,11.2 M20.5,12 A8.5,8.5 0 1 1 6.2,5.8",
            Self::Download => "M12,4 V15 M7.8,10.8 L12,15 L16.2,10.8 M5,19.5 H19",
            Self::CheckCircle => "M12,3.5 A8.5,8.5 0 1 0 12,20.5 A8.5,8.5 0 1 0 12,3.5 Z M8.2,12.3 L10.9,15 L16,9.5",
            Self::External => "M14,4.5 H19.5 V10 M19.2,4.8 L11,13 M10.5,5.5 H7 A2.5,2.5 0 0 0 4.5,8 V17 A2.5,2.5 0 0 0 7,19.5 H16 A2.5,2.5 0 0 0 18.5,17 V13.5",
            Self::Feedback => "M6.5,4 H17.5 A2.5,2.5 0 0 1 20,6.5 V13.5 A2.5,2.5 0 0 1 17.5,16 H11.2 L7.2,19.8 V16 H6.5 A2.5,2.5 0 0 1 4,13.5 V6.5 A2.5,2.5 0 0 1 6.5,4 Z M12,7.2 V10.5 M12,13.3 H12.02",
            Self::Shield => "M12,3.5 L19,6.2 V11.5 C19,16.1 16,19.3 12,20.8 C8,19.3 5,16.1 5,11.5 V6.2 Z M9.2,12 L11.2,14 L15.2,9.8",
            Self::Server => "M5.5,3.5 H18.5 A2,2 0 0 1 20.5,5.5 V8.5 A2,2 0 0 1 18.5,10.5 H5.5 A2,2 0 0 1 3.5,8.5 V5.5 A2,2 0 0 1 5.5,3.5 Z M5.5,13.5 H18.5 A2,2 0 0 1 20.5,15.5 V18.5 A2,2 0 0 1 18.5,20.5 H5.5 A2,2 0 0 1 3.5,18.5 V15.5 A2,2 0 0 1 5.5,13.5 Z M7.5,7 H7.52 M7.5,17 H7.52",
            Self::ToolEncode => "M8.5,7.5 L4,12 L8.5,16.5 M15.5,7.5 L20,12 L15.5,16.5 M13.5,5.5 L10.5,18.5",
            Self::ToolChecksum => "M12,3.5 L19,6.2 V11.5 C19,16.1 16,19.3 12,20.8 C8,19.3 5,16.1 5,11.5 V6.2 Z M9.2,12 L11.2,14 L15.2,9.8",
            Self::ToolBits => "M6.5,4.5 H8 A1.5,1.5 0 0 1 9.5,6 V9 A1.5,1.5 0 0 1 8,10.5 H6.5 A1.5,1.5 0 0 1 5,9 V6 A1.5,1.5 0 0 1 6.5,4.5 Z M15,5.7 L16.8,4.5 V10.5 M14.8,10.5 H18.8 M5.5,14.7 L7.3,13.5 V19.5 M5.3,19.5 H9.3 M16,13.5 H17.5 A1.5,1.5 0 0 1 19,15 V18 A1.5,1.5 0 0 1 17.5,19.5 H16 A1.5,1.5 0 0 1 14.5,18 V15 A1.5,1.5 0 0 1 16,13.5 Z",
            Self::ToolFloat => "M3.5,10.5 C6,4 9.5,4 12,10.5 C14.5,17 18,17 20.5,10.5 M4,19 H20",
            Self::ToolTime => "M12,3.5 A8.5,8.5 0 1 0 12,20.5 A8.5,8.5 0 1 0 12,3.5 Z M12,7.5 V12 L15.2,14",
            Self::ToolProtocol => "M6.5,6 H17.5 A2,2 0 0 1 19.5,8 V16 A2,2 0 0 1 17.5,18 H6.5 A2,2 0 0 1 4.5,16 V8 A2,2 0 0 1 6.5,6 Z M9.5,6 V18 M14.5,6 V18 M2.5,12 H4.5 M19.5,12 H21.5",
            Self::ToolHardware => "M9,6.5 H15 A2.5,2.5 0 0 1 17.5,9 V15 A2.5,2.5 0 0 1 15,17.5 H9 A2.5,2.5 0 0 1 6.5,15 V9 A2.5,2.5 0 0 1 9,6.5 Z M10.5,9.5 H13.5 A1,1 0 0 1 14.5,10.5 V13.5 A1,1 0 0 1 13.5,14.5 H10.5 A1,1 0 0 1 9.5,13.5 V10.5 A1,1 0 0 1 10.5,9.5 Z M9.5,3.5 V6.5 M14.5,3.5 V6.5 M9.5,17.5 V20.5 M14.5,17.5 V20.5 M3.5,9.5 H6.5 M3.5,14.5 H6.5 M17.5,9.5 H20.5 M17.5,14.5 H20.5",
        }
    }
}

#[derive(Clone, Default)]
struct IconTextureCache {
    map: Arc<Mutex<HashMap<(IconId, u16, u16), TextureHandle>>>,
}

fn get_or_rasterize(
    ctx: &Context,
    icon: IconId,
    size_px: u16,
    stroke_q10: u16,
) -> Option<TextureHandle> {
    let cache = ctx.data_mut(|d| {
        d.get_temp_mut_or_default::<IconTextureCache>(egui::Id::NULL.with("serialtool_icon_cache"))
            .clone()
    });
    let key = (icon, size_px, stroke_q10);
    if let Ok(guard) = cache.map.lock()
        && let Some(tex) = guard.get(&key)
    {
        return Some(tex.clone());
    }

    let pixmap = rasterize_icon_pixmap(icon, u32::from(size_px), f32::from(stroke_q10) / 10.0)?;
    let w = pixmap.width() as usize;
    let h = pixmap.height() as usize;
    let src = pixmap.data();
    // Convert tiny-skia premultiplied RGBA -> ColorImage (straight white with alpha for crisp tinting)
    let mut pixels = Vec::with_capacity(w * h);
    for chunk in src.chunks_exact(4) {
        let a = chunk[3];
        pixels.push(Color32::from_rgba_unmultiplied(255, 255, 255, a));
    }
    let image = ColorImage::new([w, h], pixels);
    let name = format!("ico_{icon:?}_{size_px}_{stroke_q10}");
    let tex = ctx.load_texture(name, image, TextureOptions::LINEAR);
    if let Ok(mut guard) = cache.map.lock() {
        guard.insert(key, tex.clone());
    }
    Some(tex)
}

fn icon_rect(center: Pos2, size: f32, ppp: f32) -> Rect {
    let side = (size * ppp).round().max(1.0);
    let left = (center.x * ppp - side * 0.5).round();
    let top = (center.y * ppp - side * 0.5).round();
    Rect::from_min_size(
        Pos2::new(left / ppp, top / ppp),
        egui::Vec2::splat(side / ppp),
    )
}

/// Paint an exact `Themes/Icons.xaml` vector icon centered inside `rect` with `size` points and `tint`.
pub fn paint_icon(ui: &Ui, center: Pos2, size: f32, icon: IconId, tint: Color32) {
    paint_icon_stroke(ui, center, size, icon, tint, 1.65);
}

/// Paint an exact `Themes/Icons.xaml` vector icon with explicit 24×24-space stroke thickness (e.g. `1.65`, `1.85`, `2.1`).
pub fn paint_icon_stroke(
    ui: &Ui,
    center: Pos2,
    size: f32,
    icon: IconId,
    tint: Color32,
    stroke_24: f32,
) {
    let ppp = ui.ctx().pixels_per_point();
    let rect = icon_rect(center, size, ppp);
    // Exact 2:1 filtering avoids a second fractional resampling at 125% / 150% DPI.
    let px = ((rect.width() * ppp).round() as u16)
        .saturating_mul(2)
        .clamp(2, 256);
    let stroke_q10 = (stroke_24 * 10.0).round().clamp(8.0, 40.0) as u16;
    if let Some(tex) = get_or_rasterize(ui.ctx(), icon, px, stroke_q10) {
        ui.painter().image(
            tex.id(),
            rect,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            tint,
        );
    }
}

/// Paint the official Serial Tool S1 dual-flow "S" app logo (exact `IcoAppS1` + `IcoAppS1Arrows`).
pub fn paint_app_logo(ui: &Ui, center: Pos2, size: f32, text_col: Color32, accent_col: Color32) {
    paint_icon_stroke(ui, center, size, IconId::AppS1, text_col, 2.05);
    paint_icon_stroke(ui, center, size, IconId::AppS1Arrows, accent_col, 2.05);
}

/// Rasterize an `IconId` into a `size_px × size_px` white-alpha `tiny_skia::Pixmap`.
#[must_use]
pub fn rasterize_icon_pixmap(icon: IconId, size_px: u32, stroke_24: f32) -> Option<Pixmap> {
    let path = parse_svg_path(icon.svg_path())?;
    let mut pixmap = Pixmap::new(size_px, size_px)?;
    let scale = size_px as f32 / 24.0;
    let mut paint = Paint::default();
    paint.set_color(Color::WHITE);
    paint.anti_alias = true;

    let transform = Transform::from_scale(scale, scale);
    if icon.is_filled() {
        pixmap.fill_path(&path, &paint, FillRule::Winding, transform, None);
    } else {
        let stroke = Stroke {
            width: stroke_24,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        pixmap.stroke_path(&path, &paint, &stroke, transform, None);
    }
    Some(pixmap)
}

// ---------- Full SVG Path Parser (`M/m L/l H/h V/v C/c Q/q A/a Z/z`) ----------

struct PathLexer<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> PathLexer<'a> {
    fn new(s: &'a str) -> Self {
        Self {
            bytes: s.as_bytes(),
            pos: 0,
        }
    }

    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b.is_ascii_whitespace() || b == b',' {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn peek_cmd(&mut self) -> Option<u8> {
        self.skip_ws();
        let &b = self.bytes.get(self.pos)?;
        if b.is_ascii_alphabetic() {
            Some(b)
        } else {
            None
        }
    }

    fn next_cmd(&mut self) -> Option<u8> {
        let c = self.peek_cmd()?;
        self.pos += 1;
        Some(c)
    }

    fn has_number(&mut self) -> bool {
        self.skip_ws();
        matches!(
            self.bytes.get(self.pos),
            Some(b'0'..=b'9' | b'+' | b'-' | b'.')
        )
    }

    fn next_f32(&mut self) -> Option<f32> {
        self.skip_ws();
        let start = self.pos;
        if self.pos < self.bytes.len() && matches!(self.bytes[self.pos], b'+' | b'-') {
            self.pos += 1;
        }
        let mut seen_dot = false;
        while self.pos < self.bytes.len() {
            match self.bytes[self.pos] {
                b'0'..=b'9' => self.pos += 1,
                b'.' if !seen_dot => {
                    seen_dot = true;
                    self.pos += 1;
                }
                _ => break,
            }
        }
        if self.pos < self.bytes.len() && matches!(self.bytes[self.pos], b'e' | b'E') {
            let exp_start = self.pos;
            self.pos += 1;
            if self.pos < self.bytes.len() && matches!(self.bytes[self.pos], b'+' | b'-') {
                self.pos += 1;
            }
            let d_start = self.pos;
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
                self.pos += 1;
            }
            if self.pos == d_start {
                self.pos = exp_start;
            }
        }
        if self.pos == start {
            return None;
        }
        std::str::from_utf8(&self.bytes[start..self.pos])
            .ok()?
            .parse::<f32>()
            .ok()
    }

    fn next_flag(&mut self) -> Option<bool> {
        self.skip_ws();
        let &b = self.bytes.get(self.pos)?;
        match b {
            b'0' => {
                self.pos += 1;
                Some(false)
            }
            b'1' => {
                self.pos += 1;
                Some(true)
            }
            _ => None,
        }
    }
}

/// Parse an SVG path string into a `tiny_skia::Path`.
#[must_use]
pub fn parse_svg_path(d: &str) -> Option<Path> {
    let mut lex = PathLexer::new(d);
    let mut pb = PathBuilder::new();
    let mut cx = 0.0_f32;
    let mut cy = 0.0_f32;
    let mut sx = 0.0_f32;
    let mut sy = 0.0_f32;
    let mut cmd = 0u8;

    loop {
        if let Some(c) = lex.next_cmd() {
            cmd = c;
        } else if !lex.has_number() {
            break;
        }

        match cmd {
            b'M' | b'm' => {
                let rel = cmd == b'm';
                let (mut x, mut y) = (lex.next_f32()?, lex.next_f32()?);
                if rel {
                    x += cx;
                    y += cy;
                }
                pb.move_to(x, y);
                cx = x;
                cy = y;
                sx = x;
                sy = y;
                cmd = if rel { b'l' } else { b'L' };
            }
            b'L' | b'l' => {
                let rel = cmd == b'l';
                let (mut x, mut y) = (lex.next_f32()?, lex.next_f32()?);
                if rel {
                    x += cx;
                    y += cy;
                }
                pb.line_to(x, y);
                cx = x;
                cy = y;
            }
            b'H' | b'h' => {
                let rel = cmd == b'h';
                let mut x = lex.next_f32()?;
                if rel {
                    x += cx;
                }
                pb.line_to(x, cy);
                cx = x;
            }
            b'V' | b'v' => {
                let rel = cmd == b'v';
                let mut y = lex.next_f32()?;
                if rel {
                    y += cy;
                }
                pb.line_to(cx, y);
                cy = y;
            }
            b'C' | b'c' => {
                let rel = cmd == b'c';
                let (mut x1, mut y1) = (lex.next_f32()?, lex.next_f32()?);
                let (mut x2, mut y2) = (lex.next_f32()?, lex.next_f32()?);
                let (mut x, mut y) = (lex.next_f32()?, lex.next_f32()?);
                if rel {
                    x1 += cx;
                    y1 += cy;
                    x2 += cx;
                    y2 += cy;
                    x += cx;
                    y += cy;
                }
                pb.cubic_to(x1, y1, x2, y2, x, y);
                cx = x;
                cy = y;
            }
            b'Q' | b'q' => {
                let rel = cmd == b'q';
                let (mut x1, mut y1) = (lex.next_f32()?, lex.next_f32()?);
                let (mut x, mut y) = (lex.next_f32()?, lex.next_f32()?);
                if rel {
                    x1 += cx;
                    y1 += cy;
                    x += cx;
                    y += cy;
                }
                pb.quad_to(x1, y1, x, y);
                cx = x;
                cy = y;
            }
            b'A' | b'a' => {
                let rel = cmd == b'a';
                let rx = lex.next_f32()?;
                let ry = lex.next_f32()?;
                let rot_deg = lex.next_f32()?;
                let large_arc = lex.next_flag()?;
                let sweep = lex.next_flag()?;
                let (mut x, mut y) = (lex.next_f32()?, lex.next_f32()?);
                if rel {
                    x += cx;
                    y += cy;
                }
                arc_to_cubics(&mut pb, cx, cy, rx, ry, rot_deg, large_arc, sweep, x, y);
                cx = x;
                cy = y;
            }
            b'Z' | b'z' => {
                pb.close();
                cx = sx;
                cy = sy;
            }
            _ => break,
        }
    }

    pb.finish()
}

/// W3C SVG 1.1 Appendix F.6.5–F.6.6 elliptical arc to cubic Bézier segment conversion.
#[allow(clippy::too_many_arguments)]
fn arc_to_cubics(
    pb: &mut PathBuilder,
    x1: f32,
    y1: f32,
    mut rx: f32,
    mut ry: f32,
    rot_deg: f32,
    large_arc: bool,
    sweep: bool,
    x2: f32,
    y2: f32,
) {
    if (x1 - x2).abs() < 1e-6 && (y1 - y2).abs() < 1e-6 {
        return;
    }
    rx = rx.abs();
    ry = ry.abs();
    if rx < 1e-6 || ry < 1e-6 {
        pb.line_to(x2, y2);
        return;
    }

    let phi = rot_deg * PI / 180.0;
    let cos_phi = phi.cos();
    let sin_phi = phi.sin();

    let dx2 = (x1 - x2) * 0.5;
    let dy2 = (y1 - y2) * 0.5;
    let x1p = cos_phi * dx2 + sin_phi * dy2;
    let y1p = -sin_phi * dx2 + cos_phi * dy2;

    let mut rx_sq = rx * rx;
    let mut ry_sq = ry * ry;
    let x1p_sq = x1p * x1p;
    let y1p_sq = y1p * y1p;

    let lambda = x1p_sq / rx_sq + y1p_sq / ry_sq;
    if lambda > 1.0 {
        let s = lambda.sqrt();
        rx *= s;
        ry *= s;
        rx_sq = rx * rx;
        ry_sq = ry * ry;
    }

    let num = (rx_sq * ry_sq - rx_sq * y1p_sq - ry_sq * x1p_sq).max(0.0);
    let den = (rx_sq * y1p_sq + ry_sq * x1p_sq).max(1e-9);
    let sign = if large_arc == sweep { -1.0 } else { 1.0 };
    let coef = sign * (num / den).sqrt();

    let cxp = coef * (rx * y1p / ry);
    let cyp = coef * -(ry * x1p / rx);

    let cx = cos_phi * cxp - sin_phi * cyp + (x1 + x2) * 0.5;
    let cy = sin_phi * cxp + cos_phi * cyp + (y1 + y2) * 0.5;

    let ux = (x1p - cxp) / rx;
    let uy = (y1p - cyp) / ry;
    let vx = (-x1p - cxp) / rx;
    let vy = (-y1p - cyp) / ry;

    let theta1 = vec_angle(1.0, 0.0, ux, uy);
    let mut dtheta = vec_angle(ux, uy, vx, vy);
    if !sweep && dtheta > 0.0 {
        dtheta -= 2.0 * PI;
    } else if sweep && dtheta < 0.0 {
        dtheta += 2.0 * PI;
    }

    let segs = ((dtheta.abs() / (PI * 0.5)).ceil() as usize).max(1);
    let delta = dtheta / segs as f32;
    let t = (4.0 / 3.0) * (delta * 0.25).tan();

    let mut a1 = theta1;
    for _ in 0..segs {
        let a2 = a1 + delta;
        let (sin1, cos1) = a1.sin_cos();
        let (sin2, cos2) = a2.sin_cos();

        let p1x = cos1 - t * sin1;
        let p1y = sin1 + t * cos1;
        let p2x = cos2 + t * sin2;
        let p2y = sin2 - t * cos2;
        let pex = cos2;
        let pey = sin2;

        let map = |px: f32, py: f32| -> (f32, f32) {
            let ex = rx * px;
            let ey = ry * py;
            (
                cos_phi * ex - sin_phi * ey + cx,
                sin_phi * ex + cos_phi * ey + cy,
            )
        };
        let (c1x, c1y) = map(p1x, p1y);
        let (c2x, c2y) = map(p2x, p2y);
        let (ex, ey) = map(pex, pey);
        pb.cubic_to(c1x, c1y, c2x, c2y, ex, ey);
        a1 = a2;
    }
}

fn vec_angle(ux: f32, uy: f32, vx: f32, vy: f32) -> f32 {
    let dot = ux * vx + uy * vy;
    let len = ((ux * ux + uy * uy) * (vx * vx + vy * vy)).sqrt().max(1e-9);
    let cos_v = (dot / len).clamp(-1.0, 1.0);
    let ang = cos_v.acos();
    if ux * vy - uy * vx < 0.0 { -ang } else { ang }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_bounds_snap_at_fractional_display_scales() {
        for ppp in [1.0, 1.25, 1.5, 1.75, 2.0] {
            for size in [12.5, 14., 15., 23.] {
                let center = Pos2::new(45.23, 71.3);
                let rect = icon_rect(center, size, ppp);
                for point in [rect.min, rect.max] {
                    let pixel = point * ppp;
                    assert!((pixel.x - pixel.x.round()).abs() < 0.001);
                    assert!((pixel.y - pixel.y.round()).abs() < 0.001);
                }
                assert!((rect.center() - center).length() * ppp <= 0.71);
            }
        }
    }

    #[test]
    fn all_58_icons_parse_and_rasterize_cleanly() {
        assert!(IconId::ALL.len() >= 58);
        for &id in IconId::ALL {
            let pix = rasterize_icon_pixmap(id, 32, 1.65)
                .unwrap_or_else(|| panic!("Icon {id:?} failed to parse/rasterize"));
            let non_zero_alpha = pix.data().chunks_exact(4).filter(|c| c[3] > 0).count();
            assert!(
                non_zero_alpha > 8,
                "Icon {id:?} produced empty pixmap ({non_zero_alpha} pixels)"
            );
        }
    }
}
