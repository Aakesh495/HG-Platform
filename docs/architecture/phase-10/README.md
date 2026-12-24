# Phase 10 — HG Mod Engine Documentation

This directory documents the **actual implemented** HG Mod Engine (`engines/hg-mod-engine`, `LGPL-3.0-or-later`, `#![forbid(unsafe_code)]`).

## Document Index

1. [architecture.md](architecture.md) — Modular crate layout, host layering, and engine integration.
2. [mod-package-format.md](mod-package-format.md) — `.hgmod` v1 archive and unpacked dev-directory layout.
3. [manifest-schema.md](manifest-schema.md) — Strict `hgmod.json` schema (`deny_unknown_fields`).
4. [lifecycle.md](lifecycle.md) — Explicit state machine and rollback semantics.
5. [dependency-resolution.md](dependency-resolution.md) — Deterministic SemVer resolution and cycle diagnostics.
6. [permissions-and-capabilities.md](permissions-and-capabilities.md) — Deny-by-default host capability checks.
7. [wasm-runtime.md](wasm-runtime.md) — Pure-Rust `wasmi` sandbox, fuel/memory/table limits, and `hg_mod_v1` API.
8. [security-model.md](security-model.md) — Threat model, mitigations, and explicit residual risks.
9. [archive-security.md](archive-security.md) — Path confinement, Windows defenses, zip-bomb & SHA-256 checks.
10. [event-system.md](event-system.md) — Controlled typed event dispatcher and isolation.
11. [resource-integration.md](resource-integration.md) — Additive `hg-resource` ownership/protection APIs.
12. [networking-integration.md](networking-integration.md) — `HGMN` compatibility handshake over `hg-networking`.
13. [hot-reload.md](hot-reload.md) — Scoped safe hot reload and rollback.
14. [configuration.md](configuration.md) — Per-mod isolated config storage, migration, and recovery.
15. [performance.md](performance.md) — Release-mode benchmarks on Ryzen 7 5825U / 16 GB RAM.
16. [testing.md](testing.md) — Automated test matrix and exact verification results.
17. [limitations.md](limitations.md) — Honest summary of deferred/unimplemented capabilities.
18. [phase-10-completion-report.md](phase-10-completion-report.md) — Final Phase 10 summary, commits, and CI status.
