#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use std::env;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use vanilla_mcdoc_rs::{
    AssetKind, AssetRef, AssetRefKind, Atlas, Identifier, Lang, McVersion, NoopRemapper,
    SpriteSource, TransformOptions, collect_ids, parse_value, transform, transform_to_string,
};
use zip::ZipArchive;

static DOWNLOAD_LOCK: Mutex<()> = Mutex::new(());
static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

const VERSIONS: &[&str] = &[
    "1.21.1", "1.21.2", "1.21.4", "1.21.5", "1.21.6", "1.21.7", "1.21.9", "1.21.11", "26.1",
    "26.2", "26.3", "26.4", "26.4.1",
];

const MANIFEST_URL: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";
const RESOURCES_BASE_URL: &str = "https://resources.download.minecraft.net";

#[derive(Debug)]
enum FetchOutcome<T> {
    Ready(T),
    Skipped(String),
}

struct CachedVersion {
    version: McVersion,
    version_str: String,
    client_jar: PathBuf,
    asset_index: PathBuf,
    sounds_json: PathBuf,
}

fn cache_dir() -> PathBuf {
    if let Ok(dir) = env::var("VANILLA_MCDOC_CACHE")
        && !dir.trim().is_empty()
    {
        return PathBuf::from(dir);
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join("vanilla-cache")
}

fn is_offline() -> bool {
    env::var("VANILLA_MCDOC_OFFLINE").is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
}

fn require_vanilla() -> bool {
    env::var("VANILLA_MCDOC_REQUIRE_VANILLA")
        .is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
}

fn http_client() -> reqwest::blocking::Client {
    reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(120))
        .user_agent("vanilla-mcdoc-rs-tests/0.1")
        .build()
        .expect("failed to build reqwest client")
}

fn download_to_file(
    client: &reqwest::blocking::Client,
    url: &str,
    dest: &Path,
) -> Result<(), String> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create directory {}: {e}", parent.display()))?;
    }

    let response = client
        .get(url)
        .send()
        .map_err(|e| format!("HTTP GET {url} failed: {e}"))?;
    if !response.status().is_success() {
        return Err(format!(
            "HTTP GET {url} returned status {}",
            response.status()
        ));
    }
    let bytes = response
        .bytes()
        .map_err(|e| format!("failed reading response body from {url}: {e}"))?;

    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp = dest.with_extension(format!(
        "{}.tmp.{}.{seq}",
        dest.extension().and_then(|s| s.to_str()).unwrap_or("part"),
        std::process::id()
    ));
    fs::write(&tmp, &bytes).map_err(|e| format!("failed writing {}: {e}", tmp.display()))?;
    fs::rename(&tmp, dest).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!(
            "failed renaming {} -> {}: {e}",
            tmp.display(),
            dest.display()
        )
    })?;
    Ok(())
}

fn load_or_fetch_manifest(
    client: &reqwest::blocking::Client,
    cache: &Path,
    force_refresh: bool,
) -> Result<Value, String> {
    let manifest_path = cache.join("version_manifest_v2.json");
    if force_refresh || !manifest_path.exists() {
        if is_offline() {
            return Err("offline mode enabled and version_manifest_v2.json is not cached".into());
        }
        download_to_file(client, MANIFEST_URL, &manifest_path)?;
    }
    let raw = fs::read_to_string(&manifest_path)
        .map_err(|e| format!("failed reading {}: {e}", manifest_path.display()))?;
    serde_json::from_str(&raw)
        .map_err(|e| format!("failed parsing {}: {e}", manifest_path.display()))
}

fn find_version_url(manifest: &Value, version: &str) -> Option<String> {
    manifest
        .get("versions")?
        .as_array()?
        .iter()
        .find(|entry| entry.get("id").and_then(Value::as_str) == Some(version))
        .and_then(|entry| entry.get("url").and_then(Value::as_str))
        .map(ToOwned::to_owned)
}

