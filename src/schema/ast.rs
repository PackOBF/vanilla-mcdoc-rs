//! AST types for SpyglassMC `vanilla-mcdoc` `symbols.json` parsed directly from
//! [`serde_json::Value`] so deserialization works identically whether or not
//! `serde_json`'s `arbitrary_precision` feature is enabled.

use crate::error::{Error, Result};
use crate::version::{McVersion, VersionRange};
use serde_json::{Map, Value};
use std::collections::HashMap;

/// Parsed pruned mcdoc schema containing symbol definitions and dispatcher tables.
#[derive(Clone, Debug)]
pub struct SchemaFile {
    /// Upstream `vanilla-mcdoc` commit ref hash.
    pub git_ref: String,
    /// Symbol table keyed by canonical mcdoc path (e.g. `"::java::assets::model::Model"`).
    pub symbols: HashMap<String, McdocType>,
    /// Dispatcher table keyed by registry name (e.g. `"minecraft:item_model"`), then variant key.
    pub dispatchers: HashMap<String, HashMap<String, McdocType>>,
}

impl SchemaFile {
    /// Parses a pruned `assets_schema.json` string.
    pub fn from_json_str(json: &str) -> Result<Self> {
        let value: Value = serde_json::from_str(json)?;
        Self::from_value(&value)
    }

    /// Parses a pruned schema from a [`serde_json::Value`].
    pub fn from_value(value: &Value) -> Result<Self> {
        let obj = value
            .as_object()
            .ok_or_else(|| Error::Schema("schema root must be an object".to_string()))?;

        let git_ref = obj
            .get("ref")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_string();

        let mcdoc_obj = obj
            .get("mcdoc")
            .and_then(Value::as_object)
            .ok_or_else(|| Error::Schema("missing `mcdoc` table".to_string()))?;

        let mut symbols = HashMap::with_capacity(mcdoc_obj.len());
        for (k, v) in mcdoc_obj {
            symbols.insert(k.clone(), McdocType::from_value(v)?);
        }

        let disp_obj = obj
            .get("mcdoc/dispatcher")
            .and_then(Value::as_object)
            .ok_or_else(|| Error::Schema("missing `mcdoc/dispatcher` table".to_string()))?;

        let mut dispatchers = HashMap::with_capacity(disp_obj.len());
        for (reg, entries_val) in disp_obj {
            let entries_obj = entries_val
                .as_object()
                .ok_or_else(|| Error::Schema(format!("dispatcher `{reg}` must be an object")))?;
            let mut entries = HashMap::with_capacity(entries_obj.len());
            for (dk, dv) in entries_obj {
                entries.insert(dk.clone(), McdocType::from_value(dv)?);
            }
            dispatchers.insert(reg.clone(), entries);
        }

        Ok(Self {
            git_ref,
            symbols,
            dispatchers,
        })
    }
}

/// Extracted metadata from mcdoc attributes (`#[since]`, `#[until]`, `#[id]`, `#[texture_slot]`, etc.).
#[derive(Clone, Debug, Default)]
pub struct Attributes {
    /// Version compatibility range `[since, until)`.
    pub version: VersionRange,
    /// `#[id(...)]` attribute if present.
    pub id: Option<IdAttr>,
    /// `#[texture_slot(...)]` kind (`"definition"`, `"value"`, `"reference"`).
    pub texture_slot: Option<TextureSlotKind>,
    /// `#[canonical]` flag (preferred union branch).
    pub canonical: bool,
    /// `#[deprecated]` marker if present.
    pub deprecated: bool,
}

/// Kind of a `#[texture_slot(...)]` attribute on model textures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextureSlotKind {
    Definition,
    Value,
    Reference,
}

/// Parsed `#[id(...)]` attribute.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IdAttr {
    /// Registry name (e.g. `"texture"`, `"model"`, `"sound"`, `"font"`). `None` means bare `#[id]`.
    pub registry: Option<String>,
    /// Implicit path prefix (e.g. `"entity/bed/"`, `"entity/equipment/humanoid/"`).
    pub path: Option<String>,
    /// Excluded identifiers (e.g. `["builtin/generated", "builtin/entity"]`).
    pub exclude: Vec<String>,
    /// Whether this `#[id]` marks a definition rather than a reference.
    pub definition: bool,
    /// Custom override flag: texture path stored with a `.png` file extension (e.g. font bitmap `file`).
    pub with_png_extension: bool,
}

