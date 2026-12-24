//! # `hg-gameplay-engine` — HG Gameplay Engine
//!
//! Safe (`#![forbid(unsafe_code)]`), `LGPL-3.0-or-later`, game-agnostic gameplay orchestration
//! layer for HG Platform. Reuses existing engines without duplicating ECS, physics, resource
//! identity, scripting, event, or archive security infrastructure:
//! - `hg-entity` (`EntityId`) for validated generational entity references.
//! - `hg-physics` (`BodyId`, `PhysicsWorld`, `Vec3`) for collision-aware motion requests.
//! - `hg-resource` (`AssetId`) for canonical item/resource identity.
//! - `hg-scripting-engine` (`ScriptingEngine`) for isolated, capability-gated event callbacks.
//! - `hg-networking` (`AuthorityRole`, `Packet`, `MessageType::Payload`) for validated commands.
//! - `hg-mod-engine` path-confinement and SHA-256 helpers for atomic save/load.
//!
//! ## Licensing Boundary
//! Licensed under `LGPL-3.0-or-later`. MIT-licensed launcher crates (`apps/hg-launcher`,
//! `crates/*`, `runtimes/hg-native-client`) must never depend on `hg-gameplay-engine`.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod diagnostics;
pub mod error;
pub mod events;
pub mod game;
pub mod interaction;
pub mod inventory;
pub mod networking;
pub mod player;
pub mod rules;
pub mod save;
pub mod scripting;
pub mod state;
pub mod systems;

pub use diagnostics::GameplayDiagnosticsSnapshot;
pub use error::{GameplayError, GameplayResult};
pub use events::{GameplayEvent, GameplayEventQueue};
pub use game::{
    GameplayEngine, GameplayEngineConfig, GameplayEngineSubsystem, GAMEPLAY_ENGINE_SUBSYSTEM_ID,
};
pub use interaction::{
    InteractionId, InteractionKind, InteractionManager, InteractionOutcome, InteractionPermission,
    InteractionRequest, InteractionTarget,
};
pub use inventory::{
    Inventory, InventoryId, InventoryManager, InventorySnapshot, ItemDefinition, ItemId, ItemStack,
    MAX_ITEM_METADATA_BYTES, MAX_ITEM_METADATA_KEYS,
};
pub use networking::{
    AuthoritativeCommandValidator, AuthoritativeStateHeader, GameplayCommand,
    GameplayCommandEnvelope, ReconciliationOutcome, GAMEPLAY_NET_MAGIC, MAX_GAMEPLAY_NET_BYTES,
};
pub use player::{MovementIntent, PlayerId, PlayerInputCommand, PlayerRegistry, PlayerState};
pub use rules::{
    GameRulesConfig, GameRulesRegistry, RuleDefinition, RuleValue, MAX_GAME_RULES, MAX_RULE_KEY_LEN,
};
pub use save::{
    GameplaySaveData, GameplaySaveStore, SaveMigrator, GAMEPLAY_SAVE_FORMAT_VERSION,
    MAX_GAMEPLAY_SAVE_BYTES,
};
pub use scripting::{GameplayScriptBridge, ScriptDispatchSummary};
pub use state::{GameStateVersion, GameplaySnapshot, GameplayState};
pub use systems::{
    GameplaySystem, GameplaySystemContext, GameplaySystemId, GameplaySystemRegistry,
    SystemDiagnosticEntry,
};
