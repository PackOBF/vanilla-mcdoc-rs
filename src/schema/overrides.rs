//! Explicit declarative override layer applied on top of the pruned `vanilla-mcdoc` schema.
//!
//! Never edit `schema/assets_schema.json` by hand — record all upstream inaccuracies,
//! missing defaults, special identifier formats, and verified `since`/`until` corrections here.

use crate::schema::ast::{IdAttr, McdocType, McdocTypeKind, SchemaFile, StructField, StructKey};
use crate::version::{McVersion, VersionRange};
use std::collections::HashMap;

/// Default dispatcher tag table applied when the discriminator field is absent in JSON.
#[derive(Clone, Debug, Default)]
pub struct SchemaOverrides {
    /// Maps dispatcher registry name -> default variant key when discriminator field is omitted.
    pub default_dispatcher_tags: HashMap<String, String>,
}

/// Declarative override for a struct field's `#[id(...)]` attribute.
struct FieldIdOverride {
    symbol: &'static str,
    field: &'static str,
    registry: &'static str,
    path: Option<&'static str>,
    exclude: &'static [&'static str],
    with_png_extension: bool,
    reason: &'static str,
}

/// Declarative override for a struct field's `[since, until)` version bounds.
#[allow(dead_code)]
struct FieldVersionOverride {
    symbol: &'static str,
    field: &'static str,
    since: Option<&'static str>,
    until: Option<&'static str>,
    reason: &'static str,
}

/// Declarative override for an enum variant's `[since, until)` version bounds.
#[allow(dead_code)]
struct EnumValueVersionOverride {
    symbol: &'static str,
    value: &'static str,
    since: Option<&'static str>,
    until: Option<&'static str>,
    reason: &'static str,
}

/// Declarative override for a dispatcher entry's `[since, until)` version bounds.
#[allow(dead_code)]
struct DispatcherEntryVersionOverride {
    registry: &'static str,
    key: &'static str,
    since: Option<&'static str>,
    until: Option<&'static str>,
    reason: &'static str,
}

/// Default discriminator tags when a dispatcher key field is omitted in JSON.
const DEFAULT_DISPATCHER_TAGS: &[(&str, &str)] = &[
    // In `sounds.json`, object entries without `"type"` default to `"file"`, which
    // references a `.ogg` sound file (`SoundId`), NOT a sound event.
    ("minecraft:sound_type", "file"),
];

/// Identifier overrides where `vanilla-mcdoc` omits `#[id(...)]`, omits built-in excludes,
/// or uses a special `.png` file extension format.
const FIELD_ID_OVERRIDES: &[FieldIdOverride] = &[
    FieldIdOverride {
        symbol: "::java::assets::font::BitmapProvider",
        field: "file",
        registry: "texture",
        path: None,
        exclude: &[],
        with_png_extension: true,
        reason: "Font bitmap `file` references a texture path WITH a `.png` suffix (tracked as FontTexture).",
    },
    FieldIdOverride {
        symbol: "::java::assets::model::Model",
        field: "parent",
        registry: "model",
        path: None,
        exclude: &["builtin/generated", "builtin/entity", "builtin/missing"],
        with_png_extension: false,
        reason: "Vanilla models use engine-builtin parents (`builtin/generated`, `builtin/entity`) that are not pack model files.",
    },
];

/// Version-bound overrides on struct fields discovered from auditing real vanilla assets.
/// Populated whenever upstream `vanilla-mcdoc` `since`/`until` bounds disagree with Mojang's jars.
const FIELD_VERSION_OVERRIDES: &[FieldVersionOverride] = &[];

/// Version-bound overrides on enum values discovered from auditing real vanilla assets.
const ENUM_VERSION_OVERRIDES: &[EnumValueVersionOverride] = &[];

/// Version-bound overrides on dispatcher entries discovered from auditing real vanilla assets.
const DISPATCHER_VERSION_OVERRIDES: &[DispatcherEntryVersionOverride] = &[];

