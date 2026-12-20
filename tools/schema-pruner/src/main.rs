//! Reproducible pruner for SpyglassMC's `vanilla-mcdoc` `symbols.json`.
//!
//! Computes the full, uncut transitive closure reachable from Minecraft resource-pack
//! asset root symbols (including all NBT, data component, and block-state dispatchers),
//! strips documentation comments (`desc`), and writes deterministic compact JSON to
//! `schema/assets_schema.json`.
//!
//! Usage:
//!   cargo run -p schema-pruner -- --input path/to/symbols.json --output schema/assets_schema.json
//!   cargo run -p schema-pruner -- --output schema/assets_schema.json           # downloads upstream
//!   cargo run -p schema-pruner -- --input path/to/symbols.json --check        # verifies checked-in schema

use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

const DEFAULT_SYMBOLS_URL: &str =
    "https://raw.githubusercontent.com/SpyglassMC/vanilla-mcdoc/refs/heads/generated/symbols.json";
const DEFAULT_OUTPUT: &str = "schema/assets_schema.json";

/// Root resource-pack symbols whose full transitive closure is kept in the schema.
const ASSET_ROOTS: &[&str] = &[
    "::java::assets::model::Model",
    "::java::assets::block_state_definition::BlockStateDefinition",
    "::java::assets::item_definition::ItemDefinition",
    "::java::assets::font::Font",
    "::java::assets::sounds::Sounds",
    "::java::assets::equipment::Equipment",
    "::java::assets::atlas::Atlas",
    "::java::assets::particle::Particle",
    "::java::assets::texture_meta::TextureMeta",
    "::java::assets::waypoint_style::WaypointStyle",
    "::java::assets::shader::post::PostEffect",
    "::java::assets::shader::program::ShaderProgram",
];

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut input_path: Option<PathBuf> = None;
    let mut url = DEFAULT_SYMBOLS_URL.to_string();
    let mut output_path = PathBuf::from(DEFAULT_OUTPUT);
    let mut check_mode = false;

    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--input" | "-i" => {
                let p = args.next().ok_or("--input requires a file path")?;
                input_path = Some(PathBuf::from(p));
            }
            "--url" => {
                url = args.next().ok_or("--url requires a URL")?;
            }
            "--output" | "-o" => {
                let p = args.next().ok_or("--output requires a file path")?;
                output_path = PathBuf::from(p);
            }
            "--check" => {
                check_mode = true;
            }
            "--help" | "-h" => {
                println!(
                    "Usage: schema-pruner [--input <symbols.json> | --url <url>] [--output <path>] [--check]"
                );
                return Ok(());
            }
            other => {
                return Err(format!("unknown argument: {other}").into());
            }
        }
    }

    let raw_json = match input_path {
        Some(path) => fs::read_to_string(&path)?,
        None => {
            eprintln!("Fetching {url}...");
            reqwest::blocking::get(&url)?.error_for_status()?.text()?
        }
    };

    let root: Value = serde_json::from_str(&raw_json)?;
    let pruned = prune_symbols(&root)?;
    let compact = serde_json::to_string(&pruned)?;

    if check_mode {
        let existing = fs::read_to_string(&output_path)?;
        if existing.trim() == compact.trim() {
            println!(
                "Schema at {} is up to date ({} bytes).",
                output_path.display(),
                compact.len()
            );
            return Ok(());
        }
        return Err(format!(
            "Schema at {} is out of date; re-run schema-pruner without --check",
            output_path.display()
        )
        .into());
    }

    if let Some(parent) = output_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    fs::write(&output_path, &compact)?;

    let sym_count = pruned["mcdoc"].as_object().map_or(0, Map::len);
    let disp_count = pruned["mcdoc/dispatcher"].as_object().map_or(0, Map::len);
    println!(
        "Wrote full asset schema to {} ({sym_count} symbols, {disp_count} dispatchers, {} bytes).",
        output_path.display(),
        compact.len()
    );
    Ok(())
}

