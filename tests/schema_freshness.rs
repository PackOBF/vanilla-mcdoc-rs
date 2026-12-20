#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use vanilla_mcdoc_rs::schema::ast::{McdocTypeKind, StructField, StructKey};
use vanilla_mcdoc_rs::{AssetKind, Schema};

#[test]
fn embedded_schema_loads_and_has_expected_size() {
    let schema = Schema::embedded().expect("embedded schema should load cleanly");
    assert!(
        schema.symbol_count() > 700,
        "expected > 700 symbols in full uncut embedded schema, got {}",
        schema.symbol_count()
    );
    assert!(
        schema.dispatcher_count() >= 40,
        "expected >= 40 dispatchers in full uncut embedded schema, got {}",
        schema.dispatcher_count()
    );
    assert!(
        !schema.git_ref().is_empty(),
        "embedded schema should record an upstream git_ref"
    );

    for dispatcher in [
        "minecraft:data_component",
        "minecraft:data_component_predicate",
        "mcdoc:custom_data",
        "mcdoc:block_state_keys",
    ] {
        assert!(
            schema.get_dispatcher(dispatcher).is_some(),
            "expected full uncut dispatcher `{dispatcher}` in embedded schema"
        );
    }
}

#[test]
fn every_asset_kind_root_symbol_exists_in_embedded_schema() {
    let schema = Schema::embedded().unwrap();
    let all_kinds = [
        AssetKind::Model,
        AssetKind::Blockstate,
        AssetKind::Item,
        AssetKind::Font,
        AssetKind::Sounds,
        AssetKind::Equipment,
        AssetKind::Atlas,
        AssetKind::Particle,
        AssetKind::TextureMeta,
        AssetKind::WaypointStyle,
        AssetKind::PostEffect,
        AssetKind::ShaderProgram,
    ];

    for kind in all_kinds {
        let root = kind.root_symbol();
        assert!(
            schema.get_symbol(root).is_some(),
            "missing root symbol `{root}` for AssetKind::{kind:?}"
        );
    }
}

#[test]
fn asset_kind_from_pack_path_handles_normal_overlays_windows_and_non_assets() {
    // Standard paths
    assert_eq!(
        AssetKind::from_pack_path("assets/minecraft/models/item/diamond_sword.json"),
        Some(AssetKind::Model)
    );
    assert_eq!(
        AssetKind::from_pack_path("assets/custom/blockstates/ruby_ore.json"),
        Some(AssetKind::Blockstate)
    );
    assert_eq!(
        AssetKind::from_pack_path("assets/minecraft/items/stick.json"),
        Some(AssetKind::Item)
    );
    assert_eq!(
        AssetKind::from_pack_path("assets/minecraft/font/default.json"),
        Some(AssetKind::Font)
    );
    assert_eq!(
        AssetKind::from_pack_path("assets/minecraft/sounds.json"),
        Some(AssetKind::Sounds)
    );
    assert_eq!(
        AssetKind::from_pack_path("assets/custom/equipment/ruby_armor.json"),
        Some(AssetKind::Equipment)
    );
    assert_eq!(
        AssetKind::from_pack_path("assets/minecraft/models/equipment/iron.json"),
        Some(AssetKind::Equipment)
    );
    assert_eq!(
        AssetKind::from_pack_path("assets/minecraft/atlases/blocks.json"),
        Some(AssetKind::Atlas)
    );
    assert_eq!(
        AssetKind::from_pack_path("assets/minecraft/particles/flame.json"),
        Some(AssetKind::Particle)
    );
    assert_eq!(
        AssetKind::from_pack_path("assets/minecraft/textures/block/water_still.png.mcmeta"),
        Some(AssetKind::TextureMeta)
    );
    assert_eq!(
        AssetKind::from_pack_path("assets/minecraft/waypoint_style/default.json"),
        Some(AssetKind::WaypointStyle)
    );
    assert_eq!(
        AssetKind::from_pack_path("assets/minecraft/post_effect/blur.json"),
        Some(AssetKind::PostEffect)
    );
    assert_eq!(
        AssetKind::from_pack_path("assets/minecraft/shaders/core/position.json"),
        Some(AssetKind::ShaderProgram)
    );

    // Overlay paths
    assert_eq!(
        AssetKind::from_pack_path("overlay_1/assets/minecraft/models/item/stick.json"),
        Some(AssetKind::Model)
    );
    assert_eq!(
        AssetKind::from_pack_path("overlays/v1_21_6/assets/custom/sounds.json"),
        Some(AssetKind::Sounds)
    );
    assert_eq!(
        AssetKind::from_pack_path("overlay_26_1/assets/custom/textures/item/anim.png.mcmeta"),
        Some(AssetKind::TextureMeta)
    );

    // Windows backslashes
    assert_eq!(
        AssetKind::from_pack_path(r"assets\minecraft\models\block\stone.json"),
        Some(AssetKind::Model)
    );
    assert_eq!(
        AssetKind::from_pack_path(r"overlay_1\assets\custom\sounds.json"),
        Some(AssetKind::Sounds)
    );
    assert_eq!(
        AssetKind::from_pack_path(r"assets\minecraft\textures\block\lava.png.mcmeta"),
        Some(AssetKind::TextureMeta)
    );

    // Non-asset paths should return None
    assert_eq!(AssetKind::from_pack_path("pack.mcmeta"), None);
    assert_eq!(AssetKind::from_pack_path("pack.png"), None);
    assert_eq!(
        AssetKind::from_pack_path("assets/minecraft/lang/en_us.json"),
        None
    );
    assert_eq!(
        AssetKind::from_pack_path("assets/minecraft/textures/block/stone.png"),
        None
    );
    assert_eq!(
        AssetKind::from_pack_path("assets/minecraft/models/item/stick.png.mcmeta"),
        None
    );
    assert_eq!(
        AssetKind::from_pack_path("assets/minecraft/sounds/mob/zombie/say1.ogg"),
        None
    );
    assert_eq!(
        AssetKind::from_pack_path("data/minecraft/recipes/stick.json"),
        None
    );
}

