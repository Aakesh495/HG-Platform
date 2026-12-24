# Resource Identity and Handles

Source: [`engines/hg-resource/src/identity.rs`](../../../engines/hg-resource/src/identity.rs)

## Dual Identity Strategy

1. **`AssetId([u8; 16])`** — Deterministic 128-bit digest derived from the SHA-256 of the normalized logical path (e.g., `"shaders/basic.wgsl"`). Never derived from an absolute OS filesystem path, so identity remains portable across machines and unchanged across reloads.
2. **`AssetHandle<T>`** — Copyable strongly-typed handle storing:
   - `asset_id: AssetId`
   - `slot: u32`
   - `generation: NonZeroU32` (bumped on `remove()`; retired at `u32::MAX` without wrapping)
   - `version: u64` (incremented on every `commit_decoded` / reload)
   - `PhantomData<fn() -> T>` (keeps handle `Send + Sync` without leaking bounds onto `T`)

## Path Normalization

`normalize_logical_path(raw)`:
- Rejects empty strings, NUL bytes, leading `/`, drive-letter/colon prefixes (`:`), and `..` traversal segments.
- Converts `\` to `/` and strips redundant `.` or duplicate slashes.

## Handle Safety Rules

- `ResourceRegistry::get(handle)` validates slot bounds, `retired == false`, `generation`, `asset_id`, `AssetLoadState::Loaded`, and `TypeId::of::<T>()`.
- Stale handles after `remove()`, `unload()`, or cache eviction return `ResourceError::StaleHandle`.
- Cross-type confusion returns `ResourceError::TypeMismatch`.
- `latest_handle::<T>(id)` returns a fresh handle carrying the latest post-reload `version`.

## Resource Categories (`ResourceKind`)

Graphics (`Texture`, `Mesh`, `Model`, `Material`, `ShaderProgram`, `ShaderSource`), Audio (`AudioClip`, `SoundEffect`, `MusicMetadata`), World (`WorldConfig`, `EnvironmentData`, `TerrainMetadata`, `WorldGenConfig`), General (`Font`, `Image`, `Config`, `Localization`, `Metadata`, `Binary`).
