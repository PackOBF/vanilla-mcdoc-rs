#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::{Value, json};
use std::collections::BTreeMap;
use vanilla_mcdoc_rs::{
    AssetKind, AssetRef, AssetRefKind, Atlas, FilterPattern, Identifier, McVersion, NoopRemapper,
    PackMcmeta, SpriteSource, TransformOptions, UnstitchRegion, collect_ids, normalize_json_number,
    parse_value, process_json_str, transform, transform_to_string,
};

// ============================================================================
// 1. sounds.json
// ============================================================================

#[test]
fn sounds_shorthand_default_type_file_and_event() {
    let raw = r#"{
        "custom.mixed": {
            "subtitle": "subtitles.custom.mixed",
            "sounds": [
                "custom:foo",
                "mob/zombie/say1",
                { "name": "custom:omitted_type", "volume": 0.8, "pitch": 1.0 },
                { "name": "custom:explicit_file", "type": "file" },
                { "name": "custom:prefixed_file", "type": "minecraft:file" },
                { "name": "custom:event_short", "type": "event" },
                { "name": "custom:event_prefixed", "type": "minecraft:event" }
            ]
        }
    }"#;

    let mut value = parse_value(raw).unwrap();
    let refs = collect_ids(AssetKind::Sounds, &value, None).unwrap();

    let sounds: Vec<String> = refs
        .iter()
        .filter(|r| r.kind == AssetRefKind::Sound)
        .map(|r| r.id.to_string())
        .collect();
    let events: Vec<String> = refs
        .iter()
        .filter(|r| r.kind == AssetRefKind::SoundEvent)
        .map(|r| r.id.to_string())
        .collect();

    assert_eq!(
        sounds,
        vec![
            "custom:foo",
            "mob/zombie/say1",
            "custom:omitted_type",
            "custom:explicit_file",
            "custom:prefixed_file",
        ]
    );
    assert_eq!(events, vec!["custom:event_short", "custom:event_prefixed"]);

    // Remap ONLY AssetRefKind::Sound under `custom` namespace; SoundEvent must remain untouched.
    let opts = TransformOptions::default();
    transform(AssetKind::Sounds, &mut value, &opts, &|r: &AssetRef| {
        if r.kind == AssetRefKind::Sound && r.id.namespace == "custom" {
            Some(format!("obf:{}", r.id.path))
        } else {
            None
        }
    })
    .unwrap();

    let entries = value["custom.mixed"]["sounds"].as_array().unwrap();
    assert_eq!(entries[0], json!("obf:foo"));
    assert_eq!(entries[1], json!("mob/zombie/say1"));
    assert_eq!(entries[2]["name"], json!("obf:omitted_type"));
    assert_eq!(entries[3]["name"], json!("obf:explicit_file"));
    assert_eq!(entries[4]["name"], json!("obf:prefixed_file"));
    // Event entries MUST NOT be rewritten as .ogg Sound files
    assert_eq!(entries[5]["name"], json!("custom:event_short"));
    assert_eq!(entries[6]["name"], json!("custom:event_prefixed"));
}

// ============================================================================
// 2. font
// ============================================================================

#[test]
fn font_bitmap_png_suffix_and_all_providers() {
    let raw = r#"{
        "providers": [
            {
                "type": "bitmap",
                "file": "my_pack:font/custom.png",
                "ascent": 7,
                "height": 8,
                "chars": ["\uE001"]
            },
            {
                "type": "minecraft:bitmap",
                "file": "font/ascii.png",
                "ascent": 7,
                "chars": ["A"]
            },
            {
                "type": "ttf",
                "file": "my_pack:custom.ttf",
                "shift": [0.0, 1.0],
                "size": 11.0,
                "oversample": 2.0,
                "skip": "xyz"
            },
            {
                "type": "space",
                "advances": { " ": 4, "\u200c": 0 }
            },
            {
                "type": "unihex",
                "hex_file": "minecraft:font/unifont.zip",
                "size_overrides": [
                    { "from": "\u0000", "to": "\u00ff", "left": 0, "right": 7 }
                ]
            },
            {
                "type": "reference",
                "id": "my_pack:other_font",
                "filter": { "uniform": false, "jp": true }
            }
        ]
    }"#;

    let mut value = parse_value(raw).unwrap();
    let refs = collect_ids(AssetKind::Font, &value, None).unwrap();

    let font_textures: Vec<(&str, String)> = refs
        .iter()
        .filter(|r| r.kind == AssetRefKind::FontTexture)
        .map(|r| (r.raw.as_str(), r.id.to_string()))
        .collect();
    assert_eq!(
        font_textures,
        vec![
            ("my_pack:font/custom.png", "my_pack:font/custom".to_string()),
            ("font/ascii.png", "font/ascii".to_string()),
        ]
    );

    let font_refs: Vec<String> = refs
        .iter()
        .filter(|r| r.kind == AssetRefKind::Font)
        .map(|r| r.id.to_string())
        .collect();
    assert_eq!(font_refs, vec!["my_pack:other_font"]);

    // Rewrite FontTexture preserving `.png` suffix and Font reference
    let opts = TransformOptions::default();
    transform(
        AssetKind::Font,
        &mut value,
        &opts,
        &|r: &AssetRef| match r.kind {
            AssetRefKind::FontTexture if r.id.namespace == "my_pack" => {
                Some(format!("_:f/{}.png", r.id.path))
            }
            AssetRefKind::Font if r.id.namespace == "my_pack" => Some("_:other".to_string()),
            _ => None,
        },
    )
    .unwrap();

    let providers = value["providers"].as_array().unwrap();
    assert_eq!(providers[0]["file"], json!("_:f/font/custom.png"));
    assert_eq!(providers[1]["file"], json!("font/ascii.png"));
    assert_eq!(providers[5]["id"], json!("_:other"));
    assert_eq!(providers[5]["filter"]["jp"], json!(true));
}

#[test]
fn font_unihex_size_overrides_across_versions() {
    let with_overrides = r#"{
        "providers": [
            {
                "type": "unihex",
                "hex_file": "minecraft:font/unifont.zip",
                "size_overrides": [
                    { "from": "a", "to": "z", "left": 1, "right": 6 }
                ]
            }
        ]
    }"#;
    let without_overrides = r#"{
        "providers": [
            {
                "type": "unihex",
                "hex_file": "minecraft:font/unifont.zip"
            }
        ]
    }"#;

    for v in [McVersion::new(&[1, 21, 5]), McVersion::new(&[1, 21, 6])] {
        let opts = TransformOptions {
            target_version: Some(v.clone()),
            clean_numbers: true,
            strip_unknown_fields: true,
        };
        let mut val_with = parse_value(with_overrides).unwrap();
        transform(AssetKind::Font, &mut val_with, &opts, &NoopRemapper).unwrap();
        assert!(
            val_with["providers"][0].get("size_overrides").is_some(),
            "size_overrides should be preserved in {v}"
        );

        let mut val_without = parse_value(without_overrides).unwrap();
        transform(AssetKind::Font, &mut val_without, &opts, &NoopRemapper).unwrap();
        assert_eq!(
            val_without["providers"][0]["hex_file"],
            json!("minecraft:font/unifont.zip")
        );
    }
}

// ============================================================================
// 3. models
// ============================================================================

