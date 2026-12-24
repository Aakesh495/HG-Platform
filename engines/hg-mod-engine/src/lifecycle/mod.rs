//! Explicit mod lifecycle state machine with validated transitions and diagnostics.

use serde::{Deserialize, Serialize};

use crate::error::{ModError, ModResult};
use crate::identity::ModId;

/// Explicit lifecycle state of a managed mod.
///
/// Primary happy path:
/// `Discovered → Validated → Resolved → Prepared → Loaded → Active → Unloading → Unloaded`
///
/// Any failure stage moves cleanly to [`ModState::Failed`] so rollback and diagnostics
/// remain explicit and unrelated mods remain unaffected.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModState {
    /// Package or directory found on disk.
    #[default]
    Discovered,
    /// Manifest schema, compatibility, and integrity passed validation.
    Validated,
    /// Dependencies, conflicts, and deterministic load order resolved.
    Resolved,
    /// Private storage, configuration, permissions, and staged runtime prepared.
    Prepared,
    /// Runtime instance constructed and resources registered (not yet active).
    Loaded,
    /// Mod initialized and actively receiving approved events.
    Active,
    /// Performing orderly cleanup of events, runtime state, and owned resources.
    Unloading,
    /// Completely unloaded with zero active callbacks or owned handles.
    Unloaded,
    /// Terminal error state for a failed lifecycle stage (safe recovery via unload/reload).
    Failed,
}

impl ModState {
    /// Checks whether transitioning from `self` to `next` is permitted.
    pub const fn can_transition_to(self, next: Self) -> bool {
        use ModState::*;
        matches!(
            (self, next),
            (Discovered, Validated | Failed | Unloaded)
                | (Validated, Resolved | Failed | Unloaded)
                | (Resolved, Prepared | Failed | Unloaded)
                | (Prepared, Loaded | Unloading | Failed | Unloaded)
                | (Loaded, Active | Unloading | Failed)
                | (Active, Unloading | Failed)
                | (Unloading, Unloaded | Failed)
                | (Unloaded, Discovered | Validated | Resolved)
                | (Failed, Unloading | Unloaded | Validated)
        )
    }

    /// Validates and returns `next` or a structured [`ModError::InvalidTransition`].
    pub fn transition(self, mod_id: &ModId, next: Self) -> ModResult<Self> {
        if self.can_transition_to(next) {
            Ok(next)
        } else {
            Err(ModError::InvalidTransition {
                mod_id: mod_id.clone(),
                from: self,
                to: next,
            })
        }
    }
}

/// Immutable diagnostic record emitted whenever a mod transitions state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModLifecycleEvent {
    /// Affected mod ID.
    pub mod_id: ModId,
    /// Previous state.
    pub from: ModState,
    /// New state.
    pub to: ModState,
    /// Optional sanitized diagnostic detail (e.g., failure summary).
    pub reason: Option<String>,
}
