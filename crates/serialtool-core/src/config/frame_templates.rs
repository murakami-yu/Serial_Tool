//! `Config/frame_templates.json` (`camelCase` array) loader/saver with per-item v1 migration,
//! validation, and corrupt-item isolation (matching `MainViewModel.LoadTemplates`).

use crate::framing::FrameTemplate;

pub const FRAME_TEMPLATES_FILE_NAME: &str = "frame_templates.json";

#[derive(Debug, Clone)]
pub struct FrameTemplatesLoadResult {
    pub templates: Vec<FrameTemplate>,
    pub skipped_corrupt_items: usize,
    pub fell_back_to_defaults: bool,
}

/// Parse `Config/frame_templates.json` (`camelCase`).
///
/// - If the root JSON is malformed or not a JSON array, returns `Err` so the caller can back up
///   the corrupt file and seed `FrameTemplate::default_presets()`.
/// - Within a valid array, each element is migrated (`migrate_v1`) or deserialized independently
///   and validated (`validate()`); corrupt individual items are skipped without losing valid items.
/// - Only if zero valid templates remain does this fall back to `FrameTemplate::default_presets()`.
pub fn load_frame_templates_from_str(json: &str) -> Result<FrameTemplatesLoadResult, String> {
    let root: serde_json::Value =
        serde_json::from_str(json).map_err(|e| format!("frame_templates.json 解析失败: {e}"))?;
    let arr = root
        .as_array()
        .ok_or_else(|| "frame_templates.json 根节点必须为数组".to_string())?;

    let mut templates = Vec::new();
    let mut skipped_corrupt_items = 0usize;

    for el in arr {
        let migrated = FrameTemplate::migrate_v1(el);
        let candidate = migrated.or_else(|| serde_json::from_value::<FrameTemplate>(el.clone()).ok());
        match candidate {
            Some(t) if t.validate().is_ok() => templates.push(t),
            _ => skipped_corrupt_items += 1,
        }
    }

    if templates.is_empty() {
        return Ok(FrameTemplatesLoadResult {
            templates: FrameTemplate::default_presets(),
            skipped_corrupt_items,
            fell_back_to_defaults: true,
        });
    }

    Ok(FrameTemplatesLoadResult {
        templates,
        skipped_corrupt_items,
        fell_back_to_defaults: false,
    })
}

/// Serialize protocol templates in exact v1.8.5 `camelCase` JSON array format.
pub fn save_frame_templates_to_string(templates: &[FrameTemplate]) -> Result<String, String> {
    serde_json::to_string_pretty(templates)
        .map_err(|e| format!("frame_templates.json 序列化失败: {e}"))
}