#[test]
fn model_textures_variables_builtins_and_unknown_keys() {
    let raw = r##"{
        "parent": "custom:block/base",
        "credit": "Made with Blockbench",
        "groups": [{ "name": "root", "children": [0] }],
        "optifine_cit_custom": { "match": "anything", "nested": [1, 2, 3] },
        "textures": {
            "0": "custom:block/ruby",
            "1": "minecraft:block/stone",
            "all": "#0",
            "particle": "#all",
            "overlay": "#particle"
        },
        "display": {
            "gui": { "scale": [1, 1, 1] },
            "custom_slot": { "scale": [2, 2, 2] }
        },
        "elements": [
            {
                "name": "cube_0",
                "__comment": "Blockbench export comment",
                "from": [0.0, 0.0, 0.0],
                "to": [16.0, 16.0, 16.0],
                "faces": {
                    "north": { "texture": "#0" }
                }
            }
        ]
    }"##;

    let value = parse_value(raw).unwrap();
    let refs = collect_ids(AssetKind::Model, &value, None).unwrap();

    let models: Vec<String> = refs
        .iter()
        .filter(|r| r.kind == AssetRefKind::Model)
        .map(|r| r.id.to_string())
        .collect();
    let textures: Vec<String> = refs
        .iter()
        .filter(|r| r.kind == AssetRefKind::Texture)
        .map(|r| r.id.to_string())
        .collect();

    assert_eq!(models, vec!["custom:block/base"]);
    assert_eq!(textures, vec!["custom:block/ruby", "block/stone"]);
    assert!(!refs.iter().any(|r| r.raw.starts_with('#')));

    // Builtin parents must be excluded
    for builtin in [
        "builtin/generated",
        "minecraft:builtin/generated",
        "builtin/entity",
    ] {
        let builtin_model = json!({ "parent": builtin });
        let builtin_refs = collect_ids(AssetKind::Model, &builtin_model, None).unwrap();
        assert!(
            builtin_refs.is_empty(),
            "builtin parent `{builtin}` must be excluded, got {builtin_refs:?}"
        );
    }

    let remapper = |r: &AssetRef| {
        if r.id.namespace == "custom" {
            Some(format!("_:{}", r.id.path))
        } else {
            None
        }
    };

    // 1. Default (`strip_unknown_fields: true`): strips Blockbench/custom fields & unknown display slot
    let mut stripped = value.clone();
    let opts_strip = TransformOptions::default();
    assert!(opts_strip.strip_unknown_fields);
    transform(AssetKind::Model, &mut stripped, &opts_strip, &remapper).unwrap();

    assert_eq!(stripped["parent"], json!("_:block/base"));
    assert_eq!(stripped["textures"]["0"], json!("_:block/ruby"));
    assert_eq!(stripped["textures"]["1"], json!("minecraft:block/stone"));
    assert_eq!(stripped["textures"]["all"], json!("#0"));
    assert_eq!(stripped["textures"]["particle"], json!("#all"));
    assert!(stripped.get("credit").is_none());
    assert!(stripped.get("groups").is_none());
    assert!(stripped.get("optifine_cit_custom").is_none());
    assert!(stripped["display"].get("gui").is_some());
    assert!(stripped["display"].get("custom_slot").is_none());
    assert!(stripped["elements"][0].get("name").is_none());
    assert!(stripped["elements"][0].get("__comment").is_none());

    // 2. `strip_unknown_fields: false`: preserves all Blockbench/custom fields & unknown display slot
    let mut preserved = value;
    let opts_preserve = TransformOptions {
        target_version: None,
        clean_numbers: true,
        strip_unknown_fields: false,
    };
    transform(AssetKind::Model, &mut preserved, &opts_preserve, &remapper).unwrap();

    assert_eq!(preserved["parent"], json!("_:block/base"));
    assert_eq!(preserved["textures"]["0"], json!("_:block/ruby"));
    assert_eq!(preserved["textures"]["1"], json!("minecraft:block/stone"));
    assert_eq!(preserved["textures"]["all"], json!("#0"));
    assert_eq!(preserved["textures"]["particle"], json!("#all"));
    assert_eq!(preserved["credit"], json!("Made with Blockbench"));
    assert_eq!(preserved["groups"][0]["name"], json!("root"));
    assert_eq!(preserved["optifine_cit_custom"]["match"], json!("anything"));
    assert!(preserved["display"].get("gui").is_some());
    assert!(preserved["display"].get("custom_slot").is_some());
    assert_eq!(preserved["elements"][0]["name"], json!("cube_0"));
    assert_eq!(
        preserved["elements"][0]["__comment"],
        json!("Blockbench export comment")
    );
}

#[test]
fn model_lenient_numbers_and_number_cleanup() {
    let raw = r##"{
        "parent": "minecraft:block/cube",
        "elements": [
            {
                "from": [0.0, -0.0, 1e2],
                "to": [16.000, 1.500, 0.123456789012345],
                "light_emission": 15.0,
                "faces": {
                    "up": { "texture": "#0", "tintindex": "1", "rotation": 90.0 }
                }
            }
        ]
    }"##;

    let opts = TransformOptions {
        target_version: Some(McVersion::new(&[1, 21, 4])),
        clean_numbers: true,
        strip_unknown_fields: true,
    };
    let out = process_json_str(AssetKind::Model, raw, &opts, &NoopRemapper).unwrap();
    let parsed: Value = serde_json::from_str(&out).unwrap();

    assert_eq!(parsed["elements"][0]["from"], json!([0, 0, 100]));
    assert_eq!(parsed["elements"][0]["light_emission"], json!(15));
    assert_eq!(parsed["elements"][0]["faces"]["up"]["rotation"], json!(90));
    // String number is leniently accepted and untouched
    assert_eq!(
        parsed["elements"][0]["faces"]["up"]["tintindex"],
        json!("1")
    );
    // Negative zero cleaned to 0
    assert!(!out.contains("-0.0"));
    assert!(out.contains("[0,0,100]"));

    // Huge exponent safely returns None instead of panicking or OOMing
    assert_eq!(normalize_json_number("1e20000"), None);
}

#[cfg(feature = "arbitrary_precision")]
#[test]
fn model_arbitrary_precision_high_precision_and_huge_exponent() {
    let raw = r##"{
        "parent": "minecraft:block/cube",
        "elements": [
            {
                "from": [0.12345678901234567890123456789, 1e20000, -0.0],
                "to": [1.0, 2.50, 1e2],
                "faces": { "north": { "texture": "#0" } }
            }
        ]
    }"##;

    let opts = TransformOptions::default();
    let out = process_json_str(AssetKind::Model, raw, &opts, &NoopRemapper).unwrap();
    assert!(out.contains("0.12345678901234567890123456789"));
    assert!(
        out.contains("1e20000") || out.contains("1e+20000"),
        "expected huge exponent to remain untouched, got: {out}"
    );
    assert!(out.contains("[1,2.5,100]"));
}

