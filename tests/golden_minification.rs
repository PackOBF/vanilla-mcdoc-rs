#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::Value;
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use vanilla_mcdoc_rs::{
    AssetKind, AssetRef, AssetRefKind, Atlas, Identifier, Lang, McVersion, NoopRemapper,
    PackMcmeta, Remapper, TransformOptions, collect_ids, parse_value, transform_to_string,
};

const COVERED_FIXTURES: &[&str] = &[
    "models.json",
    "blockstates.json",
    "items.json",
    "fonts_and_sounds.json",
    "equipment_particles_waypoints.json",
    "texture_meta_and_shaders.json",
    "atlases_lang_mcmeta.json",
];

enum CaseKind {
    Mcdoc(AssetKind),
    Atlas,
    Lang,
    PackMcmeta,
}

impl CaseKind {
    fn parse(raw: &str) -> Self {
        match raw {
            "model" => Self::Mcdoc(AssetKind::Model),
            "blockstate" => Self::Mcdoc(AssetKind::Blockstate),
            "item" => Self::Mcdoc(AssetKind::Item),
            "font" => Self::Mcdoc(AssetKind::Font),
            "sounds" => Self::Mcdoc(AssetKind::Sounds),
            "equipment" => Self::Mcdoc(AssetKind::Equipment),
            "particle" => Self::Mcdoc(AssetKind::Particle),
            "waypoint_style" => Self::Mcdoc(AssetKind::WaypointStyle),
            "texture_meta" => Self::Mcdoc(AssetKind::TextureMeta),
            "post_effect" => Self::Mcdoc(AssetKind::PostEffect),
            "shader_program" => Self::Mcdoc(AssetKind::ShaderProgram),
            "atlas" => Self::Atlas,
            "lang" => Self::Lang,
            "pack_mcmeta" => Self::PackMcmeta,
            other => panic!("unknown golden fixture case kind: {other:?}"),
        }
    }
}

struct MapRemapper {
    by_kind: HashMap<String, HashMap<String, String>>,
}

impl Remapper for MapRemapper {
    fn remap(&self, reference: &AssetRef) -> Option<String> {
        let kind_key = ref_kind_key(&reference.kind);
        let table = self.by_kind.get(kind_key)?;
        let display = reference.id.to_string();
        if let Some(replacement) = table.get(&display) {
            return Some(replacement.clone());
        }
        let full = reference.id.full_string();
        table.get(&full).cloned()
    }
}

fn ref_kind_key(kind: &AssetRefKind) -> &str {
    match kind {
        AssetRefKind::Model => "model",
        AssetRefKind::Texture => "texture",
        AssetRefKind::FontTexture => "font_texture",
        AssetRefKind::Sound => "sound",
        AssetRefKind::SoundEvent => "sound_event",
        AssetRefKind::Font => "font",
        AssetRefKind::Shader => "shader",
        AssetRefKind::Other(other) => other.as_str(),
    }
}

struct GoldenCase {
    name: String,
    kind: CaseKind,
    target_version: Option<McVersion>,
    strip_unknown_fields: bool,
    clean_numbers: bool,
    remapper: MapRemapper,
    expected_refs: Option<Vec<(String, String, Option<String>)>>,
    input: Value,
    expected: String,
}

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
}

