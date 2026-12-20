//! Hand-written typed representation of Minecraft `pack.mcmeta` files.
//!
//! Supports both legacy (`pack_format` / `supported_formats` / `formats`) and modern
//! (`min_format` / `max_format` with `[major, minor]` versions) formats while preserving
//! all unknown, modded, or custom server metadata fields untouched.

use crate::error::{Error, Result};
use crate::numbers::clean_json_numbers;
use crate::types::atlas::FilterPattern;
use crate::types::value_as_i32;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Number, Value};

/// Root structure of a Minecraft `pack.mcmeta` file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PackMcmeta {
    /// Core `"pack"` metadata section, if present.
    pub pack: Option<PackMetadata>,
    /// Optional `"overlays"` section defining version-gated overlay directories.
    pub overlays: Option<PackOverlays>,
    /// Optional `"filter"` section blocking lower-pack resources.
    pub filter: Option<PackFilter>,
    /// Any unknown, modded, or extra top-level fields (`language`, `features`, etc.).
    pub extra: Map<String, Value>,
}

/// The `"pack"` metadata object inside `pack.mcmeta`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PackMetadata {
    /// Pack description (string, JSON text component object, or array).
    pub description: Option<Value>,
    /// Legacy single pack format number (up to 1.21.8).
    pub pack_format: Option<i32>,
    /// Legacy supported format range (1.20.2–1.21.8).
    pub supported_formats: Option<FormatRange>,
    /// Modern minimum supported format version (1.21.9+ / 26.x).
    pub min_format: Option<PackVersion>,
    /// Modern maximum supported format version (1.21.9+ / 26.x).
    pub max_format: Option<PackVersion>,
    /// Any unknown or modded fields preserved verbatim.
    pub extra: Map<String, Value>,
}

/// The `"overlays"` section of `pack.mcmeta`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PackOverlays {
    /// Ordered list of overlay directory entries.
    pub entries: Option<Vec<OverlayEntry>>,
    /// Any unknown or modded fields preserved verbatim.
    pub extra: Map<String, Value>,
}

/// A single entry in `overlays.entries`.
#[derive(Clone, Debug, PartialEq)]
pub struct OverlayEntry {
    /// Relative directory name inside the resource pack.
    pub directory: String,
    /// Modern minimum format version (1.21.9+ / 26.x).
    pub min_format: Option<PackVersion>,
    /// Modern maximum format version (1.21.9+ / 26.x).
    pub max_format: Option<PackVersion>,
    /// Legacy format range (1.20.2–1.21.8).
    pub formats: Option<FormatRange>,
    /// Any unknown or modded fields preserved verbatim.
    pub extra: Map<String, Value>,
}

/// A Minecraft pack format version: either a major integer (`69`) or `[major, minor]` (`[69, 0]`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PackVersion {
    /// Single major format number (e.g. `69`).
    Integer(i32),
    /// Explicit `[major, minor]` pair (e.g. `[84, 0]`).
    Decimal([i32; 2]),
}

/// Legacy inclusive pack format range (`34`, `[34, 46]`, or `{"min_inclusive": ..., "max_inclusive": ...}`).
#[derive(Clone, Debug, PartialEq)]
pub enum FormatRange {
    /// Single format number.
    Int(i32),
    /// Two-element `[min, max]` array.
    List([i32; 2]),
    /// Explicit inclusive range object.
    Object {
        /// Minimum inclusive pack version.
        min_inclusive: PackVersion,
        /// Maximum inclusive pack version.
        max_inclusive: PackVersion,
        /// Any unknown or modded fields preserved verbatim.
        extra: Map<String, Value>,
    },
}

/// The `"filter"` section of `pack.mcmeta`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PackFilter {
    /// Resource-location regex rules blocking assets from lower packs.
    pub block: Vec<FilterPattern>,
    /// Any unknown or modded fields preserved verbatim.
    pub extra: Map<String, Value>,
}

