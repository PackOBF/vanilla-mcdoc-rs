//! Runtime `vanilla-mcdoc` walker over [`serde_json::Value`].
//!
//! Supports:
//! - Extracting and visiting referenced asset identifiers (`visit_ids`, `collect_ids`)
//! - Full uncut `vanilla-mcdoc` traversal, including NBT/component/block-state dispatchers,
//!   `parent`/`key`/multi-step dynamic accessors, generic `template`/`concrete` instantiation,
//!   and `indexed` lookups
//! - Transforming JSON in place: remapping asset identifiers via a caller-provided [`Remapper`],
//!   stripping fields/entries incompatible with an optional `target_version`, optionally
//!   stripping unknown/custom fields (`strip_unknown_fields`, enabled by default), and
//!   optionally normalizing numbers with [`crate::numbers::clean_json_numbers`].

use crate::error::{Error, Result};
use crate::identifier::{AssetRef, AssetRefKind, Identifier, Remapper};
use crate::numbers::clean_json_numbers;
use crate::schema::Schema;
use crate::schema::ast::{
    AccessorStep, DispatcherIndex, IdAttr, LiteralValue, McdocType, McdocTypeKind, StructField,
    StructKey, TextureSlotKind,
};
use crate::version::{McVersion, VersionRange};
use serde_json::{Map, Value};
use std::collections::HashMap;

/// Maximum nesting depth for recursive JSON/schema walking (WASM-safe stack guard).
const MAX_DEPTH: usize = 128;

/// Supported Minecraft Java Edition resource-pack JSON asset types backed by `vanilla-mcdoc`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AssetKind {
    /// `assets/<ns>/models/<path>.json`
    Model,
    /// `assets/<ns>/blockstates/<path>.json`
    Blockstate,
    /// `assets/<ns>/items/<path>.json`
    Item,
    /// `assets/<ns>/font/<path>.json`
    Font,
    /// `assets/<ns>/sounds.json`
    Sounds,
    /// `assets/<ns>/equipment/<path>.json`
    Equipment,
    /// `assets/<ns>/atlases/<path>.json`
    Atlas,
    /// `assets/<ns>/particles/<path>.json`
    Particle,
    /// `assets/<ns>/textures/<path>.png.mcmeta`
    TextureMeta,
    /// `assets/<ns>/waypoint_style/<path>.json`
    WaypointStyle,
    /// `assets/<ns>/post_effect/<path>.json`
    PostEffect,
    /// `assets/<ns>/shaders/<path>.json`
    ShaderProgram,
}

impl AssetKind {
    /// Returns the canonical `vanilla-mcdoc` root symbol path for this asset kind.
    #[must_use]
    pub const fn root_symbol(self) -> &'static str {
        match self {
            Self::Model => "::java::assets::model::Model",
            Self::Blockstate => "::java::assets::block_state_definition::BlockStateDefinition",
            Self::Item => "::java::assets::item_definition::ItemDefinition",
            Self::Font => "::java::assets::font::Font",
            Self::Sounds => "::java::assets::sounds::Sounds",
            Self::Equipment => "::java::assets::equipment::Equipment",
            Self::Atlas => "::java::assets::atlas::Atlas",
            Self::Particle => "::java::assets::particle::Particle",
            Self::TextureMeta => "::java::assets::texture_meta::TextureMeta",
            Self::WaypointStyle => "::java::assets::waypoint_style::WaypointStyle",
            Self::PostEffect => "::java::assets::shader::post::PostEffect",
            Self::ShaderProgram => "::java::assets::shader::program::ShaderProgram",
        }
    }

    /// Infers an [`AssetKind`] from a resource-pack-relative path (including overlay paths
    /// such as `"overlay_1/assets/minecraft/models/item/stick.json"`).
    #[must_use]
    pub fn from_pack_path(path: &str) -> Option<Self> {
        let normalized = path.replace('\\', "/");
        let after_assets = if let Some(rest) = normalized.strip_prefix("assets/") {
            rest
        } else if let Some((_, rest)) = normalized.split_once("/assets/") {
            rest
        } else {
            return None;
        };

        let (_, sub) = after_assets.split_once('/')?;
        if sub == "sounds.json" {
            return Some(Self::Sounds);
        }
        if sub.ends_with(".png.mcmeta") && sub.starts_with("textures/") {
            return Some(Self::TextureMeta);
        }
        if !sub.ends_with(".json") {
            return None;
        }
        let (category, rest) = sub.split_once('/')?;
        match category {
            // In MC 1.21.2–1.21.3 equipment definitions lived under `models/equipment/*.json`
            // before moving to `equipment/*.json` in 1.21.4.
            "models" if rest.starts_with("equipment/") => Some(Self::Equipment),
            "models" => Some(Self::Model),
            "blockstates" => Some(Self::Blockstate),
            "items" => Some(Self::Item),
            "font" => Some(Self::Font),
            "equipment" => Some(Self::Equipment),
            "atlases" => Some(Self::Atlas),
            "particles" => Some(Self::Particle),
            "waypoint_style" => Some(Self::WaypointStyle),
            "post_effect" => Some(Self::PostEffect),
            "shaders" => Some(Self::ShaderProgram),
            _ => None,
        }
    }
}

/// Configuration for [`transform`] operations.
#[derive(Clone, Debug)]
pub struct TransformOptions {
    /// Optional target Minecraft version. When set, fields/entries incompatible with this
    /// version according to `since`/`until` bounds are stripped.
    pub target_version: Option<McVersion>,
    /// Whether to normalize JSON numbers via [`clean_json_numbers`] after transformation.
    pub clean_numbers: bool,
    /// Whether to strip unknown/custom object fields not defined by the vanilla schema.
    ///
    /// Defaults to `true` (only vanilla schema fields are retained). Set to `false` to
    /// preserve custom/modded keys (such as Blockbench `credit`/`groups` or OptiFine fields).
    pub strip_unknown_fields: bool,
}

impl Default for TransformOptions {
    fn default() -> Self {
        Self {
            target_version: None,
            clean_numbers: true,
            strip_unknown_fields: true,
        }
    }
}

/// Visits all referenced asset identifiers in `value` for the given `kind`, calling `visitor`
/// for each discovered [`AssetRef`].
pub fn visit_ids(
    schema: &Schema,
    kind: AssetKind,
    value: &Value,
    target_version: Option<&McVersion>,
    visitor: &mut impl FnMut(AssetRef),
) -> Result<()> {
    let root = schema
        .get_symbol(kind.root_symbol())
        .ok_or_else(|| Error::UnsupportedAssetKind(kind.root_symbol().to_string()))?;
    let mut walker = ReadWalker {
        schema,
        target_version,
        visitor,
        frames: Vec::new(),
    };
    walker.walk_value(value, root, &[], None, None, 0)
}

