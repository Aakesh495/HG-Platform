# Known Limitations and Deferred Extensions

1. **Cooperative `wasmi` fuel metering:** Cannot preempt blocking host functions. Every
   `hg_script_v1` host import is strictly bounded, in-memory, and non-blocking.
2. **Timing side channels:** Shared-process WASM execution does not eliminate timing side
   channels between scripts or the host.
3. **Logical memory accounting:** `logical_memory_bytes_estimate` and `memory_budget_bytes` are
   logical linear-memory estimates, not OS-enforced RSS limits.
4. **No second text-scripting VM:** Lua/Rhai is intentionally deferred behind `ScriptRuntime`.
5. **Minimal initial `hg_script_v1` ABI:** Exposes tick, identity, capability introspection,
   sanitized logging, config read, isolated KV storage, read-only resource existence lookup, and
   deferred task enqueueing. Graphics, audio, worldgen, ECS, and direct script-packet dispatch
   APIs are deferred extension points.
6. **Deferred task payload delivery:** `hg_script_on_deferred(tag_code: i32)` currently receives
   a deterministic FNV-1a hash of the tag; full payload pass-through via guest memory allocation
   is deferred until an allocator ABI is introduced in a future API version.
7. **Inherited Phase 9/10 limitations:** Ed25519 package signing remains deferred (SHA-256 checks
   integrity only), plain TCP/UDP helpers are unencrypted, no live encrypted QUIC loopback E2E
   test, and no DDoS stateless retry tokens or NAT traversal.
8. **Host `ResourceRegistry` & `ModEngine` coupling:** `hg-core::Subsystem` callbacks do not
   receive simultaneous `&mut` borrows to sibling subsystems; automated cross-subsystem event
   forwarding (e.g., mod unload automatically triggering `unload_mod_scripts`) must be driven
   by the host orchestrator using the explicit engine APIs.
