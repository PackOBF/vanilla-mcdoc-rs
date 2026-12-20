//! # `vanilla-mcdoc-rs`
//!
//! Hybrid Minecraft Java Edition resource-pack JSON parser, analyzer, version filter,
//! and transformer.
//!
//! ## Architecture
//! - **Hand-written typed structs** ([`Atlas`], [`Lang`], [`PackMcmeta`]) for formats that
//!   consumers structurally query or rebuild.
//! - **Runtime `vanilla-mcdoc` walker over [`serde_json::Value`]** for all other
//!   resource-pack JSON assets (`models`, `blockstates`, `items`, `font`, `sounds.json`,
//!   `equipment`, `particles`, `waypoint_style`, `post_effect`, `shaders`, `*.png.mcmeta`),
//!   backed by an embedded pruned schema and an explicit declarative override layer.
//!
//! The core library performs **zero runtime filesystem or network I/O**, making it safe for
//! native targets, JNI, and `wasm32-unknown-unknown`.
//!
//! ## Example
//!
//! ```
//! use vanilla_mcdoc_rs::{
//!     AssetKind, AssetRefKind, McVersion, TransformOptions, collect_ids, parse_value,
//!     transform_to_string,
//! };
//!
//! let raw = r##"{
//!     "parent": "minecraft:item/generated",
//!     "textures": { "layer0": "my_pack:item/ruby", "particle": "#layer0" },
//!     "overrides": [{ "predicate": { "custom_model_data": 1 }, "model": "my_pack:item/ruby_alt" }],
//!     "credit": "Made with Blockbench"
//! }"##;
//!
//! let mut value = parse_value(raw).unwrap();
//! let refs = collect_ids(AssetKind::Model, &value, None).unwrap();
//! assert!(refs.iter().any(|r| r.kind == AssetRefKind::Texture && r.id.to_string() == "my_pack:item/ruby"));
//! assert!(!refs.iter().any(|r| r.raw == "#layer0"));
//!
//! // Target 1.21.4+: `overrides` and unknown `credit` are stripped by default.
//! let opts = TransformOptions {
//!     target_version: Some(McVersion::new(&[1, 21, 4])),
//!     clean_numbers: true,
//!     strip_unknown_fields: true,
//! };
//! let out = transform_to_string(AssetKind::Model, &mut value, &opts, &|r: &vanilla_mcdoc_rs::AssetRef| {
//!     if r.kind == AssetRefKind::Texture && r.id.namespace == "my_pack" {
//!         Some("_:a".to_string())
//!     } else {
//!         None
//!     }
//! })
//! .unwrap();
//!
//! assert!(!out.contains("overrides"));
//! assert!(!out.contains("credit"));
//! assert!(out.contains("\"_:a\""));
//! ```

pub mod error;
pub mod identifier;
pub mod numbers;
pub mod schema;
pub mod types;
pub mod version;
pub mod walker;

pub use error::{Error, Result};
pub use identifier::{AssetRef, AssetRefKind, Identifier, NoopRemapper, Remapper};
pub use numbers::{clean_json_numbers, normalize_json_number};
pub use schema::Schema;
pub use types::{
    Atlas, FilterPattern, FormatRange, Lang, OverlayEntry, PackFilter, PackMcmeta, PackMetadata,
    PackOverlays, PackVersion, SpriteSource, UnstitchRegion, directory_source_prefix,
};
pub use version::{McVersion, VersionRange};
pub use walker::{AssetKind, TransformOptions};

use serde_json::Value;

/// Parses a JSON string into a [`serde_json::Value`].
pub fn parse_value(json: &str) -> Result<Value> {
    Ok(serde_json::from_str(json)?)
}

/// Visits all referenced asset identifiers in `value` using the embedded pruned schema.
pub fn visit_ids(
    kind: AssetKind,
    value: &Value,
    target_version: Option<&McVersion>,
    visitor: &mut impl FnMut(AssetRef),
) -> Result<()> {
    let schema = Schema::embedded()?;
    walker::visit_ids(schema, kind, value, target_version, visitor)
}

/// Collects all referenced asset identifiers in `value` using the embedded pruned schema.
pub fn collect_ids(
    kind: AssetKind,
    value: &Value,
    target_version: Option<&McVersion>,
) -> Result<Vec<AssetRef>> {
    let schema = Schema::embedded()?;
    walker::collect_ids(schema, kind, value, target_version)
}

/// Transforms `value` in place using the embedded pruned schema: filters fields/entries
/// incompatible with `options.target_version`, rewrites asset identifiers via `remapper`,
/// preserves unknown keys, and optionally normalizes numbers.
pub fn transform(
    kind: AssetKind,
    value: &mut Value,
    options: &TransformOptions,
    remapper: &impl Remapper,
) -> Result<()> {
    let schema = Schema::embedded()?;
    walker::transform(schema, kind, value, options, remapper)
}

/// Convenience helper that runs [`transform`] and emits compact JSON.
pub fn transform_to_string(
    kind: AssetKind,
    value: &mut Value,
    options: &TransformOptions,
    remapper: &impl Remapper,
) -> Result<String> {
    transform(kind, value, options, remapper)?;
    Ok(serde_json::to_string(value)?)
}

/// Convenience helper that parses `json`, transforms it, and emits compact JSON.
pub fn process_json_str(
    kind: AssetKind,
    json: &str,
    options: &TransformOptions,
    remapper: &impl Remapper,
) -> Result<String> {
    let mut value = parse_value(json)?;
    transform_to_string(kind, &mut value, options, remapper)
}