/// Core mcdoc type AST node.
#[derive(Clone, Debug)]
pub struct McdocType {
    /// Node kind and payload.
    pub kind: McdocTypeKind,
    /// Parsed attributes attached directly to this type node.
    pub attrs: Attributes,
}

/// Discriminated mcdoc type variants.
#[derive(Clone, Debug)]
pub enum McdocTypeKind {
    Any,
    Boolean,
    String,
    Int,
    Float,
    Double,
    Byte,
    Short,
    Long,
    ByteArray,
    IntArray,
    LongArray,
    Literal(LiteralValue),
    Enum {
        values: Vec<EnumValue>,
    },
    Struct {
        fields: Vec<StructField>,
    },
    Union {
        members: Vec<McdocType>,
    },
    List {
        item: Box<McdocType>,
    },
    Tuple {
        items: Vec<McdocType>,
    },
    Reference {
        path: String,
    },
    Dispatcher {
        registry: String,
        indices: Vec<DispatcherIndex>,
    },
    Template {
        type_params: Vec<String>,
        child: Box<McdocType>,
    },
    Concrete {
        child: Box<McdocType>,
        type_args: Vec<McdocType>,
    },
    Indexed {
        child: Box<McdocType>,
        indices: Vec<DispatcherIndex>,
    },
}

/// Literal constant value in mcdoc.
#[derive(Clone, Debug, PartialEq)]
pub enum LiteralValue {
    String(String),
    Boolean(bool),
    Int(i64),
    Float(f64),
}

/// A single variant of an mcdoc `enum`.
#[derive(Clone, Debug)]
pub struct EnumValue {
    pub identifier: String,
    pub value: LiteralValue,
    pub attrs: Attributes,
}

/// A field entry inside an mcdoc `struct`.
#[derive(Clone, Debug)]
pub enum StructField {
    Pair {
        key: StructKey,
        ty: McdocType,
        optional: bool,
        attrs: Attributes,
    },
    Spread {
        ty: McdocType,
        attrs: Attributes,
    },
}

/// Key of a [`StructField::Pair`].
#[derive(Clone, Debug)]
pub enum StructKey {
    /// Static string key (e.g. `"parent"`, `"textures"`).
    Static(String),
    /// Dynamic key matched against a type (e.g. `string` or an `enum` reference).
    Dynamic(Box<McdocType>),
}

/// Index into a `dispatcher` or `indexed` type.
#[derive(Clone, Debug)]
pub enum DispatcherIndex {
    Static(String),
    Dynamic(Vec<AccessorStep>),
}

/// Single step in a dynamic dispatcher accessor path.
#[derive(Clone, Debug)]
pub enum AccessorStep {
    Field(String),
    Parent,
    Key,
}

