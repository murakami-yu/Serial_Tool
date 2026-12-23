//! Pure-Rust `egui 0.38` design system aligned with `Lyra` (`lyra-ui`):
//! runtime OS CJK/monospace fonts via `fontdb 0.23`, full 6-category 52-token palette,
//! and 60,000-point UART waveform renderer with `tiny-skia` offscreen PNG export.

pub mod fonts;
pub mod palette;
pub mod waveform;

pub use fonts::{LoadedFontsReport, TERMINAL_FONT_FAMILY, load_system_fonts};
pub use palette::{
    ARGBColor, PALETTE_CATEGORIES, Palette52, PalettePreset, TokenCategory, TokenSpec,
    builtin_presets,
};
pub use waveform::{WaveformViewState, draw_waveform_canvas, export_waveform_png};
