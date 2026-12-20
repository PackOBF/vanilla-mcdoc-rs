use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;

/// A Minecraft resource location (`<namespace>:<path>`).
///
/// Consistent with Minecraft and PackOBF conventions, parsing a string without `:`
/// defaults the namespace to `"minecraft"`, and [`fmt::Display`] omits the `"minecraft:"`
/// prefix for the default namespace.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Identifier {
    /// Namespace segment (e.g. `"minecraft"` or `"custom"`).
    pub namespace: String,
    /// Path segment (e.g. `"block/stone"`).
    pub path: String,
}

impl Default for Identifier {
    fn default() -> Self {
        Self {
            namespace: "minecraft".to_string(),
            path: String::new(),
        }
    }
}

impl Identifier {
    /// Creates a new [`Identifier`] from an explicit namespace and path.
    #[must_use]
    pub fn new(namespace: impl Into<String>, path: impl Into<String>) -> Self {
        Self {
            namespace: namespace.into(),
            path: path.into(),
        }
    }

    /// Parses a Minecraft resource location, defaulting to the `"minecraft"` namespace
    /// if no `:` separator is present.
    #[must_use]
    pub fn parse(raw: &str) -> Self {
        match raw.split_once(':') {
            Some((namespace, path)) if !namespace.is_empty() => Self::new(namespace, path),
            Some((_, path)) => Self::new("minecraft", path),
            None => Self::new("minecraft", raw),
        }
    }

    /// Returns the always-namespaced representation (`"{namespace}:{path}"`).
    #[must_use]
    pub fn full_string(&self) -> String {
        format!("{}:{}", self.namespace, self.path)
    }

    /// Returns a new identifier with `prefix` prepended to `path`.
    #[must_use]
    pub fn with_path_prefix(&self, prefix: &str) -> Self {
        if prefix.is_empty() {
            return self.clone();
        }
        Self {
            namespace: self.namespace.clone(),
            path: format!("{prefix}{}", self.path),
        }
    }

    /// Strips `prefix` from `path`, returning `None` if `path` does not start with `prefix`.
    #[must_use]
    pub fn strip_path_prefix(&self, prefix: &str) -> Option<Self> {
        self.path
            .strip_prefix(prefix)
            .map(|rest| Self::new(self.namespace.clone(), rest))
    }

    /// Returns `true` if the namespace is `"minecraft"`.
    #[must_use]
    pub fn is_minecraft(&self) -> bool {
        self.namespace == "minecraft"
    }
}

impl fmt::Display for Identifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.namespace == "minecraft" {
            f.write_str(&self.path)
        } else {
            write!(f, "{}:{}", self.namespace, self.path)
        }
    }
}

impl Serialize for Identifier {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for Identifier {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Ok(Self::parse(&raw))
    }
}

/// Category of a Minecraft resource-pack asset reference extracted from JSON.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AssetRefKind {
    /// Model reference (`assets/<ns>/models/<path>.json`).
    Model,
    /// Texture or atlas sprite reference (`assets/<ns>/textures/<path>.png`).
    Texture,
    /// Font bitmap texture reference stored with a `.png` suffix in `font/*.json`.
    FontTexture,
    /// Sound file reference (`assets/<ns>/sounds/<path>.ogg`).
    Sound,
    /// Sound event reference (`weighed_sound_event`, NOT a `.ogg` file).
    SoundEvent,
    /// Font definition reference (`assets/<ns>/font/<path>.json`).
    Font,
    /// Shader program or stage reference.
    Shader,
    /// Generic or registry-scoped identifier (e.g. `dimension`, `entity_type`, `trim_material`).
    Other(String),
}

/// A single asset identifier reference discovered by the mcdoc walker.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct AssetRef {
    /// Category of the referenced asset.
    pub kind: AssetRefKind,
    /// Normalized asset identifier (with any schema `path_prefix` applied, and `.png`
    /// stripped for [`AssetRefKind::FontTexture`]).
    pub id: Identifier,
    /// Implicit path prefix specified by the mcdoc schema (e.g. `Some("entity/bed/")`
    /// or `Some("entity/equipment/humanoid/")`), if any.
    pub path_prefix: Option<String>,
    /// Exact raw string as it appeared in the JSON document.
    pub raw: String,
}

/// Callback trait for rewriting asset references during transformation.
///
/// Implementations are passed by reference so callers never rely on global mutable state.
pub trait Remapper {
    /// Returns the replacement JSON string for `reference`, or `None` to leave it unchanged.
    fn remap(&self, reference: &AssetRef) -> Option<String>;
}

impl<F> Remapper for F
where
    F: Fn(&AssetRef) -> Option<String>,
{
    fn remap(&self, reference: &AssetRef) -> Option<String> {
        self(reference)
    }
}

/// A no-op [`Remapper`] that leaves all identifiers untouched.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoopRemapper;

impl Remapper for NoopRemapper {
    fn remap(&self, _reference: &AssetRef) -> Option<String> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifier_parse_and_display() {
        let implicit = Identifier::parse("block/stone");
        assert_eq!(implicit.namespace, "minecraft");
        assert_eq!(implicit.path, "block/stone");
        assert_eq!(implicit.to_string(), "block/stone");
        assert_eq!(implicit.full_string(), "minecraft:block/stone");

        let explicit = Identifier::parse("minecraft:block/stone");
        assert_eq!(explicit, implicit);

        let custom = Identifier::parse("my_pack:item/sword");
        assert_eq!(custom.namespace, "my_pack");
        assert_eq!(custom.path, "item/sword");
        assert_eq!(custom.to_string(), "my_pack:item/sword");
    }
}
