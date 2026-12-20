//! Hand-written typed representation of Minecraft atlas definitions
//! (`assets/<namespace>/atlases/<name>.json`).

use crate::error::{Error, Result};
use crate::identifier::Identifier;
use crate::numbers::clean_json_numbers;
use crate::types::{f64_to_value, value_as_f64};
use regex::Regex;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};
use std::borrow::Cow;
use std::collections::BTreeMap;

/// A Minecraft texture atlas definition (`assets/<ns>/atlases/<name>.json`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Atlas {
    /// Ordered list of sprite sources that populate this atlas.
    pub sources: Vec<SpriteSource>,
    /// Any unknown or modded top-level fields preserved verbatim.
    pub extra: Map<String, Value>,
}

/// A single sprite source entry in an [`Atlas`].
#[derive(Clone, Debug, PartialEq)]
pub enum SpriteSource {
    /// Includes a single texture file, optionally mapped to a different sprite name.
    Single {
        /// Path to the texture asset (without `.png`).
        resource: Identifier,
        /// Optional override sprite identifier; defaults to `resource` when `None`.
        sprite: Option<Identifier>,
        /// Any unknown or modded fields preserved verbatim.
        extra: Map<String, Value>,
    },
    /// Includes all textures inside a directory under `textures/<source>/`.
    Directory {
        /// Source directory relative to `textures/`.
        source: String,
        /// Prefix prepended to the resulting sprite paths.
        prefix: String,
        /// Any unknown or modded fields preserved verbatim.
        extra: Map<String, Value>,
    },
    /// Removes previously collected sprites matching `pattern`.
    Filter {
        /// Regex pattern matching sprite namespaces and/or paths.
        pattern: FilterPattern,
        /// Any unknown or modded fields preserved verbatim.
        extra: Map<String, Value>,
    },
    /// Cuts rectangular sub-regions out of a single texture sheet.
    Unstitch {
        /// Source texture sheet identifier.
        resource: Identifier,
        /// Optional horizontal divisor (defaults to `1.0` in Minecraft).
        divisor_x: Option<f64>,
        /// Optional vertical divisor (defaults to `1.0` in Minecraft).
        divisor_y: Option<f64>,
        /// Sub-regions to extract as individual sprites.
        regions: Vec<UnstitchRegion>,
        /// Any unknown or modded fields preserved verbatim.
        extra: Map<String, Value>,
    },
    /// Generates recolored sprite variants by remapping a palette key texture.
    PalettedPermutations {
        /// Base textures to permute.
        textures: Vec<Identifier>,
        /// Palette key texture defining the source colors.
        palette_key: Identifier,
        /// Map from permutation suffix name to palette texture identifier.
        permutations: BTreeMap<String, Identifier>,
        /// Optional separator between base texture path and permutation name (defaults to `"_"`).
        separator: Option<String>,
        /// Any unknown or modded fields preserved verbatim.
        extra: Map<String, Value>,
    },
    /// Any unrecognized, future, or modded sprite source preserved verbatim.
    Unknown(Value),
}

/// Regex filter pattern matching a resource location's namespace and/or path.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FilterPattern {
    /// Optional regex matching the namespace.
    pub namespace: Option<String>,
    /// Optional regex matching the path.
    pub path: Option<String>,
    /// Any unknown or modded fields preserved verbatim.
    pub extra: Map<String, Value>,
}

/// A rectangular region extracted by [`SpriteSource::Unstitch`].
#[derive(Clone, Debug, PartialEq)]
pub struct UnstitchRegion {
    /// Output sprite identifier for this region.
    pub sprite: Identifier,
    /// Horizontal offset in divided units.
    pub x: f64,
    /// Vertical offset in divided units.
    pub y: f64,
    /// Width in divided units.
    pub width: f64,
    /// Height in divided units.
    pub height: f64,
    /// Any unknown or modded fields preserved verbatim.
    pub extra: Map<String, Value>,
}

impl Atlas {
    /// Parses an [`Atlas`] from a JSON string.
    pub fn from_json(json: &str) -> Result<Self> {
        let value: Value = serde_json::from_str(json)?;
        Self::from_value(value)
    }

    /// Parses an [`Atlas`] from a [`serde_json::Value`].
    pub fn from_value(value: Value) -> Result<Self> {
        let Value::Object(mut map) = value else {
            return Err(Error::InvalidRootType { expected: "object" });
        };

        let sources = match map.remove("sources") {
            Some(Value::Array(items)) => items
                .into_iter()
                .map(SpriteSource::from_value)
                .collect::<Result<Vec<_>>>()?,
            Some(_) => {
                return Err(Error::Schema(
                    "atlas field \"sources\" must be an array".to_string(),
                ));
            }
            None => Vec::new(),
        };

        Ok(Self {
            sources,
            extra: map,
        })
    }

