# Phase 15.1 — Minecraft Java Edition 26.3 Compatibility Hardening

## Summary

Phase 15.1 hardens the pure-Rust, read-only **Minecraft Java Edition 26.3** (`DataVersion = 5023`) world-reading foundation in `engines/hg-world/src/mc_world/` with **zero new external crates.io dependencies** and **`#![forbid(unsafe_code)]`**.

## Capabilities Added / Hardened

| Capability | Module | Notes |
|---|---|---|
| `lz4-java` `LZ4Block` codec (`compression = 4`) | `lz4.rs`, `region.rs` | 21-byte `LZ4Block` header, raw (`0x10`) & LZ4 block (`0x20`), 28-bit masked `XXHash32` (`seed = 0x9747_b28c`), strict `max_bytes` bomb cap |
| External `.mcc` overflow chunks (`0x80` bit) | `region.rs` | Resolves `c.<cx>.<cz>.mcc` strictly inside the same region dir via canonical parent check + symlink/regular-file/size guards; typed `MissingExternalChunk` / `UnsafePath` errors |
| Java Modified UTF-8 | `nbt.rs` | Decodes & encodes `0xC0 0x80` embedded NUL and CESU-8 UTF-16 surrogate pairs; rejects raw `0x00`, lone surrogates, and invalid overlongs |
| Stored lighting nibble arrays | `extras.rs`, `chunk.rs` | Exact `2,048`-byte `BlockLight` & `SkyLight` validation & preservation; never fabricates absent lighting |
| Block entities | `extras.rs`, `chunk.rs` | Parses `block_entities` preserving full `raw_nbt` for unknown types & fields |
| Entity region files (`entities/`) | `extras.rs`, `loader.rs` | Parallel `dimensions/minecraft/<dim>/entities/r.<rx>.<rz>.mca` reader preserving full entity NBT |
| POI region files (`poi/`) | `extras.rs`, `loader.rs` | Parallel `dimensions/minecraft/<dim>/poi/r.<rx>.<rz>.mca` reader preserving sections, `Valid`, `Records`, `free_tickets`, and raw NBT |
| Game rules (`data/minecraft/game_rules.dat`) | `extras.rs`, `loader.rs` | Safe read-only parser for boolean/int/float/string rules + raw NBT preservation for unknown tags |
| Unknown NBT tag preservation | `chunk.rs`, `metadata.rs`, `extras.rs` | `extra_nbt` / `raw_nbt` retained across `McLevelMetadata`, `McChunk`, `McChunkSection`, `McBlockEntity`, `McEntityChunk`, `McEntityRecord`, `McPoiChunk`, `McPoiRecord`, and `McGameRules` |

## Release Benchmark (AMD Ryzen 7 5825U, 16 GB RAM, Windows 11)

Measured with `cargo run -p hg-world --example mc_world_bench --release --locked` (synthetic Zlib-compressed 16-entry 4-bit MC 26.3 section, 200 iterations across 16 chunk slots):

- `compressed_chunk_bytes`: `245`
- `region_open_validate_us`: `18 µs`
- `chunk_decompress_and_decode_us`: p50 `185 µs`, p95 `274 µs`, p99 `336 µs`, max `543 µs`
- `section_to_world_chunk_us`: p50 `22 µs`, p95 `34 µs`, p99 `60 µs`, max `121 µs`

## Real Mojang-Generated MC 26.3 World Validation Procedure

No real Mojang-generated MC 26.3 world fixture is bundled in this public repository, and `HG_MC_26_3_TEST_WORLD` was not set in the audit environment. To validate against a **legally obtained** MC 26.3 world safely without modifying it:

1. Copy a disposable test world folder to an isolated path outside the repository.
2. Point `HG_MC_26_3_TEST_WORLD` at that **copy** (never a live personal world).
3. Run read-only inspection verifying `level.dat`, `data/minecraft/world_gen_settings.dat`, `data/minecraft/game_rules.dat`, and `dimensions/minecraft/{overworld,the_nether,the_end}/{region,entities,poi}/r.*.mca`.
4. Verify SHA-256 hashes of every file in the copy remain identical before and after loading.

## Remaining Explicit Limitations

1. **Real Mojang-generated 26.3 world fixture:** `NOT VERIFIED` locally (synthetic deterministic fixtures only). Phase 15.1 is therefore classified **COMPLETE WITH CONDITIONS**.
2. **Read-only scope:** `.mca` and `level.dat` writing remain intentionally deferred until full round-trip parity is verified against real worlds.
3. **Simulation deferred:** Light propagation simulation and villager POI AI are out of scope (stored data decoding only).
4. **Pure-Rust LZ4 decoder only:** Only `lz4-java` `LZ4Block` decoding (plus raw-block test encoder) is included; full LZ4 compression encoder is deferred with world writing.
