//! Pure-Rust `egui 0.38` design system aligned 1:1 with SerialTool v1.8.5 (`DesignSystem.xaml` + `Themes/Icons.xaml`):
//! - Exact 58-icon single-stroke vector engine (`icons.rs`) via `tiny-skia` HiDPI cached textures
//! - Runtime OS CJK/monospace fonts via `fontdb 0.23` (zero bundled fonts)
//! - Full 6-preset × 6-category × 52-token real-time `Palette52` & `PaletteFlyout`
//! - 3-tier `PerformanceProfile` (Auto / Standard / LowPower)
//! - Pixel-faithful 44px frameless `AppTitleBar` (5 views with icons + Win11 Snap Layouts rect reporting)
//! - Reusable v1.8.5 widgets (`segmented_control`, `segmented_control_icons`, `ios_switch`, `ios_switch_xs`,
//!   `rounded_checkbox`, `styled_combo`, `circle_icon_btn`, `circle_send_btn`, `InlineBaudComboBox`, `QuickColorPopover`)
//! - Intuitive v1.8.5 `ChartView` (stacked RX/TX UART 8N1 logic-analyzer oscilloscope + 12-col Field Plot + 2x PNG/CSV export).

pub mod anim;
pub mod fonts;
pub mod icons;
pub mod input;
pub mod palette;
pub mod palette_flyout;
pub mod performance;
pub mod shortcuts;
pub mod title_bar;
pub mod waveform;
pub mod widgets;

pub use anim::{
    DualCrossSlideSample, EaseKind, ScalarAnim, TOAST_ENTER_OPACITY_SEC, TOAST_ENTER_SLIDE_SEC,
    TOAST_EXIT_SEC, TOAST_HOLD_SEC, TOAST_TOTAL_SEC, ToastAnimSample, animate_bool_cubic,
    animate_directional_switch, animate_dual_cross_slide, animate_entrance, animate_hover,
    animate_pulse_seq, animate_scalar, animate_segment_pill, animate_spin_360, animations_enabled,
    cubic_ease_out, eval_pulse_anim, eval_toast_anim, lerp_color, lerp_f32, paint_clipped_child,
    quad_ease_in, scale_alpha, set_animations_enabled, snap_scalar,
};

pub use fonts::{
    LoadedFontsReport, TERMINAL_FONT_FAMILY, load_system_fonts, load_system_fonts_with_custom,
    load_system_fonts_with_terminal_cjk,
};
pub use icons::{IconId, paint_app_logo, paint_icon, paint_icon_stroke, rasterize_icon_pixmap};
pub use palette::{
    ACCENT_SWATCHES, ARGBColor, Derived12Tokens, HighlightPalette, PALETTE_CATEGORIES, Palette52,
    PalettePreset, QUICK_SWATCHES, TOKEN_SPECS, TokenCategory, TokenSpec, blend_over,
    builtin_presets, compute_default_term_tab_strip_bg, compute_derived_control_border,
    compute_derived_separator, compute_highlight_palette, contrast_ratio,
    derive_ansi_bright_white, ensure_chromatic_for_hue_pick, ensure_contrast_color, hsv_to_argb,
    idx, pick_high_contrast_badge_colors, relative_luminance, rgb_to_hsv,
};
pub use palette_flyout::{
    PaletteFlyoutOutput, PaletteFlyoutState, UltraEffect, draw_palette_flyout,
};
pub use performance::{
    LOW_CPU_CORE_THRESHOLD, LOW_MEMORY_THRESHOLD_BYTES, MIN_FULL_GPU_RENDER_TIER, PerformanceMode,
    PerformanceProfile, evaluate_hardware, format_mode, parse_mode,
};
pub use title_bar::{ActiveFlyout, AppView, TitleBarOutput, TitleBarProps, draw_title_bar};
pub use waveform::{
    ChartViewOutput, ChartViewState, WaveformViewState, draw_chart_view, draw_waveform_canvas,
    export_dual_uart_png, export_field_plot_png, export_waveform_png, format_freq_hz,
    format_time_sec,
};
pub use widgets::{
    BAUD_PRESETS, BaudComboBoxState, ButtonKind, MAX_BAUD_INPUT, MIN_BAUD_INPUT,
    QuickColorPopoverState, VectorIcon, borderless_icon_btn, circle_icon_btn, circle_send_btn,
    compute_combo_popup_width, danger_button, draw_app_s1_icon, draw_quick_color_popover,
    icon_button, icon_text_button, inline_baud_combo, ios_switch, ios_switch_xs,
    paint_checkerboard, paint_dashed_rounded_rect, paint_rotated_chevron, paint_rotated_refresh,
    paint_vector_icon, paint_wavy_underline, pill_badge, primary_button, rounded_checkbox,
    segmented_control, segmented_control_icons, status_dot, styled_combo, subtle_button,
    tinted_button,
};
