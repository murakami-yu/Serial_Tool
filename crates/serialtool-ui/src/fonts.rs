//! Runtime Windows system CJK & monospace font discovery via `fontdb 0.23` (zero bundled fonts).
//!
//! Aligned with `Lyra`'s `lyra-ui/src/fonts.rs` and SerialTool v1.8.5's validated terminal combo
//! (`Cascadia Mono` + `SimSun` / `Microsoft YaHei UI`), plus custom `UiFontFamily` override
//! and deduplicated shared `Arc<FontData>` buffers to minimize working set memory.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use egui::{FontData, FontDefinitions, FontFamily};
use tracing::{debug, warn};

pub const TERMINAL_FONT_FAMILY: &str = "terminal";

#[cfg(target_os = "windows")]
pub const MONO_CANDIDATES: &[&str] = &[
    "Cascadia Mono",
    "Consolas",
    "Lucida Console",
    "Courier New",
];

#[cfg(not(target_os = "windows"))]
pub const MONO_CANDIDATES: &[&str] = &[
    "SF Mono",
    "Menlo",
    "DejaVu Sans Mono",
    "Liberation Mono",
    "Courier New",
];

#[cfg(target_os = "windows")]
pub const UI_CJK_CANDIDATES: &[&str] = &[
    "Microsoft YaHei UI",
    "Microsoft YaHei",
    "SimHei",
    "DengXian",
];

#[cfg(not(target_os = "windows"))]
pub const UI_CJK_CANDIDATES: &[&str] = &[
    "PingFang SC",
    "Noto Sans CJK SC",
    "Source Han Sans SC",
    "WenQuanYi Micro Hei",
];

#[cfg(target_os = "windows")]
pub const TERMINAL_CJK_CANDIDATES: &[&str] = &[
    "SimSun",
    "NSimSun",
    "Microsoft YaHei UI",
    "Microsoft YaHei",
];

#[cfg(not(target_os = "windows"))]
pub const TERMINAL_CJK_CANDIDATES: &[&str] = &["PingFang SC", "Noto Sans CJK SC"];

#[derive(Debug, Clone, Default)]
pub struct LoadedFontsReport {
    pub custom_ui_family: Option<String>,
    pub mono_family: Option<String>,
    pub ui_cjk_family: Option<String>,
    pub terminal_cjk_family: Option<String>,
    pub total_font_bytes: usize,
    pub load_ms: f64,
}

/// Discover and register system monospace + UI CJK fonts into `egui::Context`.
/// Defers loading the secondary `SimSun` terminal `.ttc` (~17.5 MiB) until TerminalView is opened
/// so idle working set stays lean while preserving 100% CJK glyph coverage everywhere.
pub fn load_system_fonts(ctx: &egui::Context) -> LoadedFontsReport {
    load_system_fonts_with_custom(ctx, "")
}

/// Discover and register system fonts with an optional user `UiFontFamily` override.
pub fn load_system_fonts_with_custom(
    ctx: &egui::Context,
    custom_ui_family: &str,
) -> LoadedFontsReport {
    load_system_fonts_inner(ctx, custom_ui_family, false)
}

/// Upgrade the `"terminal"` font family to include `SimSun` (v1.8.5 `Cascadia Mono` + `SimSun`
/// fixed-width CJK pair) on demand when the user opens `TerminalView`.
pub fn load_system_fonts_with_terminal_cjk(
    ctx: &egui::Context,
    custom_ui_family: &str,
) -> LoadedFontsReport {
    load_system_fonts_inner(ctx, custom_ui_family, true)
}

fn load_system_fonts_inner(
    ctx: &egui::Context,
    custom_ui_family: &str,
    include_dedicated_terminal_cjk: bool,
) -> LoadedFontsReport {
    let start = std::time::Instant::now();
    let mut db = fontdb::Database::new();
    db.load_system_fonts();

    let (defs, mut report) = build_font_definitions_inner(
        &db,
        custom_ui_family,
        include_dedicated_terminal_cjk,
    );
    if report.mono_family.is_some()
        || report.ui_cjk_family.is_some()
        || report.custom_ui_family.is_some()
    {
        ctx.set_fonts(defs);
    } else {
        warn!("no system CJK/monospace fonts resolved via fontdb; using egui defaults");
    }
    report.load_ms = start.elapsed().as_secs_f64() * 1000.0;
    report
}