    /// Converts this [`Atlas`] back into a [`serde_json::Value`].
    #[must_use]
    pub fn to_value(&self) -> Value {
        let mut map = self.extra.clone();
        let sources = self.sources.iter().map(SpriteSource::to_value).collect();
        map.insert("sources".to_string(), Value::Array(sources));
        Value::Object(map)
    }

    /// Removes all unknown/custom fields (`extra` maps) and unrecognized [`SpriteSource::Unknown`]
    /// entries from this atlas in place.
    pub fn strip_unknown_fields(&mut self) {
        self.extra.clear();
        self.sources.retain_mut(|src| match src {
            SpriteSource::Single { extra, .. }
            | SpriteSource::Directory { extra, .. }
            | SpriteSource::PalettedPermutations { extra, .. } => {
                extra.clear();
                true
            }
            SpriteSource::Filter { pattern, extra } => {
                pattern.extra.clear();
                extra.clear();
                true
            }
            SpriteSource::Unstitch { regions, extra, .. } => {
                for region in regions {
                    region.extra.clear();
                }
                extra.clear();
                true
            }
            SpriteSource::Unknown(_) => false,
        });
    }

    /// Serializes this [`Atlas`] to compact JSON with normalized numbers, preserving
    /// whatever fields are currently stored in `self`.
    pub fn to_compact_json(&self) -> Result<String> {
        let mut val = self.to_value();
        clean_json_numbers(&mut val);
        Ok(serde_json::to_string(&val)?)
    }

    /// Serializes this [`Atlas`] to compact JSON with normalized numbers, optionally
    /// stripping unknown/custom fields and unrecognized sprite sources.
    pub fn to_compact_json_with_options(&self, strip_unknown_fields: bool) -> Result<String> {
        if strip_unknown_fields {
            let mut stripped = self.clone();
            stripped.strip_unknown_fields();
            stripped.to_compact_json()
        } else {
            self.to_compact_json()
        }
    }