impl McdocType {
    /// Parses an [`McdocType`] from a [`serde_json::Value`].
    pub fn from_value(value: &Value) -> Result<Self> {
        let obj = value
            .as_object()
            .ok_or_else(|| Error::Schema("mcdoc type node must be an object".to_string()))?;

        let kind_str = obj
            .get("kind")
            .and_then(Value::as_str)
            .ok_or_else(|| Error::Schema("mcdoc type node missing `kind`".to_string()))?;

        let attrs = parse_attributes(obj.get("attributes"))?;

        let kind = match kind_str {
            "any" | "unsafe" => McdocTypeKind::Any,
            "boolean" => McdocTypeKind::Boolean,
            "string" => McdocTypeKind::String,
            "int" => McdocTypeKind::Int,
            "float" => McdocTypeKind::Float,
            "double" => McdocTypeKind::Double,
            "byte" => McdocTypeKind::Byte,
            "short" => McdocTypeKind::Short,
            "long" => McdocTypeKind::Long,
            "byte_array" => McdocTypeKind::ByteArray,
            "int_array" => McdocTypeKind::IntArray,
            "long_array" => McdocTypeKind::LongArray,
            "literal" => {
                let lit_obj = obj
                    .get("value")
                    .and_then(Value::as_object)
                    .ok_or_else(|| Error::Schema("literal missing `value`".to_string()))?;
                McdocTypeKind::Literal(parse_literal(lit_obj)?)
            }
            "enum" => {
                let raw_vals = obj
                    .get("values")
                    .and_then(Value::as_array)
                    .ok_or_else(|| Error::Schema("enum missing `values`".to_string()))?;
                let mut values = Vec::with_capacity(raw_vals.len());
                for item in raw_vals {
                    values.push(parse_enum_value(item)?);
                }
                McdocTypeKind::Enum { values }
            }
            "struct" => {
                let raw_fields = obj
                    .get("fields")
                    .and_then(Value::as_array)
                    .ok_or_else(|| Error::Schema("struct missing `fields`".to_string()))?;
                let mut fields = Vec::with_capacity(raw_fields.len());
                for item in raw_fields {
                    fields.push(parse_struct_field(item)?);
                }
                McdocTypeKind::Struct { fields }
            }
            "union" => {
                let raw_members = obj
                    .get("members")
                    .and_then(Value::as_array)
                    .ok_or_else(|| Error::Schema("union missing `members`".to_string()))?;
                let mut members = Vec::with_capacity(raw_members.len());
                for item in raw_members {
                    members.push(Self::from_value(item)?);
                }
                McdocTypeKind::Union { members }
            }
            "list" => {
                let item = obj
                    .get("item")
                    .ok_or_else(|| Error::Schema("list missing `item`".to_string()))?;
                McdocTypeKind::List {
                    item: Box::new(Self::from_value(item)?),
                }
            }
            "tuple" => {
                let raw_items = obj
                    .get("items")
                    .and_then(Value::as_array)
                    .ok_or_else(|| Error::Schema("tuple missing `items`".to_string()))?;
                let mut items = Vec::with_capacity(raw_items.len());
                for item in raw_items {
                    items.push(Self::from_value(item)?);
                }
                McdocTypeKind::Tuple { items }
            }
            "reference" => {
                let path = obj
                    .get("path")
                    .and_then(Value::as_str)
                    .ok_or_else(|| Error::Schema("reference missing `path`".to_string()))?;
                McdocTypeKind::Reference {
                    path: path.to_string(),
                }
            }
            "dispatcher" => {
                let registry = obj
                    .get("registry")
                    .and_then(Value::as_str)
                    .ok_or_else(|| Error::Schema("dispatcher missing `registry`".to_string()))?;
                let indices = parse_indices(obj.get("parallelIndices"))?;
                McdocTypeKind::Dispatcher {
                    registry: registry.to_string(),
                    indices,
                }
            }
            "template" => {
                let child = obj
                    .get("child")
                    .ok_or_else(|| Error::Schema("template missing `child`".to_string()))?;
                let raw_params = obj
                    .get("typeParams")
                    .and_then(Value::as_array)
                    .ok_or_else(|| Error::Schema("template missing `typeParams`".to_string()))?;
                let mut type_params = Vec::with_capacity(raw_params.len());
                for p in raw_params {
                    let path = p
                        .get("path")
                        .and_then(Value::as_str)
                        .ok_or_else(|| Error::Schema("typeParam missing `path`".to_string()))?;
                    type_params.push(path.to_string());
                }
                McdocTypeKind::Template {
                    type_params,
                    child: Box::new(Self::from_value(child)?),
                }
            }
            "concrete" => {
                let child = obj
                    .get("child")
                    .ok_or_else(|| Error::Schema("concrete missing `child`".to_string()))?;
                let raw_args = obj
                    .get("typeArgs")
                    .and_then(Value::as_array)
                    .ok_or_else(|| Error::Schema("concrete missing `typeArgs`".to_string()))?;
                let mut type_args = Vec::with_capacity(raw_args.len());
                for a in raw_args {
                    type_args.push(Self::from_value(a)?);
                }
                McdocTypeKind::Concrete {
                    child: Box::new(Self::from_value(child)?),
                    type_args,
                }
            }
            "indexed" => {
                let child = obj
                    .get("child")
                    .ok_or_else(|| Error::Schema("indexed missing `child`".to_string()))?;
                let indices = parse_indices(obj.get("parallelIndices"))?;
                McdocTypeKind::Indexed {
                    child: Box::new(Self::from_value(child)?),
                    indices,
                }
            }
            other => {
                return Err(Error::Schema(format!("unsupported mcdoc kind: `{other}`")));
            }
        };

        Ok(Self { kind, attrs })
    }
}

