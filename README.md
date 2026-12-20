<div align="center">
  <img width="720" src="assets/banner.svg" alt="vanilla-mcdoc-rs">

  <p>An AI-generated Rust library for parsing, analyzing, version-filtering, and transforming Minecraft: Java Edition resource-pack JSON files using vanilla-mcdoc.</p>

  <p>
    <a href="#testing"><img
        src="https://img.shields.io/badge/Minecraft-1.21.1%20--%2026.4.1-3189ff?style=flat&labelColor=1e293b"
        alt="Minecraft 1.21.1 to 26.4.1"
    ></a>
    <a href="Cargo.toml"><img
        src="https://img.shields.io/badge/Rust-2024-3189ff?style=flat&labelColor=1e293b&logo=rust&logoColor=white"
        alt="Rust 2024"
    ></a>
    <a href="#testing"><img
        src="https://img.shields.io/badge/WASM-wasm32-3189ff?style=flat&labelColor=1e293b&logo=webassembly&logoColor=white"
        alt="WASM wasm32-unknown-unknown"
    ></a>
    <a href="LICENSE.md"><img
        src="https://img.shields.io/badge/License-MIT-3189ff?style=flat&labelColor=1e293b"
        alt="MIT License"
    ></a>
  </p>

  <sub>
    <a href="#architecture">Architecture</a> |
    <a href="#supported-assets">Supported assets</a> |
    <a href="#usage">Usage</a> |
    <a href="#schema-overrides">Schema overrides</a> |
    <a href="#testing">Testing</a>
  </sub>
</div>

<br>