/// Collects all referenced asset identifiers in `value` for the given `kind`.
pub fn collect_ids(
    schema: &Schema,
    kind: AssetKind,
    value: &Value,
    target_version: Option<&McVersion>,
) -> Result<Vec<AssetRef>> {
    let mut refs = Vec::new();
    visit_ids(schema, kind, value, target_version, &mut |r| refs.push(r))?;
    Ok(refs)
}

/// Transforms `value` in place for the given `kind`:
/// 1. Strips fields, dynamic enum keys, and array entries incompatible with
///    `options.target_version` (when set).
/// 2. Strips unknown/custom object fields when `options.strip_unknown_fields` is `true`
///    (default), or preserves them untouched when `false`.
/// 3. Rewrites asset identifier strings using `remapper`.
/// 4. Optionally normalizes numbers via [`clean_json_numbers`].
pub fn transform(
    schema: &Schema,
    kind: AssetKind,
    value: &mut Value,
    options: &TransformOptions,
    remapper: &impl Remapper,
) -> Result<()> {
    let root = schema
        .get_symbol(kind.root_symbol())
        .ok_or_else(|| Error::UnsupportedAssetKind(kind.root_symbol().to_string()))?;
    let mut walker = MutWalker {
        schema,
        target_version: options.target_version.as_ref(),
        strip_unknown_fields: options.strip_unknown_fields,
        remapper,
        frames: Vec::new(),
    };
    walker.walk_value(value, root, &[], None, None, 0)?;
    if options.clean_numbers {
        clean_json_numbers(value);
    }
    Ok(())
}

/// A template parameter binding capturing the parameter path, bound type, and the
/// ancestor object frame depth where the `concrete` instantiation occurred (so
/// template-bound dispatchers such as `SelectCases<minecraft:data_component[component]>`
/// resolve sibling fields in their lexical instantiation frame).
#[derive(Clone, Copy)]
struct TypeBinding<'a> {
    param: &'a str,
    ty: &'a McdocType,
    frame_depth: usize,
}

type TypeEnv<'a> = [TypeBinding<'a>];

/// Lightweight snapshot of string-valued fields (and direct child object string fields)
/// in an enclosing JSON object, enabling multi-step, `parent`, and template-scoped
/// dynamic dispatcher lookups while mutating child values without aliasing borrows.
#[derive(Clone, Default)]
struct FrameSnapshot {
    strings: Vec<(String, String)>,
    nested: Vec<(String, Vec<(String, String)>)>,
}

impl FrameSnapshot {
    fn from_map(map: &Map<String, Value>) -> Self {
        let mut strings = Vec::new();
        let mut nested = Vec::new();
        for (k, v) in map {
            match v {
                Value::String(s) => strings.push((k.clone(), s.clone())),
                Value::Object(child) => {
                    let mut child_strings = Vec::new();
                    for (ck, cv) in child {
                        if let Some(cs) = cv.as_str() {
                            child_strings.push((ck.clone(), cs.to_string()));
                        }
                    }
                    if !child_strings.is_empty() {
                        nested.push((k.clone(), child_strings));
                    }
                }
                _ => {}
            }
        }
        Self { strings, nested }
    }

    fn get_path(&self, fields: &[&str]) -> Option<&str> {
        match fields {
            [field] => self
                .strings
                .iter()
                .find(|(k, _)| k == field)
                .map(|(_, v)| v.as_str()),
            [first, second] => {
                self.nested
                    .iter()
                    .find(|(k, _)| k == first)
                    .and_then(|(_, entries)| {
                        entries
                            .iter()
                            .find(|(k, _)| k == second)
                            .map(|(_, v)| v.as_str())
                    })
            }
            _ => None,
        }
    }
}

/// Abstracts an ancestor stack of JSON objects for both read-only and mutable walkers.
enum FrameStack<'a> {
    Maps(&'a [&'a Map<String, Value>]),
    Snapshots(&'a [FrameSnapshot]),
}

impl<'a> FrameStack<'a> {
    const fn len(&self) -> usize {
        match self {
            Self::Maps(m) => m.len(),
            Self::Snapshots(s) => s.len(),
        }
    }

    fn get_path_at(&self, frame_idx: usize, fields: &[&str]) -> Option<&'a str> {
        match self {
            Self::Maps(maps) => {
                let mut cur = *maps.get(frame_idx)?;
                for (i, field) in fields.iter().enumerate() {
                    let val = cur.get(*field)?;
                    if i + 1 == fields.len() {
                        return val.as_str();
                    }
                    cur = val.as_object()?;
                }
                None
            }
            Self::Snapshots(snaps) => snaps.get(frame_idx)?.get_path(fields),
        }
    }
}

struct StaticCandidate<'a> {
    ty: &'a McdocType,
    version: VersionRange,
    env: Vec<TypeBinding<'a>>,
    frame_depth: Option<usize>,
}

struct DynamicCandidate<'a> {
    key_ty: &'a McdocType,
    val_ty: &'a McdocType,
    version: VersionRange,
    env: Vec<TypeBinding<'a>>,
}

#[derive(Default)]
struct FlattenedStruct<'a> {
    static_fields: HashMap<&'a str, Vec<StaticCandidate<'a>>>,
    dynamic_fields: Vec<DynamicCandidate<'a>>,
    /// True if a spread resolved to `any` or an empty `union` (open object).
    has_any_spread: bool,
}

/// Resolves a `Reference` or `Concrete` wrapper without altering version bounds on the outer node,
/// returning the resolved type, updated template environment, and optional lexical frame depth
/// inherited from a template parameter binding.
fn resolve_type<'a>(
    schema: &'a Schema,
    ty: &'a McdocType,
    env: &[TypeBinding<'a>],
    cur_frame_depth: usize,
    inherited_depth: Option<usize>,
    depth: usize,
) -> Option<(&'a McdocType, Vec<TypeBinding<'a>>, Option<usize>)> {
    if depth > MAX_DEPTH {
        return None;
    }
    match &ty.kind {
        McdocTypeKind::Reference { path } => {
            if let Some(binding) = env.iter().rev().find(|b| b.param == path.as_str()) {
                return resolve_type(
                    schema,
                    binding.ty,
                    env,
                    cur_frame_depth,
                    Some(binding.frame_depth),
                    depth + 1,
                );
            }
            let sym = schema.get_symbol(path)?;
            resolve_type(
                schema,
                sym,
                env,
                cur_frame_depth,
                inherited_depth,
                depth + 1,
            )
        }
        McdocTypeKind::Concrete { child, type_args } => {
            // Look up the target template WITHOUT eagerly unwrapping `McdocTypeKind::Template`,
            // so `type_params` remain available for parameter binding.
            let target = match &child.kind {
                McdocTypeKind::Reference { path } => env
                    .iter()
                    .rev()
                    .find(|b| b.param == path.as_str())
                    .map(|b| b.ty)
                    .or_else(|| schema.get_symbol(path))?,
                _ => child.as_ref(),
            };
            if let McdocTypeKind::Template {
                type_params,
                child: inner,
            } = &target.kind
            {
                let mut child_env = env.to_vec();
                for (param, arg) in type_params.iter().zip(type_args.iter()) {
                    // Resolve reference arguments against the outer `env` before inserting
                    // so nested templates reusing the same parameter name (e.g. `WingsLayer<T>`
                    // spreading `Layer<T>`) bind to the concrete argument rather than
                    // shadowing themselves recursively.
                    let (bound_arg, bound_depth) = match &arg.kind {
                        McdocTypeKind::Reference { path } => env
                            .iter()
                            .rev()
                            .find(|b| b.param == path.as_str())
                            .map_or((arg, cur_frame_depth), |b| (b.ty, b.frame_depth)),
                        _ => (arg, cur_frame_depth),
                    };
                    child_env.push(TypeBinding {
                        param: param.as_str(),
                        ty: bound_arg,
                        frame_depth: bound_depth,
                    });
                }
                resolve_type(
                    schema,
                    inner,
                    &child_env,
                    cur_frame_depth,
                    inherited_depth,
                    depth + 1,
                )
            } else {
                resolve_type(
                    schema,
                    target,
                    env,
                    cur_frame_depth,
                    inherited_depth,
                    depth + 1,
                )
            }
        }
        McdocTypeKind::Template { child, .. } => resolve_type(
            schema,
            child,
            env,
            cur_frame_depth,
            inherited_depth,
            depth + 1,
        ),
        _ => Some((ty, env.to_vec(), inherited_depth)),
    }
}