fn parse_case(fixture_name: &str, idx: usize, val: &Value) -> GoldenCase {
    let obj = val
        .as_object()
        .unwrap_or_else(|| panic!("{fixture_name}: case #{idx} must be a JSON object"));

    let name = obj
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("{fixture_name}: case #{idx} missing string field `name`"))
        .to_string();

    let kind_str = obj
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("{fixture_name}::{name}: missing string field `kind`"));
    let kind = CaseKind::parse(kind_str);

    let target_version = match obj.get("target_version") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(McVersion::parse(s).unwrap_or_else(|e| {
            panic!("{fixture_name}::{name}: invalid target_version {s:?}: {e}")
        })),
        Some(other) => {
            panic!("{fixture_name}::{name}: target_version must be string or null, got {other:?}")
        }
    };

    let strip_unknown_fields = match obj.get("strip_unknown_fields") {
        None | Some(Value::Null) => true,
        Some(Value::Bool(b)) => *b,
        Some(other) => {
            panic!("{fixture_name}::{name}: strip_unknown_fields must be bool, got {other:?}")
        }
    };

    let clean_numbers = match obj.get("clean_numbers") {
        None | Some(Value::Null) => true,
        Some(Value::Bool(b)) => *b,
        Some(other) => panic!("{fixture_name}::{name}: clean_numbers must be bool, got {other:?}"),
    };

    let mut by_kind: HashMap<String, HashMap<String, String>> = HashMap::new();
    if let Some(remaps_val) = obj.get("remaps")
        && !remaps_val.is_null()
    {
        let remaps_obj = remaps_val
            .as_object()
            .unwrap_or_else(|| panic!("{fixture_name}::{name}: `remaps` must be an object"));
        for (k, v) in remaps_obj {
            let inner = v.as_object().unwrap_or_else(|| {
                panic!("{fixture_name}::{name}: `remaps.{k}` must be an object")
            });
            let mut map = HashMap::new();
            for (src, dst) in inner {
                let dst_str = dst.as_str().unwrap_or_else(|| {
                    panic!("{fixture_name}::{name}: `remaps.{k}.{src}` must be a string")
                });
                map.insert(src.clone(), dst_str.to_string());
            }
            by_kind.insert(k.clone(), map);
        }
    }

    let expected_refs = match obj.get("expected_refs") {
        None | Some(Value::Null) => None,
        Some(Value::Array(arr)) => {
            let mut refs = Vec::with_capacity(arr.len());
            for (r_idx, item) in arr.iter().enumerate() {
                let r_obj = item.as_object().unwrap_or_else(|| {
                    panic!("{fixture_name}::{name}: expected_refs[{r_idx}] must be an object")
                });
                let r_kind = r_obj
                    .get("kind")
                    .and_then(Value::as_str)
                    .unwrap_or_else(|| {
                        panic!("{fixture_name}::{name}: expected_refs[{r_idx}] missing `kind`")
                    })
                    .to_string();
                let r_id_raw = r_obj.get("id").and_then(Value::as_str).unwrap_or_else(|| {
                    panic!("{fixture_name}::{name}: expected_refs[{r_idx}] missing `id`")
                });
                let r_id = Identifier::parse(r_id_raw).to_string();
                let r_prefix = match r_obj.get("path_prefix") {
                    None | Some(Value::Null) => None,
                    Some(Value::String(s)) => Some(s.clone()),
                    Some(other) => panic!(
                        "{fixture_name}::{name}: expected_refs[{r_idx}].path_prefix must be string or null, got {other:?}"
                    ),
                };
                refs.push((r_kind, r_id, r_prefix));
            }
            Some(refs)
        }
        Some(other) => {
            panic!("{fixture_name}::{name}: expected_refs must be array or null, got {other:?}")
        }
    };

    let input = obj
        .get("input")
        .unwrap_or_else(|| panic!("{fixture_name}::{name}: missing `input`"))
        .clone();

    let expected = obj
        .get("expected")
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("{fixture_name}::{name}: missing string field `expected`"))
        .to_string();

    GoldenCase {
        name,
        kind,
        target_version,
        strip_unknown_fields,
        clean_numbers,
        remapper: MapRemapper { by_kind },
        expected_refs,
        input,
        expected,
    }
}

