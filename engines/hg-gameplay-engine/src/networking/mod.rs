//! Networking boundary primitives integrating with `hg-networking`.
//!
//! ## Honest Security & Scope Note
//! This module provides validated command envelopes, authority checks, stale-state rejection,
//! reconciliation outcomes, and bounded `hg_networking::Packet` framing (`MessageType::Payload`).
//! It does **not** implement live internet multiplayer replication or override Phase 9's
//! transport limitations (plain TCP/UDP remain unencrypted).

use hg_networking::{AuthorityRole, DeliveryMode, MessageType, Packet, PROTOCOL_VERSION};
use serde::{Deserialize, Serialize};

use crate::error::{GameplayError, GameplayResult};
use crate::player::{PlayerId, PlayerInputCommand};
use crate::state::GameStateVersion;

/// Hard maximum encoded size of one gameplay network envelope (`64 KiB`).
pub const MAX_GAMEPLAY_NET_BYTES: usize = 64 * 1024;
/// Magic prefix identifying HG Gameplay Engine payloads inside `MessageType::Payload`.
pub const GAMEPLAY_NET_MAGIC: [u8; 4] = *b"HGGP";

/// Validated gameplay command envelope sent from a client to an authoritative server.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameplayCommandEnvelope {
    /// Expected authoritative state version when the command was generated.
    pub base_state_version: GameStateVersion,
    /// Calling player ID.
    pub sender: PlayerId,
    /// Command payload.
    pub command: GameplayCommand,
}

/// Supported authoritative gameplay command variants.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum GameplayCommand {
    /// Sequence-numbered movement/orientation input.
    PlayerInput(PlayerInputCommand),
    /// Request to inspect/use/collect a resource or entity.
    Interact {
        /// Numeric interaction kind code.
        kind_code: u32,
        /// Target raw entity packed key or resource tag.
        target_tag: String,
    },
}

/// Authoritative state header pushed by server to clients for reconciliation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthoritativeStateHeader {
    /// Authoritative simulation tick.
    pub simulation_tick: u64,
    /// Monotonic state version.
    pub state_version: GameStateVersion,
    /// Latest acknowledged player input sequence.
    pub ack_input_sequence: u64,
}

/// Result of comparing a client's predicted state against an authoritative header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReconciliationOutcome {
    /// Prediction matches authoritative state version.
    Accepted,
    /// Client lagged behind or diverged; must snap/replay from authoritative state.
    ReconcileRequired {
        /// Authoritative state version to align to.
        target_version: GameStateVersion,
    },
    /// Packet is older than already applied state and must be ignored.
    StaleIgnored,
}

/// Validates incoming gameplay commands against authority role, ownership, and state freshness.
#[derive(Debug)]
pub struct AuthoritativeCommandValidator {
    role: AuthorityRole,
    max_version_lag: u64,
    rejected_commands: u64,
}

impl AuthoritativeCommandValidator {
    /// Creates a validator enforcing `role` and maximum allowed `base_state_version` lag.
    pub fn new(role: AuthorityRole, max_version_lag: u64) -> Self {
        Self {
            role,
            max_version_lag,
            rejected_commands: 0,
        }
    }