impl PackMcmeta {
    /// Parses a [`PackMcmeta`] from a JSON string.
    pub fn from_json(json: &str) -> Result<Self> {
        let value: Value = serde_json::from_str(json)?;
        Self::from_value(value)
    }

    /// Parses a [`PackMcmeta`] from a [`serde_json::Value`].
    pub fn from_value(value: Value) -> Result<Self> {
        let Value::Object(mut map) = value else {
            return Err(Error::InvalidRootType { expected: "object" });
        };

        let pack = map
            .remove("pack")
            .filter(|v| !v.is_null())
            .map(PackMetadata::from_value)
            .transpose()?;

        let overlays = map
            .remove("overlays")
            .filter(|v| !v.is_null())
            .map(PackOverlays::from_value)
            .transpose()?;

        let filter = map
            .remove("filter")
            .filter(|v| !v.is_null())
            .map(PackFilter::from_value)
            .transpose()?;

        Ok(Self {
            pack,
            overlays,
            filter,
            extra: map,
        })
    }

    /// Converts this [`PackMcmeta`] back into a [`serde_json::Value`].
    #[must_use]
    pub fn to_value(&self) -> Value {
        let mut map = self.extra.clone();
        if let Some(pack) = &self.pack {
            map.insert("pack".to_string(), pack.to_value());
        }
        if let Some(overlays) = &self.overlays {
            map.insert("overlays".to_string(), overlays.to_value());
        }
        if let Some(filter) = &self.filter {
            map.insert("filter".to_string(), filter.to_value());
        }
        Value::Object(map)
    }

    /// Serializes this [`PackMcmeta`] to compact JSON with normalized numbers.
    pub fn to_compact_json(&self) -> Result<String> {
        let mut val = self.to_value();
        clean_json_numbers(&mut val);
        Ok(serde_json::to_string(&val)?)
    }

    /// Returns the slice of configured overlay entries, or an empty slice if none.
    #[must_use]
    pub fn overlay_entries(&self) -> &[OverlayEntry] {
        self.overlays
            .as_ref()
            .and_then(|o| o.entries.as_deref())
            .unwrap_or_default()
    }

    /// Returns `true` if `filter.block` contains at least one rule.
    #[must_use]
    pub fn has_resource_filters(&self) -> bool {
        self.filter.as_ref().is_some_and(|f| !f.block.is_empty())
    }
}

impl Serialize for PackMcmeta {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        self.to_value().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for PackMcmeta {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Self::from_value(value).map_err(serde::de::Error::custom)
    }
}

impl PackMetadata {
    /// Parses a [`PackMetadata`] from a [`serde_json::Value`].
    pub fn from_value(value: Value) -> Result<Self> {
        let Value::Object(mut map) = value else {
            return Err(Error::Schema(
                "pack.mcmeta \"pack\" field must be an object".to_string(),
            ));
        };

        let description = map.remove("description").filter(|v| !v.is_null());
        let pack_format = map
            .remove("pack_format")
            .filter(|v| !v.is_null())
            .map(|v| value_as_i32(&v, "pack_format"))
            .transpose()?;
        let supported_formats = map
            .remove("supported_formats")
            .filter(|v| !v.is_null())
            .map(FormatRange::from_value)
            .transpose()?;
        let min_format = map
            .remove("min_format")
            .filter(|v| !v.is_null())
            .map(PackVersion::from_value)
            .transpose()?;
        let max_format = map
            .remove("max_format")
            .filter(|v| !v.is_null())
            .map(PackVersion::from_value)
            .transpose()?;

        Ok(Self {
            description,
            pack_format,
            supported_formats,
            min_format,
            max_format,
            extra: map,
        })
    }