#[test]
fn declarative_overrides_are_active() {
    let schema = Schema::embedded().unwrap();

    // 1. `minecraft:sound_type` defaults omitted `"type"` to `"file"`
    assert_eq!(
        schema.default_dispatcher_tag("minecraft:sound_type"),
        Some("file")
    );

    // 2. `BitmapProvider.file` has `with_png_extension == true`
    let bitmap = schema
        .get_symbol("::java::assets::font::BitmapProvider")
        .expect("BitmapProvider symbol should exist");
    let McdocTypeKind::Struct { fields } = &bitmap.kind else {
        panic!("BitmapProvider should be a struct");
    };
    let file_field = fields
        .iter()
        .find_map(|f| match f {
            StructField::Pair {
                key: StructKey::Static(name),
                ty,
                ..
            } if name == "file" => Some(ty),
            _ => None,
        })
        .expect("BitmapProvider should have a `file` field");
    let id_attr = file_field
        .attrs
        .id
        .as_ref()
        .expect("BitmapProvider.file should have an id attribute");
    assert_eq!(id_attr.registry.as_deref(), Some("texture"));
    assert!(
        id_attr.with_png_extension,
        "BitmapProvider.file should have with_png_extension == true"
    );

    // 3. `Model.parent` excludes engine-builtin models
    let model = schema
        .get_symbol("::java::assets::model::Model")
        .expect("Model symbol should exist");
    let McdocTypeKind::Struct { fields } = &model.kind else {
        panic!("Model should be a struct");
    };
    let parent_field = fields
        .iter()
        .find_map(|f| match f {
            StructField::Pair {
                key: StructKey::Static(name),
                ty,
                ..
            } if name == "parent" => Some(ty),
            _ => None,
        })
        .expect("Model should have a `parent` field");
    let parent_id = parent_field
        .attrs
        .id
        .as_ref()
        .expect("Model.parent should have an id attribute");
    assert!(parent_id.exclude.iter().any(|e| e == "builtin/generated"));
    assert!(parent_id.exclude.iter().any(|e| e == "builtin/entity"));
}