#[test]
fn model_version_gated_fields_and_texture_material() {
    let raw = r##"{
        "parent": "minecraft:item/generated",
        "textures": {
            "layer0": { "sprite": "custom:item/translucent_gem", "force_translucent": true }
        },
        "overrides": [
            { "predicate": { "custom_model_data": 1 }, "model": "custom:item/alt" }
        ],
        "display": {
            "gui": { "scale": [1, 1, 1] },
            "on_shelf": { "scale": [0.5, 0.5, 0.5] }
        },
        "elements": [
            {
                "from": [0, 0, 0],
                "to": [16, 16, 16],
                "light_emission": 10,
                "shade": true,
                "shade_direction_override": "up",
                "faces": { "north": { "texture": "#layer0" } }
            }
        ]
    }"##;

    // 1.21.1: keeps `overrides`, strips `light_emission`, keeps `shade`, strips `shade_direction_override` & `on_shelf`
    let mut v1_21_1 = parse_value(raw).unwrap();
    transform(
        AssetKind::Model,
        &mut v1_21_1,
        &TransformOptions {
            target_version: Some(McVersion::new(&[1, 21, 1])),
            clean_numbers: true,
            strip_unknown_fields: true,
        },
        &NoopRemapper,
    )
    .unwrap();
    assert!(v1_21_1.get("overrides").is_some());
    assert!(v1_21_1["elements"][0].get("light_emission").is_none());
    assert!(v1_21_1["elements"][0].get("shade").is_some());
    assert!(
        v1_21_1["elements"][0]
            .get("shade_direction_override")
            .is_none()
    );
    assert!(v1_21_1["display"].get("on_shelf").is_none());
    assert!(v1_21_1["display"].get("gui").is_some());

    // 1.21.2: keeps `overrides` and keeps `light_emission`
    let mut v1_21_2 = parse_value(raw).unwrap();
    transform(
        AssetKind::Model,
        &mut v1_21_2,
        &TransformOptions {
            target_version: Some(McVersion::new(&[1, 21, 2])),
            clean_numbers: true,
            strip_unknown_fields: true,
        },
        &NoopRemapper,
    )
    .unwrap();
    assert!(v1_21_2.get("overrides").is_some());
    assert!(v1_21_2["elements"][0].get("light_emission").is_some());

    // 1.21.4: strips `overrides`, keeps `light_emission`
    let mut v1_21_4 = parse_value(raw).unwrap();
    transform(
        AssetKind::Model,
        &mut v1_21_4,
        &TransformOptions {
            target_version: Some(McVersion::new(&[1, 21, 4])),
            clean_numbers: true,
            strip_unknown_fields: true,
        },
        &NoopRemapper,
    )
    .unwrap();
    assert!(v1_21_4.get("overrides").is_none());
    assert!(v1_21_4["elements"][0].get("light_emission").is_some());

    // 1.21.6: strips `display.on_shelf`
    let mut v1_21_6 = parse_value(raw).unwrap();
    transform(
        AssetKind::Model,
        &mut v1_21_6,
        &TransformOptions {
            target_version: Some(McVersion::new(&[1, 21, 6])),
            clean_numbers: true,
            strip_unknown_fields: true,
        },
        &NoopRemapper,
    )
    .unwrap();
    assert!(v1_21_6["display"].get("on_shelf").is_none());

    // 1.21.9: keeps `display.on_shelf`
    let mut v1_21_9 = parse_value(raw).unwrap();
    transform(
        AssetKind::Model,
        &mut v1_21_9,
        &TransformOptions {
            target_version: Some(McVersion::new(&[1, 21, 9])),
            clean_numbers: true,
            strip_unknown_fields: true,
        },
        &NoopRemapper,
    )
    .unwrap();
    assert!(v1_21_9["display"].get("on_shelf").is_some());

    // 26.2: keeps `shade`, strips `shade_direction_override`, extracts & rewrites TextureMaterial.sprite
    let mut v26_2 = parse_value(raw).unwrap();
    let refs_26_2 = collect_ids(AssetKind::Model, &v26_2, Some(&McVersion::new(&[26, 2]))).unwrap();
    assert!(refs_26_2.iter().any(|r| {
        r.kind == AssetRefKind::Texture && r.id.to_string() == "custom:item/translucent_gem"
    }));
    transform(
        AssetKind::Model,
        &mut v26_2,
        &TransformOptions {
            target_version: Some(McVersion::new(&[26, 2])),
            clean_numbers: true,
            strip_unknown_fields: true,
        },
        &|r: &AssetRef| {
            if r.kind == AssetRefKind::Texture && r.id.namespace == "custom" {
                Some("_:gem".to_string())
            } else {
                None
            }
        },
    )
    .unwrap();
    assert!(v26_2["elements"][0].get("shade").is_some());
    assert!(
        v26_2["elements"][0]
            .get("shade_direction_override")
            .is_none()
    );
    assert_eq!(v26_2["textures"]["layer0"]["sprite"], json!("_:gem"));
    assert_eq!(
        v26_2["textures"]["layer0"]["force_translucent"],
        json!(true)
    );

    // 26.3: strips `shade`, keeps `shade_direction_override`
    let mut v26_3 = parse_value(raw).unwrap();
    transform(
        AssetKind::Model,
        &mut v26_3,
        &TransformOptions {
            target_version: Some(McVersion::new(&[26, 3])),
            clean_numbers: true,
            strip_unknown_fields: true,
        },
        &NoopRemapper,
    )
    .unwrap();
    assert!(v26_3["elements"][0].get("shade").is_none());
    assert_eq!(
        v26_3["elements"][0]["shade_direction_override"],
        json!("up")
    );
}

// ============================================================================
// 4. items (item_definition)
// ============================================================================

#[test]
fn item_definition_nested_dispatchers_components_and_version_fields() {
    let raw = r#"{
        "oversized_in_gui": true,
        "swap_animation_scale": 0.5,
        "model": {
            "type": "minecraft:composite",
            "models": [
                {
                    "type": "condition",
                    "property": "minecraft:component",
                    "predicate": "minecraft:custom_data",
                    "value": { "custom_tag": 42, "nested": { "flag": true, "list": [1, 2] } },
                    "on_true": {
                        "type": "select",
                        "property": "component",
                        "component": "minecraft:custom_name",
                        "cases": [
                            {
                                "when": { "text": "Excalibur", "color": "gold" },
                                "model": {
                                    "type": "minecraft:model",
                                    "model": "custom:item/excalibur",
                                    "transformation": [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1]
                                }
                            }
                        ],
                        "fallback": {
                            "type": "range_dispatch",
                            "property": "minecraft:custom_model_data",
                            "entries": [
                                {
                                    "threshold": 1.0,
                                    "model": { "type": "model", "model": "custom:item/tier1" }
                                }
                            ],
                            "fallback": { "type": "bundle/selected_item" }
                        }
                    },
                    "on_false": {
                        "type": "minecraft:special",
                        "base": "custom:item/special_base",
                        "model": {
                            "type": "minecraft:chest",
                            "texture": "custom:my_chest",
                            "openness": 0.25
                        }
                    }
                }
            ]
        }
    }"#;

    let value = parse_value(raw).unwrap();
    let refs = collect_ids(AssetKind::Item, &value, None).unwrap();

    let mut models: Vec<String> = refs
        .iter()
        .filter(|r| r.kind == AssetRefKind::Model)
        .map(|r| r.id.to_string())
        .collect();
    models.sort();
    assert_eq!(
        models,
        vec![
            "custom:item/excalibur",
            "custom:item/special_base",
            "custom:item/tier1",
        ]
    );

    let chest_tex = refs
        .iter()
        .find(|r| r.kind == AssetRefKind::Texture)
        .expect("should find special chest texture");
    assert_eq!(chest_tex.path_prefix.as_deref(), Some("entity/chest/"));
    assert_eq!(chest_tex.id.to_string(), "custom:entity/chest/my_chest");

    // Version gating on ItemDefinition & Model
    let mut v1_21_5 = value.clone();
    transform(
        AssetKind::Item,
        &mut v1_21_5,
        &TransformOptions {
            target_version: Some(McVersion::new(&[1, 21, 5])),
            clean_numbers: true,
            strip_unknown_fields: true,
        },
        &NoopRemapper,
    )
    .unwrap();
    assert!(v1_21_5.get("oversized_in_gui").is_none());
    assert!(v1_21_5.get("swap_animation_scale").is_none());
    // Component payload preserved untouched
    assert_eq!(
        v1_21_5["model"]["models"][0]["value"]["nested"]["flag"],
        json!(true)
    );
    assert!(
        v1_21_5["model"]["models"][0]["on_true"]["cases"][0]["model"]
            .get("transformation")
            .is_none()
    );

    let mut v1_21_6 = value.clone();
    transform(
        AssetKind::Item,
        &mut v1_21_6,
        &TransformOptions {
            target_version: Some(McVersion::new(&[1, 21, 6])),
            clean_numbers: true,
            strip_unknown_fields: true,
        },
        &NoopRemapper,
    )
    .unwrap();
    assert!(v1_21_6.get("oversized_in_gui").is_some());
    assert!(v1_21_6.get("swap_animation_scale").is_none());

    let mut v1_21_11 = value.clone();
    transform(
        AssetKind::Item,
        &mut v1_21_11,
        &TransformOptions {
            target_version: Some(McVersion::new(&[1, 21, 11])),
            clean_numbers: true,
            strip_unknown_fields: true,
        },
        &NoopRemapper,
    )
    .unwrap();
    assert!(v1_21_11.get("oversized_in_gui").is_some());
    assert!(v1_21_11.get("swap_animation_scale").is_some());
    assert!(
        v1_21_11["model"]["models"][0]["on_true"]["cases"][0]["model"]
            .get("transformation")
            .is_none()
    );

    let mut v26_1 = value;
    transform(
        AssetKind::Item,
        &mut v26_1,
        &TransformOptions {
            target_version: Some(McVersion::new(&[26, 1])),
            clean_numbers: true,
            strip_unknown_fields: true,
        },
        &NoopRemapper,
    )
    .unwrap();
    assert!(
        v26_1["model"]["models"][0]["on_true"]["cases"][0]["model"]
            .get("transformation")
            .is_some()
    );
}