fn parse_struct_field(value: &Value) -> Result<StructField> {
    let obj = value
        .as_object()
        .ok_or_else(|| Error::Schema("struct field must be an object".to_string()))?;
    let kind = obj
        .get("kind")
        .and_then(Value::as_str)
        .ok_or_else(|| Error::Schema("struct field missing `kind`".to_string()))?;
    let attrs = parse_attributes(obj.get("attributes"))?;
    let ty_val = obj
        .get("type")
        .ok_or_else(|| Error::Schema("struct field missing `type`".to_string()))?;
    let ty = McdocType::from_value(ty_val)?;

    match kind {
        "pair" => {
            let key_val = obj
                .get("key")
                .ok_or_else(|| Error::Schema("pair field missing `key`".to_string()))?;
            let key = match key_val {
                Value::String(s) => StructKey::Static(s.clone()),
                other => StructKey::Dynamic(Box::new(McdocType::from_value(other)?)),
            };
            let optional = obj
                .get("optional")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            Ok(StructField::Pair {
                key,
                ty,
                optional,
                attrs,
            })
        }
        "spread" => Ok(StructField::Spread { ty, attrs }),
        other => Err(Error::Schema(format!(
            "unsupported struct field kind: `{other}`"
        ))),
    }
}

fn parse_enum_value(value: &Value) -> Result<EnumValue> {
    let obj = value
        .as_object()
        .ok_or_else(|| Error::Schema("enum value must be an object".to_string()))?;
    let identifier = obj
        .get("identifier")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let attrs = parse_attributes(obj.get("attributes"))?;
    let val = obj
        .get("value")
        .ok_or_else(|| Error::Schema("enum value missing `value`".to_string()))?;
    let lit = match val {
        Value::String(s) => LiteralValue::String(s.clone()),
        Value::Bool(b) => LiteralValue::Boolean(*b),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                LiteralValue::Int(i)
            } else if let Some(f) = n.as_f64() {
                LiteralValue::Float(f)
            } else {
                return Err(Error::Schema("invalid numeric enum value".to_string()));
            }
        }
        _ => return Err(Error::Schema("unsupported enum value type".to_string())),
    };
    Ok(EnumValue {
        identifier,
        value: lit,
        attrs,
    })
}

fn parse_literal(obj: &Map<String, Value>) -> Result<LiteralValue> {
    let kind = obj.get("kind").and_then(Value::as_str).unwrap_or("");
    let val = obj
        .get("value")
        .ok_or_else(|| Error::Schema("literal value missing `value`".to_string()))?;
    match kind {
        "string" => val
            .as_str()
            .map(|s| LiteralValue::String(s.to_string()))
            .ok_or_else(|| Error::Schema("expected string literal".to_string())),
        "boolean" => val
            .as_bool()
            .map(LiteralValue::Boolean)
            .ok_or_else(|| Error::Schema("expected boolean literal".to_string())),
        "byte" | "short" | "int" | "long" => val
            .as_i64()
            .map(LiteralValue::Int)
            .ok_or_else(|| Error::Schema("expected int literal".to_string())),
        "float" | "double" => val
            .as_f64()
            .map(LiteralValue::Float)
            .ok_or_else(|| Error::Schema("expected float literal".to_string())),
        other => Err(Error::Schema(format!(
            "unsupported literal kind: `{other}`"
        ))),
    }
}