fn prune_symbols(root: &Value) -> Result<Value, Box<dyn std::error::Error>> {
    let ref_hash = root.get("ref").and_then(Value::as_str).unwrap_or("unknown");
    let mcdoc = root
        .get("mcdoc")
        .and_then(Value::as_object)
        .ok_or("missing top-level `mcdoc` object")?;
    let dispatchers = root
        .get("mcdoc/dispatcher")
        .and_then(Value::as_object)
        .ok_or("missing top-level `mcdoc/dispatcher` object")?;

    let mut seen_symbols: BTreeSet<String> = BTreeSet::new();
    let mut seen_dispatchers: BTreeSet<String> = BTreeSet::new();
    let mut queue: VecDeque<String> = VecDeque::new();

    for &asset_root in ASSET_ROOTS {
        if !mcdoc.contains_key(asset_root) {
            return Err(format!("missing expected root symbol `{asset_root}`").into());
        }
        seen_symbols.insert(asset_root.to_string());
        queue.push_back(asset_root.to_string());
    }

    while let Some(sym) = queue.pop_front() {
        if let Some(node) = mcdoc.get(&sym) {
            collect_refs(
                node,
                mcdoc,
                dispatchers,
                &mut seen_symbols,
                &mut seen_dispatchers,
                &mut queue,
            );
        }
    }

    let mut out_mcdoc: BTreeMap<String, Value> = BTreeMap::new();
    for sym in seen_symbols {
        if let Some(node) = mcdoc.get(&sym) {
            out_mcdoc.insert(sym, strip_desc(node));
        }
    }

    let mut out_dispatchers: BTreeMap<String, Value> = BTreeMap::new();
    for reg in seen_dispatchers {
        if let Some(entries) = dispatchers.get(&reg).and_then(Value::as_object) {
            let mut clean_entries = BTreeMap::new();
            for (k, v) in entries {
                clean_entries.insert(k.clone(), strip_desc(v));
            }
            out_dispatchers.insert(reg, Value::Object(clean_entries.into_iter().collect()));
        }
    }

    Ok(json!({
        "ref": ref_hash,
        "mcdoc": out_mcdoc,
        "mcdoc/dispatcher": out_dispatchers,
    }))
}

fn collect_refs(
    node: &Value,
    mcdoc: &Map<String, Value>,
    dispatchers: &Map<String, Value>,
    seen_symbols: &mut BTreeSet<String>,
    seen_dispatchers: &mut BTreeSet<String>,
    queue: &mut VecDeque<String>,
) {
    match node {
        Value::Object(map) => {
            if let Some(kind) = map.get("kind").and_then(Value::as_str) {
                match kind {
                    "reference" => {
                        if let Some(path) = map.get("path").and_then(Value::as_str)
                            && mcdoc.contains_key(path)
                            && seen_symbols.insert(path.to_string())
                        {
                            queue.push_back(path.to_string());
                        }
                    }
                    "dispatcher" => {
                        if let Some(reg) = map.get("registry").and_then(Value::as_str)
                            && dispatchers.contains_key(reg)
                            && seen_dispatchers.insert(reg.to_string())
                            && let Some(entries) = dispatchers.get(reg).and_then(Value::as_object)
                        {
                            for entry_val in entries.values() {
                                collect_refs(
                                    entry_val,
                                    mcdoc,
                                    dispatchers,
                                    seen_symbols,
                                    seen_dispatchers,
                                    queue,
                                );
                            }
                        }
                    }
                    _ => {}
                }
            }
            for (k, v) in map {
                if k == "desc" {
                    continue;
                }
                collect_refs(v, mcdoc, dispatchers, seen_symbols, seen_dispatchers, queue);
            }
        }
        Value::Array(arr) => {
            for item in arr {
                collect_refs(
                    item,
                    mcdoc,
                    dispatchers,
                    seen_symbols,
                    seen_dispatchers,
                    queue,
                );
            }
        }
        _ => {}
    }
}

/// Recursively strips `desc` documentation fields while keeping the entire schema intact.
fn strip_desc(node: &Value) -> Value {
    match node {
        Value::Object(map) => {
            let mut out = Map::new();
            for (k, v) in map {
                if k == "desc" {
                    continue;
                }
                out.insert(k.clone(), strip_desc(v));
            }
            Value::Object(out)
        }
        Value::Array(arr) => Value::Array(arr.iter().map(strip_desc).collect()),
        other => other.clone(),
    }
}