#[test]
fn item_special_models_emit_prefixed_textures() {
    let cases = [
        (
            "bed",
            json!({ "type": "bed", "texture": "custom:red" }),
            "entity/bed/",
            "custom:entity/bed/red",
        ),
        (
            "chest",
            json!({ "type": "chest", "texture": "custom:christmas" }),
            "entity/chest/",
            "custom:entity/chest/christmas",
        ),
        (
            "shulker_box",
            json!({ "type": "shulker_box", "texture": "custom:purple" }),
            "entity/shulker/",
            "custom:entity/shulker/purple",
        ),
        (
            "standing_sign",
            json!({ "type": "standing_sign", "wood_type": "oak", "texture": "custom:oak_sign" }),
            "entity/signs/",
            "custom:entity/signs/oak_sign",
        ),
        (
            "hanging_sign",
            json!({ "type": "hanging_sign", "wood_type": "oak", "texture": "custom:oak_hanging" }),
            "entity/signs/hanging/",
            "custom:entity/signs/hanging/oak_hanging",
        ),
        (
            "head",
            json!({ "type": "head", "kind": "player", "texture": "custom:steve" }),
            "entity/",
            "custom:entity/steve",
        ),
    ];

    for (label, special_model, expected_prefix, expected_id) in cases {
        let doc = json!({
            "model": {
                "type": "special",
                "base": "minecraft:item/template_skull",
                "model": special_model
            }
        });
        let refs = collect_ids(AssetKind::Item, &doc, Some(&McVersion::new(&[1, 21, 6]))).unwrap();
        let tex = refs
            .iter()
            .find(|r| r.kind == AssetRefKind::Texture)
            .unwrap_or_else(|| panic!("expected texture ref for special model `{label}`"));
        assert_eq!(
            tex.path_prefix.as_deref(),
            Some(expected_prefix),
            "wrong path_prefix for `{label}`"
        );
        assert_eq!(
            tex.id.to_string(),
            expected_id,
            "wrong full id for `{label}`"
        );
    }
}

#[test]
fn item_definition_full_component_and_predicate_dispatchers() {
    // 1. `select` with `property: "minecraft:component"`, `component: "minecraft:equippable"`
    //    - Extracts & remaps `camera_overlay` texture ID
    //    - Version-strips `can_be_sheared` / `shearing_sound` in 1.21.5, preserves in 1.21.6+
    //    - Strips unknown custom field when `strip_unknown_fields: true`, preserves when `false`
    let equippable_raw = r#"{
        "model": {
            "type": "minecraft:select",
            "property": "minecraft:component",
            "component": "minecraft:equippable",
            "cases": [
                {
                    "when": {
                        "slot": "head",
                        "camera_overlay": "custom:misc/visor_overlay",
                        "can_be_sheared": true,
                        "shearing_sound": "minecraft:entity.sheep.shear",
                        "custom_mod_flag": "extra_value"
                    },
                    "model": { "type": "minecraft:model", "model": "custom:item/visor" }
                }
            ],
            "fallback": { "type": "minecraft:model", "model": "minecraft:item/carved_pumpkin" }
        }
    }"#;

    let equippable_val = parse_value(equippable_raw).unwrap();
    let eq_refs = collect_ids(AssetKind::Item, &equippable_val, None).unwrap();
    assert!(
        eq_refs.iter().any(|r| {
            r.kind == AssetRefKind::Texture && r.id.to_string() == "custom:misc/visor_overlay"
        }),
        "expected camera_overlay texture ref, got {eq_refs:?}"
    );
    assert!(
        eq_refs
            .iter()
            .any(|r| r.kind == AssetRefKind::Model && r.id.to_string() == "custom:item/visor"),
        "expected case model ref, got {eq_refs:?}"
    );

    let remapper = |r: &AssetRef| {
        if r.id.namespace != "custom" {
            return None;
        }
        match r.kind {
            AssetRefKind::Texture => Some(format!("_:t/{}", r.id.path)),
            AssetRefKind::Model => Some(format!("_:m/{}", r.id.path)),
            _ => None,
        }
    };

    // Target 1.21.5 + strip_unknown_fields: true
    let mut eq_1_21_5 = equippable_val.clone();
    transform(
        AssetKind::Item,
        &mut eq_1_21_5,
        &TransformOptions {
            target_version: Some(McVersion::new(&[1, 21, 5])),
            clean_numbers: true,
            strip_unknown_fields: true,
        },
        &remapper,
    )
    .unwrap();
    let when_1_21_5 = &eq_1_21_5["model"]["cases"][0]["when"];
    assert_eq!(
        when_1_21_5["camera_overlay"],
        json!("_:t/misc/visor_overlay")
    );
    assert!(when_1_21_5.get("can_be_sheared").is_none());
    assert!(when_1_21_5.get("shearing_sound").is_none());
    assert!(when_1_21_5.get("custom_mod_flag").is_none());
    assert_eq!(
        eq_1_21_5["model"]["cases"][0]["model"]["model"],
        json!("_:m/item/visor")
    );

    // Target 1.21.6 + strip_unknown_fields: true
    let mut eq_1_21_6 = equippable_val.clone();
    transform(
        AssetKind::Item,
        &mut eq_1_21_6,
        &TransformOptions {
            target_version: Some(McVersion::new(&[1, 21, 6])),
            clean_numbers: true,
            strip_unknown_fields: true,
        },
        &remapper,
    )
    .unwrap();
    let when_1_21_6 = &eq_1_21_6["model"]["cases"][0]["when"];
    assert_eq!(
        when_1_21_6["camera_overlay"],
        json!("_:t/misc/visor_overlay")
    );
    assert_eq!(when_1_21_6["can_be_sheared"], json!(true));
    assert_eq!(
        when_1_21_6["shearing_sound"],
        json!("minecraft:entity.sheep.shear")
    );
    assert!(when_1_21_6.get("custom_mod_flag").is_none());

    // Target 1.21.6 + strip_unknown_fields: false
    let mut eq_preserved = equippable_val;
    transform(
        AssetKind::Item,
        &mut eq_preserved,
        &TransformOptions {
            target_version: Some(McVersion::new(&[1, 21, 6])),
            clean_numbers: true,
            strip_unknown_fields: false,
        },
        &remapper,
    )
    .unwrap();
    assert_eq!(
        eq_preserved["model"]["cases"][0]["when"]["custom_mod_flag"],
        json!("extra_value")
    );

    // 2. `select` with `property: "minecraft:component"`, `component: "minecraft:custom_model_data"`
    //    Strips unknown custom field inside `when` (`CustomModelData`), keeps valid fields
    let cmd_raw = r#"{
        "model": {
            "type": "minecraft:select",
            "property": "minecraft:component",
            "component": "minecraft:custom_model_data",
            "cases": [
                {
                    "when": {
                        "floats": [1.0, 2.5],
                        "flags": [true, false],
                        "strings": ["tier_1"],
                        "colors": [16711680],
                        "unknown_extra_key": "strip_me"
                    },
                    "model": { "type": "minecraft:model", "model": "custom:item/cmd_sword" }
                }
            ],
            "fallback": { "type": "minecraft:model", "model": "minecraft:item/iron_sword" }
        }
    }"#;

    let mut cmd_val = parse_value(cmd_raw).unwrap();
    transform(
        AssetKind::Item,
        &mut cmd_val,
        &TransformOptions {
            target_version: Some(McVersion::new(&[1, 21, 5])),
            clean_numbers: true,
            strip_unknown_fields: true,
        },
        &NoopRemapper,
    )
    .unwrap();
    let cmd_when = &cmd_val["model"]["cases"][0]["when"];
    assert_eq!(cmd_when["floats"], json!([1, 2.5]));
    assert_eq!(cmd_when["flags"], json!([true, false]));
    assert_eq!(cmd_when["strings"], json!(["tier_1"]));
    assert_eq!(cmd_when["colors"], json!([16711680]));
    assert!(cmd_when.get("unknown_extra_key").is_none());

    // 3. `condition` with `property: "minecraft:component"`, `predicate: "minecraft:custom_data"`
    //    vs `predicate: "minecraft:damage"`:
    //    - `custom_data` preserves arbitrary custom NBT keys even when `strip_unknown_fields: true`
    //    - `damage` strips unknown custom keys when `strip_unknown_fields: true`
    let pred_raw = r#"{
        "model": {
            "type": "minecraft:condition",
            "property": "minecraft:component",
            "predicate": "minecraft:custom_data",
            "value": {
                "arbitrary_nbt_key": 123,
                "nested_custom": { "anything": "kept" }
            },
            "on_true": {
                "type": "minecraft:condition",
                "property": "minecraft:component",
                "predicate": "minecraft:damage",
                "value": {
                    "durability": { "min": 1, "max": 100 },
                    "damage": 5,
                    "bogus_predicate_key": "remove_me"
                },
                "on_true": { "type": "minecraft:model", "model": "custom:item/damaged" },
                "on_false": { "type": "minecraft:model", "model": "custom:item/pristine" }
            },
            "on_false": { "type": "minecraft:model", "model": "minecraft:item/stick" }
        }
    }"#;

    let mut pred_val = parse_value(pred_raw).unwrap();
    transform(
        AssetKind::Item,
        &mut pred_val,
        &TransformOptions {
            target_version: Some(McVersion::new(&[1, 21, 5])),
            clean_numbers: true,
            strip_unknown_fields: true,
        },
        &NoopRemapper,
    )
    .unwrap();
    assert_eq!(pred_val["model"]["value"]["arbitrary_nbt_key"], json!(123));
    assert_eq!(
        pred_val["model"]["value"]["nested_custom"]["anything"],
        json!("kept")
    );
    let dmg_val = &pred_val["model"]["on_true"]["value"];
    assert_eq!(dmg_val["durability"], json!({ "min": 1, "max": 100 }));
    assert_eq!(dmg_val["damage"], json!(5));
    assert!(dmg_val.get("bogus_predicate_key").is_none());

    // 4. `select` with `property: "minecraft:component"`, `component: "minecraft:item_model"`:
    //    - With `target_version: None` or `Some(1.21.5)`: `select` `component` property is active
    //      (`since = 1.21.5`) and `item_model` resolves to `AssetRefKind::Other("item_definition")`
    //    - With `target_version: Some(1.21.4)`: `select` `component` property (`since = 1.21.5`) is excluded
    let item_model_raw = r#"{
        "model": {
            "type": "minecraft:select",
            "property": "minecraft:component",
            "component": "minecraft:item_model",
            "cases": [
                {
                    "when": "custom:ruby_blade",
                    "model": { "type": "minecraft:model", "model": "custom:item/ruby_blade_display" }
                }
            ],
            "fallback": { "type": "minecraft:model", "model": "minecraft:item/diamond_sword" }
        }
    }"#;
    let item_model_val = parse_value(item_model_raw).unwrap();

    for target in [None, Some(McVersion::new(&[1, 21, 5]))] {
        let refs = collect_ids(AssetKind::Item, &item_model_val, target.as_ref()).unwrap();
        let modern_ref = refs
            .iter()
            .find(|r| r.raw == "custom:ruby_blade")
            .expect("expected item_model ref when unversioned or 1.21.5+");
        assert_eq!(
            modern_ref.kind,
            AssetRefKind::Other("item_definition".to_string())
        );
        assert_eq!(modern_ref.id.to_string(), "custom:ruby_blade");
    }

    let refs_1_21_4 = collect_ids(
        AssetKind::Item,
        &item_model_val,
        Some(&McVersion::new(&[1, 21, 4])),
    )
    .unwrap();
    assert!(
        !refs_1_21_4.iter().any(|r| r.raw == "custom:ruby_blade"),
        "select `component` property is since 1.21.5, so 1.21.4 should not walk `when` as a component"
    );
}