fn ensure_version_cached(
    client: &reqwest::blocking::Client,
    cache: &Path,
    version_str: &str,
) -> FetchOutcome<CachedVersion> {
    let _guard = DOWNLOAD_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let ver_dir = cache.join(version_str);
    let meta_path = cache.join(format!("{version_str}.json"));
    let client_jar = ver_dir.join("client.jar");
    let asset_index = ver_dir.join("asset_index.json");
    let sounds_json = ver_dir.join("sounds.json");

    let version = McVersion::parse(version_str)
        .unwrap_or_else(|e| panic!("invalid test version {version_str}: {e}"));

    if client_jar.exists() && asset_index.exists() && sounds_json.exists() {
        return FetchOutcome::Ready(CachedVersion {
            version,
            version_str: version_str.to_string(),
            client_jar,
            asset_index,
            sounds_json,
        });
    }

    if is_offline() {
        return FetchOutcome::Skipped(format!(
            "SKIPPED (offline): Minecraft {version_str} not cached in {}",
            ver_dir.display()
        ));
    }

    let handle_err = |msg: String| -> FetchOutcome<CachedVersion> {
        if require_vanilla() {
            panic!(
                "VANILLA_MCDOC_REQUIRE_VANILLA=1: failed to fetch Minecraft {version_str}: {msg}"
            );
        }
        FetchOutcome::Skipped(format!(
            "SKIPPED (network unavailable) for Minecraft {version_str}: {msg}"
        ))
    };

    // 1. Version metadata JSON (<ver>.json)
    if !meta_path.exists() {
        let manifest = match load_or_fetch_manifest(client, cache, false) {
            Ok(m) => m,
            Err(e) => return handle_err(e),
        };
        let ver_url = match find_version_url(&manifest, version_str) {
            Some(u) => u,
            None => {
                // Re-fetch manifest once in case cache is stale.
                match load_or_fetch_manifest(client, cache, true) {
                    Ok(fresh) => match find_version_url(&fresh, version_str) {
                        Some(u) => u,
                        None => {
                            return FetchOutcome::Skipped(format!(
                                "SKIPPED (not in Mojang manifest): Minecraft {version_str}"
                            ));
                        }
                    },
                    Err(e) => return handle_err(e),
                }
            }
        };
        if let Err(e) = download_to_file(client, &ver_url, &meta_path) {
            return handle_err(e);
        }
    }

    let meta_raw = match fs::read_to_string(&meta_path) {
        Ok(s) => s,
        Err(e) => return handle_err(format!("failed reading {}: {e}", meta_path.display())),
    };
    let meta: Value = match serde_json::from_str(&meta_raw) {
        Ok(v) => v,
        Err(e) => return handle_err(format!("failed parsing {}: {e}", meta_path.display())),
    };

    // 2. Client JAR
    if !client_jar.exists() {
        let Some(jar_url) = meta
            .pointer("/downloads/client/url")
            .and_then(Value::as_str)
        else {
            return handle_err("missing downloads.client.url in version metadata".into());
        };
        if let Err(e) = download_to_file(client, jar_url, &client_jar) {
            return handle_err(e);
        }
    }

    // 3. Asset index
    if !asset_index.exists() {
        let Some(index_url) = meta.pointer("/assetIndex/url").and_then(Value::as_str) else {
            return handle_err("missing assetIndex.url in version metadata".into());
        };
        if let Err(e) = download_to_file(client, index_url, &asset_index) {
            return handle_err(e);
        }
    }

    // 4. sounds.json from asset index
    if !sounds_json.exists() {
        let idx_raw = match fs::read_to_string(&asset_index) {
            Ok(s) => s,
            Err(e) => return handle_err(format!("failed reading {}: {e}", asset_index.display())),
        };
        let idx: Value = match serde_json::from_str(&idx_raw) {
            Ok(v) => v,
            Err(e) => return handle_err(format!("failed parsing {}: {e}", asset_index.display())),
        };
        let Some(hash) = idx
            .pointer("/objects/minecraft~1sounds.json/hash")
            .and_then(Value::as_str)
        else {
            return handle_err("missing minecraft/sounds.json hash in asset index".into());
        };
        let sounds_url = format!("{RESOURCES_BASE_URL}/{}/{hash}", &hash[0..2]);
        if let Err(e) = download_to_file(client, &sounds_url, &sounds_json) {
            return handle_err(e);
        }
    }

    FetchOutcome::Ready(CachedVersion {
        version,
        version_str: version_str.to_string(),
        client_jar,
        asset_index,
        sounds_json,
    })
}

/// Recursively computes human-readable diffs between `original` and `transformed`.
fn diff_json(path: &str, original: &Value, transformed: &Value, diffs: &mut Vec<String>) {
    if original == transformed {
        return;
    }
    match (original, transformed) {
        (Value::Object(a), Value::Object(b)) => {
            for (k, v_a) in a {
                let child_path = format!("{path}.{k}");
                match b.get(k) {
                    None => diffs.push(format!("STRIPPED key {child_path} (was {v_a})")),
                    Some(v_b) if v_a != v_b => diff_json(&child_path, v_a, v_b, diffs),
                    _ => {}
                }
            }
            for (k, v_b) in b {
                if !a.contains_key(k) {
                    diffs.push(format!("ADDED key {path}.{k} = {v_b}"));
                }
            }
        }
        (Value::Array(a), Value::Array(b)) => {
            if a.len() == b.len() {
                for (i, (v_a, v_b)) in a.iter().zip(b.iter()).enumerate() {
                    if v_a != v_b {
                        diff_json(&format!("{path}[{i}]"), v_a, v_b, diffs);
                    }
                }
            } else {
                diffs.push(format!(
                    "ARRAY length changed at {path}: {} -> {} (orig={original}, after={transformed})",
                    a.len(),
                    b.len()
                ));
            }
        }
        _ => {
            diffs.push(format!("CHANGED {path}: {original} -> {transformed}"));
        }
    }
}

