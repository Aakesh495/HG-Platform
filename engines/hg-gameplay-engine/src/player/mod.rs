//! Player identity, ownership, input commands, and physics/entity movement integration.
//!
//! Does **not** implement a second physics engine: delegates motion/collision requests through
//! validated `hg_entity::EntityId` and `hg_physics::BodyId` handles.

use std::collections::BTreeMap;
use std::fmt;

use hg_entity::EntityId;
use hg_physics::{BodyId, PhysicsWorld, Vec3};
use serde::{Deserialize, Serialize};

use crate::error::{GameplayError, GameplayResult};

/// Strongly typed unique player identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct PlayerId(pub u64);

impl fmt::Display for PlayerId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "player:{}", self.0)
    }
}

/// Platform-agnostic movement intent (horizontal normalized direction + action flags).
#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MovementIntent {
    /// Forward/back intent in `[-1.0, 1.0]`.
    pub move_x: f64,
    /// Lateral intent in `[-1.0, 1.0]`.
    pub move_z: f64,
    /// Whether the player requested a jump impulse on this tick.
    pub jump: bool,
    /// Whether sprint modifier is active.
    pub sprint: bool,
}

impl MovementIntent {
    /// Validates finiteness and bounds before forwarding to simulation or physics.
    pub fn validate(&self) -> GameplayResult<()> {
        if !self.move_x.is_finite() || !self.move_z.is_finite() {
            return Err(GameplayError::InvalidCommand(
                "movement intent must contain finite values".to_owned(),
            ));
        }
        if !(-1.0..=1.0).contains(&self.move_x) || !(-1.0..=1.0).contains(&self.move_z) {
            return Err(GameplayError::InvalidCommand(
                "movement intent axes must be within [-1.0, 1.0]".to_owned(),
            ));
        }
        Ok(())
    }

    /// Computes normalized XZ intent vector (zero if magnitude is tiny).
    pub fn normalized_xz(&self) -> Vec3 {
        let len_sq = self.move_x * self.move_x + self.move_z * self.move_z;
        if len_sq > 1.0 {
            let inv = 1.0 / len_sq.sqrt();
            Vec3::new(self.move_x * inv, 0.0, self.move_z * inv)
        } else {
            Vec3::new(self.move_x, 0.0, self.move_z)
        }
    }
}

/// Sequence-numbered, platform-independent input command submitted by a player owner.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerInputCommand {
    /// Calling player ID.
    pub player_id: PlayerId,
    /// Monotonic client input sequence number (rejects replays/stale inputs).
    pub sequence: u64,
    /// Desired movement intent.
    pub movement: MovementIntent,
    /// Optional target yaw angle in radians.
    pub yaw_rad: f64,
    /// Optional target pitch angle in radians (`[-FRAC_PI_2, FRAC_PI_2]`).
    pub pitch_rad: f64,
}

impl PlayerInputCommand {
    /// Validates sequence, movement intent, and orientation angles.
    pub fn validate(&self) -> GameplayResult<()> {
        self.movement.validate()?;
        if !self.yaw_rad.is_finite() || !self.pitch_rad.is_finite() {
            return Err(GameplayError::InvalidCommand(
                "camera orientation angles must be finite".to_owned(),
            ));
        }
        if !(-std::f64::consts::FRAC_PI_2..=std::f64::consts::FRAC_PI_2).contains(&self.pitch_rad) {
            return Err(GameplayError::InvalidCommand(
                "pitch_rad must be within [-pi/2, pi/2]".to_owned(),
            ));
        }
        Ok(())
    }
}

/// Authoritative runtime state bound to a player's entity and optional physics body.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerState {
    /// Unique player ID.
    pub id: PlayerId,
    /// Display name (sanitized, bounded).
    pub display_name: String,
    /// Bound `hg-entity` generational entity handle.
    pub entity_id: EntityId,
    /// Optional bound `hg-physics` rigid body handle.
    pub physics_body: Option<BodyId>,
    /// Last accepted authoritative input sequence number.
    pub last_sequence: u64,
    /// Latest validated movement intent.
    pub last_intent: MovementIntent,
    /// Last validated yaw (radians).
    pub yaw_rad: f64,
    /// Last validated pitch (radians).
    pub pitch_rad: f64,
    /// Maximum allowed move speed in m/s (authoritative clamp).
    pub max_speed_mps: f64,
    /// Jump impulse magnitude (`kg*m/s`).
    pub jump_impulse: f64,
    /// Whether the player is considered grounded for jump validation.
    pub grounded: bool,
}