/// Applies all declarative overrides to `schema` in place and returns runtime lookup metadata.
pub fn apply_overrides(schema: &mut SchemaFile) -> SchemaOverrides {
    let mut default_dispatcher_tags = HashMap::new();
    for &(registry, default_tag) in DEFAULT_DISPATCHER_TAGS {
        default_dispatcher_tags.insert(registry.to_string(), default_tag.to_string());
    }

    for ov in FIELD_ID_OVERRIDES {
        let _ = ov.reason;
        if let Some(sym) = schema.symbols.get_mut(ov.symbol) {
            apply_field_id_override(sym, ov);
        }
    }

    for ov in FIELD_VERSION_OVERRIDES {
        let _ = ov.reason;
        if let Some(sym) = schema.symbols.get_mut(ov.symbol) {
            let range = parse_override_range(ov.since, ov.until);
            apply_field_version_override(sym, ov.field, &range);
        }
    }

    for ov in ENUM_VERSION_OVERRIDES {
        let _ = ov.reason;
        if let Some(sym) = schema.symbols.get_mut(ov.symbol) {
            let range = parse_override_range(ov.since, ov.until);
            apply_enum_version_override(sym, ov.value, &range);
        }
    }

    for ov in DISPATCHER_VERSION_OVERRIDES {
        let _ = ov.reason;
        if let Some(entries) = schema.dispatchers.get_mut(ov.registry)
            && let Some(entry) = entries.get_mut(ov.key)
        {
            entry.attrs.version = parse_override_range(ov.since, ov.until);
        }
    }

    SchemaOverrides {
        default_dispatcher_tags,
    }
}

fn parse_override_range(since: Option<&str>, until: Option<&str>) -> VersionRange {
    VersionRange {
        since: since.and_then(|s| McVersion::parse(s).ok()),
        until: until.and_then(|u| McVersion::parse(u).ok()),
    }
}

fn apply_field_id_override(ty: &mut McdocType, ov: &FieldIdOverride) {
    match &mut ty.kind {
        McdocTypeKind::Struct { fields } => {
            for field in fields {
                if let StructField::Pair {
                    key: StructKey::Static(name),
                    ty: field_ty,
                    ..
                } = field
                    && name == ov.field
                {
                    field_ty.attrs.id = Some(IdAttr {
                        registry: Some(ov.registry.to_string()),
                        path: ov.path.map(str::to_string),
                        exclude: ov.exclude.iter().map(|s| (*s).to_string()).collect(),
                        definition: false,
                        with_png_extension: ov.with_png_extension,
                    });
                }
            }
        }
        McdocTypeKind::Template { child, .. } => apply_field_id_override(child, ov),
        McdocTypeKind::Union { members } => {
            for m in members {
                apply_field_id_override(m, ov);
            }
        }
        _ => {}
    }
}

fn apply_field_version_override(ty: &mut McdocType, field_name: &str, range: &VersionRange) {
    match &mut ty.kind {
        McdocTypeKind::Struct { fields } => {
            for field in fields {
                if let StructField::Pair {
                    key: StructKey::Static(name),
                    attrs,
                    ..
                } = field
                    && name == field_name
                {
                    attrs.version = range.clone();
                }
            }
        }
        McdocTypeKind::Template { child, .. } => {
            apply_field_version_override(child, field_name, range);
        }
        McdocTypeKind::Union { members } => {
            for m in members {
                apply_field_version_override(m, field_name, range);
            }
        }
        _ => {}
    }
}

fn apply_enum_version_override(ty: &mut McdocType, value_str: &str, range: &VersionRange) {
    if let McdocTypeKind::Enum { values } = &mut ty.kind {
        for v in values {
            if let crate::schema::ast::LiteralValue::String(s) = &v.value
                && s == value_str
            {
                v.attrs.version = range.clone();
            }
        }
    }
}