    /// Normalizes a directory source path as a prefix ending with `'/'` (unless empty).
    #[must_use]
    pub fn directory_source_prefix(source: &str) -> Cow<'_, str> {
        directory_source_prefix(source)
    }

    /// Resolves a sprite identifier to its underlying texture asset identifier, if mapped
    /// by a `single` or `directory` source and not subsequently filtered out.
    #[must_use]
    pub fn get_identifier(&self, texture_id: &Identifier) -> Option<Identifier> {
        let mut result: Option<Identifier> = None;

        for source in &self.sources {
            match source {
                SpriteSource::Single {
                    resource, sprite, ..
                } => {
                    let name = sprite.as_ref().unwrap_or(resource);
                    if name == texture_id && result.is_none() {
                        result = Some(resource.clone());
                    }
                }
                SpriteSource::Directory { source, prefix, .. }
                    if texture_id.path.starts_with(prefix) =>
                {
                    if result.is_none() {
                        let remaining_path = &texture_id.path[prefix.len()..];
                        let source_prefix = directory_source_prefix(source);
                        result = Some(Identifier::new(
                            texture_id.namespace.clone(),
                            format!("{source_prefix}{remaining_path}"),
                        ));
                    }
                }
                SpriteSource::Filter { pattern, .. }
                    if result.is_some() && filter_matches(pattern, texture_id) =>
                {
                    result = None;
                }
                _ => {}
            }
        }

        result
    }

    /// Returns all sprite identifiers produced by this atlas from the given texture asset ID,
    /// including `single`, `directory`, `unstitch`, and `paletted_permutations` sources,
    /// accounting for subsequent `filter` removals.
    #[must_use]
    pub fn get_sprites(&self, texture_id: &Identifier) -> Vec<Identifier> {
        let mut sprites = Vec::new();
        for source in &self.sources {
            match source {
                SpriteSource::Single {
                    resource, sprite, ..
                } if resource == texture_id => {
                    sprites.push(sprite.clone().unwrap_or_else(|| resource.clone()));
                }
                SpriteSource::Directory { source, prefix, .. } => {
                    let source_prefix = directory_source_prefix(source);
                    if let Some(path) = texture_id.path.strip_prefix(source_prefix.as_ref()) {
                        sprites.push(Identifier::new(
                            texture_id.namespace.clone(),
                            format!("{prefix}{path}"),
                        ));
                    }
                }
                SpriteSource::Unstitch {
                    resource, regions, ..
                } if resource == texture_id => {
                    sprites.extend(regions.iter().map(|region| region.sprite.clone()));
                }
                SpriteSource::PalettedPermutations {
                    textures,
                    permutations,
                    separator,
                    ..
                } if textures.contains(texture_id) => {
                    let sep = separator.as_deref().unwrap_or("_");
                    sprites.extend(permutations.keys().map(|permutation| {
                        Identifier::new(
                            texture_id.namespace.clone(),
                            format!("{}{sep}{permutation}", texture_id.path),
                        )
                    }));
                }
                SpriteSource::Filter { pattern, .. } => {
                    sprites.retain(|sprite| !filter_matches(pattern, sprite));
                }
                _ => {}
            }
        }
        sprites
    }

    /// Returns sprite identifiers produced directly by `single` and `directory` sources
    /// (excluding `unstitch` and `paletted_permutations`), accounting for subsequent `filter` removals.
    #[must_use]
    pub fn get_direct_sprites(&self, texture_id: &Identifier) -> Vec<Identifier> {
        let mut sprites = Vec::new();
        for source in &self.sources {
            match source {
                SpriteSource::Single {
                    resource, sprite, ..
                } if resource == texture_id => {
                    sprites.push(sprite.clone().unwrap_or_else(|| resource.clone()));
                }
                SpriteSource::Directory { source, prefix, .. } => {
                    let source_prefix = directory_source_prefix(source);
                    if let Some(path) = texture_id.path.strip_prefix(source_prefix.as_ref()) {
                        sprites.push(Identifier::new(
                            texture_id.namespace.clone(),
                            format!("{prefix}{path}"),
                        ));
                    }
                }
                SpriteSource::Filter { pattern, .. } => {
                    sprites.retain(|sprite| !filter_matches(pattern, sprite));
                }
                _ => {}
            }
        }
        sprites
    }

    /// Returns `true` if `sprite_id` is explicitly declared by a `single`, `unstitch`,
    /// or `paletted_permutations` source and not subsequently removed by a `filter`.
    #[must_use]
    pub fn has_declared_sprite(&self, sprite_id: &Identifier) -> bool {
        let mut declared = false;
        for source in &self.sources {
            match source {
                SpriteSource::Single {
                    resource, sprite, ..
                } => {
                    if sprite.as_ref().unwrap_or(resource) == sprite_id {
                        declared = true;
                    }
                }
                SpriteSource::Unstitch { regions, .. } => {
                    if regions.iter().any(|region| &region.sprite == sprite_id) {
                        declared = true;
                    }
                }
                SpriteSource::PalettedPermutations {
                    textures,
                    permutations,
                    separator,
                    ..
                } => {
                    let sep = separator.as_deref().unwrap_or("_");
                    if textures.iter().any(|texture| {
                        permutations.keys().any(|permutation| {
                            Identifier::new(
                                texture.namespace.clone(),
                                format!("{}{sep}{permutation}", texture.path),
                            ) == *sprite_id
                        })
                    }) {
                        declared = true;
                    }
                }
                SpriteSource::Filter { pattern, .. } => {
                    if declared && filter_matches(pattern, sprite_id) {
                        declared = false;
                    }
                }
                SpriteSource::Directory { .. } | SpriteSource::Unknown(_) => {}
            }
        }
        declared
    }

    /// Collects all concrete texture asset identifiers referenced by this atlas
    /// (`single.resource`, `unstitch.resource`, and `paletted_permutations.{textures, palette_key, permutations}`).
    #[must_use]
    pub fn collect_texture_ids(&self) -> Vec<Identifier> {
        let mut ids = Vec::new();
        for source in &self.sources {
            match source {
                SpriteSource::Single { resource, .. } | SpriteSource::Unstitch { resource, .. } => {
                    ids.push(resource.clone());
                }
                SpriteSource::PalettedPermutations {
                    textures,
                    palette_key,
                    permutations,
                    ..
                } => {
                    ids.extend(textures.iter().cloned());
                    ids.push(palette_key.clone());
                    ids.extend(permutations.values().cloned());
                }
                SpriteSource::Directory { .. }
                | SpriteSource::Filter { .. }
                | SpriteSource::Unknown(_) => {}
            }
        }
        ids
    }
}

