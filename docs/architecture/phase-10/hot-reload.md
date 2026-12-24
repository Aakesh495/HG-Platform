# Scoped Hot Reload

Implemented in `engines/hg-mod-engine/src/hot_reload/mod.rs` and `ModEngine::hot_reload`.

## Eligibility Rules

- Replacement package must satisfy the unsigned-package trust policy (`allow_unsigned_local`).
- Both the active package and replacement package must declare `hotReloadable: true`.
- Mod ID and `ModRuntimeKind` must match (changing runtime kind requires a controlled restart).
- Replacement must pass full manifest validation, host compatibility, capability policy (including requiring `SubscribeEvents` when `eventSubscriptions` is non-empty), and updated dependency graph resolution **before** touching the active mod.

## Swap & Rollback Sequence

1. Prepare, load, and activate replacement runtime while the old mod remains active.
2. On any preparation/load/activation failure, unload the candidate and preserve the active mod untouched.
3. Call `unregister_mod_assets` **before** mutating active state; if any owned asset is pinned (`ResourcePinned`), unload the candidate and preserve the active mod and its assets untouched.
4. Register replacement assets; if registration fails, explicitly attempt rollback of old assets (logging and returning any rollback error in `ModError::HotReloadFailed` — never silently swallowed).
5. Atomically replace event subscriptions and unload the previous runtime instance.
6. Return `HotReloadReport` with previous/new version, new digest, and resource counts.