#[must_use]
pub fn build_font_definitions(db: &fontdb::Database) -> (FontDefinitions, LoadedFontsReport) {
    build_font_definitions_inner(db, "", true)
}

#[must_use]
pub fn build_font_definitions_with_custom(
    db: &fontdb::Database,
    custom_ui_family: &str,
) -> (FontDefinitions, LoadedFontsReport) {
    build_font_definitions_inner(db, custom_ui_family, true)
}

#[must_use]
fn build_font_definitions_inner(
    db: &fontdb::Database,
    custom_ui_family: &str,
    include_dedicated_terminal_cjk: bool,
) -> (FontDefinitions, LoadedFontsReport) {
    let mut fonts = FontDefinitions::default();
    let mut report = LoadedFontsReport::default();
    // Deduplicate identical backing files (e.g. msyh.ttc faces or repeated family requests)
    let mut file_cache: HashMap<(PathBuf, u32), String> = HashMap::new();

    let mut load_and_insert = |id: fontdb::ID, key_prefix: &str, matched: &str| -> Option<String> {
        let (source, face_index) = db.face_source(id)?;
        if let fontdb::Source::File(ref path) = source
            && let Some(existing) = file_cache.get(&(path.clone(), face_index))
        {
            return Some(existing.clone());
        }
        let bytes = match source {
            fontdb::Source::File(ref path) => std::fs::read(path).ok()?,
            fontdb::Source::Binary(ref data) => data.as_ref().as_ref().to_vec(),
            fontdb::Source::SharedFile(_, ref data) => data.as_ref().as_ref().to_vec(),
        };
        if bytes.is_empty() {
            return None;
        }
        report.total_font_bytes += bytes.len();
        let key = format!("{key_prefix}_{matched}");
        let mut data = FontData::from_owned(bytes);
        data.index = face_index;
        // Fit both axes to the physical pixel grid without disabling antialiasing.
        // Keep the shaper's advances, including the terminal's fixed cell width.
        #[cfg(windows)]
        {
            use egui::epaint::text::{HintingTarget, SmoothHinting};
            data.tweak.hinting_target = HintingTarget::Smooth(SmoothHinting {
                light: false,
                symmetric_rendering: false,
                preserve_linear_metrics: false,
            });
        }
        fonts.font_data.insert(key.clone(), Arc::new(data));
        if let fontdb::Source::File(path) = source {
            file_cache.insert((path, face_index), key.clone());
        }
        Some(key)
    };

    // Optional user-configured custom UI font (UiFontFamily in ui_settings.json)
    let custom_trim = custom_ui_family.trim();
    if !custom_trim.is_empty()
        && let Some((id, matched)) = find_face(db, custom_trim)
        && let Some(key) = load_and_insert(id, "st_custom", &matched)
    {
        fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(0, key.clone());
        report.custom_ui_family = Some(matched);
    }

    let mut mono_key: Option<String> = None;
    for &cand in MONO_CANDIDATES {
        if let Some((id, matched)) = find_face(db, cand)
            && let Some(key) = load_and_insert(id, "st_sys_mono", &matched)
        {
            fonts
                .families
                .entry(FontFamily::Monospace)
                .or_default()
                .insert(0, key.clone());
            mono_key = Some(key);
            report.mono_family = Some(matched.clone());
            debug!(family = %matched, "loaded system monospace font");
            break;
        }
    }

    let mut ui_cjk_key: Option<String> = None;
    let has_custom_ui = report.custom_ui_family.is_some();
    for &cand in UI_CJK_CANDIDATES {
        if let Some((id, matched)) = find_face(db, cand)
            && let Some(key) = load_and_insert(id, "st_sys_cjk", &matched)
        {
            // Place Microsoft YaHei UI ahead of egui's Ubuntu-Light so Latin + CJK match WPF v1.8.5!
            let prop = fonts.families.entry(FontFamily::Proportional).or_default();
            if has_custom_ui && !prop.is_empty() {
                prop.insert(1, key.clone());
            } else {
                prop.insert(0, key.clone());
            }
            fonts
                .families
                .entry(FontFamily::Monospace)
                .or_default()
                .push(key.clone());
            ui_cjk_key = Some(key);
            report.ui_cjk_family = Some(matched.clone());
            debug!(family = %matched, "loaded system UI CJK font");
            break;
        }
    }

    // Dedicated terminal family: Cascadia Mono (or Consolas) + SimSun (loaded lazily on TerminalView)
    let mut term_cjk_key: Option<String> = None;
    if include_dedicated_terminal_cjk {
        for &cand in TERMINAL_CJK_CANDIDATES {
            if let Some((id, matched)) = find_face(db, cand)
                && let Some(key) = load_and_insert(id, "st_term_cjk", &matched)
            {
                term_cjk_key = Some(key);
                report.terminal_cjk_family = Some(matched.clone());
                debug!(family = %matched, "loaded terminal CJK font");
                break;
            }
        }
    } else if let Some(ref ui_name) = report.ui_cjk_family {
        report.terminal_cjk_family = Some(ui_name.clone());
    }

    let mut term_chain = Vec::new();
    if let Some(mk) = mono_key {
        term_chain.push(mk);
    }
    if let Some(tk) = term_cjk_key.or(ui_cjk_key) {
        term_chain.push(tk);
    }
    if let Some(existing_mono) = fonts.families.get(&FontFamily::Monospace) {
        for f in existing_mono {
            if !term_chain.contains(f) {
                term_chain.push(f.clone());
            }
        }
    }
    fonts
        .families
        .insert(FontFamily::Name(TERMINAL_FONT_FAMILY.into()), term_chain);

    (fonts, report)
}