impl Serialize for Atlas {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        self.to_value().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Atlas {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Self::from_value(value).map_err(serde::de::Error::custom)
    }
}

impl SpriteSource {
    /// Creates a [`SpriteSource::Single`] with no extra fields.
    #[must_use]
    pub fn single(resource: Identifier, sprite: Option<Identifier>) -> Self {
        Self::Single {
            resource,
            sprite,
            extra: Map::new(),
        }
    }

    /// Creates a [`SpriteSource::Directory`] with no extra fields.
    #[must_use]
    pub fn directory(source: impl Into<String>, prefix: impl Into<String>) -> Self {
        Self::Directory {
            source: source.into(),
            prefix: prefix.into(),
            extra: Map::new(),
        }
    }

    /// Creates a [`SpriteSource::Filter`] with no extra fields.
    #[must_use]
    pub fn filter(pattern: FilterPattern) -> Self {
        Self::Filter {
            pattern,
            extra: Map::new(),
        }
    }

    /// Creates a [`SpriteSource::Unstitch`] with no extra fields.
    #[must_use]
    pub fn unstitch(
        resource: Identifier,
        divisor_x: Option<f64>,
        divisor_y: Option<f64>,
        regions: Vec<UnstitchRegion>,
    ) -> Self {
        Self::Unstitch {
            resource,
            divisor_x,
            divisor_y,
            regions,
            extra: Map::new(),
        }
    }

    /// Creates a [`SpriteSource::PalettedPermutations`] with no extra fields.
    #[must_use]
    pub fn paletted_permutations(
        textures: Vec<Identifier>,
        palette_key: Identifier,
        permutations: BTreeMap<String, Identifier>,
        separator: Option<String>,
    ) -> Self {
        Self::PalettedPermutations {
            textures,
            palette_key,
            permutations,
            separator,
            extra: Map::new(),
        }
    }

    /// Parses a [`SpriteSource`] from a [`serde_json::Value`].
    ///
    /// Unknown or modded `"type"` values (as well as non-object entries) are preserved
    /// verbatim as [`SpriteSource::Unknown`].
    pub fn from_value(value: Value) -> Result<Self> {
        let Value::Object(map) = value else {
            return Ok(Self::Unknown(value));
        };

        let Some(raw_type) = map.get("type").and_then(Value::as_str) else {
            return Ok(Self::Unknown(Value::Object(map)));
        };

        let kind = raw_type.strip_prefix("minecraft:").unwrap_or(raw_type);
        match kind {
            "single" => {
                let mut map = map;
                map.remove("type");
                let resource = take_required_identifier(&mut map, "resource", "single")?;
                let sprite = take_optional_identifier(&mut map, "sprite", "single")?;
                Ok(Self::Single {
                    resource,
                    sprite,
                    extra: map,
                })
            }
            "directory" => {
                let mut map = map;
                map.remove("type");
                let source = take_required_string(&mut map, "source", "directory")?;
                let prefix = take_required_string(&mut map, "prefix", "directory")?;
                Ok(Self::Directory {
                    source,
                    prefix,
                    extra: map,
                })
            }
            "filter" => {
                let mut map = map;
                map.remove("type");
                let pattern_val = map.remove("pattern").ok_or_else(|| {
                    Error::Schema("atlas filter source missing \"pattern\"".to_string())
                })?;
                let pattern = FilterPattern::from_value(pattern_val)?;
                Ok(Self::Filter {
                    pattern,
                    extra: map,
                })
            }
            "unstitch" => {
                let mut map = map;
                map.remove("type");
                let resource = take_required_identifier(&mut map, "resource", "unstitch")?;
                let divisor_x = map
                    .remove("divisor_x")
                    .map(|v| value_as_f64(&v, "divisor_x"))
                    .transpose()?;
                let divisor_y = map
                    .remove("divisor_y")
                    .map(|v| value_as_f64(&v, "divisor_y"))
                    .transpose()?;
                let regions_val = map.remove("regions").ok_or_else(|| {
                    Error::Schema("atlas unstitch source missing \"regions\"".to_string())
                })?;
                let Value::Array(region_items) = regions_val else {
                    return Err(Error::Schema(
                        "atlas unstitch field \"regions\" must be an array".to_string(),
                    ));
                };
                let regions = region_items
                    .into_iter()
                    .map(UnstitchRegion::from_value)
                    .collect::<Result<Vec<_>>>()?;
                Ok(Self::Unstitch {
                    resource,
                    divisor_x,
                    divisor_y,
                    regions,
                    extra: map,
                })
            }
            "paletted_permutations" => {
                let mut map = map;
                map.remove("type");
                let textures_val = map.remove("textures").ok_or_else(|| {
                    Error::Schema(
                        "atlas paletted_permutations source missing \"textures\"".to_string(),
                    )
                })?;
                let Value::Array(texture_items) = textures_val else {
                    return Err(Error::Schema(
                        "atlas paletted_permutations field \"textures\" must be an array"
                            .to_string(),
                    ));
                };
                let mut textures = Vec::with_capacity(texture_items.len());
                for item in texture_items {
                    let Value::String(s) = item else {
                        return Err(Error::Schema(
                            "atlas paletted_permutations \"textures\" entries must be strings"
                                .to_string(),
                        ));
                    };
                    textures.push(Identifier::parse(&s));
                }

                let palette_key =
                    take_required_identifier(&mut map, "palette_key", "paletted_permutations")?;

                let perms_val = map.remove("permutations").ok_or_else(|| {
                    Error::Schema(
                        "atlas paletted_permutations source missing \"permutations\"".to_string(),
                    )
                })?;
                let Value::Object(perms_map) = perms_val else {
                    return Err(Error::Schema(
                        "atlas paletted_permutations field \"permutations\" must be an object"
                            .to_string(),
                    ));
                };
                let mut permutations = BTreeMap::new();
                for (k, v) in perms_map {
                    let Value::String(s) = v else {
                        return Err(Error::Schema(format!(
                            "atlas paletted_permutations entry {k:?} must be a string"
                        )));
                    };
                    permutations.insert(k, Identifier::parse(&s));
                }

                let separator =
                    take_optional_string(&mut map, "separator", "paletted_permutations")?;

                Ok(Self::PalettedPermutations {
                    textures,
                    palette_key,
                    permutations,
                    separator,
                    extra: map,
                })
            }
            _ => Ok(Self::Unknown(Value::Object(map))),
        }
    }

