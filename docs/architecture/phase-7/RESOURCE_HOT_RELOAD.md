# Resource Hot Reload

Source: [`engines/hg-resource/src/hot_reload.rs`](../../../engines/hg-resource/src/hot_reload.rs)

## Design

- **Release safety:** `HotReloadConfig::default()` sets `enabled: cfg!(debug_assertions)` so release builds disable filesystem polling by default.
- **Throttled polling:** `poll_interval` defaults to `500 ms`; no extra filesystem-watcher crate is required.
- **Double verification:** Tracks `(logical_path, last_mtime, last_sha256)`. Only reports an asset as changed when both `mtime` differs **and** the re-read bounded SHA-256 hash differs from the previous content hash.
- **Safe replacement & rollback:** `ResourceRegistry::reload::<T>(id)` reads and decodes the replacement *before* touching the live slot. If disk read, decode, or budget check fails, the previous valid resource remains intact and live.
- **Dependency propagation:** `reload::<T>(id)` returns `(new_handle, affected_dependents)` computed via `ResourceDependencyGraph::reload_propagation_order(id)`.