// ============================================================================
// 5. blockstates
// ============================================================================

#[test]
fn blockstates_variants_multipart_and_z_rotation_version_gate() {
    let variants_raw = r#"{
        "variants": {
            "facing=north": { "model": "custom:block/lamp", "y": 90, "z": 180 },
            "facing=south": [
                { "model": "custom:block/lamp_a", "weight": 3, "z": 90 },
                { "model": "minecraft:block/stone", "weight": 1 }
            ]
        }
    }"#;

    let multipart_raw = r#"{
        "multipart": [
            {
                "apply": { "model": "custom:block/post", "z": 270 }
            },
            {
                "when": { "OR": [{ "north": "true" }, { "AND": [{ "east": "true" }, { "west": "false" }] }] },
                "apply": [
                    { "model": "custom:block/side_a", "y": 90 },
                    { "model": "custom:block/side_b", "x": 180, "z": 90 }
                ]
            }
        ]
    }"#;

    // Collect IDs from both variants and multipart
    let variants_val = parse_value(variants_raw).unwrap();
    let variant_models: Vec<String> = collect_ids(AssetKind::Blockstate, &variants_val, None)
        .unwrap()
        .into_iter()
        .filter(|r| r.kind == AssetRefKind::Model)
        .map(|r| r.id.to_string())
        .collect();
    assert_eq!(
        variant_models,
        vec!["custom:block/lamp", "custom:block/lamp_a", "block/stone"]
    );

    let multipart_val = parse_value(multipart_raw).unwrap();
    let multipart_models: Vec<String> = collect_ids(AssetKind::Blockstate, &multipart_val, None)
        .unwrap()
        .into_iter()
        .filter(|r| r.kind == AssetRefKind::Model)
        .map(|r| r.id.to_string())
        .collect();
    assert_eq!(
        multipart_models,
        vec![
            "custom:block/post",
            "custom:block/side_a",
            "custom:block/side_b"
        ]
    );

    // `z` rotation stripped before 1.21.11
    let mut v1_21_9 = variants_val.clone();
    transform(
        AssetKind::Blockstate,
        &mut v1_21_9,
        &TransformOptions {
            target_version: Some(McVersion::new(&[1, 21, 9])),
            clean_numbers: true,
            strip_unknown_fields: true,
        },
        &NoopRemapper,
    )
    .unwrap();
    assert!(v1_21_9["variants"]["facing=north"].get("z").is_none());
    assert_eq!(v1_21_9["variants"]["facing=north"]["y"], json!(90));
    assert!(v1_21_9["variants"]["facing=south"][0].get("z").is_none());

    // `z` rotation preserved in 1.21.11+
    let mut v1_21_11 = variants_val;
    transform(
        AssetKind::Blockstate,
        &mut v1_21_11,
        &TransformOptions {
            target_version: Some(McVersion::new(&[1, 21, 11])),
            clean_numbers: true,
            strip_unknown_fields: true,
        },
        &NoopRemapper,
    )
    .unwrap();
    assert_eq!(v1_21_11["variants"]["facing=north"]["z"], json!(180));
    assert_eq!(v1_21_11["variants"]["facing=south"][0]["z"], json!(90));

    // Also check multipart `z` stripping in 1.21.9 vs 1.21.11
    let mut mp_old = multipart_val.clone();
    transform(
        AssetKind::Blockstate,
        &mut mp_old,
        &TransformOptions {
            target_version: Some(McVersion::new(&[1, 21, 9])),
            clean_numbers: true,
            strip_unknown_fields: true,
        },
        &NoopRemapper,
    )
    .unwrap();
    assert!(mp_old["multipart"][0]["apply"].get("z").is_none());
    assert!(mp_old["multipart"][1]["apply"][1].get("z").is_none());

    let mut mp_new = multipart_val;
    transform(
        AssetKind::Blockstate,
        &mut mp_new,
        &TransformOptions {
            target_version: Some(McVersion::new(&[1, 21, 11])),
            clean_numbers: true,
            strip_unknown_fields: true,
        },
        &NoopRemapper,
    )
    .unwrap();
    assert_eq!(mp_new["multipart"][0]["apply"]["z"], json!(270));
    assert_eq!(mp_new["multipart"][1]["apply"][1]["z"], json!(90));
}