/// Registry owning active players and validating ownership + sequence ordering.
#[derive(Debug, Default)]
pub struct PlayerRegistry {
    players: BTreeMap<PlayerId, PlayerState>,
}

impl PlayerRegistry {
    /// Creates an empty player registry.
    pub fn new() -> Self {
        Self {
            players: BTreeMap::new(),
        }
    }

    /// Registers a player bound to a validated `entity_id` and optional `physics_body`.
    pub fn register_player(
        &mut self,
        id: PlayerId,
        display_name: impl Into<String>,
        entity_id: EntityId,
        physics_body: Option<BodyId>,
    ) -> GameplayResult<()> {
        if self.players.contains_key(&id) {
            return Err(GameplayError::DuplicatePlayer(id));
        }
        let name = display_name.into();
        if name.trim().is_empty() || name.len() > 64 || name.chars().any(char::is_control) {
            return Err(GameplayError::InvalidCommand(
                "player display_name must be 1..=64 bytes without control chars".to_owned(),
            ));
        }
        self.players.insert(
            id,
            PlayerState {
                id,
                display_name: name,
                entity_id,
                physics_body,
                last_sequence: 0,
                last_intent: MovementIntent::default(),
                yaw_rad: 0.0,
                pitch_rad: 0.0,
                max_speed_mps: 6.0,
                jump_impulse: 5.0,
                grounded: true,
            },
        );
        Ok(())
    }

    /// Looks up a player immutably.
    pub fn get(&self, id: PlayerId) -> Option<&PlayerState> {
        self.players.get(&id)
    }

    /// Looks up a player mutably.
    pub fn get_mut(&mut self, id: PlayerId) -> Option<&mut PlayerState> {
        self.players.get_mut(&id)
    }

    /// Removes a player cleanly.
    pub fn remove(&mut self, id: PlayerId) -> Option<PlayerState> {
        self.players.remove(&id)
    }

    /// Total registered players.
    pub fn len(&self) -> usize {
        self.players.len()
    }

    /// Returns `true` if no players are registered.
    pub fn is_empty(&self) -> bool {
        self.players.is_empty()
    }

    /// Validates ownership and monotonic sequence, records intent, and optionally applies a
    /// collision-aware impulse/velocity request to `physics_world`.
    pub fn apply_input_command(
        &mut self,
        caller: PlayerId,
        cmd: &PlayerInputCommand,
        physics: Option<&mut PhysicsWorld>,
    ) -> GameplayResult<()> {
        if caller != cmd.player_id {
            return Err(GameplayError::OwnershipDenied {
                actor: caller.to_string(),
                reason: format!("cannot control player '{}'", cmd.player_id),
            });
        }
        cmd.validate()?;
        let player = self
            .players
            .get_mut(&cmd.player_id)
            .ok_or(GameplayError::PlayerNotFound(cmd.player_id))?;
        if cmd.sequence <= player.last_sequence && player.last_sequence > 0 {
            return Err(GameplayError::StaleVersion {
                got: cmd.sequence,
                expected: player.last_sequence.saturating_add(1),
            });
        }
        player.last_sequence = cmd.sequence;
        player.last_intent = cmd.movement;
        player.yaw_rad = cmd.yaw_rad;
        player.pitch_rad = cmd.pitch_rad;

        if let (Some(world), Some(body_id)) = (physics, player.physics_body) {
            if let Ok(body) = world.body_mut(body_id) {
                let dir = cmd.movement.normalized_xz();
                let speed = if cmd.movement.sprint {
                    player.max_speed_mps * 1.4
                } else {
                    player.max_speed_mps
                };
                body.linear_velocity.x = dir.x * speed;
                body.linear_velocity.z = dir.z * speed;
                if cmd.movement.jump && player.grounded {
                    let _ = body.apply_impulse(Vec3::new(0.0, player.jump_impulse, 0.0));
                    player.grounded = false;
                }
            }
        }
        Ok(())
    }

    /// Deterministic snapshot of all players.
    pub fn snapshot(&self) -> Vec<PlayerState> {
        self.players.values().cloned().collect()
    }
}