    /// Converts this [`SpriteSource`] back into a [`serde_json::Value`], emitting
    /// the canonical short `"type"` name for known variants.
    #[must_use]
    pub fn to_value(&self) -> Value {
        match self {
            Self::Single {
                resource,
                sprite,
                extra,
            } => {
                let mut map = extra.clone();
                map.insert("type".to_string(), Value::String("single".to_string()));
                map.insert("resource".to_string(), Value::String(resource.to_string()));
                if let Some(sp) = sprite {
                    map.insert("sprite".to_string(), Value::String(sp.to_string()));
                }
                Value::Object(map)
            }
            Self::Directory {
                source,
                prefix,
                extra,
            } => {
                let mut map = extra.clone();
                map.insert("type".to_string(), Value::String("directory".to_string()));
                map.insert("source".to_string(), Value::String(source.clone()));
                map.insert("prefix".to_string(), Value::String(prefix.clone()));
                Value::Object(map)
            }
            Self::Filter { pattern, extra } => {
                let mut map = extra.clone();
                map.insert("type".to_string(), Value::String("filter".to_string()));
                map.insert("pattern".to_string(), pattern.to_value());
                Value::Object(map)
            }
            Self::Unstitch {
                resource,
                divisor_x,
                divisor_y,
                regions,
                extra,
            } => {
                let mut map = extra.clone();
                map.insert("type".to_string(), Value::String("unstitch".to_string()));
                map.insert("resource".to_string(), Value::String(resource.to_string()));
                if let Some(dx) = divisor_x {
                    map.insert("divisor_x".to_string(), f64_to_value(*dx));
                }
                if let Some(dy) = divisor_y {
                    map.insert("divisor_y".to_string(), f64_to_value(*dy));
                }
                map.insert(
                    "regions".to_string(),
                    Value::Array(regions.iter().map(UnstitchRegion::to_value).collect()),
                );
                Value::Object(map)
            }
            Self::PalettedPermutations {
                textures,
                palette_key,
                permutations,
                separator,
                extra,
            } => {
                let mut map = extra.clone();
                map.insert(
                    "type".to_string(),
                    Value::String("paletted_permutations".to_string()),
                );
                map.insert(
                    "textures".to_string(),
                    Value::Array(
                        textures
                            .iter()
                            .map(|t| Value::String(t.to_string()))
                            .collect(),
                    ),
                );
                map.insert(
                    "palette_key".to_string(),
                    Value::String(palette_key.to_string()),
                );
                let perms_obj = permutations
                    .iter()
                    .map(|(k, v)| (k.clone(), Value::String(v.to_string())))
                    .collect();
                map.insert("permutations".to_string(), Value::Object(perms_obj));
                if let Some(sep) = separator {
                    map.insert("separator".to_string(), Value::String(sep.clone()));
                }
                Value::Object(map)
            }
            Self::Unknown(value) => value.clone(),
        }
    }
}