// ============================================================================
// 6. atlases
// ============================================================================

#[test]
fn atlas_all_sources_queries_unknown_preservation_and_rebuild() {
    let raw = r#"{
        "custom_top_level": "keep_me",
        "sources": [
            {
                "type": "minecraft:single",
                "resource": "custom:item/sword_tex",
                "sprite": "custom:item/sword_sprite",
                "mod_hint": true
            },
            {
                "type": "directory",
                "source": "block",
                "prefix": "block/"
            },
            {
                "type": "minecraft:unstitch",
                "resource": "custom:gui/sheet",
                "divisor_x": 16.0,
                "divisor_y": 16.0,
                "regions": [
                    { "sprite": "custom:gui/icon_a", "x": 0.0, "y": 0.0, "width": 8.0, "height": 8.0 }
                ]
            },
            {
                "type": "paletted_permutations",
                "textures": ["custom:trims/armor"],
                "palette_key": "minecraft:trims/color_palettes/trim_palette",
                "permutations": {
                    "gold": "minecraft:trims/color_palettes/gold",
                    "ruby": "custom:trims/color_palettes/ruby"
                },
                "separator": "_"
            },
            {
                "type": "minecraft:filter",
                "pattern": { "namespace": "custom", "path": "^block/hidden_.*" }
            },
            {
                "type": "modded:future_source",
                "some_param": [1, 2, 3]
            }
        ]
    }"#;

    let atlas = Atlas::from_json(raw).unwrap();
    assert_eq!(atlas.sources.len(), 6);
    assert_eq!(atlas.extra.get("custom_top_level"), Some(&json!("keep_me")));

    // Verify unknown source preserved
    assert!(
        matches!(&atlas.sources[5], SpriteSource::Unknown(v) if v["type"] == "modded:future_source")
    );

    // Verify extra field on Single preserved
    match &atlas.sources[0] {
        SpriteSource::Single { extra, .. } => {
            assert_eq!(extra.get("mod_hint"), Some(&json!(true)));
        }
        other => panic!("expected Single, got {other:?}"),
    }

    // `get_identifier`: single & directory & filter
    assert_eq!(
        atlas.get_identifier(&Identifier::parse("custom:item/sword_sprite")),
        Some(Identifier::parse("custom:item/sword_tex"))
    );
    assert_eq!(
        atlas.get_identifier(&Identifier::parse("custom:block/oak")),
        Some(Identifier::parse("custom:block/oak"))
    );
    assert_eq!(
        atlas.get_identifier(&Identifier::parse("custom:block/hidden_ore")),
        None
    );

    // `get_sprites` vs `get_direct_sprites`
    let unstitch_tex = Identifier::parse("custom:gui/sheet");
    assert_eq!(
        atlas.get_sprites(&unstitch_tex),
        vec![Identifier::parse("custom:gui/icon_a")]
    );
    assert!(atlas.get_direct_sprites(&unstitch_tex).is_empty());

    let trim_tex = Identifier::parse("custom:trims/armor");
    let trim_sprites = atlas.get_sprites(&trim_tex);
    assert_eq!(
        trim_sprites,
        vec![
            Identifier::parse("custom:trims/armor_gold"),
            Identifier::parse("custom:trims/armor_ruby"),
        ]
    );
    assert!(atlas.get_direct_sprites(&trim_tex).is_empty());

    // `has_declared_sprite`
    assert!(atlas.has_declared_sprite(&Identifier::parse("custom:item/sword_sprite")));
    assert!(atlas.has_declared_sprite(&Identifier::parse("custom:gui/icon_a")));
    assert!(atlas.has_declared_sprite(&Identifier::parse("custom:trims/armor_ruby")));
    assert!(!atlas.has_declared_sprite(&Identifier::parse("custom:block/oak")));

    // Simulate atlas rebuilding (as PackOBF's `rebuild_atlases` does)
    let mut rebuilt = Atlas {
        sources: vec![
            SpriteSource::single(Identifier::parse("_:a"), Some(Identifier::parse("_:s"))),
            SpriteSource::directory("block", "block/"),
            SpriteSource::unstitch(
                Identifier::parse("_:sheet"),
                Some(16.0),
                Some(16.0),
                vec![UnstitchRegion::new(
                    Identifier::parse("_:icon"),
                    0.0,
                    0.0,
                    8.0,
                    8.0,
                )],
            ),
            SpriteSource::paletted_permutations(
                vec![Identifier::parse("_:base")],
                Identifier::parse("trims/color_palettes/trim_palette"),
                BTreeMap::from([("gold".to_string(), Identifier::parse("_:gold"))]),
                None,
            ),
            SpriteSource::filter(FilterPattern::new(
                Some("custom".to_string()),
                Some("^tmp/.*".to_string()),
            )),
            atlas.sources[5].clone(),
        ],
        extra: atlas.extra.clone(),
    };

    let compact = rebuilt.to_compact_json().unwrap();
    let reparsed = Atlas::from_json(&compact).unwrap();
    assert_eq!(reparsed, rebuilt);
    assert!(compact.contains("\"custom_top_level\":\"keep_me\""));
    assert!(compact.contains("\"type\":\"modded:future_source\""));
    // Numbers cleaned (16.0 -> 16)
    assert!(compact.contains("\"divisor_x\":16"));

    // Keep mutable binding used cleanly
    rebuilt.sources.clear();
    assert!(rebuilt.sources.is_empty());
}

