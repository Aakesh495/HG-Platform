//! Typed error types for the HG Gameplay Engine.

use std::path::PathBuf;

use thiserror::Error;

use crate::inventory::InventoryId;
use crate::player::PlayerId;
use crate::state::GameplayState;
use crate::systems::GameplaySystemId;

/// Result alias used across `hg-gameplay-engine`.
pub type GameplayResult<T> = Result<T, GameplayError>;

/// Central error enum returned by HG Gameplay Engine operations.
#[derive(Debug, Error)]
pub enum GameplayError {
    /// Invalid gameplay engine configuration parameter.
    #[error("invalid gameplay configuration for '{field}': {message}")]
    InvalidConfig {
        /// Offending field name.
        field: &'static str,
        /// Validation reason.
        message: String,
    },

    /// Illegal lifecycle state transition.
    #[error("invalid gameplay lifecycle transition: {from:?} -> {to:?}")]
    InvalidTransition {
        /// Current lifecycle state.
        from: GameplayState,
        /// Attempted next state.
        to: GameplayState,
    },

    /// Duplicate gameplay system registration.
    #[error("duplicate gameplay system '{0}'")]
    DuplicateSystem(GameplaySystemId),

    /// Gameplay system not found.
    #[error("gameplay system '{0}' not found")]
    SystemNotFound(GameplaySystemId),

    /// Missing dependency declared by a gameplay system.
    #[error("gameplay system '{system}' depends on missing system '{dependency}'")]
    MissingSystemDependency {
        /// Declaring system.
        system: GameplaySystemId,
        /// Missing dependency ID.
        dependency: GameplaySystemId,
    },

    /// Dependency cycle detected during deterministic topological sort.
    #[error("gameplay system dependency cycle detected involving: {0:?}")]
    SystemDependencyCycle(Vec<GameplaySystemId>),

    /// Invalid or rejected game rule update.
    #[error("invalid game rule '{key}': {reason}")]
    InvalidRule {
        /// Rule key.
        key: String,
        /// Rejection reason.
        reason: String,
    },

    /// Player identity not found.
    #[error("player '{0}' not found")]
    PlayerNotFound(PlayerId),

    /// Duplicate player registration.
    #[error("duplicate player '{0}'")]
    DuplicatePlayer(PlayerId),

    /// Ownership check failed.
    #[error("ownership denied for actor '{actor}': {reason}")]
    OwnershipDenied {
        /// Calling actor identifier.
        actor: String,
        /// Denial reason.
        reason: String,
    },

    /// Invalid movement intent or input command.
    #[error("invalid player command: {0}")]
    InvalidCommand(String),

    /// Stale command or snapshot version rejected.
    #[error("stale sequence/version rejected (got {got}, expected >= {expected})")]
    StaleVersion {
        /// Received sequence or state version.
        got: u64,
        /// Minimum accepted sequence or version.
        expected: u64,
    },

    /// Interaction validation failure.
    #[error("interaction rejected: {0}")]
    InteractionRejected(String),

    /// Inventory error (capacity, stack limit, ownership, metadata, or missing slot).
    #[error("inventory error for '{inventory_id}': {message}")]
    InventoryError {
        /// Target inventory ID.
        inventory_id: InventoryId,
        /// Failure detail.
        message: String,
    },

    /// Bounded queue overflow.
    #[error("gameplay queue '{queue}' full (capacity {capacity})")]
    QueueFull {
        /// Queue name.
        queue: &'static str,
        /// Configured hard capacity.
        capacity: usize,
    },

    /// Scripting bridge error.
    #[error("gameplay scripting bridge error: {0}")]
    ScriptingError(String),

    /// Networking validation or packet error.
    #[error("gameplay networking error: {0}")]
    NetworkingError(String),

    /// Save/load schema, integrity, migration, or confinement error.
    #[error("gameplay save error: {0}")]
    SaveError(String),

    /// Underlying filesystem I/O failure.
    #[error("I/O error during {context} ({path}): {source}")]
    Io {
        /// Operation label.
        context: &'static str,
        /// Target path.
        path: PathBuf,
        /// OS error source.
        #[source]
        source: std::io::Error,
    },
}