fn find_face(db: &fontdb::Database, candidate: &str) -> Option<(fontdb::ID, String)> {
    let query = fontdb::Query {
        families: &[fontdb::Family::Name(candidate)],
        weight: fontdb::Weight::NORMAL,
        stretch: fontdb::Stretch::Normal,
        style: fontdb::Style::Normal,
    };
    if let Some(id) = db.query(&query) {
        return Some((id, candidate.to_string()));
    }
    let needle = candidate.to_ascii_lowercase();
    let mut best: Option<(fontdb::ID, u16, String)> = None;
    for face in db.faces() {
        if face.style != fontdb::Style::Normal {
            continue;
        }
        let matched = face.families.iter().find_map(|(name, _)| {
            let lower = name.to_ascii_lowercase();
            if lower == needle || lower.contains(&needle) {
                Some(name.clone())
            } else {
                None
            }
        });
        if let Some(name) = matched {
            let dist = face.weight.0.abs_diff(fontdb::Weight::NORMAL.0);
            if best.as_ref().is_none_or(|(_, d, _)| dist < *d) {
                best = Some((face.id, dist, name));
            }
        }
    }
    best.map(|(id, _, name)| (id, name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_font_loader_discovers_windows_fonts_with_zero_bundled_binaries() {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        let (defs, report) = build_font_definitions(&db);
        assert!(
            defs.families
                .contains_key(&FontFamily::Name(TERMINAL_FONT_FAMILY.into()))
        );
        #[cfg(target_os = "windows")]
        {
            assert!(
                report.mono_family.is_some(),
                "expected Cascadia Mono or Consolas on Windows"
            );
            assert!(
                report.ui_cjk_family.is_some(),
                "expected Microsoft YaHei on Windows"
            );
            assert!(
                report.terminal_cjk_family.is_some(),
                "expected SimSun or YaHei on Windows"
            );
        }
    }
}
