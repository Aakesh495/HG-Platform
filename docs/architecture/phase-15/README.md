# Phase 15 — Minecraft Java Edition 26.3 World Compatibility

## Overview

Phase 15 adds a pure-Rust, safe (`#![forbid(unsafe_code)]`), read-only-by-default **Minecraft Java Edition 26.3** ("Wilderness Bound", `DataVersion = 5023`) world compatibility layer inside `engines/hg-world/src/mc_world/`, reusing the existing locked `flate2 = "1.1.11"` crate (zero new external dependencies).

## Verified Format Constants (Minecraft Java Edition 26.3)

| Field | Value | Source Notes |
|---|---|---|
| Release | **26.3** ("Wilderness Bound") | September 2026 release |
| `DataVersion` | `5023` | `level.dat` & chunk root |
| Data Pack Format | `121.0` | Verified technical spec |
| Resource Pack Format | `97.1` | Verified technical spec |
| Protocol Version | `777` | Verified technical spec |
| Dimension region path | `dimensions/minecraft/<dim>/region/r.<rx>.<rz>.mca` | 26.1+ / 26.3 namespaced layout (legacy `region/` read-only fallback supported) |
| World gen settings | `data/minecraft/world_gen_settings.dat` | Split out of `level.dat` in 26.1+ / 26.3 |
| Block state palette | `{ id, properties }` or compact string `"minecraft:stone"` | Pre-26.3 `{ Name, Properties }` also supported |
| `level.dat` additions | `version_history`, `singleplayer_uuid`, `difficulty_settings`, `spawn.pos` | Legacy fallbacks retained for diagnostics |

## Module Architecture (`engines/hg-world/src/mc_world/`)

- `nbt.rs` — Bounded big-endian NBT parser/writer for all 13 tags (`0..=12`), with `NbtLimits` capping depth (`64`), total tags (`250_000`), string length (`64 KiB`), array lengths (`1_048_576`), and decompressed output (`16 MiB`) against zip/gzip bombs.
- `region.rs` — Read-only Anvil `.mca` reader validating the 8,192-byte header, rejecting out-of-bounds/overlapping sectors and symlinks, supporting GZip (`1`), Zlib (`2`), and Uncompressed (`3`), and returning typed `UnsupportedCompression` errors for LZ4 (`4`) and external `.mcc` overflow (`0x80`).
- `metadata.rs` — Safe `level.dat` and companion `data/minecraft/world_gen_settings.dat` readers.
- `chunk.rs` — Chunk, section (`16×16×16`), block-state palette (`id`/`properties`, compact string, legacy `Name`/`Properties`), non-spanning 64-bit word unpacking (`block_states`, `4×4×4` `biomes`, 9-bit `Heightmaps`), deterministic `BlockStateRegistry`, and conversion into `hg_world::WorldChunk`.
- `loader.rs` — `McWorldLoader::open_readonly` preserving source world files byte-for-byte, isolating chunk/region decode errors, registering `WorldChunk` sections into `hg_world::WorldEngine`, and emitting `McWorldDiagnostics`.

## Security & Licensing Boundaries

- Zero `unsafe` code (`#![forbid(unsafe_code)]`).
- `hg-world` remains `LGPL-3.0-or-later`; MIT-licensed launcher crates (`apps/hg-launcher`, `crates/*`, `runtimes/hg-native-client`) do not depend on it.
- Symlinked world roots, metadata files, region directories, and `.mca` files are rejected via `fs::symlink_metadata`.
- No copyrighted Mojang worlds, textures, or assets are included in this repository. All automated tests use deterministic synthetic fixtures.

## Release Benchmark (AMD Ryzen 7 5825U, 16 GB RAM, Windows 11)

Measured with `cargo run -p hg-world --example mc_world_bench --release --locked` (synthetic Zlib-compressed 16-entry 4-bit MC 26.3 section, 200 iterations across 16 chunk slots):

- `compressed_chunk_bytes`: `245`
- `region_open_validate_us`: `22 µs` (8,192-byte header + sector bounds + overlap check)
- `chunk_decompress_and_decode_us`: p50 `160 µs`, p95 `240 µs`, p99 `415 µs`, max `457 µs`
- `section_to_world_chunk_us`: p50 `18 µs`, p95 `32 µs`, p99 `79 µs`, max `98 µs`

## Known Limitations (Explicit)

1. **No real Mojang-generated MC 26.3 world fixture bundled or tested locally:** Tests validate spec-compliant synthetic fixtures matching verified 26.3 constants (`DataVersion = 5023`, `id`/`properties` palette, `version_history`, split `world_gen_settings.dat`, namespaced dimension layout). Testing against a legally obtained real Mojang-generated 26.3 world remains recommended before claiming full production world-load parity.
2. **LZ4 (`compression = 4`) and external `.mcc` overflow chunks (`0x80`)** are detected and rejected cleanly rather than decoded.
3. **Read-only Phase 15 scope:** Writing back to `.mca` / `level.dat` is deferred until full round-trip parity (lighting, block entities, entities, POI, and `game_rules.dat`) is implemented.
4. **Java modified UTF-8:** Rare embedded NUL / surrogate-pair edge cases are rejected rather than silently corrupted.
5. **Sub-systems deferred:** Lighting (`BlockLight` / `SkyLight` presence is flagged only), block entities, entity region files, and `game_rules.dat` are out of scope for this foundation phase.
