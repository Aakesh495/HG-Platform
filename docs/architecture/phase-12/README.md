# Phase 12 — HG Gameplay Engine

`engines/hg-gameplay-engine` (`LGPL-3.0-or-later`, `#![forbid(unsafe_code)]`) is the generic,
game-agnostic gameplay orchestration layer for HG Platform. It coordinates rules, systems, players,
interactions, inventories, bounded events, scripting callbacks, networking command validation, and
confined atomic save/load **without duplicating** ECS, physics, resource identity, scripting, or
archive-security infrastructure.

## Documents

- `architecture.md` — Module layout, reused engine dependencies, and MIT/LGPL boundary.
- `lifecycle-and-systems.md` — `GameplayState` machine and Kahn-ordered `GameplaySystemRegistry`.
- `rules-player-interaction.md` — Rules, player/physics controller integration, and interactions.
- `inventory-and-save.md` — Atomic inventories (`AssetId`) and confined `.hgsave` persistence.
- `scripting-and-networking.md` — Phase 11 bridge and Phase 9 authority/reconciliation boundary.
- `determinism-and-benchmarks.md` — Determinism guarantees and measured release benchmarks.
- `limitations.md` — Honest limitations and deferred future extension points.