    /// Converts this [`PackMetadata`] back into a [`serde_json::Value`].
    #[must_use]
    pub fn to_value(&self) -> Value {
        let mut map = self.extra.clone();
        if let Some(desc) = &self.description {
            map.insert("description".to_string(), desc.clone());
        }
        if let Some(fmt) = self.pack_format {
            map.insert("pack_format".to_string(), Value::Number(Number::from(fmt)));
        }
        if let Some(supported) = &self.supported_formats {
            map.insert("supported_formats".to_string(), supported.to_value());
        }
        if let Some(min_fmt) = self.min_format {
            map.insert("min_format".to_string(), min_fmt.to_value());
        }
        if let Some(max_fmt) = self.max_format {
            map.insert("max_format".to_string(), max_fmt.to_value());
        }
        Value::Object(map)
    }
}

impl Serialize for PackMetadata {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        self.to_value().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for PackMetadata {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Self::from_value(value).map_err(serde::de::Error::custom)
    }
}

impl PackOverlays {
    /// Parses a [`PackOverlays`] from a [`serde_json::Value`].
    pub fn from_value(value: Value) -> Result<Self> {
        let Value::Object(mut map) = value else {
            return Err(Error::Schema(
                "pack.mcmeta \"overlays\" field must be an object".to_string(),
            ));
        };

        let entries = match map.remove("entries") {
            Some(Value::Array(items)) => Some(
                items
                    .into_iter()
                    .map(OverlayEntry::from_value)
                    .collect::<Result<Vec<_>>>()?,
            ),
            Some(Value::Null) | None => None,
            Some(_) => {
                return Err(Error::Schema(
                    "pack.mcmeta \"overlays.entries\" must be an array".to_string(),
                ));
            }
        };

        Ok(Self {
            entries,
            extra: map,
        })
    }

    /// Converts this [`PackOverlays`] back into a [`serde_json::Value`].
    #[must_use]
    pub fn to_value(&self) -> Value {
        let mut map = self.extra.clone();
        if let Some(entries) = &self.entries {
            map.insert(
                "entries".to_string(),
                Value::Array(entries.iter().map(OverlayEntry::to_value).collect()),
            );
        }
        Value::Object(map)
    }
}

impl Serialize for PackOverlays {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        self.to_value().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for PackOverlays {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Self::from_value(value).map_err(serde::de::Error::custom)
    }
}

impl OverlayEntry {
    /// Parses an [`OverlayEntry`] from a [`serde_json::Value`].
    pub fn from_value(value: Value) -> Result<Self> {
        let Value::Object(mut map) = value else {
            return Err(Error::Schema(
                "pack.mcmeta overlay entry must be an object".to_string(),
            ));
        };

        let directory = match map.remove("directory") {
            Some(Value::String(s)) => s,
            Some(_) => {
                return Err(Error::Schema(
                    "pack.mcmeta overlay \"directory\" must be a string".to_string(),
                ));
            }
            None => {
                return Err(Error::Schema(
                    "pack.mcmeta overlay entry missing \"directory\"".to_string(),
                ));
            }
        };

        let min_format = map
            .remove("min_format")
            .filter(|v| !v.is_null())
            .map(PackVersion::from_value)
            .transpose()?;
        let max_format = map
            .remove("max_format")
            .filter(|v| !v.is_null())
            .map(PackVersion::from_value)
            .transpose()?;
        let formats = map
            .remove("formats")
            .filter(|v| !v.is_null())
            .map(FormatRange::from_value)
            .transpose()?;

        Ok(Self {
            directory,
            min_format,
            max_format,
            formats,
            extra: map,
        })
    }

    /// Converts this [`OverlayEntry`] back into a [`serde_json::Value`].
    #[must_use]
    pub fn to_value(&self) -> Value {
        let mut map = self.extra.clone();
        map.insert(
            "directory".to_string(),
            Value::String(self.directory.clone()),
        );
        if let Some(min_fmt) = self.min_format {
            map.insert("min_format".to_string(), min_fmt.to_value());
        }
        if let Some(max_fmt) = self.max_format {
            map.insert("max_format".to_string(), max_fmt.to_value());
        }
        if let Some(formats) = &self.formats {
            map.insert("formats".to_string(), formats.to_value());
        }
        Value::Object(map)
    }
}

impl Serialize for OverlayEntry {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        self.to_value().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for OverlayEntry {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Self::from_value(value).map_err(serde::de::Error::custom)
    }
}