/// Evaluates a list of [`DispatcherIndex`] entries against the ancestor object stack and
/// optional current map key, returning the resolved string key if found.
fn evaluate_accessor<'a>(
    indices: &'a [DispatcherIndex],
    frames: &FrameStack<'a>,
    base_frame_depth: Option<usize>,
    current_key: Option<&'a str>,
) -> Option<&'a str> {
    let effective_len = base_frame_depth.map_or_else(|| frames.len(), |d| d.min(frames.len()));

    for index in indices {
        match index {
            DispatcherIndex::Static(key) => return Some(key.as_str()),
            DispatcherIndex::Dynamic(steps) => {
                if let [AccessorStep::Key] = steps.as_slice() {
                    if let Some(k) = current_key {
                        return Some(k);
                    }
                    continue;
                }

                let mut parent_hops = 0_usize;
                let mut field_steps: Vec<&str> = Vec::new();
                for step in steps {
                    match step {
                        AccessorStep::Parent => parent_hops += 1,
                        AccessorStep::Field(f) => field_steps.push(f.as_str()),
                        AccessorStep::Key => {
                            if let Some(k) = current_key {
                                field_steps.push(k);
                            }
                        }
                    }
                }

                if field_steps.is_empty() {
                    continue;
                }

                if let Some(target_idx) = effective_len.checked_sub(1 + parent_hops)
                    && let Some(val) = frames.get_path_at(target_idx, &field_steps)
                {
                    return Some(val);
                }
            }
        }
    }
    None
}

/// Resolves a dispatcher node given the enclosing object stack, lexical frame depth, and
/// optional current map key.
fn resolve_dispatcher<'a>(
    schema: &'a Schema,
    registry: &str,
    indices: &[DispatcherIndex],
    frames: &FrameStack<'_>,
    base_frame_depth: Option<usize>,
    current_key: Option<&str>,
) -> Option<&'a McdocType> {
    let entries = schema.get_dispatcher(registry)?;

    if let Some(raw) = evaluate_accessor(indices, frames, base_frame_depth, current_key) {
        let normalized = raw.strip_prefix("minecraft:").unwrap_or(raw);
        if let Some(found) = entries.get(normalized).or_else(|| entries.get(raw)) {
            return Some(found);
        }
        return entries.get("%unknown").or_else(|| entries.get("%fallback"));
    }

    // Discriminator field was absent: apply default override first, then `%none`, then `%unknown`.
    if let Some(default_tag) = schema.default_dispatcher_tag(registry)
        && let Some(found) = entries.get(default_tag)
    {
        return Some(found);
    }
    entries
        .get("%none")
        .or_else(|| entries.get("%unknown"))
        .or_else(|| entries.get("%fallback"))
}

/// Resolves an `Indexed` type (`child[indices]`) to the selected field type if `child`
/// resolves to a struct, or `None` if unresolved.
#[allow(clippy::too_many_arguments)]
fn resolve_indexed<'a>(
    schema: &'a Schema,
    child: &'a McdocType,
    indices: &[DispatcherIndex],
    env: &[TypeBinding<'a>],
    frames: &FrameStack<'_>,
    base_frame_depth: Option<usize>,
    current_key: Option<&str>,
    depth: usize,
) -> Option<&'a McdocType> {
    if depth > MAX_DEPTH {
        return None;
    }
    let (resolved, _, child_depth) = resolve_type(
        schema,
        child,
        env,
        frames.len(),
        base_frame_depth,
        depth + 1,
    )?;

    let target_ty = match &resolved.kind {
        McdocTypeKind::Dispatcher {
            registry,
            indices: disp_indices,
        } => resolve_dispatcher(
            schema,
            registry,
            disp_indices,
            frames,
            child_depth,
            current_key,
        )?,
        _ => resolved,
    };

    let (target_resolved, _, _) =
        resolve_type(schema, target_ty, env, frames.len(), child_depth, depth + 1)?;

    let key = evaluate_accessor(indices, frames, base_frame_depth, current_key)?;
    if let McdocTypeKind::Struct { fields } = &target_resolved.kind {
        for field in fields {
            if let StructField::Pair {
                key: StructKey::Static(name),
                ty,
                ..
            } = field
                && name == key
            {
                return Some(ty);
            }
        }
    }
    None
}

