//! Hand-written typed representation of Minecraft language files
//! (`assets/<namespace>/lang/<name>.json`).

use crate::error::{Error, Result};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::ops::{Deref, DerefMut};

/// A Minecraft language translation table mapping translation keys to localized strings.
///
/// Backed by a [`BTreeMap`] for deterministic, sorted JSON output.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Lang(pub BTreeMap<String, String>);

impl Lang {
    /// Creates an empty [`Lang`] table.
    #[must_use]
    pub const fn new() -> Self {
        Self(BTreeMap::new())
    }

    /// Parses a [`Lang`] file from a JSON string.
    pub fn from_json(json: &str) -> Result<Self> {
        let value: Value = serde_json::from_str(json)?;
        Self::from_value(value)
    }

    /// Parses a [`Lang`] table from a [`serde_json::Value`].
    ///
    /// Returns [`Error::InvalidRootType`] if the root is not a JSON object, or
    /// [`Error::Schema`] if any entry value is not a string.
    pub fn from_value(value: Value) -> Result<Self> {
        let Value::Object(map) = value else {
            return Err(Error::InvalidRootType { expected: "object" });
        };

        let mut entries = BTreeMap::new();
        for (key, val) in map {
            let Value::String(text) = val else {
                return Err(Error::Schema(format!(
                    "lang entry {key:?} must be a string"
                )));
            };
            entries.insert(key, text);
        }

        Ok(Self(entries))
    }

    /// Converts this [`Lang`] table into a [`serde_json::Value::Object`].
    #[must_use]
    pub fn to_value(&self) -> Value {
        let map: Map<String, Value> = self
            .0
            .iter()
            .map(|(k, v)| (k.clone(), Value::String(v.clone())))
            .collect();
        Value::Object(map)
    }

    /// Serializes this [`Lang`] table to compact JSON with sorted keys.
    pub fn to_compact_json(&self) -> Result<String> {
        Ok(serde_json::to_string(&self.0)?)
    }

    /// Returns a shared reference to the underlying map of entries.
    #[must_use]
    pub const fn entries(&self) -> &BTreeMap<String, String> {
        &self.0
    }

    /// Returns a mutable reference to the underlying map of entries.
    #[must_use]
    pub const fn entries_mut(&mut self) -> &mut BTreeMap<String, String> {
        &mut self.0
    }

    /// Looks up a translation string by key.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&str> {
        self.0.get(key).map(String::as_str)
    }

    /// Inserts or updates a translation entry, returning the previous value if present.
    pub fn insert(&mut self, key: impl Into<String>, value: impl Into<String>) -> Option<String> {
        self.0.insert(key.into(), value.into())
    }

    /// Removes a translation entry by key, returning its value if present.
    pub fn remove(&mut self, key: &str) -> Option<String> {
        self.0.remove(key)
    }

    /// Returns the number of translation entries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Returns `true` if there are no translation entries.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl Deref for Lang {
    type Target = BTreeMap<String, String>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for Lang {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl From<BTreeMap<String, String>> for Lang {
    fn from(map: BTreeMap<String, String>) -> Self {
        Self(map)
    }
}

impl From<Lang> for BTreeMap<String, String> {
    fn from(lang: Lang) -> Self {
        lang.0
    }
}

impl Serialize for Lang {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Lang {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Self::from_value(value).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_serializes_deterministically() {
        let raw = r#"{
            "item.custom.zeta": "Zeta",
            "item.custom.alpha": "Alpha"
        }"#;
        let mut lang = Lang::from_json(raw).unwrap();
        assert_eq!(lang.len(), 2);
        assert!(!lang.is_empty());
        assert_eq!(lang.get("item.custom.alpha"), Some("Alpha"));

        lang.insert("item.custom.beta", "Beta");
        let compact = lang.to_compact_json().unwrap();
        assert_eq!(
            compact,
            r#"{"item.custom.alpha":"Alpha","item.custom.beta":"Beta","item.custom.zeta":"Zeta"}"#
        );

        let roundtrip: Lang = serde_json::from_str(&compact).unwrap();
        assert_eq!(roundtrip, lang);
    }

    #[test]
    fn rejects_invalid_root_and_non_string_values() {
        let err = Lang::from_json("[]").unwrap_err();
        assert!(matches!(err, Error::InvalidRootType { expected: "object" }));

        let err = Lang::from_json(r#"{"a": 123}"#).unwrap_err();
        assert!(matches!(err, Error::Schema(_)));
    }
}