struct VersionCorpus {
    all_models: HashSet<Identifier>,
    all_textures: HashSet<Identifier>,
    all_sounds: HashSet<Identifier>,
    atlases: Vec<(String, String)>,
    langs: Vec<(String, String)>,
    mcdoc_assets: Vec<(String, AssetKind, String)>,
}

fn load_corpus(cached: &CachedVersion) -> VersionCorpus {
    let mut all_models = HashSet::new();
    let mut all_textures = HashSet::new();
    let mut all_sounds = HashSet::new();
    let mut atlases = Vec::new();
    let mut langs = Vec::new();
    let mut mcdoc_assets = Vec::new();

    // Parse asset_index.json for all vanilla .ogg sounds.
    let idx_raw = fs::read_to_string(&cached.asset_index).expect("read asset_index.json");
    let idx: Value = serde_json::from_str(&idx_raw).expect("parse asset_index.json");
    if let Some(objects) = idx.get("objects").and_then(Value::as_object) {
        for key in objects.keys() {
            if let Some(rest) = key
                .strip_prefix("minecraft/sounds/")
                .and_then(|s| s.strip_suffix(".ogg"))
            {
                all_sounds.insert(Identifier::new("minecraft", rest));
            }
        }
    }

    // Add sounds.json as an mcdoc asset.
    let sounds_raw = fs::read_to_string(&cached.sounds_json).expect("read sounds.json");
    mcdoc_assets.push((
        "assets/minecraft/sounds.json".to_string(),
        AssetKind::Sounds,
        sounds_raw,
    ));

    // Read client.jar
    let jar_file = fs::File::open(&cached.client_jar).expect("open client.jar");
    let mut archive = ZipArchive::new(jar_file).expect("open zip archive");

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).expect("read zip entry");
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().to_string();
        let Some(sub) = name.strip_prefix("assets/minecraft/") else {
            continue;
        };

        if sub.starts_with("models/equipment/") && sub.ends_with(".json") {
            // MC 1.21.2–1.21.3 stored equipment definitions under `models/equipment/*.json`.
            let mut buf = String::new();
            entry.read_to_string(&mut buf).expect("read equipment json");
            mcdoc_assets.push((name, AssetKind::Equipment, buf));
        } else if let Some(rest) = sub
            .strip_prefix("models/")
            .and_then(|s| s.strip_suffix(".json"))
        {
            all_models.insert(Identifier::new("minecraft", rest));
            let mut buf = String::new();
            entry.read_to_string(&mut buf).expect("read model json");
            mcdoc_assets.push((name, AssetKind::Model, buf));
        } else if let Some(rest) = sub
            .strip_prefix("textures/")
            .and_then(|s| s.strip_suffix(".png"))
        {
            all_textures.insert(Identifier::new("minecraft", rest));
        } else if sub.starts_with("textures/") && sub.ends_with(".png.mcmeta") {
            let mut buf = String::new();
            entry
                .read_to_string(&mut buf)
                .expect("read texture mcmeta json");
            mcdoc_assets.push((name, AssetKind::TextureMeta, buf));
        } else if sub.starts_with("post_effect/") && sub.ends_with(".json") {
            let mut buf = String::new();
            entry
                .read_to_string(&mut buf)
                .expect("read post_effect json");
            mcdoc_assets.push((name, AssetKind::PostEffect, buf));
        } else if sub.starts_with("shaders/") && sub.ends_with(".json") {
            let mut buf = String::new();
            entry.read_to_string(&mut buf).expect("read shader json");
            // Prior to 1.21.2, post-processing effects lived under `shaders/post/*.json`.
            let kind = if sub.starts_with("shaders/post/")
                && cached.version < McVersion::new(&[1, 21, 2])
            {
                AssetKind::PostEffect
            } else {
                AssetKind::ShaderProgram
            };
            mcdoc_assets.push((name, kind, buf));
        } else if sub.starts_with("blockstates/") && sub.ends_with(".json") {
            let mut buf = String::new();
            entry
                .read_to_string(&mut buf)
                .expect("read blockstate json");
            mcdoc_assets.push((name, AssetKind::Blockstate, buf));
        } else if sub.starts_with("items/") && sub.ends_with(".json") {
            let mut buf = String::new();
            entry.read_to_string(&mut buf).expect("read item json");
            mcdoc_assets.push((name, AssetKind::Item, buf));
        } else if sub.starts_with("font/") && sub.ends_with(".json") {
            let mut buf = String::new();
            entry.read_to_string(&mut buf).expect("read font json");
            mcdoc_assets.push((name, AssetKind::Font, buf));
        } else if sub.starts_with("equipment/") && sub.ends_with(".json") {
            let mut buf = String::new();
            entry.read_to_string(&mut buf).expect("read equipment json");
            mcdoc_assets.push((name, AssetKind::Equipment, buf));
        } else if sub.starts_with("particles/") && sub.ends_with(".json") {
            let mut buf = String::new();
            entry.read_to_string(&mut buf).expect("read particle json");
            mcdoc_assets.push((name, AssetKind::Particle, buf));
        } else if sub.starts_with("waypoint_style/") && sub.ends_with(".json") {
            let mut buf = String::new();
            entry
                .read_to_string(&mut buf)
                .expect("read waypoint_style json");
            mcdoc_assets.push((name, AssetKind::WaypointStyle, buf));
        } else if sub.starts_with("atlases/") && sub.ends_with(".json") {
            let mut buf = String::new();
            entry.read_to_string(&mut buf).expect("read atlas json");
            atlases.push((name, buf));
        } else if sub.starts_with("lang/")
            && sub.ends_with(".json")
            && sub != "lang/deprecated.json"
        {
            // Note: `lang/deprecated.json` is Mojang's translation deprecation manifest
            // (`{"removed": [...], "renamed": {...}}`), not a language translation map.
            let mut buf = String::new();
            entry.read_to_string(&mut buf).expect("read lang json");
            langs.push((name, buf));
        }
    }

    VersionCorpus {
        all_models,
        all_textures,
        all_sounds,
        atlases,
        langs,
        mcdoc_assets,
    }
}