#[test]
fn atlas_strip_unknown_fields_and_compact_json_options() {
    let raw = r#"{
        "custom_top": "remove_when_stripping",
        "sources": [
            {
                "type": "single",
                "resource": "custom:item/sword",
                "source_extra": 123
            },
            {
                "type": "unstitch",
                "resource": "custom:gui/sheet",
                "divisor_x": 16.0,
                "divisor_y": 16.0,
                "unstitch_extra": true,
                "regions": [
                    {
                        "sprite": "custom:gui/icon",
                        "x": 0.0,
                        "y": 0.0,
                        "width": 8.0,
                        "height": 8.0,
                        "region_extra": "drop_me"
                    }
                ]
            },
            {
                "type": "filter",
                "pattern": { "namespace": "custom", "pattern_extra": "drop_me" },
                "filter_extra": "drop_me"
            },
            {
                "type": "modded:custom_source",
                "payload": [1, 2, 3]
            }
        ]
    }"#;

    let atlas = Atlas::from_json(raw).unwrap();

    // `to_compact_json()` and `to_compact_json_with_options(false)` preserve all extras & Unknown
    let preserved_a = atlas.to_compact_json().unwrap();
    let preserved_b = atlas.to_compact_json_with_options(false).unwrap();
    assert_eq!(preserved_a, preserved_b);
    assert!(preserved_a.contains("custom_top"));
    assert!(preserved_a.contains("source_extra"));
    assert!(preserved_a.contains("unstitch_extra"));
    assert!(preserved_a.contains("region_extra"));
    assert!(preserved_a.contains("pattern_extra"));
    assert!(preserved_a.contains("filter_extra"));
    assert!(preserved_a.contains("modded:custom_source"));

    // `to_compact_json_with_options(true)` strips all extra maps and `SpriteSource::Unknown`
    let stripped_json = atlas.to_compact_json_with_options(true).unwrap();
    assert!(!stripped_json.contains("custom_top"));
    assert!(!stripped_json.contains("source_extra"));
    assert!(!stripped_json.contains("unstitch_extra"));
    assert!(!stripped_json.contains("region_extra"));
    assert!(!stripped_json.contains("pattern_extra"));
    assert!(!stripped_json.contains("filter_extra"));
    assert!(!stripped_json.contains("modded:custom_source"));
    assert!(stripped_json.contains("custom:item/sword"));
    assert!(stripped_json.contains("custom:gui/icon"));

    // In-place `strip_unknown_fields()` produces the same result
    let mut atlas_mut = atlas;
    atlas_mut.strip_unknown_fields();
    assert!(atlas_mut.extra.is_empty());
    assert_eq!(atlas_mut.sources.len(), 3);
    assert_eq!(atlas_mut.to_compact_json().unwrap(), stripped_json);
}

// ============================================================================
// 7. equipment
// ============================================================================

#[test]
fn equipment_layers_prefixed_textures_and_version_gates() {
    let raw = r#"{
        "layers": {
            "humanoid": [
                { "texture": "custom:ruby", "dyeable": { "color_when_undyed": -6265536 } }
            ],
            "humanoid_leggings": [
                { "texture": "custom:ruby" }
            ],
            "wings": [
                { "texture": "custom:ruby_elytra", "use_player_texture": false }
            ],
            "happy_ghast_body": [
                { "texture": "custom:harness" }
            ],
            "humanoid_baby": [
                { "texture": "custom:ruby_baby" }
            ]
        },
        "trim_overrides": [
            {
                "material": "minecraft:gold",
                "layers": {
                    "humanoid": [
                        { "texture": "custom:gold_override" }
                    ]
                }
            }
        ]
    }"#;

    let value = parse_value(raw).unwrap();
    let refs = collect_ids(AssetKind::Equipment, &value, None).unwrap();

    let tex_refs: Vec<(Option<&str>, String)> = refs
        .iter()
        .filter(|r| r.kind == AssetRefKind::Texture)
        .map(|r| (r.path_prefix.as_deref(), r.id.to_string()))
        .collect();

    assert!(tex_refs.contains(&(
        Some("entity/equipment/humanoid/"),
        "custom:entity/equipment/humanoid/ruby".to_string()
    )));
    assert!(tex_refs.contains(&(
        Some("entity/equipment/humanoid_leggings/"),
        "custom:entity/equipment/humanoid_leggings/ruby".to_string()
    )));
    assert!(tex_refs.contains(&(
        Some("entity/equipment/wings/"),
        "custom:entity/equipment/wings/ruby_elytra".to_string()
    )));
    assert!(tex_refs.contains(&(
        Some("entity/equipment/happy_ghast_body/"),
        "custom:entity/equipment/happy_ghast_body/harness".to_string()
    )));
    assert!(tex_refs.contains(&(
        Some("entity/equipment/humanoid_baby/"),
        "custom:entity/equipment/humanoid_baby/ruby_baby".to_string()
    )));

    // 1.21.5: strips `happy_ghast_body`, `humanoid_baby`, and `trim_overrides`
    let mut v1_21_5 = value.clone();
    transform(
        AssetKind::Equipment,
        &mut v1_21_5,
        &TransformOptions {
            target_version: Some(McVersion::new(&[1, 21, 5])),
            clean_numbers: true,
            strip_unknown_fields: true,
        },
        &NoopRemapper,
    )
    .unwrap();
    assert!(v1_21_5["layers"].get("humanoid").is_some());
    assert!(v1_21_5["layers"].get("happy_ghast_body").is_none());
    assert!(v1_21_5["layers"].get("humanoid_baby").is_none());
    assert!(v1_21_5.get("trim_overrides").is_none());

    // 1.21.6: keeps `happy_ghast_body`, strips `humanoid_baby` and `trim_overrides`
    let mut v1_21_6 = value.clone();
    transform(
        AssetKind::Equipment,
        &mut v1_21_6,
        &TransformOptions {
            target_version: Some(McVersion::new(&[1, 21, 6])),
            clean_numbers: true,
            strip_unknown_fields: true,
        },
        &NoopRemapper,
    )
    .unwrap();
    assert!(v1_21_6["layers"].get("happy_ghast_body").is_some());
    assert!(v1_21_6["layers"].get("humanoid_baby").is_none());
    assert!(v1_21_6.get("trim_overrides").is_none());

    // 26.2: keeps `humanoid_baby`, strips `trim_overrides`
    let mut v26_2 = value.clone();
    transform(
        AssetKind::Equipment,
        &mut v26_2,
        &TransformOptions {
            target_version: Some(McVersion::new(&[26, 2])),
            clean_numbers: true,
            strip_unknown_fields: true,
        },
        &NoopRemapper,
    )
    .unwrap();
    assert!(v26_2["layers"].get("humanoid_baby").is_some());
    assert!(v26_2.get("trim_overrides").is_none());

    // 26.3: keeps `trim_overrides`
    let mut v26_3 = value;
    transform(
        AssetKind::Equipment,
        &mut v26_3,
        &TransformOptions {
            target_version: Some(McVersion::new(&[26, 3])),
            clean_numbers: true,
            strip_unknown_fields: true,
        },
        &NoopRemapper,
    )
    .unwrap();
    assert!(v26_3.get("trim_overrides").is_some());
}

// ============================================================================
// 8. Full obfuscation/remapping end-to-end test
// ============================================================================