    /// Validates an incoming command envelope before applying it to live simulation state.
    pub fn validate(
        &mut self,
        authenticated_player: PlayerId,
        current_version: GameStateVersion,
        env: &GameplayCommandEnvelope,
    ) -> GameplayResult<()> {
        if self.role == AuthorityRole::ClientPredicted {
            self.rejected_commands += 1;
            return Err(GameplayError::NetworkingError(
                "client-predicted endpoint cannot accept authoritative remote commands".to_owned(),
            ));
        }
        if env.sender != authenticated_player {
            self.rejected_commands += 1;
            return Err(GameplayError::OwnershipDenied {
                actor: authenticated_player.to_string(),
                reason: format!(
                    "command sender '{}' does not match authenticated peer",
                    env.sender
                ),
            });
        }
        if env.base_state_version.0 > current_version.0 {
            self.rejected_commands += 1;
            return Err(GameplayError::StaleVersion {
                got: env.base_state_version.0,
                expected: current_version.0,
            });
        }
        let lag = current_version.0.saturating_sub(env.base_state_version.0);
        if lag > self.max_version_lag {
            self.rejected_commands += 1;
            return Err(GameplayError::StaleVersion {
                got: env.base_state_version.0,
                expected: current_version.0.saturating_sub(self.max_version_lag),
            });
        }
        match &env.command {
            GameplayCommand::PlayerInput(input) => {
                if input.player_id != authenticated_player {
                    self.rejected_commands += 1;
                    return Err(GameplayError::OwnershipDenied {
                        actor: authenticated_player.to_string(),
                        reason: "player_id inside command does not match authenticated sender"
                            .to_owned(),
                    });
                }
                if let Err(e) = input.validate() {
                    self.rejected_commands += 1;
                    return Err(e);
                }
            }
            GameplayCommand::Interact { target_tag, .. } => {
                if target_tag.is_empty()
                    || target_tag.len() > 128
                    || target_tag.chars().any(char::is_control)
                {
                    self.rejected_commands += 1;
                    return Err(GameplayError::InvalidCommand(
                        "invalid interaction target_tag".to_owned(),
                    ));
                }
            }
        }
        Ok(())
    }

    /// Evaluates reconciliation between a client's applied version and an incoming server header.
    pub fn evaluate_reconciliation(
        applied_version: GameStateVersion,
        incoming: &AuthoritativeStateHeader,
    ) -> ReconciliationOutcome {
        if incoming.state_version < applied_version {
            ReconciliationOutcome::StaleIgnored
        } else if incoming.state_version == applied_version {
            ReconciliationOutcome::Accepted
        } else {
            ReconciliationOutcome::ReconcileRequired {
                target_version: incoming.state_version,
            }
        }
    }

    /// Encodes a command envelope into a bounded `hg_networking::Packet` (`MessageType::Payload`).
    pub fn encode_command_packet(
        sequence: u32,
        env: &GameplayCommandEnvelope,
    ) -> GameplayResult<Packet> {
        let json = serde_json::to_vec(env)
            .map_err(|e| GameplayError::NetworkingError(format!("encode failed: {e}")))?;
        let mut payload = Vec::with_capacity(GAMEPLAY_NET_MAGIC.len() + json.len());
        payload.extend_from_slice(&GAMEPLAY_NET_MAGIC);
        payload.extend_from_slice(&json);
        if payload.len() > MAX_GAMEPLAY_NET_BYTES {
            return Err(GameplayError::NetworkingError(format!(
                "gameplay packet size {} exceeds limit {MAX_GAMEPLAY_NET_BYTES}",
                payload.len()
            )));
        }
        Ok(Packet::new(
            PROTOCOL_VERSION,
            DeliveryMode::ReliableOrdered,
            MessageType::Payload,
            sequence,
            payload,
        ))
    }

    /// Decodes and validates a gameplay command packet from `hg_networking::Packet`.
    pub fn decode_command_packet(packet: &Packet) -> GameplayResult<GameplayCommandEnvelope> {
        if packet.header.message_type != MessageType::Payload {
            return Err(GameplayError::NetworkingError(
                "unexpected packet message_type for gameplay command".to_owned(),
            ));
        }
        if packet.payload.len() < GAMEPLAY_NET_MAGIC.len()
            || packet.payload.len() > MAX_GAMEPLAY_NET_BYTES
        {
            return Err(GameplayError::NetworkingError(
                "gameplay packet payload length out of bounds".to_owned(),
            ));
        }
        if packet.payload[..4] != GAMEPLAY_NET_MAGIC {
            return Err(GameplayError::NetworkingError(
                "invalid gameplay packet magic header".to_owned(),
            ));
        }
        serde_json::from_slice(&packet.payload[4..])
            .map_err(|e| GameplayError::NetworkingError(format!("decode failed: {e}")))
    }

    /// Total commands rejected by validation.
    pub const fn rejected_commands(&self) -> u64 {
        self.rejected_commands
    }
}