impl PackVersion {
    /// Returns the major format number.
    #[must_use]
    pub const fn major(self) -> i32 {
        match self {
            Self::Integer(major) | Self::Decimal([major, _]) => major,
        }
    }

    /// Returns the minor format number (`0` for [`PackVersion::Integer`]).
    #[must_use]
    pub const fn minor(self) -> i32 {
        match self {
            Self::Integer(_) => 0,
            Self::Decimal([_, minor]) => minor,
        }
    }

    /// Returns `(major, minor)`.
    #[must_use]
    pub const fn as_tuple(self) -> (i32, i32) {
        (self.major(), self.minor())
    }

    /// Parses a [`PackVersion`] from a [`serde_json::Value`].
    pub fn from_value(value: Value) -> Result<Self> {
        match value {
            Value::Array(items) => match items.as_slice() {
                [major] => Ok(Self::Integer(value_as_i32(major, "pack_version[0]")?)),
                [major, minor] => Ok(Self::Decimal([
                    value_as_i32(major, "pack_version[0]")?,
                    value_as_i32(minor, "pack_version[1]")?,
                ])),
                _ => Err(Error::Schema(
                    "pack version array must have 1 or 2 integers".to_string(),
                )),
            },
            other => Ok(Self::Integer(value_as_i32(&other, "pack_version")?)),
        }
    }

    /// Converts this [`PackVersion`] back into a [`serde_json::Value`].
    #[must_use]
    pub fn to_value(self) -> Value {
        match self {
            Self::Integer(major) => Value::Number(Number::from(major)),
            Self::Decimal([major, minor]) => Value::Array(vec![
                Value::Number(Number::from(major)),
                Value::Number(Number::from(minor)),
            ]),
        }
    }
}

impl Serialize for PackVersion {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        self.to_value().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for PackVersion {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Self::from_value(value).map_err(serde::de::Error::custom)
    }
}

impl FormatRange {
    /// Parses a [`FormatRange`] from a [`serde_json::Value`].
    pub fn from_value(value: Value) -> Result<Self> {
        match value {
            Value::Array(items) => match items.as_slice() {
                [min, max] => Ok(Self::List([
                    value_as_i32(min, "formats[0]")?,
                    value_as_i32(max, "formats[1]")?,
                ])),
                _ => Err(Error::Schema(
                    "format range array must have exactly 2 integers".to_string(),
                )),
            },
            Value::Object(mut map) => {
                let min_val = map.remove("min_inclusive").ok_or_else(|| {
                    Error::Schema("format range object missing \"min_inclusive\"".to_string())
                })?;
                let max_val = map.remove("max_inclusive").ok_or_else(|| {
                    Error::Schema("format range object missing \"max_inclusive\"".to_string())
                })?;
                let min_inclusive = PackVersion::from_value(min_val)?;
                let max_inclusive = PackVersion::from_value(max_val)?;
                Ok(Self::Object {
                    min_inclusive,
                    max_inclusive,
                    extra: map,
                })
            }
            other => Ok(Self::Int(value_as_i32(&other, "formats")?)),
        }
    }

    /// Converts this [`FormatRange`] back into a [`serde_json::Value`].
    #[must_use]
    pub fn to_value(&self) -> Value {
        match self {
            Self::Int(v) => Value::Number(Number::from(*v)),
            Self::List([min, max]) => Value::Array(vec![
                Value::Number(Number::from(*min)),
                Value::Number(Number::from(*max)),
            ]),
            Self::Object {
                min_inclusive,
                max_inclusive,
                extra,
            } => {
                let mut map = extra.clone();
                map.insert("min_inclusive".to_string(), min_inclusive.to_value());
                map.insert("max_inclusive".to_string(), max_inclusive.to_value());
                Value::Object(map)
            }
        }
    }
}

impl Serialize for FormatRange {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        self.to_value().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for FormatRange {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Self::from_value(value).map_err(serde::de::Error::custom)
    }
}