impl Serialize for SpriteSource {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        self.to_value().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for SpriteSource {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Self::from_value(value).map_err(serde::de::Error::custom)
    }
}

impl FilterPattern {
    /// Creates a new [`FilterPattern`] with no extra fields.
    #[must_use]
    pub fn new(namespace: Option<String>, path: Option<String>) -> Self {
        Self {
            namespace,
            path,
            extra: Map::new(),
        }
    }

    /// Parses a [`FilterPattern`] from a [`serde_json::Value`].
    pub fn from_value(value: Value) -> Result<Self> {
        let Value::Object(mut map) = value else {
            return Err(Error::Schema(
                "filter pattern must be an object".to_string(),
            ));
        };
        let namespace = take_optional_string(&mut map, "namespace", "filter pattern")?;
        let path = take_optional_string(&mut map, "path", "filter pattern")?;
        Ok(Self {
            namespace,
            path,
            extra: map,
        })
    }

    /// Converts this [`FilterPattern`] back into a [`serde_json::Value`].
    #[must_use]
    pub fn to_value(&self) -> Value {
        let mut map = self.extra.clone();
        if let Some(ns) = &self.namespace {
            map.insert("namespace".to_string(), Value::String(ns.clone()));
        }
        if let Some(path) = &self.path {
            map.insert("path".to_string(), Value::String(path.clone()));
        }
        Value::Object(map)
    }

    /// Returns `true` if `id` matches this pattern's namespace and path regular expressions.
    #[must_use]
    pub fn matches(&self, id: &Identifier) -> bool {
        filter_matches(self, id)
    }
}

impl Serialize for FilterPattern {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        self.to_value().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for FilterPattern {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Self::from_value(value).map_err(serde::de::Error::custom)
    }
}

impl UnstitchRegion {
    /// Creates a new [`UnstitchRegion`] with no extra fields.
    #[must_use]
    pub fn new(sprite: Identifier, x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            sprite,
            x,
            y,
            width,
            height,
            extra: Map::new(),
        }
    }

    /// Parses an [`UnstitchRegion`] from a [`serde_json::Value`].
    pub fn from_value(value: Value) -> Result<Self> {
        let Value::Object(mut map) = value else {
            return Err(Error::Schema(
                "unstitch region must be an object".to_string(),
            ));
        };
        let sprite = take_required_identifier(&mut map, "sprite", "unstitch region")?;
        let x = take_required_f64(&mut map, "x", "unstitch region")?;
        let y = take_required_f64(&mut map, "y", "unstitch region")?;
        let width = take_required_f64(&mut map, "width", "unstitch region")?;
        let height = take_required_f64(&mut map, "height", "unstitch region")?;
        Ok(Self {
            sprite,
            x,
            y,
            width,
            height,
            extra: map,
        })
    }

    /// Converts this [`UnstitchRegion`] back into a [`serde_json::Value`].
    #[must_use]
    pub fn to_value(&self) -> Value {
        let mut map = self.extra.clone();
        map.insert("sprite".to_string(), Value::String(self.sprite.to_string()));
        map.insert("x".to_string(), f64_to_value(self.x));
        map.insert("y".to_string(), f64_to_value(self.y));
        map.insert("width".to_string(), f64_to_value(self.width));
        map.insert("height".to_string(), f64_to_value(self.height));
        Value::Object(map)
    }
}

impl Serialize for UnstitchRegion {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        self.to_value().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for UnstitchRegion {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Self::from_value(value).map_err(serde::de::Error::custom)
    }
}

/// Returns `source` normalized as a directory prefix with a trailing `'/'`.
///
/// Avoids allocating when `source` is empty or already ends with `'/'`,
/// returning [`Cow::Borrowed`] in those cases and [`Cow::Owned`] otherwise.
#[must_use]
pub fn directory_source_prefix(source: &str) -> Cow<'_, str> {
    if source.is_empty() || source.ends_with('/') {
        Cow::Borrowed(source)
    } else {
        Cow::Owned(format!("{source}/"))
    }
}