fn run_fixture_file(fixture_name: &str) {
    let path = fixtures_dir().join(fixture_name);
    let raw = fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("failed to read golden fixture {}: {e}", path.display()));
    let root: Value = serde_json::from_str(&raw)
        .unwrap_or_else(|e| panic!("failed to parse golden fixture {fixture_name}: {e}"));

    let cases = root
        .as_object()
        .and_then(|o| o.get("cases"))
        .and_then(Value::as_array)
        .unwrap_or_else(|| panic!("{fixture_name}: root must be an object with a `cases` array"));
    assert!(
        !cases.is_empty(),
        "{fixture_name}: fixture must contain at least one test case"
    );

    let mut seen_names = BTreeSet::new();
    for (idx, case_val) in cases.iter().enumerate() {
        let case = parse_case(fixture_name, idx, case_val);
        assert!(
            seen_names.insert(case.name.clone()),
            "{fixture_name}: duplicate test case name {:?}",
            case.name
        );

        match case.kind {
            CaseKind::Mcdoc(asset_kind) => {
                if let Some(mut expected_refs) = case.expected_refs {
                    let collected =
                        collect_ids(asset_kind, &case.input, case.target_version.as_ref())
                            .unwrap_or_else(|e| {
                                panic!("{fixture_name}::{}: collect_ids failed: {e}", case.name)
                            });
                    let mut actual_refs: Vec<(String, String, Option<String>)> = collected
                        .into_iter()
                        .map(|r| {
                            (
                                ref_kind_key(&r.kind).to_string(),
                                r.id.to_string(),
                                r.path_prefix,
                            )
                        })
                        .collect();
                    actual_refs.sort();
                    expected_refs.sort();
                    assert_eq!(
                        actual_refs, expected_refs,
                        "\n[{fixture_name}::{}] expected_refs mismatch!\n  actual:   {actual_refs:?}\n  expected: {expected_refs:?}",
                        case.name
                    );
                }

                let opts = TransformOptions {
                    target_version: case.target_version,
                    clean_numbers: case.clean_numbers,
                    strip_unknown_fields: case.strip_unknown_fields,
                };

                let mut value = case.input;
                let actual = transform_to_string(asset_kind, &mut value, &opts, &case.remapper)
                    .unwrap_or_else(|e| {
                        panic!(
                            "{fixture_name}::{}: transform_to_string failed: {e}",
                            case.name
                        )
                    });

                assert_eq!(
                    actual, case.expected,
                    "\n[{fixture_name}::{}] minified output mismatch!\n  actual:   {actual}\n  expected: {}",
                    case.name, case.expected
                );

                // Idempotency check: re-parse actual and transform again with NoopRemapper.
                let mut reparsed = parse_value(&actual).unwrap_or_else(|e| {
                    panic!(
                        "{fixture_name}::{}: failed to re-parse actual output: {e}",
                        case.name
                    )
                });
                let second = transform_to_string(asset_kind, &mut reparsed, &opts, &NoopRemapper)
                    .unwrap_or_else(|e| {
                        panic!(
                            "{fixture_name}::{}: idempotency pass failed: {e}",
                            case.name
                        )
                    });
                assert_eq!(
                    second, actual,
                    "\n[{fixture_name}::{}] transform is not idempotent!\n  first:  {actual}\n  second: {second}",
                    case.name
                );
            }
            CaseKind::Atlas => {
                let raw_input = serde_json::to_string(&case.input).unwrap();
                let atlas = Atlas::from_json(&raw_input).unwrap_or_else(|e| {
                    panic!(
                        "{fixture_name}::{}: Atlas::from_json failed: {e}",
                        case.name
                    )
                });
                let actual = atlas
                    .to_compact_json_with_options(case.strip_unknown_fields)
                    .unwrap_or_else(|e| {
                        panic!(
                            "{fixture_name}::{}: Atlas::to_compact_json_with_options failed: {e}",
                            case.name
                        )
                    });

                assert_eq!(
                    actual, case.expected,
                    "\n[{fixture_name}::{}] minified atlas mismatch!\n  actual:   {actual}\n  expected: {}",
                    case.name, case.expected
                );

                let reparsed = Atlas::from_json(&actual).unwrap_or_else(|e| {
                    panic!(
                        "{fixture_name}::{}: Atlas idempotency re-parse failed: {e}",
                        case.name
                    )
                });
                let second = reparsed
                    .to_compact_json_with_options(case.strip_unknown_fields)
                    .unwrap();
                assert_eq!(
                    second, actual,
                    "\n[{fixture_name}::{}] Atlas minification is not idempotent!\n  first:  {actual}\n  second: {second}",
                    case.name
                );
            }
            CaseKind::Lang => {
                let raw_input = serde_json::to_string(&case.input).unwrap();
                let lang = Lang::from_json(&raw_input).unwrap_or_else(|e| {
                    panic!("{fixture_name}::{}: Lang::from_json failed: {e}", case.name)
                });
                let actual = lang.to_compact_json().unwrap_or_else(|e| {
                    panic!(
                        "{fixture_name}::{}: Lang::to_compact_json failed: {e}",
                        case.name
                    )
                });

                assert_eq!(
                    actual, case.expected,
                    "\n[{fixture_name}::{}] minified lang mismatch!\n  actual:   {actual}\n  expected: {}",
                    case.name, case.expected
                );

                let reparsed = Lang::from_json(&actual).unwrap_or_else(|e| {
                    panic!(
                        "{fixture_name}::{}: Lang idempotency re-parse failed: {e}",
                        case.name
                    )
                });
                let second = reparsed.to_compact_json().unwrap();
                assert_eq!(
                    second, actual,
                    "\n[{fixture_name}::{}: Lang minification is not idempotent!\n  first:  {actual}\n  second: {second}",
                    case.name
                );
            }
            CaseKind::PackMcmeta => {
                let raw_input = serde_json::to_string(&case.input).unwrap();
                let mcmeta = PackMcmeta::from_json(&raw_input).unwrap_or_else(|e| {
                    panic!(
                        "{fixture_name}::{}: PackMcmeta::from_json failed: {e}",
                        case.name
                    )
                });
                let actual = mcmeta.to_compact_json().unwrap_or_else(|e| {
                    panic!(
                        "{fixture_name}::{}: PackMcmeta::to_compact_json failed: {e}",
                        case.name
                    )
                });

                assert_eq!(
                    actual, case.expected,
                    "\n[{fixture_name}::{}] minified pack.mcmeta mismatch!\n  actual:   {actual}\n  expected: {}",
                    case.name, case.expected
                );

                let reparsed = PackMcmeta::from_json(&actual).unwrap_or_else(|e| {
                    panic!(
                        "{fixture_name}::{}: PackMcmeta idempotency re-parse failed: {e}",
                        case.name
                    )
                });
                let second = reparsed.to_compact_json().unwrap();
                assert_eq!(
                    second, actual,
                    "\n[{fixture_name}::{}] PackMcmeta minification is not idempotent!\n  first:  {actual}\n  second: {second}",
                    case.name
                );
            }
        }
    }
}

