//! Shared serde & validation helpers for zero-breakage v1.8.5 config compatibility.

use serde::{Deserialize, Deserializer};

/// Deserialize a value, treating JSON `null` as `T::default()`.
pub fn null_to_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

/// Deserialize a `bool`, treating JSON `null` as `true`.
pub fn null_to_true<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Option::<bool>::deserialize(deserializer)?.unwrap_or(true))
}

/// Deserialize an `i32`, treating JSON `null` as `1000`.
pub fn null_to_1000_i32<'de, D>(deserializer: D) -> Result<i32, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Option::<i32>::deserialize(deserializer)?.unwrap_or(1000))
}

/// Deserialize an `f64`, treating JSON `null` as `1.0`.
pub fn null_to_one_f64<'de, D>(deserializer: D) -> Result<f64, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Option::<f64>::deserialize(deserializer)?.unwrap_or(1.0))
}

/// Returns `true` if `s` is a valid WPF/v1.8.5 color hex string (`#RRGGBB` or `#AARRGGBB`).
#[must_use]
pub fn is_valid_argb_hex(s: Option<&str>) -> bool {
    let Some(raw) = s else {
        return false;
    };
    let trimmed = raw.trim();
    if !trimmed.starts_with('#') {
        return false;
    }
    let hex = &trimmed[1..];
    (hex.len() == 6 || hex.len() == 8) && hex.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Normalize a valid color hex string (trimmed), or return `None` if invalid.
#[must_use]
pub fn clean_argb_hex(s: Option<&str>) -> Option<String> {
    let raw = s?.trim();
    if is_valid_argb_hex(Some(raw)) {
        Some(raw.to_string())
    } else {
        None
    }
}