fn filter_matches(pattern: &FilterPattern, id: &Identifier) -> bool {
    let ns_match = pattern
        .namespace
        .as_ref()
        .is_none_or(|regex| Regex::new(regex).is_ok_and(|re| re.is_match(&id.namespace)));
    let path_match = pattern
        .path
        .as_ref()
        .is_none_or(|regex| Regex::new(regex).is_ok_and(|re| re.is_match(&id.path)));
    ns_match && path_match
}

fn take_required_string(map: &mut Map<String, Value>, key: &str, ctx: &str) -> Result<String> {
    match map.remove(key) {
        Some(Value::String(s)) => Ok(s),
        Some(_) => Err(Error::Schema(format!(
            "atlas {ctx} field {key:?} must be a string"
        ))),
        None => Err(Error::Schema(format!("atlas {ctx} missing {key:?}"))),
    }
}

fn take_optional_string(
    map: &mut Map<String, Value>,
    key: &str,
    ctx: &str,
) -> Result<Option<String>> {
    match map.remove(key) {
        Some(Value::String(s)) => Ok(Some(s)),
        Some(Value::Null) | None => Ok(None),
        Some(_) => Err(Error::Schema(format!(
            "atlas {ctx} field {key:?} must be a string"
        ))),
    }
}

fn take_required_identifier(
    map: &mut Map<String, Value>,
    key: &str,
    ctx: &str,
) -> Result<Identifier> {
    let raw = take_required_string(map, key, ctx)?;
    Ok(Identifier::parse(&raw))
}

fn take_optional_identifier(
    map: &mut Map<String, Value>,
    key: &str,
    ctx: &str,
) -> Result<Option<Identifier>> {
    Ok(take_optional_string(map, key, ctx)?.map(|s| Identifier::parse(&s)))
}

