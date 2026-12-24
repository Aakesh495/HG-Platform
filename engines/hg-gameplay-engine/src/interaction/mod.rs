//! Generic interaction framework using validated entity/resource handles.

use std::collections::BTreeMap;

use hg_entity::EntityId;
use hg_resource::AssetId;
use serde::{Deserialize, Serialize};

use crate::error::{GameplayError, GameplayResult};
use crate::player::PlayerId;

/// Monotonic unique handle for an interaction request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct InteractionId(pub u64);

/// Generic interaction category.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InteractionKind {
    /// Inspect or examine target.
    Inspect,
    /// Activate or toggle target.
    Use,
    /// Collect or acquire target.
    Collect,
    /// Generic custom interaction tag.
    Custom(u32),
}

/// Target reference strictly typed to validated HG engine handles (zero raw pointers).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum InteractionTarget {
    /// World-scoped generational entity handle.
    Entity {
        /// Target entity.
        entity_id: EntityId,
    },
    /// Stable logical resource handle.
    Resource {
        /// Target asset ID.
        asset_id: AssetId,
    },
}

/// Permission policy controlling who may perform an interaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InteractionPermission {
    /// Any valid player within range.
    Anyone,
    /// Only the explicitly specified owner player.
    OwnerOnly(PlayerId),
    /// Interaction disabled / locked.
    Denied,
}

/// Validated interaction request submitted by an actor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InteractionRequest {
    /// Actor submitting the request.
    pub actor: PlayerId,
    /// Target handle.
    pub target: InteractionTarget,
    /// Action category.
    pub kind: InteractionKind,
    /// Actor-to-target distance in meters (verified against `max_range_m`).
    pub distance_m: f64,
    /// Whether the target is currently available/alive.
    pub target_available: bool,
    /// Target permission policy.
    pub permission: InteractionPermission,
}

/// Explicit outcome of an interaction attempt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InteractionOutcome {
    /// Interaction succeeded and committed.
    Completed {
        /// Request ID.
        id: InteractionId,
    },
    /// Interaction cancelled cleanly (e.g., by an authorized script hook).
    Cancelled {
        /// Request ID.
        id: InteractionId,
        /// Redacted reason.
        reason: String,
    },
}

/// Manages interaction validation, range checks, permissions, and deterministic tick cooldowns.
#[derive(Debug)]
pub struct InteractionManager {
    next_id: u64,
    max_range_m: f64,
    cooldown_ticks: u64,
    cooldowns: BTreeMap<(PlayerId, InteractionKindTag), u64>,
    rejected_count: u64,
    completed_count: u64,
    cancelled_count: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct InteractionKindTag(u64);

impl From<InteractionKind> for InteractionKindTag {
    fn from(k: InteractionKind) -> Self {
        match k {
            InteractionKind::Inspect => Self(1),
            InteractionKind::Use => Self(2),
            InteractionKind::Collect => Self(3),
            InteractionKind::Custom(c) => Self(100 + u64::from(c)),
        }
    }
}

impl InteractionManager {
    /// Creates an interaction manager with default range and tick-based cooldown.
    pub fn new(max_range_m: f64, cooldown_ticks: u64) -> Self {
        Self {
            next_id: 1,
            max_range_m: max_range_m.max(0.5),
            cooldown_ticks,
            cooldowns: BTreeMap::new(),
            rejected_count: 0,
            completed_count: 0,
            cancelled_count: 0,
        }
    }

    /// Validates range, finiteness, target availability, permissions, and cooldowns without
    /// mutating state yet; commits cooldown on `Ok(InteractionOutcome::Completed { .. })`.
    pub fn execute(
        &mut self,
        req: &InteractionRequest,
        current_tick: u64,
        cancelled_reason: Option<String>,
    ) -> GameplayResult<InteractionOutcome> {
        if !req.distance_m.is_finite() || req.distance_m < 0.0 || req.distance_m > self.max_range_m
        {
            self.rejected_count = self.rejected_count.saturating_add(1);
            return Err(GameplayError::InteractionRejected(format!(
                "distance {:.2}m outside allowed range [0.0, {:.2}]m",
                req.distance_m, self.max_range_m
            )));
        }
        if !req.target_available {
            self.rejected_count = self.rejected_count.saturating_add(1);
            return Err(GameplayError::InteractionRejected(
                "target is unavailable or destroyed".to_owned(),
            ));
        }
        match req.permission {
            InteractionPermission::Anyone => {}
            InteractionPermission::OwnerOnly(owner) if owner == req.actor => {}
            InteractionPermission::OwnerOnly(_) | InteractionPermission::Denied => {
                self.rejected_count = self.rejected_count.saturating_add(1);
                return Err(GameplayError::InteractionRejected(
                    "actor lacks permission to interact with target".to_owned(),
                ));
            }
        }
        let cd_key = (req.actor, InteractionKindTag::from(req.kind));
        if let Some(&ready_at) = self.cooldowns.get(&cd_key) {
            if current_tick < ready_at {
                self.rejected_count = self.rejected_count.saturating_add(1);
                return Err(GameplayError::InteractionRejected(format!(
                    "interaction on cooldown until tick {ready_at}"
                )));
            }
        }

        let id = InteractionId(self.next_id);
        self.next_id = self.next_id.saturating_add(1);

        if let Some(reason) = cancelled_reason {
            self.cancelled_count = self.cancelled_count.saturating_add(1);
            return Ok(InteractionOutcome::Cancelled { id, reason });
        }

        if self.cooldown_ticks > 0 {
            self.cooldowns
                .insert(cd_key, current_tick.saturating_add(self.cooldown_ticks));
        }
        self.completed_count = self.completed_count.saturating_add(1);
        Ok(InteractionOutcome::Completed { id })
    }

    /// Total rejected interactions.
    pub const fn rejected_count(&self) -> u64 {
        self.rejected_count
    }

    /// Total completed interactions.
    pub const fn completed_count(&self) -> u64 {
        self.completed_count
    }

    /// Total cancelled interactions.
    pub const fn cancelled_count(&self) -> u64 {
        self.cancelled_count
    }
}