> [!WARNING]
> This project has been developed by AI agents, I ([Misieur](https://github.com/misieur)) started coding in Rust in January 2026 (as far as I know), and I do know how to code in Rust; however, almost all of the code in this project has not been manually reviewed by a human. This project is for [PackOBF](https://github.com/PackOBF/PackOBF), I am confident that this isn't a big issue as nowadays AI Agents are able to write high quality code that have very few bugs. In scenarios that let AI agents verify, and test each changes against real vanilla (and custom) assets and with the help of the Rust's type system, the code can actually be safe to use. Beginning after this notice, all of the code in this repository were written by AI.

> **AI development disclosure.** AI coding agents built `vanilla-mcdoc-rs` under Misieur's direction. They designed the hybrid typed-struct and runtime `vanilla-mcdoc` walker architecture, wrote the reproducible `schema-pruner` tool, audited the full uncut schema against Mojang's client JARs and `sounds.json` files across 13 releases (`1.21.1` through `26.4.1`), and added declarative overrides for upstream inaccuracies found during that audit.

## Architecture

`vanilla-mcdoc-rs` combines hand-written Rust structs for formats that callers query or rebuild structurally (`Atlas`, `Lang`, `PackMcmeta`) with a runtime `vanilla-mcdoc` walker over `serde_json::Value` for every other resource-pack JSON format.

```mermaid
flowchart LR
    A[SpyglassMC symbols.json] --> B[tools/schema-pruner]
    B --> C[schema/assets_schema.json<br/>739 symbols, 42 dispatchers]
    C --> D[Embedded LazyLock Schema]
    E[src/schema/overrides.rs] --> D
    D --> F[src/walker.rs<br/>visit_ids / collect_ids / transform]
    G[Hand-written structs<br/>Atlas, Lang, PackMcmeta] --> H[Compact JSON output]
    F --> H
```

The embedded schema ([schema/assets_schema.json](schema/assets_schema.json), 565 KiB vs. 2.6 MiB raw) keeps the full transitive closure reachable from all 12 resource-pack root symbols with zero cut dispatchers, including `minecraft:data_component`, `minecraft:data_component_predicate`, `mcdoc:custom_data`, and `mcdoc:block_state_keys`. It is compiled in with `include_str!` and initialized once via `std::sync::LazyLock`, so the core library performs no filesystem or network I/O and compiles for native targets, JNI, and `wasm32-unknown-unknown` (both with and without `serde_json/arbitrary_precision`).

## Supported assets

| Asset | Pack path | Handler | Notes |
| --- | --- | --- | --- |
| Models | `assets/<ns>/models/*.json` | Runtime walker | Ignores `#` texture variables and `builtin/*` parents; strips version-gated fields (`overrides`, `light_emission`, `shade`, `shade_direction_override`, `display.on_shelf`) and supports `26.1+` `TextureMaterial`. |
| Blockstates | `assets/<ns>/blockstates/*.json` | Runtime walker | Handles `variants` (single and weighted array) and `multipart` (`AND`/`OR`, single and array `apply`); version-gates `z` rotation (`1.21.11+`). |
| Item definitions | `assets/<ns>/items/*.json` | Runtime walker | Walks all item model, tint, condition, numeric, select, special, and full uncut `minecraft:component` / predicate dispatchers; version-gates `oversized_in_gui`, `swap_animation_scale`, and `transformation`. |
| Fonts | `assets/<ns>/font/*.json` | Runtime walker | Tracks bitmap `file` references as `AssetRefKind::FontTexture` (stripping `.png` on read and preserving it on rewrite); handles `ttf`, `space`, `legacy_unicode`, `unihex`, `reference`, and `filter`. |
| Sounds | `assets/<ns>/sounds.json` | Runtime walker | Defaults omitted `"type"` to `"file"` (`AssetRefKind::Sound`); leaves `"type": "event"` as `AssetRefKind::SoundEvent` so sound events are never treated as `.ogg` paths. |
| Equipment | `assets/<ns>/equipment/*.json` (and `1.21.2` `models/equipment/*.json`) | Runtime walker | Walks all layer types with implicit `entity/equipment/<layer>/` path prefixes; version-gates `happy_ghast_body`, `humanoid_baby`, `nautilus_*`, and `trim_overrides`. |
| Particles & waypoints | `particles/*.json`, `waypoint_style/*.json` | Runtime walker | Resolves `particle/` and `gui/sprites/hud/locator_bar_dot/` prefixed texture references. |
| Texture metadata | `textures/**/*.png.mcmeta` | Runtime walker | Handles `animation`, `villager`, `texture` (`mipmap_strategy`, `alpha_cutoff_bias`), `palette`, and `gui.scaling` (`stretch`, `tile`, `nine_slice`). |
| Shaders & post effects | `post_effect/*.json`, `shaders/**/*.json` | Runtime walker | Handles `1.21.1` legacy post effects, `1.21.2+` `inputs`/`program`, `1.21.6+` `UniformBlocks`, and `ShaderProgram` fields. |
| Atlases | `assets/<ns>/atlases/*.json` | [`Atlas`](src/types/atlas.rs) | Typed `SpriteSource` variants (`single`, `directory`, `filter`, `unstitch`, `paletted_permutations` with short and `minecraft:` aliases), `Unknown(Value)` fallback, `get_identifier` / `get_sprites` / `get_direct_sprites` / `has_declared_sprite`, and `strip_unknown_fields()`. |
| Languages | `assets/<ns>/lang/*.json` | [`Lang`](src/types/lang.rs) | Deterministic `BTreeMap<String, String>` serialization. |
| Pack metadata | `pack.mcmeta` | [`PackMcmeta`](src/types/pack_mcmeta.rs) | Supports legacy (`pack_format`, `supported_formats`) and modern (`min_format`, `max_format`, `[major, minor]`) formats; always preserves custom `extra` fields. |

By default (`TransformOptions::strip_unknown_fields = true`), non-vanilla fields such as Blockbench `credit`, `groups`, `elements[].name`, and custom OptiFine keys are stripped from assets while open maps like `minecraft:custom_data` remain intact. Set `strip_unknown_fields: false` (or `Atlas::to_compact_json_with_options(false)`) to keep unknown keys.

## Usage

Add the dependency in `Cargo.toml` (enable `arbitrary_precision` when consuming alongside `serde_json/arbitrary_precision`, as PackOBF does):

```toml
[dependencies]
vanilla-mcdoc-rs = { git = "https://github.com/PackOBF/vanilla-mcdoc-rs", features = ["arbitrary_precision"] }
```

Parse a JSON asset, collect its referenced IDs, strip version-incompatible and custom fields, clean numbers, and rewrite custom namespace references:

```rust
use vanilla_mcdoc_rs::{
    AssetKind, AssetRef, AssetRefKind, McVersion, TransformOptions, collect_ids, parse_value,
    transform_to_string,
};

fn main() -> vanilla_mcdoc_rs::Result<()> {
    let raw = r##"{
        "parent": "minecraft:item/generated",
        "textures": { "layer0": "my_pack:item/ruby", "particle": "#layer0" },
        "overrides": [{ "predicate": { "custom_model_data": 1 }, "model": "my_pack:item/ruby_alt" }],
        "credit": "Made with Blockbench"
    }"##;

    let mut value = parse_value(raw)?;

    // Collect referenced asset IDs (texture variables like `#layer0` are ignored)
    let refs = collect_ids(AssetKind::Model, &value, None)?;
    assert!(refs.iter().any(|r| r.kind == AssetRefKind::Texture && r.id.to_string() == "my_pack:item/ruby"));

    // Filter for 1.21.4+ (`overrides` and custom `credit` stripped by default) and remap custom IDs
    let opts = TransformOptions {
        target_version: Some(McVersion::new(&[1, 21, 4])),
        clean_numbers: true,
        strip_unknown_fields: true,
    };
    let compact = transform_to_string(AssetKind::Model, &mut value, &opts, &|r: &AssetRef| {
        if r.kind == AssetRefKind::Texture && r.id.namespace == "my_pack" {
            Some("_:a".to_string())
        } else {
            None
        }
    })?;
    println!("{compact}");
    Ok(())
}
```

For atlases, language files, and `pack.mcmeta`, use `Atlas::from_json`, `Lang::from_json`, and `PackMcmeta::from_json` directly with `to_compact_json()` or `Atlas::to_compact_json_with_options(strip_unknown_fields)`.

## Schema overrides

All deviations from upstream `vanilla-mcdoc` live in [src/schema/overrides.rs](src/schema/overrides.rs) instead of hand-editing `schema/assets_schema.json`.

| Target | Override | Evidence |
| --- | --- | --- |
| `minecraft:sound_type` dispatcher | Default missing `"type"` to `"file"` | `sounds.json` object entries without `"type"` reference `.ogg` files, not sound events. |
| `::java::assets::font::BitmapProvider.file` | `id(registry = "texture", with_png_extension = true)` | Upstream omits `#[id]` on bitmap `file`, which stores a texture path with a `.png` suffix (`AssetRefKind::FontTexture`). |
| `::java::assets::model::Model.parent` | Exclude `builtin/generated`, `builtin/entity`, `builtin/missing` | Engine-hardcoded built-in parents are not pack model files. |

## Testing

```sh
# Full test suite (unit, edge cases, 66 golden minification cases, schema freshness, 13-version vanilla audit)
cargo test --workspace
cargo test --workspace --features arbitrary_precision

# Offline mode (skips uncached Mojang downloads)
VANILLA_MCDOC_OFFLINE=1 cargo test --workspace

# Strict vanilla mode (fail if Mojang downloads cannot be fetched)
VANILLA_MCDOC_REQUIRE_VANILLA=1 cargo test --test vanilla_assets -- --nocapture

# Clippy, rustdoc, and WASM checks
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy --workspace --all-targets --features arbitrary_precision -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps
cargo check --lib --target wasm32-unknown-unknown
cargo check --lib --features arbitrary_precision --target wasm32-unknown-unknown
```

| Suite | Coverage | Recorded result |
| --- | --- | --- |
| Unit tests & doctest ([src/](src)) | `Identifier`, `McVersion`, `VersionRange`, `clean_json_numbers`, `Atlas`, `Lang`, `PackMcmeta` | 15 unit + 1 doc test passed |
| Schema freshness ([tests/schema_freshness.rs](tests/schema_freshness.rs)) | Embedded schema size, all 12 `AssetKind` roots, uncut dispatchers, `from_pack_path`, overrides | 4 tests passed |
| Edge cases ([tests/edge_cases.rs](tests/edge_cases.rs)) | `sounds.json`, `font`, `models`, `items` (including full NBT/component dispatchers), `blockstates`, `atlases`, `equipment`, `arbitrary_precision`, remapping | 16 passed (default) / 17 passed (`arbitrary_precision`) |
| Golden minification ([tests/golden_minification.rs](tests/golden_minification.rs)) | 66 input-to-minified-output cases across 7 files in [tests/fixtures/](tests/fixtures) verifying exact compact JSON, extracted `AssetRef`s, and idempotency | 8 test suites (66 cases) passed |
| Vanilla corpus audit ([tests/vanilla_assets.rs](tests/vanilla_assets.rs)) | Mojang client JARs, asset indices, and `sounds.json` cached in `VANILLA_MCDOC_CACHE` (default `target/vanilla-cache`) across 13 releases (`1.21.1`, `1.21.2`, `1.21.4`, `1.21.5`, `1.21.6`, `1.21.7`, `1.21.9`, `1.21.11`, `26.1`, `26.2`, `26.3`, `26.4`, `26.4.1`): **85,354 files** and **360,638 references** checked in both keep and strict unknown-field modes, plus cross-version stripping | 2 tests passed, 0 failures |

<details>
<summary>Updating the embedded schema (tools/schema-pruner)</summary>

Regenerate [schema/assets_schema.json](schema/assets_schema.json) from SpyglassMC's `vanilla-mcdoc` `symbols.json` using [tools/schema-pruner](tools/schema-pruner):

```sh
# Download latest upstream symbols.json and regenerate schema/assets_schema.json
cargo run -p schema-pruner -- --output schema/assets_schema.json

# Prune a local symbols.json copy
cargo run -p schema-pruner -- --input path/to/symbols.json --output schema/assets_schema.json

# Verify the checked-in schema matches symbols.json (CI check)
cargo run -p schema-pruner -- --input path/to/symbols.json --check
```

</details>

<div align="center">
<br>
<sub>
  <a href="src/schema/overrides.rs">Overrides</a> |
  <a href="https://github.com/PackOBF/PackOBF">PackOBF</a> |
  <a href="https://github.com/SpyglassMC/vanilla-mcdoc">vanilla-mcdoc</a> |
  <a href="LICENSE.md">MIT License</a>
</sub><br>
<sub>By PackOBF Team | Schema metadata derived from SpyglassMC/vanilla-mcdoc</sub>
</div>