fn validate_version(cached: &CachedVersion) -> Option<String> {
    let corpus = load_corpus(cached);

    let mut parse_failures: Vec<String> = Vec::new();
    let mut version_diffs: Vec<String> = Vec::new();
    let mut ref_failures: Vec<String> = Vec::new();
    let mut roundtrip_failures: Vec<String> = Vec::new();

    // 1. Parse and validate all atlases, building the ground-truth atlas sprite set.
    let mut parsed_atlases: Vec<Atlas> = Vec::with_capacity(corpus.atlases.len());
    for (path, raw) in &corpus.atlases {
        match Atlas::from_json(raw) {
            Ok(atlas) => {
                for (idx, src) in atlas.sources.iter().enumerate() {
                    if let SpriteSource::Unknown(val) = src {
                        parse_failures.push(format!(
                            "{path}: unexpected SpriteSource::Unknown at sources[{idx}]: {val}"
                        ));
                    }
                }
                parsed_atlases.push(atlas);
            }
            Err(e) => parse_failures.push(format!("{path}: Atlas::from_json failed: {e}")),
        }
    }

    // Build all_atlas_sprites = union of sprites resolved from all_textures + declared sprites.
    let mut all_atlas_sprites: HashSet<Identifier> = HashSet::new();
    for atlas in &parsed_atlases {
        for tex in &corpus.all_textures {
            for sprite in atlas.get_sprites(tex) {
                all_atlas_sprites.insert(sprite);
            }
        }
        for src in &atlas.sources {
            match src {
                SpriteSource::Single {
                    resource, sprite, ..
                } => {
                    all_atlas_sprites.insert(sprite.clone().unwrap_or_else(|| resource.clone()));
                }
                SpriteSource::Unstitch { regions, .. } => {
                    for region in regions {
                        all_atlas_sprites.insert(region.sprite.clone());
                    }
                }
                SpriteSource::PalettedPermutations {
                    textures,
                    permutations,
                    separator,
                    ..
                } => {
                    let sep = separator.as_deref().unwrap_or("_");
                    for tex in textures {
                        for perm in permutations.keys() {
                            all_atlas_sprites.insert(Identifier::new(
                                tex.namespace.clone(),
                                format!("{}{sep}{perm}", tex.path),
                            ));
                        }
                    }
                }
                SpriteSource::Directory { .. }
                | SpriteSource::Filter { .. }
                | SpriteSource::Unknown(_) => {}
            }
        }
    }

    // 2. Parse and validate all lang files.
    for (path, raw) in &corpus.langs {
        if let Err(e) = Lang::from_json(raw) {
            parse_failures.push(format!("{path}: Lang::from_json failed: {e}"));
        }
    }

    // 3. Validate every mcdoc-backed JSON asset.
    let opts_keep = TransformOptions {
        target_version: Some(cached.version.clone()),
        clean_numbers: false,
        strip_unknown_fields: false,
    };
    let opts_strip = TransformOptions {
        target_version: Some(cached.version.clone()),
        clean_numbers: false,
        strip_unknown_fields: true,
    };

    let mut total_refs: usize = 0;
    let mut counts_by_kind: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut stripped_key_counts: BTreeMap<String, usize> = BTreeMap::new();

    for (path, kind, raw) in &corpus.mcdoc_assets {
        let kind_label = match kind {
            AssetKind::Model => "models",
            AssetKind::Blockstate => "blockstates",
            AssetKind::Item => "items",
            AssetKind::Font => "font",
            AssetKind::Sounds => "sounds",
            AssetKind::Equipment => "equipment",
            AssetKind::Particle => "particles",
            AssetKind::WaypointStyle => "waypoint_style",
            AssetKind::Atlas => "atlases",
            AssetKind::TextureMeta => "texture_meta",
            AssetKind::PostEffect => "post_effect",
            AssetKind::ShaderProgram => "shaders",
        };
        *counts_by_kind.entry(kind_label).or_insert(0) += 1;

        let original = match parse_value(raw) {
            Ok(v) => v,
            Err(e) => {
                parse_failures.push(format!("{path}: parse_value failed: {e}"));
                continue;
            }
        };

        // 3a. Reference extraction & accuracy
        let refs = match collect_ids(*kind, &original, Some(&cached.version)) {
            Ok(r) => r,
            Err(e) => {
                parse_failures.push(format!("{path}: collect_ids failed: {e}"));
                continue;
            }
        };
        total_refs += refs.len();

        for r in &refs {
            check_asset_ref(
                path,
                r,
                &corpus.all_models,
                &corpus.all_textures,
                &corpus.all_sounds,
                &all_atlas_sprites,
                &parsed_atlases,
                &mut ref_failures,
            );
        }

        // 3b. Version accuracy audit (strip_unknown_fields = false): targeting the asset's
        // own version must NOT strip ANY active version-gated field.
        let mut cloned = original.clone();
        if let Err(e) = transform(*kind, &mut cloned, &opts_keep, &NoopRemapper) {
            parse_failures.push(format!("{path}: transform (keep) failed: {e}"));
            continue;
        }
        if cloned != original {
            let mut diffs = Vec::new();
            diff_json("$", &original, &cloned, &mut diffs);
            for d in diffs {
                let key_sig = normalize_stripped_diff(kind_label, &d);
                if !is_known_vanilla_dead_version_field(path, &cached.version, &key_sig) {
                    version_diffs.push(format!("{path}: {d} (sig={key_sig})"));
                }
            }
        }

        // 3c. Strict unknown-field audit (strip_unknown_fields = true): verify that ONLY
        // known non-functional Mojang editor/author metadata keys are stripped across vanilla.
        let mut stripped = original.clone();
        if let Err(e) = transform(*kind, &mut stripped, &opts_strip, &NoopRemapper) {
            parse_failures.push(format!("{path}: transform (strip) failed: {e}"));
            continue;
        }
        if stripped != original {
            let mut diffs = Vec::new();
            diff_json("$", &original, &stripped, &mut diffs);
            for d in diffs {
                let key_sig = normalize_stripped_diff(kind_label, &d);
                *stripped_key_counts.entry(key_sig.clone()).or_insert(0) += 1;
                if !is_known_vanilla_nonfunctional_field(&key_sig)
                    && !is_known_vanilla_dead_version_field(path, &cached.version, &key_sig)
                {
                    version_diffs.push(format!("{path}: [strict strip] {d} (sig={key_sig})"));
                }
            }
        }

        // 3d. Round-trip semantic equivalence via transform_to_string (keep unknown fields).
        let mut rt_val = original;
        match transform_to_string(*kind, &mut rt_val, &opts_keep, &NoopRemapper) {
            Ok(serialized) => match parse_value(&serialized) {
                Ok(reparsed) => {
                    if reparsed != cloned {
                        roundtrip_failures.push(format!(
                            "{path}: round-trip JSON not semantically equal to transformed output"
                        ));
                    }
                }
                Err(e) => roundtrip_failures.push(format!("{path}: reparsing failed: {e}")),
            },
            Err(e) => roundtrip_failures.push(format!("{path}: transform_to_string failed: {e}")),
        }
    }

    if !stripped_key_counts.is_empty() {
        eprintln!(
            "[MC {}] strict-mode stripped non-functional vanilla metadata: {:?}",
            cached.version_str, stripped_key_counts
        );
    }

    let total_files = corpus.atlases.len() + corpus.langs.len() + corpus.mcdoc_assets.len();
    let total_failures =
        parse_failures.len() + version_diffs.len() + ref_failures.len() + roundtrip_failures.len();

    eprintln!(
        "[MC {}] checked {} files (atlases={}, lang={}, {:?}), verified {} refs, failures={}",
        cached.version_str,
        total_files,
        corpus.atlases.len(),
        corpus.langs.len(),
        counts_by_kind,
        total_refs,
        total_failures
    );

    if total_failures > 0 {
        let mut report = format!("Vanilla audit FAILED for MC {}:\n", cached.version_str);
        if !parse_failures.is_empty() {
            report.push_str(&format!(
                "\n--- Parse failures ({}) ---\n",
                parse_failures.len()
            ));
            for f in parse_failures.iter().take(50) {
                report.push_str(&format!("  {f}\n"));
            }
        }
        if !version_diffs.is_empty() {
            report.push_str(&format!(
                "\n--- Version accuracy diffs ({}) ---\n",
                version_diffs.len()
            ));
            for d in version_diffs.iter().take(80) {
                report.push_str(&format!("  {d}\n"));
            }
            if version_diffs.len() > 80 {
                report.push_str(&format!(
                    "  ... and {} more diffs\n",
                    version_diffs.len() - 80
                ));
            }
        }
        if !ref_failures.is_empty() {
            report.push_str(&format!(
                "\n--- Reference accuracy failures ({}) ---\n",
                ref_failures.len()
            ));
            for r in ref_failures.iter().take(80) {
                report.push_str(&format!("  {r}\n"));
            }
            if ref_failures.len() > 80 {
                report.push_str(&format!(
                    "  ... and {} more ref failures\n",
                    ref_failures.len() - 80
                ));
            }
        }
        if !roundtrip_failures.is_empty() {
            report.push_str(&format!(
                "\n--- Round-trip failures ({}) ---\n",
                roundtrip_failures.len()
            ));
            for f in roundtrip_failures.iter().take(30) {
                report.push_str(&format!("  {f}\n"));
            }
        }
        return Some(report);
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn check_asset_ref(
    file_path: &str,
    r: &AssetRef,
    all_models: &HashSet<Identifier>,
    all_textures: &HashSet<Identifier>,
    all_sounds: &HashSet<Identifier>,
    all_atlas_sprites: &HashSet<Identifier>,
    parsed_atlases: &[Atlas],
    failures: &mut Vec<String>,
) {
    match &r.kind {
        AssetRefKind::Texture => {
            if r.raw.starts_with('#') || r.id.path.starts_with('#') {
                failures.push(format!(
                    "{file_path}: texture variable leaked as Texture ref: {r:?}"
                ));
                return;
            }
            // `minecraft:missingno` is Minecraft's built-in hardcoded missing-texture sprite
            // (synthesized in code by `MissingTextureAtlasSprite`, not a `.png` file).
            let is_builtin_missingno = r.id.namespace == "minecraft" && r.id.path == "missingno";
            let resolved = is_builtin_missingno
                || all_textures.contains(&r.id)
                || all_atlas_sprites.contains(&r.id)
                || parsed_atlases.iter().any(|a| a.has_declared_sprite(&r.id));
            if !resolved {
                failures.push(format!(
                    "{file_path}: unresolved Texture ref: id={} raw={:?} path_prefix={:?}",
                    r.id, r.raw, r.path_prefix
                ));
            }
        }
        AssetRefKind::Model => {
            if !all_models.contains(&r.id) {
                failures.push(format!(
                    "{file_path}: unresolved Model ref: id={} raw={:?} path_prefix={:?}",
                    r.id, r.raw, r.path_prefix
                ));
            }
        }
        AssetRefKind::FontTexture => {
            if !all_textures.contains(&r.id) {
                failures.push(format!(
                    "{file_path}: unresolved FontTexture ref: id={} raw={:?} path_prefix={:?}",
                    r.id, r.raw, r.path_prefix
                ));
            }
        }
        AssetRefKind::Sound => {
            if !all_sounds.contains(&r.id) {
                failures.push(format!(
                    "{file_path}: unresolved Sound ref: id={} raw={:?} path_prefix={:?}",
                    r.id, r.raw, r.path_prefix
                ));
            }
        }
        AssetRefKind::SoundEvent
        | AssetRefKind::Font
        | AssetRefKind::Shader
        | AssetRefKind::Other(_) => {}
    }
}

fn normalize_stripped_diff(kind_label: &str, diff: &str) -> String {
    let raw_path = diff
        .strip_prefix("STRIPPED key ")
        .and_then(|s| s.split(" (was ").next())
        .unwrap_or(diff);
    let mut normalized = String::with_capacity(raw_path.len());
    let mut chars = raw_path.chars().peekable();
    while let Some(c) = chars.next() {
        normalized.push(c);
        if c == '[' {
            let mut saw_digit = false;
            while let Some(&next) = chars.peek() {
                if next.is_ascii_digit() {
                    saw_digit = true;
                    chars.next();
                } else {
                    break;
                }
            }
            if saw_digit {
                normalized.push('*');
            }
        }
    }
    format!("{kind_label}::{normalized}")
}

/// Non-functional editor/author metadata or leftover typos that Mojang's own vanilla JARs
/// contain and Minecraft's parser ignores. Everything else MUST be preserved in strict mode.
fn is_known_vanilla_nonfunctional_field(sig: &str) -> bool {
    matches!(
        sig,
        "models::$.elements[*].name"
            | "models::$.elements[*].__comment"
            | "models::$.__comment"
            | "models::$.groups"
            | "models::$.texture_size"
            | "models::$.credit"
            | "post_effect::$.passes[*].uniforms[*].RadiusMultiplier"
    )
}

/// Version-gated fields that Mojang left behind in specific vanilla JAR assets even after
/// Minecraft stopped parsing them in that version.
fn is_known_vanilla_dead_version_field(path: &str, version: &McVersion, sig: &str) -> bool {
    // Vanilla 1.21.2–1.21.4 client JARs still ship `entity_outline_box_blur.json` with a
    // leftover `blend` object even though Minecraft stopped parsing `ShaderProgram.blend` in 1.21.2.
    path == "assets/minecraft/shaders/post/entity_outline_box_blur.json"
        && sig == "shaders::$.blend"
        && version >= &McVersion::new(&[1, 21, 2])
        && version < &McVersion::new(&[1, 21, 5])
}

fn read_jar_json(jar_path: &Path, entry_path: &str) -> Option<Value> {
    let file = fs::File::open(jar_path).ok()?;
    let mut archive = ZipArchive::new(file).ok()?;
    let mut entry = archive.by_name(entry_path).ok()?;
    let mut buf = String::new();
    entry.read_to_string(&mut buf).ok()?;
    parse_value(&buf).ok()
}

fn find_jar_json_matching(
    jar_path: &Path,
    prefix: &str,
    predicate: impl Fn(&Value) -> bool,
) -> Option<(String, Value)> {
    let file = fs::File::open(jar_path).ok()?;
    let mut archive = ZipArchive::new(file).ok()?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).ok()?;
        let name = entry.name().to_string();
        if !name.starts_with(prefix) || !name.ends_with(".json") {
            continue;
        }
        let mut buf = String::new();
        if entry.read_to_string(&mut buf).is_err() {
            continue;
        }
        if let Ok(val) = parse_value(&buf)
            && predicate(&val)
        {
            return Some((name, val));
        }
    }
    None
}

