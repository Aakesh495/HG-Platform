# Controlled Script Hot Reload

`ScriptingEngine::hot_reload` replaces a script safely without leaving partially registered state:

1. Strictly validates the replacement manifest, module byte caps, and API/engine compatibility.
2. Verifies the current script is `Active` or `Suspended`, both manifests opt into
   `hotReloadable: true`, IDs and runtime kinds match, and no pinned resource dependency is dropped.
3. Rejects permission escalation on mod-owned scripts (must remain a subset of previous granted
   permissions).
4. Flushes dirty storage on the outgoing instance before swapping.
5. Compiles, instantiates, and activates the replacement runtime **while the previous instance
   remains live**.
6. If preparation, loading, or activation fails, unloads the candidate, increments
   `reload_failure_count`, and preserves the previous active script untouched.
7. On success, cancels stale queued tasks, swaps event subscriptions, drops the old runtime,
   preserves existing configuration, and increments `reload_success_count`.