impl PackFilter {
    /// Parses a [`PackFilter`] from a [`serde_json::Value`].
    pub fn from_value(value: Value) -> Result<Self> {
        let Value::Object(mut map) = value else {
            return Err(Error::Schema(
                "pack.mcmeta \"filter\" field must be an object".to_string(),
            ));
        };

        let block = match map.remove("block") {
            Some(Value::Array(items)) => items
                .into_iter()
                .map(FilterPattern::from_value)
                .collect::<Result<Vec<_>>>()?,
            Some(Value::Null) | None => Vec::new(),
            Some(_) => {
                return Err(Error::Schema(
                    "pack.mcmeta \"filter.block\" must be an array".to_string(),
                ));
            }
        };

        Ok(Self { block, extra: map })
    }

    /// Converts this [`PackFilter`] back into a [`serde_json::Value`].
    #[must_use]
    pub fn to_value(&self) -> Value {
        let mut map = self.extra.clone();
        map.insert(
            "block".to_string(),
            Value::Array(self.block.iter().map(FilterPattern::to_value).collect()),
        );
        Value::Object(map)
    }
}

impl Serialize for PackFilter {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        self.to_value().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for PackFilter {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Self::from_value(value).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_legacy_and_modern_pack_mcmeta_preserving_extras() {
        let raw = r#"{
            "pack": {
                "description": { "text": "My Pack", "color": "gold" },
                "pack_format": 34,
                "supported_formats": { "min_inclusive": 34, "max_inclusive": 64, "note": "legacy" },
                "min_format": [69, 0],
                "max_format": 97,
                "custom_pack_field": "kept"
            },
            "overlays": {
                "entries": [
                    { "directory": "overlay_legacy", "formats": [34, 46] },
                    { "directory": "overlay_modern", "min_format": [69, 0], "max_format": [84, 1], "extra_entry": true }
                ],
                "extra_overlays": 1
            },
            "filter": {
                "block": [
                    { "namespace": "minecraft", "path": "recipes/.*" }
                ]
            },
            "sodium": { "ignored_shaders": ["foo"] }
        }"#;

        let mcmeta = PackMcmeta::from_json(raw).unwrap();
        let pack = mcmeta.pack.as_ref().unwrap();
        assert_eq!(pack.pack_format, Some(34));
        assert_eq!(pack.min_format, Some(PackVersion::Decimal([69, 0])));
        assert_eq!(pack.max_format, Some(PackVersion::Integer(97)));
        assert_eq!(pack.extra.get("custom_pack_field"), Some(&json!("kept")));

        assert_eq!(mcmeta.overlay_entries().len(), 2);
        assert_eq!(mcmeta.overlay_entries()[0].directory, "overlay_legacy");
        assert_eq!(
            mcmeta.overlay_entries()[0].formats,
            Some(FormatRange::List([34, 46]))
        );
        assert_eq!(
            mcmeta.overlay_entries()[1].max_format,
            Some(PackVersion::Decimal([84, 1]))
        );
        assert!(mcmeta.has_resource_filters());
        assert_eq!(
            mcmeta.extra.get("sodium"),
            Some(&json!({ "ignored_shaders": ["foo"] }))
        );

        let compact = mcmeta.to_compact_json().unwrap();
        let reparsed: PackMcmeta = serde_json::from_str(&compact).unwrap();
        assert_eq!(reparsed, mcmeta);
    }

    #[test]
    fn pack_version_helpers_and_single_element_array() {
        let single = PackVersion::from_value(json!([75])).unwrap();
        assert_eq!(single, PackVersion::Integer(75));
        assert_eq!(single.as_tuple(), (75, 0));

        let dec = PackVersion::Decimal([84, 2]);
        assert_eq!(dec.major(), 84);
        assert_eq!(dec.minor(), 2);
    }

    #[test]
    fn rejects_non_object_root() {
        let err = PackMcmeta::from_json("42").unwrap_err();
        assert!(matches!(err, Error::InvalidRootType { expected: "object" }));
    }
}