fn value_contains_key(val: &Value, target_key: &str) -> bool {
    match val {
        Value::Object(map) => {
            map.contains_key(target_key) || map.values().any(|v| value_contains_key(v, target_key))
        }
        Value::Array(arr) => arr.iter().any(|v| value_contains_key(v, target_key)),
        _ => false,
    }
}

#[test]
fn vanilla_full_corpus_validation() {
    let cache = cache_dir();
    let client = http_client();

    let mut validated = 0_usize;
    let mut skipped = 0_usize;
    let mut failure_reports: Vec<String> = Vec::new();

    for &ver_str in VERSIONS {
        match ensure_version_cached(&client, &cache, ver_str) {
            FetchOutcome::Ready(cached) => {
                if let Some(report) = validate_version(&cached) {
                    failure_reports.push(report);
                }
                validated += 1;
            }
            FetchOutcome::Skipped(reason) => {
                eprintln!("{reason}");
                skipped += 1;
            }
        }
    }

    eprintln!(
        "Vanilla corpus validation complete: {validated} versions validated, {skipped} skipped, {} failed.",
        failure_reports.len()
    );

    if !failure_reports.is_empty() {
        panic!("{}", failure_reports.join("\n"));
    }
}

#[test]
fn vanilla_cross_version_stripping() {
    let cache = cache_dir();
    let client = http_client();

    // 1. 1.21.1 vanilla model with `overrides` -> targeting 1.21.4 strips "overrides".
    match ensure_version_cached(&client, &cache, "1.21.1") {
        FetchOutcome::Ready(v1_21_1) => {
            let bow = read_jar_json(&v1_21_1.client_jar, "assets/minecraft/models/item/bow.json")
                .expect("1.21.1 item/bow.json must exist");
            assert!(
                bow.get("overrides").is_some(),
                "1.21.1 item/bow.json should have overrides"
            );

            let mut transformed = bow;
            transform(
                AssetKind::Model,
                &mut transformed,
                &TransformOptions {
                    target_version: Some(McVersion::new(&[1, 21, 4])),
                    clean_numbers: false,
                    strip_unknown_fields: true,
                },
                &NoopRemapper,
            )
            .expect("transform 1.21.1 bow -> 1.21.4");
            assert!(
                transformed.get("overrides").is_none(),
                "targeting 1.21.4 must strip `overrides` from 1.21.1 item/bow.json"
            );
            eprintln!("[cross-version] 1.21.1 item/bow.json -> 1.21.4 stripped `overrides` OK");
        }
        FetchOutcome::Skipped(reason) => eprintln!("{reason}"),
    }

    // 2. 1.21.4 vanilla model with `light_emission` -> targeting 1.21.1 strips "light_emission".
    match ensure_version_cached(&client, &cache, "1.21.4") {
        FetchOutcome::Ready(v1_21_4) => {
            if let Some((path, model)) =
                find_jar_json_matching(&v1_21_4.client_jar, "assets/minecraft/models/", |v| {
                    value_contains_key(v, "light_emission")
                })
            {
                let mut transformed = model;
                transform(
                    AssetKind::Model,
                    &mut transformed,
                    &TransformOptions {
                        target_version: Some(McVersion::new(&[1, 21, 1])),
                        clean_numbers: false,
                        strip_unknown_fields: true,
                    },
                    &NoopRemapper,
                )
                .expect("transform 1.21.4 model -> 1.21.1");
                assert!(
                    !value_contains_key(&transformed, "light_emission"),
                    "targeting 1.21.1 must strip `light_emission` from {path}"
                );
                eprintln!("[cross-version] 1.21.4 {path} -> 1.21.1 stripped `light_emission` OK");
            } else {
                eprintln!("[cross-version] no 1.21.4 vanilla model with `light_emission` found");
            }
        }
        FetchOutcome::Skipped(reason) => eprintln!("{reason}"),
    }

    // 3. 26.2 vanilla model with `shade` -> targeting 26.3 strips "shade".
    match ensure_version_cached(&client, &cache, "26.2") {
        FetchOutcome::Ready(v26_2) => {
            if let Some((path, model)) =
                find_jar_json_matching(&v26_2.client_jar, "assets/minecraft/models/", |v| {
                    value_contains_key(v, "shade")
                })
            {
                let mut transformed = model;
                transform(
                    AssetKind::Model,
                    &mut transformed,
                    &TransformOptions {
                        target_version: Some(McVersion::new(&[26, 3])),
                        clean_numbers: false,
                        strip_unknown_fields: true,
                    },
                    &NoopRemapper,
                )
                .expect("transform 26.2 model -> 26.3");
                assert!(
                    !value_contains_key(&transformed, "shade"),
                    "targeting 26.3 must strip `shade` from {path}"
                );
                eprintln!("[cross-version] 26.2 {path} -> 26.3 stripped `shade` OK");
            } else {
                eprintln!("[cross-version] no 26.2 vanilla model with `shade` found");
            }
        }
        FetchOutcome::Skipped(reason) => eprintln!("{reason}"),
    }

    // 4. 26.3 vanilla model with `shade_direction_override` -> targeting 26.2 strips it.
    match ensure_version_cached(&client, &cache, "26.3") {
        FetchOutcome::Ready(v26_3) => {
            if let Some((path, model)) =
                find_jar_json_matching(&v26_3.client_jar, "assets/minecraft/models/", |v| {
                    value_contains_key(v, "shade_direction_override")
                })
            {
                let mut transformed = model;
                transform(
                    AssetKind::Model,
                    &mut transformed,
                    &TransformOptions {
                        target_version: Some(McVersion::new(&[26, 2])),
                        clean_numbers: false,
                        strip_unknown_fields: true,
                    },
                    &NoopRemapper,
                )
                .expect("transform 26.3 model -> 26.2");
                assert!(
                    !value_contains_key(&transformed, "shade_direction_override"),
                    "targeting 26.2 must strip `shade_direction_override` from {path}"
                );
                eprintln!(
                    "[cross-version] 26.3 {path} -> 26.2 stripped `shade_direction_override` OK"
                );
            } else {
                eprintln!(
                    "[cross-version] no 26.3 vanilla model with `shade_direction_override` found"
                );
            }
        }
        FetchOutcome::Skipped(reason) => eprintln!("{reason}"),
    }

    // 5. 1.21.11 vanilla blockstate with `z` rotation -> targeting 1.21.9 strips `z`.
    match ensure_version_cached(&client, &cache, "1.21.11") {
        FetchOutcome::Ready(v1_21_11) => {
            if let Some((path, bs)) =
                find_jar_json_matching(&v1_21_11.client_jar, "assets/minecraft/blockstates/", |v| {
                    value_contains_key(v, "z")
                })
            {
                let mut transformed = bs;
                transform(
                    AssetKind::Blockstate,
                    &mut transformed,
                    &TransformOptions {
                        target_version: Some(McVersion::new(&[1, 21, 9])),
                        clean_numbers: false,
                        strip_unknown_fields: true,
                    },
                    &NoopRemapper,
                )
                .expect("transform 1.21.11 blockstate -> 1.21.9");
                assert!(
                    !value_contains_key(&transformed, "z"),
                    "targeting 1.21.9 must strip `z` from {path}"
                );
                eprintln!("[cross-version] 1.21.11 {path} -> 1.21.9 stripped `z` OK");
            } else {
                eprintln!("[cross-version] no 1.21.11 vanilla blockstate with `z` rotation found");
            }
        }
        FetchOutcome::Skipped(reason) => eprintln!("{reason}"),
    }
}