#[test]
fn golden_models() {
    run_fixture_file("models.json");
}

#[test]
fn golden_blockstates() {
    run_fixture_file("blockstates.json");
}

#[test]
fn golden_items() {
    run_fixture_file("items.json");
}

#[test]
fn golden_fonts_and_sounds() {
    run_fixture_file("fonts_and_sounds.json");
}

#[test]
fn golden_equipment_particles_waypoints() {
    run_fixture_file("equipment_particles_waypoints.json");
}

#[test]
fn golden_texture_meta_and_shaders() {
    run_fixture_file("texture_meta_and_shaders.json");
}

#[test]
fn golden_atlases_lang_mcmeta() {
    run_fixture_file("atlases_lang_mcmeta.json");
}

#[test]
fn golden_all_fixture_files_covered() {
    let dir = fixtures_dir();
    let covered: BTreeSet<&str> = COVERED_FIXTURES.iter().copied().collect();
    let mut on_disk = BTreeSet::new();

    for entry in fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("failed to read fixtures dir {}: {e}", dir.display()))
    {
        let entry = entry.unwrap();
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("json")
            && let Some(name) = path.file_name().and_then(|n| n.to_str())
        {
            on_disk.insert(name.to_string());
        }
    }

    let uncovered: Vec<&String> = on_disk
        .iter()
        .filter(|name| !covered.contains(name.as_str()))
        .collect();
    assert!(
        uncovered.is_empty(),
        "uncovered golden fixture files in tests/fixtures/: {uncovered:?}"
    );
}
