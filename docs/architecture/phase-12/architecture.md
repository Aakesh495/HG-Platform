# Architecture and Reused Infrastructure

| Module | Responsibility | Reused HG Engine Infrastructure |
| --- | --- | --- |
| `state` | `GameplayState`, `GameStateVersion`, `GameplaySnapshot` | — |
| `rules` | Versioned typed `GameRulesRegistry` with bounds checks | — |
| `systems` | `GameplaySystemRegistry` (Kahn topological sort, cycle rejection, error isolation) | — |
| `player` | `PlayerRegistry`, `MovementIntent`, `PlayerInputCommand` | `hg_entity::EntityId`, `hg_physics::{BodyId, PhysicsWorld, Vec3}` |
| `interaction` | `InteractionManager` (range, permissions, cooldowns, cancellation) | `hg_entity::EntityId`, `hg_resource::AssetId` |
| `inventory` | `InventoryManager` (atomic insert/remove/transfer, metadata rules) | `hg_resource::AssetId` (`ItemId`) |
| `events` | Bounded `GameplayEventQueue` | — |
| `scripting` | `GameplayScriptBridge` (bounded, error-isolated forwarding) | `hg_scripting_engine::{ScriptEvent, ScriptingEngine}` |
| `networking` | `AuthoritativeCommandValidator`, `HGGP` packet framing, reconciliation | `hg_networking::{AuthorityRole, Packet, MessageType::Payload}` |
| `save` | `GameplaySaveStore` (`.hgsave`, SHA-256, atomic rename, corruption recovery) | `hg_mod_engine::{resolve_confined_path, is_symlink_or_reparse_point, sha256_hex}` |
| `diagnostics` | Redacted `hg.gameplay.*` snapshot | `hg_performance::Gauge` |
| `game` | `GameplayEngine`, `GameplayEngineSubsystem` (`update_priority = 32`) | `hg_core::Subsystem` |

## MIT / LGPL Boundary

Licensed under `LGPL-3.0-or-later`. MIT-licensed launcher crates (`apps/hg-launcher`, `crates/*`,
`runtimes/hg-native-client`) must never depend on `hg-gameplay-engine`.