fn take_required_f64(map: &mut Map<String, Value>, key: &str, ctx: &str) -> Result<f64> {
    let val = map
        .remove(key)
        .ok_or_else(|| Error::Schema(format!("atlas {ctx} missing {key:?}")))?;
    value_as_f64(&val, key)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn directory_source_prefix_normalization() {
        assert_eq!(directory_source_prefix(""), "");
        assert_eq!(directory_source_prefix("block/"), "block/");
        assert_eq!(directory_source_prefix("block"), "block/");
        assert_eq!(Atlas::directory_source_prefix("item"), "item/");
    }

    #[test]
    fn parses_all_variants_and_minecraft_aliases() {
        let raw = r#"{
            "custom_top": 42,
            "sources": [
                { "type": "minecraft:single", "resource": "minecraft:block/stone", "sprite": "custom:my_stone", "extra_single": true },
                { "type": "directory", "source": "block", "prefix": "block/" },
                { "type": "minecraft:filter", "pattern": { "namespace": "^custom$", "path": "^secret/.*" } },
                {
                    "type": "minecraft:unstitch",
                    "resource": "custom:sheet",
                    "divisor_x": "2",
                    "divisor_y": 2.0,
                    "regions": [
                        { "sprite": "custom:part_a", "x": 0.0, "y": "0", "width": 1, "height": 1.0 }
                    ]
                },
                {
                    "type": "paletted_permutations",
                    "textures": ["trims/items/leggings_trim"],
                    "palette_key": "trims/color_palettes/trim_palette",
                    "permutations": {
                        "quartz": "trims/color_palettes/quartz",
                        "iron": "minecraft:trims/color_palettes/iron"
                    },
                    "separator": "_"
                },
                { "type": "modid:custom_source", "foo": [1, 2, 3] }
            ]
        }"#;

        let atlas = Atlas::from_json(raw).unwrap();
        assert_eq!(atlas.sources.len(), 6);
        assert_eq!(atlas.extra.get("custom_top"), Some(&json!(42)));

        // Single variant with extra field preserved
        match &atlas.sources[0] {
            SpriteSource::Single {
                resource,
                sprite,
                extra,
            } => {
                assert_eq!(resource, &Identifier::parse("block/stone"));
                assert_eq!(sprite.as_ref(), Some(&Identifier::parse("custom:my_stone")));
                assert_eq!(extra.get("extra_single"), Some(&json!(true)));
            }
            other => panic!("expected Single, got {other:?}"),
        }

        // Unstitch lenient numbers
        match &atlas.sources[3] {
            SpriteSource::Unstitch {
                divisor_x,
                divisor_y,
                regions,
                ..
            } => {
                assert_eq!(*divisor_x, Some(2.0));
                assert_eq!(*divisor_y, Some(2.0));
                assert_eq!(regions.len(), 1);
                assert_eq!(regions[0].x, 0.0);
                assert_eq!(regions[0].width, 1.0);
            }
            other => panic!("expected Unstitch, got {other:?}"),
        }

        // Unknown variant preserved untouched
        assert!(matches!(atlas.sources[5], SpriteSource::Unknown(_)));

        // Canonical short type names emitted on serialization + clean numbers
        let compact = atlas.to_compact_json().unwrap();
        let reparsed: Value = serde_json::from_str(&compact).unwrap();
        assert_eq!(reparsed["sources"][0]["type"], "single");
        assert_eq!(reparsed["sources"][2]["type"], "filter");
        assert_eq!(reparsed["sources"][3]["type"], "unstitch");
        assert_eq!(reparsed["sources"][3]["divisor_x"], 2);
        assert_eq!(reparsed["sources"][5]["type"], "modid:custom_source");
        assert_eq!(reparsed["custom_top"], 42);

        // Serde round-trip via serde_json::from_str / to_string
        let serde_atlas: Atlas = serde_json::from_str(&compact).unwrap();
        assert_eq!(serde_atlas.sources.len(), 6);
    }

    #[test]
    fn sprite_resolution_and_filtering() {
        let mut perms = BTreeMap::new();
        perms.insert(
            "gold".to_string(),
            Identifier::parse("trims/color_palettes/gold"),
        );

        let atlas = Atlas {
            sources: vec![
                SpriteSource::directory("block", "block/"),
                SpriteSource::single(
                    Identifier::parse("custom:raw/icon"),
                    Some(Identifier::parse("custom:ui/icon")),
                ),
                SpriteSource::unstitch(
                    Identifier::parse("custom:sheet"),
                    Some(2.0),
                    Some(2.0),
                    vec![UnstitchRegion::new(
                        Identifier::parse("custom:cut/a"),
                        0.0,
                        0.0,
                        1.0,
                        1.0,
                    )],
                ),
                SpriteSource::paletted_permutations(
                    vec![Identifier::parse("trims/items/helmet")],
                    Identifier::parse("trims/color_palettes/key"),
                    perms,
                    None,
                ),
                SpriteSource::filter(FilterPattern::new(
                    Some("^custom$".to_string()),
                    Some("^block/hidden".to_string()),
                )),
            ],
            extra: Map::new(),
        };

        // get_identifier
        assert_eq!(
            atlas.get_identifier(&Identifier::parse("block/stone")),
            Some(Identifier::parse("block/stone"))
        );
        assert_eq!(
            atlas.get_identifier(&Identifier::parse("custom:ui/icon")),
            Some(Identifier::parse("custom:raw/icon"))
        );
        assert_eq!(
            atlas.get_identifier(&Identifier::parse("custom:block/hidden_ore")),
            None
        );

        // get_sprites vs get_direct_sprites
        assert_eq!(
            atlas.get_sprites(&Identifier::parse("custom:sheet")),
            vec![Identifier::parse("custom:cut/a")]
        );
        assert!(
            atlas
                .get_direct_sprites(&Identifier::parse("custom:sheet"))
                .is_empty()
        );
        assert_eq!(
            atlas.get_sprites(&Identifier::parse("trims/items/helmet")),
            vec![Identifier::parse("trims/items/helmet_gold")]
        );
        assert!(
            atlas
                .get_sprites(&Identifier::parse("custom:block/hidden_ore"))
                .is_empty()
        );

        // has_declared_sprite
        assert!(atlas.has_declared_sprite(&Identifier::parse("custom:ui/icon")));
        assert!(atlas.has_declared_sprite(&Identifier::parse("custom:cut/a")));
        assert!(atlas.has_declared_sprite(&Identifier::parse("trims/items/helmet_gold")));
        assert!(!atlas.has_declared_sprite(&Identifier::parse("block/stone")));

        // collect_texture_ids
        let tex_ids = atlas.collect_texture_ids();
        assert_eq!(
            tex_ids,
            vec![
                Identifier::parse("custom:raw/icon"),
                Identifier::parse("custom:sheet"),
                Identifier::parse("trims/items/helmet"),
                Identifier::parse("trims/color_palettes/key"),
                Identifier::parse("trims/color_palettes/gold"),
            ]
        );
    }

    #[test]
    fn rejects_non_object_root() {
        let err = Atlas::from_json("[1, 2, 3]").unwrap_err();
        assert!(matches!(err, Error::InvalidRootType { expected: "object" }));
    }
}