#[test]
fn end_to_end_obfuscation_remaps_custom_namespace_and_preserves_vanilla() {
    let remapper = |r: &AssetRef| -> Option<String> {
        if r.id.namespace != "custom" {
            return None;
        }
        match r.kind {
            AssetRefKind::Model => Some(format!("_:m/{}", r.id.path)),
            AssetRefKind::Texture => {
                // Respect implicit path prefix if any (e.g. special chest textures)
                let short = match &r.path_prefix {
                    Some(prefix) => r.id.path.strip_prefix(prefix).unwrap_or(&r.id.path),
                    None => &r.id.path,
                };
                Some(format!("_:t/{short}"))
            }
            AssetRefKind::FontTexture => Some(format!("_:f/{}.png", r.id.path)),
            AssetRefKind::Sound => Some(format!("_:s/{}", r.id.path)),
            AssetRefKind::Font => Some(format!("_:fn/{}", r.id.path)),
            AssetRefKind::SoundEvent | AssetRefKind::Shader | AssetRefKind::Other(_) => None,
        }
    };

    let opts = TransformOptions {
        target_version: Some(McVersion::new(&[1, 21, 6])),
        clean_numbers: true,
        strip_unknown_fields: true,
    };

    // Model
    let mut model = parse_value(
        r##"{
            "parent": "minecraft:item/generated",
            "textures": {
                "layer0": "custom:item/wand",
                "layer1": "minecraft:item/stick",
                "particle": "#layer0"
            }
        }"##,
    )
    .unwrap();
    let model_out = transform_to_string(AssetKind::Model, &mut model, &opts, &remapper).unwrap();
    assert!(!model_out.contains('\n'));
    let model_parsed: Value = serde_json::from_str(&model_out).unwrap();
    assert_eq!(model_parsed["parent"], json!("minecraft:item/generated"));
    assert_eq!(model_parsed["textures"]["layer0"], json!("_:t/item/wand"));
    assert_eq!(
        model_parsed["textures"]["layer1"],
        json!("minecraft:item/stick")
    );
    assert_eq!(model_parsed["textures"]["particle"], json!("#layer0"));

    // Blockstate
    let mut blockstate = parse_value(
        r#"{
            "variants": {
                "": [
                    { "model": "custom:block/altar" },
                    { "model": "minecraft:block/stone" }
                ]
            }
        }"#,
    )
    .unwrap();
    let bs_out =
        transform_to_string(AssetKind::Blockstate, &mut blockstate, &opts, &remapper).unwrap();
    let bs_parsed: Value = serde_json::from_str(&bs_out).unwrap();
    assert_eq!(
        bs_parsed["variants"][""][0]["model"],
        json!("_:m/block/altar")
    );
    assert_eq!(
        bs_parsed["variants"][""][1]["model"],
        json!("minecraft:block/stone")
    );

    // Item definition
    let mut item = parse_value(
        r#"{
            "model": {
                "type": "composite",
                "models": [
                    { "type": "model", "model": "custom:item/wand" },
                    { "type": "model", "model": "minecraft:item/stick" }
                ]
            }
        }"#,
    )
    .unwrap();
    let item_out = transform_to_string(AssetKind::Item, &mut item, &opts, &remapper).unwrap();
    let item_parsed: Value = serde_json::from_str(&item_out).unwrap();
    assert_eq!(
        item_parsed["model"]["models"][0]["model"],
        json!("_:m/item/wand")
    );
    assert_eq!(
        item_parsed["model"]["models"][1]["model"],
        json!("minecraft:item/stick")
    );

    // Font
    let mut font = parse_value(
        r#"{
            "providers": [
                { "type": "bitmap", "file": "custom:font/icons.png", "ascent": 7, "chars": ["A"] },
                { "type": "bitmap", "file": "minecraft:font/ascii.png", "ascent": 7, "chars": ["B"] },
                { "type": "reference", "id": "custom:subfont" },
                { "type": "reference", "id": "minecraft:default" }
            ]
        }"#,
    )
    .unwrap();
    let font_out = transform_to_string(AssetKind::Font, &mut font, &opts, &remapper).unwrap();
    let font_parsed: Value = serde_json::from_str(&font_out).unwrap();
    assert_eq!(
        font_parsed["providers"][0]["file"],
        json!("_:f/font/icons.png")
    );
    assert_eq!(
        font_parsed["providers"][1]["file"],
        json!("minecraft:font/ascii.png")
    );
    assert_eq!(font_parsed["providers"][2]["id"], json!("_:fn/subfont"));
    assert_eq!(
        font_parsed["providers"][3]["id"],
        json!("minecraft:default")
    );

    // Sounds
    let mut sounds = parse_value(
        r#"{
            "wand.cast": {
                "sounds": [
                    "custom:magic/cast",
                    "minecraft:entity/enderman/teleport",
                    { "name": "custom:magic/sparkle" },
                    { "name": "custom:wand.echo", "type": "event" }
                ]
            }
        }"#,
    )
    .unwrap();
    let sounds_out = transform_to_string(AssetKind::Sounds, &mut sounds, &opts, &remapper).unwrap();
    let sounds_parsed: Value = serde_json::from_str(&sounds_out).unwrap();
    assert_eq!(
        sounds_parsed["wand.cast"]["sounds"][0],
        json!("_:s/magic/cast")
    );
    assert_eq!(
        sounds_parsed["wand.cast"]["sounds"][1],
        json!("minecraft:entity/enderman/teleport")
    );
    assert_eq!(
        sounds_parsed["wand.cast"]["sounds"][2]["name"],
        json!("_:s/magic/sparkle")
    );
    assert_eq!(
        sounds_parsed["wand.cast"]["sounds"][3]["name"],
        json!("custom:wand.echo")
    );
}

// ============================================================================
// 9. pack.mcmeta
// ============================================================================

#[test]
fn pack_mcmeta_always_preserves_custom_extra_fields() {
    let raw = r#"{
        "pack": {
            "description": "Custom Pack",
            "pack_format": 46,
            "supported_formats": [34, 46],
            "custom_pack_flag": true
        },
        "overlays": {
            "custom_overlays_meta": "keep",
            "entries": [
                {
                    "directory": "overlay_v1",
                    "formats": [42, 46],
                    "custom_entry_meta": 99
                }
            ]
        },
        "language": {
            "en_pirate": { "name": "Pirate Speak", "region": "Seven Seas" }
        },
        "custom_root_section": { "author": "PackOBF", "version": "1.0.0" }
    }"#;

    let meta = PackMcmeta::from_json(raw).unwrap();
    assert_eq!(
        meta.extra["custom_root_section"]["author"],
        json!("PackOBF")
    );
    assert_eq!(
        meta.pack.as_ref().unwrap().extra["custom_pack_flag"],
        json!(true)
    );
    assert_eq!(
        meta.overlays.as_ref().unwrap().extra["custom_overlays_meta"],
        json!("keep")
    );
    assert_eq!(
        meta.overlays.as_ref().unwrap().entries.as_ref().unwrap()[0].extra["custom_entry_meta"],
        json!(99)
    );

    let compact = meta.to_compact_json().unwrap();
    let reparsed = PackMcmeta::from_json(&compact).unwrap();
    assert_eq!(reparsed, meta);
    assert!(compact.contains("\"custom_root_section\""));
    assert!(compact.contains("\"custom_pack_flag\":true"));
    assert!(compact.contains("\"custom_overlays_meta\":\"keep\""));
    assert!(compact.contains("\"custom_entry_meta\":99"));
    assert!(compact.contains("\"en_pirate\""));
}

#[test]
fn version_26_4_and_26_4_1_component_version_gate() {
    let raw = r#"{
        "model": {
            "type": "minecraft:select",
            "property": "minecraft:component",
            "component": "minecraft:tooltip_display",
            "cases": [
                {
                    "when": {
                        "hide_tooltip": false,
                        "split_lines": true
                    },
                    "model": {
                        "type": "minecraft:model",
                        "model": "custom:item/split_tooltip"
                    }
                }
            ],
            "fallback": {
                "type": "minecraft:model",
                "model": "custom:item/default_tooltip"
            }
        }
    }"#;

    // 26.3: `TooltipDisplay.split_lines` is `#[since="26.4"]`, so it is stripped.
    let mut v26_3 = parse_value(raw).unwrap();
    transform(
        AssetKind::Item,
        &mut v26_3,
        &TransformOptions {
            target_version: Some(McVersion::new(&[26, 3])),
            clean_numbers: true,
            strip_unknown_fields: true,
        },
        &NoopRemapper,
    )
    .unwrap();
    assert_eq!(
        v26_3["model"]["cases"][0]["when"].get("hide_tooltip"),
        Some(&json!(false))
    );
    assert!(
        v26_3["model"]["cases"][0]["when"]
            .get("split_lines")
            .is_none(),
        "26.3 should strip TooltipDisplay.split_lines"
    );

    // 26.4 and 26.4.1: `TooltipDisplay.split_lines` is preserved.
    for ver in [McVersion::new(&[26, 4]), McVersion::new(&[26, 4, 1])] {
        let mut doc = parse_value(raw).unwrap();
        transform(
            AssetKind::Item,
            &mut doc,
            &TransformOptions {
                target_version: Some(ver.clone()),
                clean_numbers: true,
                strip_unknown_fields: true,
            },
            &NoopRemapper,
        )
        .unwrap();
        assert_eq!(
            doc["model"]["cases"][0]["when"].get("split_lines"),
            Some(&json!(true)),
            "{ver} should preserve TooltipDisplay.split_lines"
        );
    }
}
