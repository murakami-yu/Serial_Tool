//! Runtime Windows system CJK & monospace font discovery via `fontdb 0.23` (zero bundled fonts).
//!
//! Aligned with `Lyra`'s `lyra-ui/src/fonts.rs` and SerialTool v1.8.5's validated terminal combo
//! (`Cascadia Mono` + `SimSun` / `Microsoft YaHei UI`).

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
    pub mono_family: Option<String>,
    pub ui_cjk_family: Option<String>,
    pub terminal_cjk_family: Option<String>,
    pub load_ms: f64,
}

/// Discover and register system monospace + UI CJK + terminal CJK fonts into `egui::Context`.
pub fn load_system_fonts(ctx: &egui::Context) -> LoadedFontsReport {
    let start = std::time::Instant::now();
    let mut db = fontdb::Database::new();
    db.load_system_fonts();

    let (defs, mut report) = build_font_definitions(&db);
    if report.mono_family.is_some() || report.ui_cjk_family.is_some() {
        ctx.set_fonts(defs);
    } else {
        warn!("no system CJK/monospace fonts resolved via fontdb; using egui defaults");
    }
    report.load_ms = start.elapsed().as_secs_f64() * 1000.0;
    report
}

#[must_use]
pub fn build_font_definitions(db: &fontdb::Database) -> (FontDefinitions, LoadedFontsReport) {
    let mut fonts = FontDefinitions::default();
    let mut report = LoadedFontsReport::default();

    let mut mono_key: Option<String> = None;
    for &cand in MONO_CANDIDATES {
        if let Some((id, matched)) = find_face(db, cand)
            && let Some((bytes, face_index)) = read_face_bytes(db, id)
        {
            let key = format!("st_sys_mono_{matched}");
            let mut data = FontData::from_owned(bytes);
            data.index = face_index;
            fonts.font_data.insert(key.clone(), Arc::new(data));
            fonts
                .families
                .entry(FontFamily::Monospace)
                .or_default()
                .insert(0, key.clone());
            mono_key = Some(key);
            report.mono_family = Some(matched.clone());
            debug!(family = %matched, face_index, "loaded system monospace font");
            break;
        }
    }

    let mut ui_cjk_key: Option<String> = None;
    for &cand in UI_CJK_CANDIDATES {
        if let Some((id, matched)) = find_face(db, cand)
            && let Some((bytes, face_index)) = read_face_bytes(db, id)
        {
            let key = format!("st_sys_cjk_{matched}");
            let mut data = FontData::from_owned(bytes);
            data.index = face_index;
            fonts.font_data.insert(key.clone(), Arc::new(data));
            fonts
                .families
                .entry(FontFamily::Proportional)
                .or_default()
                .push(key.clone());
            fonts
                .families
                .entry(FontFamily::Monospace)
                .or_default()
                .push(key.clone());
            ui_cjk_key = Some(key);
            report.ui_cjk_family = Some(matched.clone());
            debug!(family = %matched, face_index, "loaded system UI CJK font");
            break;
        }
    }

    // Dedicated terminal family: Cascadia Mono (or Consolas) + SimSun (v1.8.5 validated pair)
    let mut term_cjk_key: Option<String> = None;
    for &cand in TERMINAL_CJK_CANDIDATES {
        if let Some((id, matched)) = find_face(db, cand)
            && let Some((bytes, face_index)) = read_face_bytes(db, id)
        {
            let key = format!("st_term_cjk_{matched}");
            if !fonts.font_data.contains_key(&key) {
                let mut data = FontData::from_owned(bytes);
                data.index = face_index;
                fonts.font_data.insert(key.clone(), Arc::new(data));
            }
            term_cjk_key = Some(key);
            report.terminal_cjk_family = Some(matched.clone());
            debug!(family = %matched, face_index, "loaded terminal CJK font");
            break;
        }
    }

    let mut term_chain = Vec::new();
    if let Some(mk) = mono_key {
        term_chain.push(mk);
    }
    if let Some(tk) = term_cjk_key.or(ui_cjk_key) {
        term_chain.push(tk);
    }
    // Keep egui's built-in monospace fallback at tail for missing box-drawing/symbols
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

fn read_face_bytes(db: &fontdb::Database, id: fontdb::ID) -> Option<(Vec<u8>, u32)> {
    let (source, face_index) = db.face_source(id)?;
    let bytes = match source {
        fontdb::Source::File(path) => std::fs::read(&path).ok()?,
        fontdb::Source::Binary(data) => data.as_ref().as_ref().to_vec(),
        fontdb::Source::SharedFile(_, data) => data.as_ref().as_ref().to_vec(),
    };
    if bytes.is_empty() {
        return None;
    }
    Some((bytes, face_index))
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
