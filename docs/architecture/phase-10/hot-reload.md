# Scoped Hot Reload

Implemented in `engines/hg-mod-engine/src/hot_reload/mod.rs` and `ModEngine::hot_reload`.

## Eligibility Rules

- Both the active package and replacement package must declare `hotReloadable: true`.
- Mod ID and `ModRuntimeKind` must match (changing runtime kind requires a controlled restart).
- Replacement must pass full manifest validation, host compatibility, capability policy, and updated dependency graph resolution **before** touching the active mod.

## Swap & Rollback Sequence

1. Prepare, load, and activate replacement runtime while the old mod remains active.
2. On any preparation/load/activation failure, unload the candidate and preserve the active mod untouched.
3. Swap owned resources in `ResourceRegistry` (restoring the old mod's assets if re-registration fails).
4. Atomically replace event subscriptions and unload the previous runtime instance.
5. Return `HotReloadReport` with previous/new version, new digest, and resource counts.