fn parse_indices(value: Option<&Value>) -> Result<Vec<DispatcherIndex>> {
    let Some(arr) = value.and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let obj = item
            .as_object()
            .ok_or_else(|| Error::Schema("dispatcher index must be an object".to_string()))?;
        let kind = obj.get("kind").and_then(Value::as_str).unwrap_or("");
        match kind {
            "static" => {
                let v = obj
                    .get("value")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                out.push(DispatcherIndex::Static(v));
            }
            "dynamic" => {
                let mut steps = Vec::new();
                if let Some(acc) = obj.get("accessor").and_then(Value::as_array) {
                    for step in acc {
                        if let Some(field) = step.as_str() {
                            steps.push(AccessorStep::Field(field.to_string()));
                        } else if let Some(kw) = step.get("keyword").and_then(Value::as_str) {
                            match kw {
                                "parent" => steps.push(AccessorStep::Parent),
                                "key" => steps.push(AccessorStep::Key),
                                _ => {}
                            }
                        }
                    }
                }
                out.push(DispatcherIndex::Dynamic(steps));
            }
            other => {
                return Err(Error::Schema(format!(
                    "unsupported dispatcher index kind: `{other}`"
                )));
            }
        }
    }
    Ok(out)
}

fn parse_attributes(value: Option<&Value>) -> Result<Attributes> {
    let mut attrs = Attributes::default();
    let Some(arr) = value.and_then(Value::as_array) else {
        return Ok(attrs);
    };

    for item in arr {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let Some(name) = obj.get("name").and_then(Value::as_str) else {
            continue;
        };
        let val = obj.get("value");

        match name {
            "since" => {
                if let Some(s) = extract_attr_string(val) {
                    attrs.version.since = Some(McVersion::parse(s)?);
                }
            }
            "until" => {
                if let Some(s) = extract_attr_string(val) {
                    attrs.version.until = Some(McVersion::parse(s)?);
                }
            }
            "canonical" => {
                attrs.canonical = true;
            }
            "deprecated" => {
                attrs.deprecated = true;
            }
            "texture_slot" => {
                if let Some(tree) = val.and_then(extract_attr_tree)
                    && let Some(kind_str) = extract_attr_string(tree.get("kind"))
                {
                    attrs.texture_slot = match kind_str {
                        "definition" => Some(TextureSlotKind::Definition),
                        "value" => Some(TextureSlotKind::Value),
                        "reference" => Some(TextureSlotKind::Reference),
                        _ => None,
                    };
                }
            }
            "id" => {
                attrs.id = Some(parse_id_attr(val));
            }
            _ => {}
        }
    }

    Ok(attrs)
}

fn extract_attr_string(value: Option<&Value>) -> Option<&str> {
    let obj = value?.as_object()?;
    if obj.get("kind").and_then(Value::as_str) == Some("literal") {
        obj.get("value")
            .and_then(Value::as_object)
            .and_then(|v| v.get("value"))
            .and_then(Value::as_str)
    } else {
        None
    }
}

fn extract_attr_bool(value: Option<&Value>) -> Option<bool> {
    let obj = value?.as_object()?;
    if obj.get("kind").and_then(Value::as_str) == Some("literal") {
        obj.get("value")
            .and_then(Value::as_object)
            .and_then(|v| v.get("value"))
            .and_then(Value::as_bool)
    } else {
        None
    }
}

fn extract_attr_tree(value: &Value) -> Option<&Map<String, Value>> {
    let obj = value.as_object()?;
    if obj.get("kind").and_then(Value::as_str) == Some("tree") {
        obj.get("values").and_then(Value::as_object)
    } else {
        None
    }
}

fn parse_id_attr(value: Option<&Value>) -> IdAttr {
    let mut id = IdAttr::default();
    let Some(val) = value else {
        return id;
    };

    if let Some(reg) = extract_attr_string(Some(val)) {
        id.registry = Some(reg.to_string());
        return id;
    }

    if let Some(tree) = extract_attr_tree(val) {
        if let Some(reg) = extract_attr_string(tree.get("registry")) {
            id.registry = Some(reg.to_string());
        }
        if let Some(path) = extract_attr_string(tree.get("path")) {
            id.path = Some(path.to_string());
        }
        if let Some(def) = extract_attr_bool(tree.get("definition")) {
            id.definition = def;
        }
        if let Some(excl_val) = tree.get("exclude") {
            if let Some(single) = extract_attr_string(Some(excl_val)) {
                id.exclude.push(single.to_string());
            } else if let Some(excl_tree) = extract_attr_tree(excl_val) {
                for entry in excl_tree.values() {
                    if let Some(s) = extract_attr_string(Some(entry)) {
                        id.exclude.push(s.to_string());
                    }
                }
            }
        }
    }

    id
}