/// Flattens a struct (and any nested spreads/dispatchers/unions) into static and dynamic
/// field candidates for matching against `obj`.
#[allow(clippy::too_many_arguments)]
fn flatten_struct<'a>(
    schema: &'a Schema,
    fields: &'a [StructField],
    obj: &Map<String, Value>,
    frames: &FrameStack<'_>,
    current_key: Option<&str>,
    target_version: Option<&McVersion>,
    env: &[TypeBinding<'a>],
    parent_version: &VersionRange,
    out: &mut FlattenedStruct<'a>,
    depth: usize,
) {
    if depth > MAX_DEPTH {
        return;
    }

    for field in fields {
        match field {
            StructField::Pair { key, ty, attrs, .. } => {
                let effective_version = parent_version.intersect(&attrs.version);
                match key {
                    StructKey::Static(name) => {
                        out.static_fields
                            .entry(name.as_str())
                            .or_default()
                            .push(StaticCandidate {
                                ty,
                                version: effective_version,
                                env: env.to_vec(),
                                frame_depth: None,
                            });
                    }
                    StructKey::Dynamic(key_ty) => {
                        out.dynamic_fields.push(DynamicCandidate {
                            key_ty,
                            val_ty: ty,
                            version: effective_version,
                            env: env.to_vec(),
                        });
                    }
                }
            }
            StructField::Spread { ty, attrs } => {
                let spread_version = parent_version.intersect(&attrs.version);
                flatten_spread_type(
                    schema,
                    ty,
                    obj,
                    frames,
                    current_key,
                    target_version,
                    env,
                    None,
                    &spread_version,
                    out,
                    depth + 1,
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn flatten_spread_type<'a>(
    schema: &'a Schema,
    ty: &'a McdocType,
    obj: &Map<String, Value>,
    frames: &FrameStack<'_>,
    current_key: Option<&str>,
    target_version: Option<&McVersion>,
    env: &[TypeBinding<'a>],
    inherited_depth: Option<usize>,
    parent_version: &VersionRange,
    out: &mut FlattenedStruct<'a>,
    depth: usize,
) {
    if depth > MAX_DEPTH {
        return;
    }
    let ty_version = parent_version.intersect(&ty.attrs.version);
    let Some((resolved, next_env, resolved_depth)) =
        resolve_type(schema, ty, env, frames.len(), inherited_depth, depth + 1)
    else {
        return;
    };
    let effective_version = ty_version.intersect(&resolved.attrs.version);

    match &resolved.kind {
        McdocTypeKind::Any => {
            out.has_any_spread = true;
        }
        McdocTypeKind::Struct { fields } => {
            flatten_struct(
                schema,
                fields,
                obj,
                frames,
                current_key,
                target_version,
                &next_env,
                &effective_version,
                out,
                depth + 1,
            );
        }
        McdocTypeKind::Dispatcher { registry, indices } => {
            if let Some(entry) = resolve_dispatcher(
                schema,
                registry,
                indices,
                frames,
                resolved_depth,
                current_key,
            ) {
                flatten_spread_type(
                    schema,
                    entry,
                    obj,
                    frames,
                    current_key,
                    target_version,
                    &next_env,
                    resolved_depth,
                    &effective_version,
                    out,
                    depth + 1,
                );
            } else {
                out.has_any_spread = true;
            }
        }
        McdocTypeKind::Union { members } => {
            if members.is_empty() {
                out.has_any_spread = true;
            } else if let Some(best) = pick_best_union_member(
                schema,
                members,
                &Value::Object(obj.clone()),
                frames,
                current_key,
                target_version,
                &next_env,
                depth + 1,
            ) {
                flatten_spread_type(
                    schema,
                    best,
                    obj,
                    frames,
                    current_key,
                    target_version,
                    &next_env,
                    resolved_depth,
                    &effective_version,
                    out,
                    depth + 1,
                );
            }
        }
        _ => {}
    }
}

/// Scores how well a candidate [`McdocType`] matches a JSON [`Value`], returning `None` if
/// completely incompatible.
#[allow(clippy::too_many_arguments)]
fn score_match(
    schema: &Schema,
    ty: &McdocType,
    value: &Value,
    frames: &FrameStack<'_>,
    current_key: Option<&str>,
    target_version: Option<&McVersion>,
    env: &TypeEnv<'_>,
    depth: usize,
) -> Option<i32> {
    if depth > 16 {
        return Some(0);
    }

    let (resolved, next_env, resolved_depth) =
        resolve_type(schema, ty, env, frames.len(), None, depth + 1)?;

    // Factor in canonical / non-deprecated hints as gentle tie-breakers.
    let tie_bonus = i32::from(ty.attrs.canonical || resolved.attrs.canonical) * 2
        - i32::from(ty.attrs.deprecated || resolved.attrs.deprecated);

    let base = match (&resolved.kind, value) {
        (McdocTypeKind::Any, _) => 1,
        (McdocTypeKind::Literal(lit), val) => {
            if literal_matches(lit, val) {
                100
            } else {
                return None;
            }
        }
        (McdocTypeKind::Enum { values }, val) => {
            let has_id = ty.attrs.id.is_some() || resolved.attrs.id.is_some();
            if values
                .iter()
                .any(|ev| enum_value_matches(&ev.value, val, has_id))
            {
                80
            } else {
                return None;
            }
        }
        (McdocTypeKind::String, Value::String(_))
        | (McdocTypeKind::Boolean, Value::Bool(_))
        | (McdocTypeKind::Float | McdocTypeKind::Double, Value::Number(_)) => 50,
        (
            McdocTypeKind::Int | McdocTypeKind::Byte | McdocTypeKind::Short | McdocTypeKind::Long,
            Value::Number(n),
        ) => {
            if n.is_i64() || n.is_u64() {
                50
            } else {
                // Lenient float-for-int (e.g. `1.0`)
                35
            }
        }
        (
            McdocTypeKind::Int
            | McdocTypeKind::Byte
            | McdocTypeKind::Short
            | McdocTypeKind::Long
            | McdocTypeKind::Float
            | McdocTypeKind::Double,
            Value::String(s),
        ) if s.trim().parse::<f64>().is_ok() => 15,
        (McdocTypeKind::List { item }, Value::Array(arr)) => arr.first().map_or(45, |first| {
            score_match(
                schema,
                item,
                first,
                frames,
                current_key,
                target_version,
                &next_env,
                depth + 1,
            )
            .map_or(20, |s| 40 + s / 4)
        }),
        (McdocTypeKind::Tuple { items }, Value::Array(arr)) => {
            if items.len() == arr.len() {
                60
            } else {
                25
            }
        }
        (
            McdocTypeKind::ByteArray | McdocTypeKind::IntArray | McdocTypeKind::LongArray,
            Value::Array(_),
        ) => 45,
        (McdocTypeKind::Struct { fields }, Value::Object(obj)) => {
            let mut flattened = FlattenedStruct::default();
            let snap = [FrameSnapshot::from_map(obj)];
            let local_frames = FrameStack::Snapshots(&snap);
            flatten_struct(
                schema,
                fields,
                obj,
                &local_frames,
                current_key,
                target_version,
                &next_env,
                &VersionRange::default(),
                &mut flattened,
                depth + 1,
            );
            let mut matched_static = 0_i32;
            for k in obj.keys() {
                if flattened.static_fields.contains_key(k.as_str()) {
                    matched_static += 10;
                }
            }
            // Also reward structs whose required static fields are all present.
            let mut missing_required = 0_i32;
            for field in fields {
                if let StructField::Pair {
                    key: StructKey::Static(name),
                    optional: false,
                    attrs,
                    ..
                } = field
                    && target_version.is_none_or(|v| attrs.version.contains(v))
                    && !obj.contains_key(name)
                {
                    missing_required += 15;
                }
            }
            40 + matched_static - missing_required
        }
        (McdocTypeKind::Union { members }, val) => {
            if members.is_empty() {
                1
            } else {
                members
                    .iter()
                    .filter_map(|m| {
                        score_match(
                            schema,
                            m,
                            val,
                            frames,
                            current_key,
                            target_version,
                            &next_env,
                            depth + 1,
                        )
                    })
                    .max()?
            }
        }
        (McdocTypeKind::Dispatcher { registry, indices }, val) => {
            if let Some(entry) = resolve_dispatcher(
                schema,
                registry,
                indices,
                frames,
                resolved_depth,
                current_key,
            ) {
                score_match(
                    schema,
                    entry,
                    val,
                    frames,
                    current_key,
                    target_version,
                    &next_env,
                    depth + 1,
                )?
            } else {
                10
            }
        }
        (McdocTypeKind::Indexed { child, indices }, val) => {
            if let Some(entry) = resolve_indexed(
                schema,
                child,
                indices,
                &next_env,
                frames,
                resolved_depth,
                current_key,
                depth + 1,
            ) {
                score_match(
                    schema,
                    entry,
                    val,
                    frames,
                    current_key,
                    target_version,
                    &next_env,
                    depth + 1,
                )?
            } else {
                10
            }
        }
        _ => return None,
    };

    Some(base + tie_bonus)
}

fn literal_matches(lit: &LiteralValue, val: &Value) -> bool {
    match (lit, val) {
        (LiteralValue::String(s), Value::String(v)) => s == v,
        (LiteralValue::Boolean(b), Value::Bool(v)) => b == v,
        (LiteralValue::Int(i), Value::Number(n)) => n.as_i64() == Some(*i),
        (LiteralValue::Float(f), Value::Number(n)) => {
            n.as_f64().is_some_and(|v| (v - f).abs() <= f64::EPSILON)
        }
        _ => false,
    }
}

fn enum_value_matches(lit: &LiteralValue, val: &Value, allow_mc_prefix: bool) -> bool {
    match (lit, val) {
        (LiteralValue::String(s), Value::String(v)) => {
            s == v || (allow_mc_prefix && v.strip_prefix("minecraft:") == Some(s.as_str()))
        }
        _ => literal_matches(lit, val),
    }
}

#[allow(clippy::too_many_arguments)]
fn pick_best_union_member<'a>(
    schema: &'a Schema,
    members: &'a [McdocType],
    value: &Value,
    frames: &FrameStack<'_>,
    current_key: Option<&str>,
    target_version: Option<&McVersion>,
    env: &TypeEnv<'a>,
    depth: usize,
) -> Option<&'a McdocType> {
    // First try version-compatible members; if none match the value (e.g. down-targeting
    // an asset that uses a newer shape), fall back to all members so we don't drop IDs.
    let best_versioned = members
        .iter()
        .filter(|m| target_version.is_none_or(|v| m.attrs.version.contains(v)))
        .filter_map(|m| {
            score_match(
                schema,
                m,
                value,
                frames,
                current_key,
                target_version,
                env,
                depth + 1,
            )
            .map(|score| (score, m))
        })
        .max_by_key(|(score, _)| *score)
        .map(|(_, m)| m);

    if best_versioned.is_some() {
        return best_versioned;
    }

    members
        .iter()
        .filter_map(|m| {
            score_match(
                schema,
                m,
                value,
                frames,
                current_key,
                target_version,
                env,
                depth + 1,
            )
            .map(|score| (score, m))
        })
        .max_by_key(|(score, _)| *score)
        .map(|(_, m)| m)
}

/// Builds an [`AssetRef`] from a string value and effective [`IdAttr`] or [`TextureSlotKind`].
fn extract_asset_ref(
    raw: &str,
    id_attr: Option<&IdAttr>,
    texture_slot: Option<TextureSlotKind>,
) -> Option<AssetRef> {
    // Model texture slot values: strings starting with `#` are texture variable references,
    // never asset IDs. All other strings are texture/sprite identifiers.
    if texture_slot == Some(TextureSlotKind::Value) {
        if raw.starts_with('#') || raw.is_empty() {
            return None;
        }
        return Some(AssetRef {
            kind: AssetRefKind::Texture,
            id: Identifier::parse(raw),
            path_prefix: None,
            raw: raw.to_string(),
        });
    }

    let id_attr = id_attr?;
    if id_attr.definition {
        return None;
    }

    let registry = id_attr.registry.as_deref()?;

    // Font bitmap texture (`file` field) ends with `.png`
    if id_attr.with_png_extension {
        let stripped = raw.strip_suffix(".png").unwrap_or(raw);
        let base_id = Identifier::parse(stripped);
        let id = match &id_attr.path {
            Some(prefix) => base_id.with_path_prefix(prefix),
            None => base_id,
        };
        return Some(AssetRef {
            kind: AssetRefKind::FontTexture,
            id,
            path_prefix: id_attr.path.clone(),
            raw: raw.to_string(),
        });
    }

    let kind = match registry {
        "model" => AssetRefKind::Model,
        "texture" => {
            if raw.starts_with('#') {
                return None;
            }
            AssetRefKind::Texture
        }
        "sound" => AssetRefKind::Sound,
        "weighed_sound_event" => AssetRefKind::SoundEvent,
        "font" => AssetRefKind::Font,
        "shader" | "shader/vertex" | "shader/fragment" => AssetRefKind::Shader,
        other => AssetRefKind::Other(other.to_string()),
    };

    let parsed = Identifier::parse(raw);

    // Respect `exclude` lists (e.g. `builtin/generated`, `builtin/entity` on models).
    for excluded in &id_attr.exclude {
        let excl_id = Identifier::parse(excluded);
        if parsed == excl_id {
            return None;
        }
    }

    let id = match &id_attr.path {
        Some(prefix) => parsed.with_path_prefix(prefix),
        None => parsed,
    };

    Some(AssetRef {
        kind,
        id,
        path_prefix: id_attr.path.clone(),
        raw: raw.to_string(),
    })
}

/// Checks if a dynamic map key matches `key_ty` and whether the matched variant is valid for
/// `target_version`.
#[allow(clippy::too_many_arguments)]
fn dynamic_key_status(
    schema: &Schema,
    key_ty: &McdocType,
    key: &str,
    frames: &FrameStack<'_>,
    target_version: Option<&McVersion>,
    cand_version: &VersionRange,
    env: &TypeEnv<'_>,
    depth: usize,
) -> DynamicKeyMatch {
    if depth > 16 {
        return DynamicKeyMatch::CatchAll;
    }
    let Some((resolved, next_env, resolved_depth)) =
        resolve_type(schema, key_ty, env, frames.len(), None, depth + 1)
    else {
        return DynamicKeyMatch::Unmatched;
    };

    match &resolved.kind {
        McdocTypeKind::Enum { values } => {
            let allow_mc_prefix = key_ty.attrs.id.is_some() || resolved.attrs.id.is_some();
            let val = Value::String(key.to_string());
            let mut matched_any = false;
            let mut valid_for_version = false;

            for ev in values {
                if enum_value_matches(&ev.value, &val, allow_mc_prefix) {
                    matched_any = true;
                    let range = cand_version.intersect(&ev.attrs.version);
                    if target_version.is_none_or(|v| range.contains(v)) {
                        valid_for_version = true;
                    }
                }
            }

            if !matched_any {
                DynamicKeyMatch::Unmatched
            } else if valid_for_version {
                DynamicKeyMatch::MatchedValid
            } else {
                DynamicKeyMatch::MatchedVersionExcluded
            }
        }
        McdocTypeKind::Literal(lit) => {
            if literal_matches(lit, &Value::String(key.to_string())) {
                if target_version.is_none_or(|v| cand_version.contains(v)) {
                    DynamicKeyMatch::MatchedValid
                } else {
                    DynamicKeyMatch::MatchedVersionExcluded
                }
            } else {
                DynamicKeyMatch::Unmatched
            }
        }
        McdocTypeKind::Union { members } => {
            let mut saw_excluded = false;
            for member in members {
                let member_range = cand_version.intersect(&member.attrs.version);
                match dynamic_key_status(
                    schema,
                    member,
                    key,
                    frames,
                    target_version,
                    &member_range,
                    &next_env,
                    depth + 1,
                ) {
                    DynamicKeyMatch::MatchedValid => return DynamicKeyMatch::MatchedValid,
                    DynamicKeyMatch::CatchAll => {
                        if target_version.is_none_or(|v| member_range.contains(v)) {
                            return DynamicKeyMatch::CatchAll;
                        }
                        saw_excluded = true;
                    }
                    DynamicKeyMatch::MatchedVersionExcluded => saw_excluded = true,
                    DynamicKeyMatch::Unmatched => {}
                }
            }
            if saw_excluded {
                DynamicKeyMatch::MatchedVersionExcluded
            } else {
                DynamicKeyMatch::Unmatched
            }
        }
        McdocTypeKind::Dispatcher { registry, indices } => {
            resolve_dispatcher(schema, registry, indices, frames, resolved_depth, Some(key)).map_or(
                DynamicKeyMatch::CatchAll,
                |entry| {
                    let range = cand_version.intersect(&entry.attrs.version);
                    dynamic_key_status(
                        schema,
                        entry,
                        key,
                        frames,
                        target_version,
                        &range,
                        &next_env,
                        depth + 1,
                    )
                },
            )
        }
        _ => DynamicKeyMatch::CatchAll,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DynamicKeyMatch {
    /// Dynamic key is a general string/non-enum map key.
    CatchAll,
    /// Dynamic key matched an enum/literal variant that is valid for `target_version`.
    MatchedValid,
    /// Dynamic key matched an enum/literal variant whose `since`/`until` excludes `target_version`.
    MatchedVersionExcluded,
    /// Dynamic key did not match any known enum/literal variant.
    Unmatched,
}

/// Checks whether an object inside a list represents a dispatcher variant (e.g. a
/// `GlyphProvider` or `ItemModel` or `SpecialModel`) that is explicitly excluded by `target_version`.
fn is_list_item_version_excluded(
    schema: &Schema,
    item_ty: &McdocType,
    item_val: &Value,
    target_version: &McVersion,
    env: &TypeEnv<'_>,
) -> bool {
    let Some((resolved, next_env, _)) = resolve_type(schema, item_ty, env, 0, None, 0) else {
        return false;
    };

    match (&resolved.kind, item_val) {
        (McdocTypeKind::Struct { fields }, Value::Object(obj)) => {
            let snap = [FrameSnapshot::from_map(obj)];
            let frames = FrameStack::Snapshots(&snap);
            for field in fields {
                if let StructField::Spread { ty, .. } = field
                    && let Some((spread_resolved, _, _)) =
                        resolve_type(schema, ty, &next_env, 1, None, 1)
                    && let McdocTypeKind::Dispatcher { registry, indices } = &spread_resolved.kind
                    && let Some(entry) =
                        resolve_dispatcher(schema, registry, indices, &frames, None, None)
                    && !entry.attrs.version.contains(target_version)
                {
                    return true;
                }
            }
            false
        }
        (McdocTypeKind::Enum { values }, val) => {
            let allow_mc_prefix = item_ty.attrs.id.is_some() || resolved.attrs.id.is_some();
            let mut matched = false;
            let mut any_valid = false;
            for ev in values {
                if enum_value_matches(&ev.value, val, allow_mc_prefix) {
                    matched = true;
                    if ev.attrs.version.contains(target_version) {
                        any_valid = true;
                    }
                }
            }
            matched && !any_valid
        }
        _ => false,
    }
}

struct ReadWalker<'a, 'v, F> {
    schema: &'a Schema,
    target_version: Option<&'a McVersion>,
    visitor: &'a mut F,
    frames: Vec<&'v Map<String, Value>>,
}

impl<'a, 'v, F: FnMut(AssetRef)> ReadWalker<'a, 'v, F> {
    fn walk_value(
        &mut self,
        value: &'v Value,
        ty: &'a McdocType,
        env: &TypeEnv<'a>,
        inherited_depth: Option<usize>,
        current_key: Option<&'v str>,
        depth: usize,
    ) -> Result<()> {
        if depth > MAX_DEPTH {
            return Err(Error::MaxDepthExceeded(MAX_DEPTH));
        }

        // Preserve outer attributes across `Reference` / `Concrete` indirections!
        let outer_id = ty.attrs.id.as_ref();
        let outer_slot = ty.attrs.texture_slot;

        let Some((resolved, next_env, resolved_depth)) = resolve_type(
            self.schema,
            ty,
            env,
            self.frames.len(),
            inherited_depth,
            depth + 1,
        ) else {
            return Ok(());
        };
        let eff_id = outer_id.or(resolved.attrs.id.as_ref());
        let eff_slot = outer_slot.or(resolved.attrs.texture_slot);

        match &resolved.kind {
            McdocTypeKind::String => {
                if let Some(s) = value.as_str()
                    && let Some(asset_ref) = extract_asset_ref(s, eff_id, eff_slot)
                {
                    (self.visitor)(asset_ref);
                }
            }
            McdocTypeKind::Dispatcher { registry, indices } => {
                let stack = FrameStack::Maps(&self.frames);
                if let Some(entry) = resolve_dispatcher(
                    self.schema,
                    registry,
                    indices,
                    &stack,
                    resolved_depth,
                    current_key,
                ) {
                    self.walk_value(
                        value,
                        entry,
                        &next_env,
                        resolved_depth,
                        current_key,
                        depth + 1,
                    )?;
                }
            }
            McdocTypeKind::Indexed { child, indices } => {
                let stack = FrameStack::Maps(&self.frames);
                if let Some(entry) = resolve_indexed(
                    self.schema,
                    child,
                    indices,
                    &next_env,
                    &stack,
                    resolved_depth,
                    current_key,
                    depth + 1,
                ) {
                    self.walk_value(
                        value,
                        entry,
                        &next_env,
                        resolved_depth,
                        current_key,
                        depth + 1,
                    )?;
                }
            }
            McdocTypeKind::Union { members } => {
                let stack = FrameStack::Maps(&self.frames);
                if let Some(best) = pick_best_union_member(
                    self.schema,
                    members,
                    value,
                    &stack,
                    current_key,
                    self.target_version,
                    &next_env,
                    depth + 1,
                ) {
                    self.walk_value(
                        value,
                        best,
                        &next_env,
                        resolved_depth,
                        current_key,
                        depth + 1,
                    )?;
                }
            }
            McdocTypeKind::List { item } => {
                if let Some(arr) = value.as_array() {
                    for elem in arr {
                        if let Some(v) = self.target_version
                            && is_list_item_version_excluded(self.schema, item, elem, v, &next_env)
                        {
                            continue;
                        }
                        self.walk_value(elem, item, &next_env, resolved_depth, None, depth + 1)?;
                    }
                }
            }
            McdocTypeKind::Tuple { items } => {
                if let Some(arr) = value.as_array() {
                    for (elem, item_ty) in arr.iter().zip(items.iter()) {
                        self.walk_value(elem, item_ty, &next_env, resolved_depth, None, depth + 1)?;
                    }
                }
            }
            McdocTypeKind::Struct { fields } => {
                if let Some(obj) = value.as_object() {
                    self.frames.push(obj);
                    let stack = FrameStack::Maps(&self.frames);
                    let mut flattened = FlattenedStruct::default();
                    flatten_struct(
                        self.schema,
                        fields,
                        obj,
                        &stack,
                        current_key,
                        self.target_version,
                        &next_env,
                        &VersionRange::default(),
                        &mut flattened,
                        depth + 1,
                    );

                    for (k, val) in obj {
                        if let Some(cands) = flattened.static_fields.get(k.as_str()) {
                            let valid: Vec<&StaticCandidate<'a>> = cands
                                .iter()
                                .filter(|c| {
                                    self.target_version.is_none_or(|v| c.version.contains(v))
                                })
                                .collect();
                            if valid.is_empty() {
                                // Excluded in target_version -> skip its IDs too!
                                continue;
                            }
                            if let Some(chosen) =
                                self.pick_static_candidate(&valid, val, Some(k.as_str()), depth)
                            {
                                self.walk_value(
                                    val,
                                    chosen.ty,
                                    &chosen.env,
                                    chosen.frame_depth,
                                    Some(k.as_str()),
                                    depth + 1,
                                )?;
                            }
                            continue;
                        }

                        for dc in &flattened.dynamic_fields {
                            let stack = FrameStack::Maps(&self.frames);
                            match dynamic_key_status(
                                self.schema,
                                dc.key_ty,
                                k,
                                &stack,
                                self.target_version,
                                &dc.version,
                                &dc.env,
                                0,
                            ) {
                                DynamicKeyMatch::MatchedVersionExcluded => break,
                                DynamicKeyMatch::MatchedValid => {
                                    self.walk_value(
                                        val,
                                        dc.val_ty,
                                        &dc.env,
                                        None,
                                        Some(k.as_str()),
                                        depth + 1,
                                    )?;
                                    break;
                                }
                                DynamicKeyMatch::CatchAll => {
                                    if self.target_version.is_none_or(|v| dc.version.contains(v)) {
                                        self.walk_value(
                                            val,
                                            dc.val_ty,
                                            &dc.env,
                                            None,
                                            Some(k.as_str()),
                                            depth + 1,
                                        )?;
                                    }
                                    break;
                                }
                                DynamicKeyMatch::Unmatched => {}
                            }
                        }
                    }

                    self.frames.pop();
                }
            }
            _ => {}
        }

        Ok(())
    }

    fn pick_static_candidate<'b>(
        &self,
        cands: &[&'b StaticCandidate<'a>],
        val: &Value,
        current_key: Option<&str>,
        depth: usize,
    ) -> Option<&'b StaticCandidate<'a>> {
        if cands.len() == 1 {
            return cands.first().copied();
        }
        let stack = FrameStack::Maps(&self.frames);
        cands.iter().copied().max_by_key(|c| {
            score_match(
                self.schema,
                c.ty,
                val,
                &stack,
                current_key,
                self.target_version,
                &c.env,
                depth + 1,
            )
            .unwrap_or(i32::MIN)
        })
    }
}

struct MutWalker<'a, R> {
    schema: &'a Schema,
    target_version: Option<&'a McVersion>,
    strip_unknown_fields: bool,
    remapper: &'a R,
    frames: Vec<FrameSnapshot>,
}

impl<'a, R: Remapper> MutWalker<'a, R> {
    fn walk_value(
        &mut self,
        value: &mut Value,
        ty: &'a McdocType,
        env: &TypeEnv<'a>,
        inherited_depth: Option<usize>,
        current_key: Option<&str>,
        depth: usize,
    ) -> Result<()> {
        if depth > MAX_DEPTH {
            return Err(Error::MaxDepthExceeded(MAX_DEPTH));
        }

        let outer_id = ty.attrs.id.as_ref();
        let outer_slot = ty.attrs.texture_slot;

        let Some((resolved, next_env, resolved_depth)) = resolve_type(
            self.schema,
            ty,
            env,
            self.frames.len(),
            inherited_depth,
            depth + 1,
        ) else {
            return Ok(());
        };
        let eff_id = outer_id.or(resolved.attrs.id.as_ref());
        let eff_slot = outer_slot.or(resolved.attrs.texture_slot);

        match &resolved.kind {
            McdocTypeKind::String => {
                if let Value::String(s) = value
                    && let Some(asset_ref) = extract_asset_ref(s, eff_id, eff_slot)
                    && let Some(replacement) = self.remapper.remap(&asset_ref)
                {
                    *s = replacement;
                }
            }
            McdocTypeKind::Dispatcher { registry, indices } => {
                let stack = FrameStack::Snapshots(&self.frames);
                if let Some(entry) = resolve_dispatcher(
                    self.schema,
                    registry,
                    indices,
                    &stack,
                    resolved_depth,
                    current_key,
                ) {
                    self.walk_value(
                        value,
                        entry,
                        &next_env,
                        resolved_depth,
                        current_key,
                        depth + 1,
                    )?;
                }
            }
            McdocTypeKind::Indexed { child, indices } => {
                let stack = FrameStack::Snapshots(&self.frames);
                if let Some(entry) = resolve_indexed(
                    self.schema,
                    child,
                    indices,
                    &next_env,
                    &stack,
                    resolved_depth,
                    current_key,
                    depth + 1,
                ) {
                    self.walk_value(
                        value,
                        entry,
                        &next_env,
                        resolved_depth,
                        current_key,
                        depth + 1,
                    )?;
                }
            }
            McdocTypeKind::Union { members } => {
                let stack = FrameStack::Snapshots(&self.frames);
                if let Some(best) = pick_best_union_member(
                    self.schema,
                    members,
                    value,
                    &stack,
                    current_key,
                    self.target_version,
                    &next_env,
                    depth + 1,
                ) {
                    self.walk_value(
                        value,
                        best,
                        &next_env,
                        resolved_depth,
                        current_key,
                        depth + 1,
                    )?;
                }
            }
            McdocTypeKind::List { item } => {
                if let Value::Array(arr) = value {
                    if let Some(v) = self.target_version {
                        arr.retain(|elem| {
                            !is_list_item_version_excluded(self.schema, item, elem, v, &next_env)
                        });
                    }
                    for elem in arr {
                        self.walk_value(elem, item, &next_env, resolved_depth, None, depth + 1)?;
                    }
                }
            }
            McdocTypeKind::Tuple { items } => {
                if let Value::Array(arr) = value {
                    for (elem, item_ty) in arr.iter_mut().zip(items.iter()) {
                        self.walk_value(elem, item_ty, &next_env, resolved_depth, None, depth + 1)?;
                    }
                }
            }
            McdocTypeKind::Struct { fields } => {
                if let Value::Object(obj) = value {
                    self.frames.push(FrameSnapshot::from_map(obj));

                    let mut flattened = FlattenedStruct::default();
                    {
                        let stack = FrameStack::Snapshots(&self.frames);
                        flatten_struct(
                            self.schema,
                            fields,
                            obj,
                            &stack,
                            current_key,
                            self.target_version,
                            &next_env,
                            &VersionRange::default(),
                            &mut flattened,
                            depth + 1,
                        );
                    }

                    // Determine keys to strip due to `target_version` incompatibility or
                    // `strip_unknown_fields`.
                    let mut keys_to_remove: Vec<String> = Vec::new();
                    {
                        let stack = FrameStack::Snapshots(&self.frames);
                        for k in obj.keys() {
                            if let Some(cands) = flattened.static_fields.get(k.as_str()) {
                                if let Some(v) = self.target_version {
                                    let any_static_valid =
                                        cands.iter().any(|c| c.version.contains(v));
                                    if !any_static_valid {
                                        let covered_by_dynamic =
                                            flattened.dynamic_fields.iter().any(|dc| {
                                                matches!(
                                                    dynamic_key_status(
                                                        self.schema,
                                                        dc.key_ty,
                                                        k,
                                                        &stack,
                                                        Some(v),
                                                        &dc.version,
                                                        &dc.env,
                                                        0,
                                                    ),
                                                    DynamicKeyMatch::MatchedValid
                                                        | DynamicKeyMatch::CatchAll
                                                ) && dc.version.contains(v)
                                            });
                                        if !covered_by_dynamic {
                                            keys_to_remove.push(k.clone());
                                        }
                                    }
                                }
                            } else {
                                let mut matched_dynamic = false;
                                let mut excluded_by_version = false;

                                for dc in &flattened.dynamic_fields {
                                    match dynamic_key_status(
                                        self.schema,
                                        dc.key_ty,
                                        k,
                                        &stack,
                                        self.target_version,
                                        &dc.version,
                                        &dc.env,
                                        0,
                                    ) {
                                        DynamicKeyMatch::MatchedVersionExcluded => {
                                            excluded_by_version = true;
                                            matched_dynamic = true;
                                            break;
                                        }
                                        DynamicKeyMatch::MatchedValid
                                        | DynamicKeyMatch::CatchAll => {
                                            matched_dynamic = true;
                                            if let Some(v) = self.target_version
                                                && !dc.version.contains(v)
                                            {
                                                excluded_by_version = true;
                                            }
                                            break;
                                        }
                                        DynamicKeyMatch::Unmatched => {}
                                    }
                                }

                                if excluded_by_version
                                    || (!matched_dynamic
                                        && self.strip_unknown_fields
                                        && !flattened.has_any_spread)
                                {
                                    keys_to_remove.push(k.clone());
                                }
                            }
                        }
                    }

                    for k in keys_to_remove {
                        obj.remove(&k);
                    }

                    // Recurse into remaining keys.
                    for (k, val) in obj.iter_mut() {
                        if let Some(cands) = flattened.static_fields.get(k.as_str()) {
                            let valid: Vec<&StaticCandidate<'a>> = cands
                                .iter()
                                .filter(|c| {
                                    self.target_version.is_none_or(|v| c.version.contains(v))
                                })
                                .collect();
                            if let Some(chosen) =
                                self.pick_static_candidate(&valid, val, Some(k.as_str()), depth)
                            {
                                self.walk_value(
                                    val,
                                    chosen.ty,
                                    &chosen.env,
                                    chosen.frame_depth,
                                    Some(k.as_str()),
                                    depth + 1,
                                )?;
                            }
                            continue;
                        }

                        for dc in &flattened.dynamic_fields {
                            let status = {
                                let stack = FrameStack::Snapshots(&self.frames);
                                dynamic_key_status(
                                    self.schema,
                                    dc.key_ty,
                                    k,
                                    &stack,
                                    self.target_version,
                                    &dc.version,
                                    &dc.env,
                                    0,
                                )
                            };
                            match status {
                                DynamicKeyMatch::MatchedValid => {
                                    self.walk_value(
                                        val,
                                        dc.val_ty,
                                        &dc.env,
                                        None,
                                        Some(k.as_str()),
                                        depth + 1,
                                    )?;
                                    break;
                                }
                                DynamicKeyMatch::CatchAll => {
                                    if self.target_version.is_none_or(|v| dc.version.contains(v)) {
                                        self.walk_value(
                                            val,
                                            dc.val_ty,
                                            &dc.env,
                                            None,
                                            Some(k.as_str()),
                                            depth + 1,
                                        )?;
                                    }
                                    break;
                                }
                                DynamicKeyMatch::MatchedVersionExcluded => break,
                                DynamicKeyMatch::Unmatched => {}
                            }
                        }
                    }

                    self.frames.pop();
                }
            }
            _ => {}
        }

        Ok(())
    }

    fn pick_static_candidate<'b>(
        &self,
        cands: &[&'b StaticCandidate<'a>],
        val: &Value,
        current_key: Option<&str>,
        depth: usize,
    ) -> Option<&'b StaticCandidate<'a>> {
        if cands.len() == 1 {
            return cands.first().copied();
        }
        let stack = FrameStack::Snapshots(&self.frames);
        cands.iter().copied().max_by_key(|c| {
            score_match(
                self.schema,
                c.ty,
                val,
                &stack,
                current_key,
                self.target_version,
                &c.env,
                depth + 1,
            )
            .unwrap_or(i32::MIN)
        })
    }
}
