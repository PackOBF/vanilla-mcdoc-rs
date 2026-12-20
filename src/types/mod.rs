//! Hand-written typed Rust structs for Minecraft resource-pack JSON formats that
//! consumers structurally inspect or rebuild (`Atlas`, `Lang`, and `PackMcmeta`).
//!
//! All types in this module use custom `serde_json::Value`-based serialization and
//! deserialization (without `#[serde(tag)]`, `#[serde(untagged)]`, or `#[serde(flatten)]`)
//! so they work identically with and without `serde_json`'s `arbitrary_precision` feature.

pub mod atlas;
pub mod lang;
pub mod pack_mcmeta;

pub use atlas::{Atlas, FilterPattern, SpriteSource, UnstitchRegion, directory_source_prefix};
pub use lang::Lang;
pub use pack_mcmeta::{
    FormatRange, OverlayEntry, PackFilter, PackMcmeta, PackMetadata, PackOverlays, PackVersion,
};

use crate::error::{Error, Result};
use serde_json::{Number, Value};

/// Leniently parses a JSON number or numeric string as `f64`.
pub(crate) fn value_as_f64(value: &Value, field: &str) -> Result<f64> {
    match value {
        Value::Number(n) => n
            .as_f64()
            .filter(|v| v.is_finite())
            .ok_or_else(|| Error::Schema(format!("field {field:?} is not a finite number"))),
        Value::String(s) => s
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
            .ok_or_else(|| Error::Schema(format!("field {field:?} is not a valid number"))),
        _ => Err(Error::Schema(format!("field {field:?} must be a number"))),
    }
}

/// Leniently parses a JSON integer, integral float (e.g. `46.0`), or numeric string as `i32`.
pub(crate) fn value_as_i32(value: &Value, field: &str) -> Result<i32> {
    match value {
        Value::Number(n) => {
            if let Some(i) = n.as_i64().and_then(|v| i32::try_from(v).ok()) {
                return Ok(i);
            }
            if let Some(f) = n.as_f64()
                && f.is_finite()
                && f.trunc() == f
                && f >= f64::from(i32::MIN)
                && f <= f64::from(i32::MAX)
            {
                return Ok(f as i32);
            }
            Err(Error::Schema(format!(
                "field {field:?} is not a valid 32-bit integer"
            )))
        }
        Value::String(s) => {
            let trimmed = s.trim();
            if let Ok(i) = trimmed.parse::<i32>() {
                return Ok(i);
            }
            if let Ok(f) = trimmed.parse::<f64>()
                && f.is_finite()
                && f.trunc() == f
                && f >= f64::from(i32::MIN)
                && f <= f64::from(i32::MAX)
            {
                return Ok(f as i32);
            }
            Err(Error::Schema(format!(
                "field {field:?} is not a valid 32-bit integer"
            )))
        }
        _ => Err(Error::Schema(format!("field {field:?} must be an integer"))),
    }
}

/// Converts a finite `f64` into a [`serde_json::Value::Number`], falling back to `0` for non-finite values.
pub(crate) fn f64_to_value(v: f64) -> Value {
    Number::from_f64(v).map_or_else(|| Value::Number(Number::from(0)), Value::Number)
}
