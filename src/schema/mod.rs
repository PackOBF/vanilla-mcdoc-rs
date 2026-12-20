//! Embedded pruned `vanilla-mcdoc` schema loader and lookup helpers.

pub mod ast;
pub mod overrides;

use crate::error::{Error, Result};
use crate::schema::ast::{McdocType, SchemaFile};
use crate::schema::overrides::{SchemaOverrides, apply_overrides};
use std::sync::LazyLock;

const EMBEDDED_SCHEMA_JSON: &str = include_str!("../../schema/assets_schema.json");

static EMBEDDED_SCHEMA: LazyLock<std::result::Result<Schema, String>> =
    LazyLock::new(|| Schema::from_json_str(EMBEDDED_SCHEMA_JSON).map_err(|e| e.to_string()));

/// Loaded, override-patched `vanilla-mcdoc` schema ready for concurrent runtime walking.
///
/// `Schema` is immutable after construction and implements `Send + Sync`.
#[derive(Clone, Debug)]
pub struct Schema {
    file: SchemaFile,
    overrides: SchemaOverrides,
}

impl Schema {
    /// Returns a reference to the lazily-initialized embedded resource-pack schema.
    pub fn embedded() -> Result<&'static Self> {
        match &*EMBEDDED_SCHEMA {
            Ok(schema) => Ok(schema),
            Err(msg) => Err(Error::Schema(msg.clone())),
        }
    }

    /// Parses a pruned schema JSON string and applies the declarative override layer.
    pub fn from_json_str(json: &str) -> Result<Self> {
        let mut file = SchemaFile::from_json_str(json)?;
        let overrides = apply_overrides(&mut file);
        Ok(Self { file, overrides })
    }

    /// Returns the upstream `vanilla-mcdoc` commit ref embedded in this schema.
    #[must_use]
    pub fn git_ref(&self) -> &str {
        &self.file.git_ref
    }

    /// Number of symbols in the pruned schema.
    #[must_use]
    pub fn symbol_count(&self) -> usize {
        self.file.symbols.len()
    }

    /// Number of dispatcher tables in the pruned schema.
    #[must_use]
    pub fn dispatcher_count(&self) -> usize {
        self.file.dispatchers.len()
    }

    /// Looks up a symbol definition by canonical mcdoc path.
    #[must_use]
    pub fn get_symbol(&self, path: &str) -> Option<&McdocType> {
        self.file.symbols.get(path)
    }

    /// Looks up a dispatcher table by registry name (e.g. `"minecraft:item_model"`).
    #[must_use]
    pub fn get_dispatcher(
        &self,
        registry: &str,
    ) -> Option<&std::collections::HashMap<String, McdocType>> {
        self.file.dispatchers.get(registry)
    }

    /// Returns the overridden default tag for a dispatcher when its key field is omitted.
    #[must_use]
    pub fn default_dispatcher_tag(&self, registry: &str) -> Option<&str> {
        self.overrides
            .default_dispatcher_tags
            .get(registry)
            .map(String::as_str)
    }
}
