//! Multiplayer synchronization primitives integrating with `hg-entity`, `hg-world`,
//! `hg-physics`, and `hg-resource` without imposing gameplay assumptions.

use std::collections::{HashMap, VecDeque};
use std::time::Duration;

use hg_entity::{EntityId, EntityWorldId};
use hg_physics::{PhysicsTransform, Quat, Vec3};
use hg_resource::AssetId;
use hg_world::ChunkCoord;
use serde::{Deserialize, Serialize};

use crate::error::{NetworkError, NetworkResult};

/// Fixed-rate network replication tick accumulator.
#[derive(Debug, Clone)]
pub struct NetworkTick {
    tick_interval: Duration,
    accumulator: Duration,
    current_tick: u64,
}

impl NetworkTick {
    /// Creates a tick scheduler firing at `tick_hz` (clamped to `1..=240`).
    pub fn new(tick_hz: u32) -> Self {
        let hz = tick_hz.clamp(1, 240);
        Self {
            tick_interval: Duration::from_secs_f64(1.0 / f64::from(hz)),
            accumulator: Duration::ZERO,
            current_tick: 0,
        }
    }

    /// Advances the accumulator by `dt`, returning the number of ticks due (capped at `8`).
    pub fn advance(&mut self, dt: Duration) -> u32 {
        self.accumulator = self.accumulator.saturating_add(dt);
        let mut fired = 0u32;
        while self.accumulator >= self.tick_interval && fired < 8 {
            self.accumulator = self.accumulator.saturating_sub(self.tick_interval);
            self.current_tick = self.current_tick.saturating_add(1);
            fired += 1;
        }
        // Prevent spiral-of-death catch-up spikes.
        if fired == 8 {
            self.accumulator = Duration::ZERO;
        }
        fired
    }

    /// Latest emitted network tick index.
    pub const fn current_tick(&self) -> u64 {
        self.current_tick
    }
}

/// Authority model assigned to a replicated entity or simulation domain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthorityRole {
    /// Server owns canonical state; clients interpolate or reconcile.
    ServerAuthoritative,
    /// Client predicts locally pending authoritative server acknowledgement.
    ClientPredicted,
    /// Local-only non-replicated entity.
    LocalOnly,
}

/// Stable cross-peer identifier mapped to a world-scoped local `hg_entity::EntityId`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct NetEntityId(pub u64);

/// Bidirectional mapping between [`NetEntityId`] and world-scoped `hg_entity::EntityId`.
///
/// Rejects handles belonging to a different [`EntityWorldId`].
#[derive(Debug)]
pub struct EntityIdMap {
    world_id: EntityWorldId,
    next_net_id: u64,
    net_to_local: HashMap<NetEntityId, EntityId>,
    local_to_net: HashMap<EntityId, NetEntityId>,
}

impl EntityIdMap {
    /// Creates a mapping strictly bound to `world_id`.
    pub fn new(world_id: EntityWorldId) -> Self {
        Self {
            world_id,
            next_net_id: 1,
            net_to_local: HashMap::new(),
            local_to_net: HashMap::new(),
        }
    }

    /// Assigns a new [`NetEntityId`] to `local` (or returns its existing mapping).
    pub fn bind_auto(&mut self, local: EntityId) -> NetworkResult<NetEntityId> {
        self.validate_world(local)?;
        if let Some(&existing) = self.local_to_net.get(&local) {
            return Ok(existing);
        }
        let net = NetEntityId(self.next_net_id);
        self.next_net_id = self.next_net_id.saturating_add(1);
        self.net_to_local.insert(net, local);
        self.local_to_net.insert(local, net);
        Ok(net)
    }

    /// Binds an explicit server-assigned [`NetEntityId`] to `local`.
    pub fn bind_explicit(&mut self, net: NetEntityId, local: EntityId) -> NetworkResult<()> {
        self.validate_world(local)?;
        if let Some(prev) = self.net_to_local.insert(net, local) {
            self.local_to_net.remove(&prev);
        }
        if let Some(prev_net) = self.local_to_net.insert(local, net) {
            if prev_net != net {
                self.net_to_local.remove(&prev_net);
            }
        }
        Ok(())
    }

    /// Looks up the local handle for `net`.
    pub fn get_local(&self, net: NetEntityId) -> Option<EntityId> {
        self.net_to_local.get(&net).copied()
    }

    /// Looks up the network ID for `local`.
    pub fn get_net(&self, local: EntityId) -> Option<NetEntityId> {
        self.local_to_net.get(&local).copied()
    }

    /// Removes a mapping by network ID.
    pub fn unbind_net(&mut self, net: NetEntityId) -> Option<EntityId> {
        let local = self.net_to_local.remove(&net)?;
        self.local_to_net.remove(&local);
        Some(local)
    }

    /// Removes a mapping by local entity ID.
    pub fn unbind_local(&mut self, local: EntityId) -> Option<NetEntityId> {
        let net = self.local_to_net.remove(&local)?;
        self.net_to_local.remove(&net);
        Some(net)
    }

    /// Total mapped entities.
    pub fn len(&self) -> usize {
        self.net_to_local.len()
    }

    /// Returns `true` when no entities are mapped.
    pub fn is_empty(&self) -> bool {
        self.net_to_local.is_empty()
    }

    fn validate_world(&self, local: EntityId) -> NetworkResult<()> {
        if local.world_id() != self.world_id {
            return Err(NetworkError::Sync(format!(
                "cross-world EntityId rejected (expected world {}, got {})",
                self.world_id.raw(),
                local.world_id().raw()
            )));
        }
        Ok(())
    }
}

/// Serializable physics transform payload synced from `hg_physics::PhysicsTransform`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransformSnapshot {
    /// World-space translation `[x, y, z]`.
    pub position: [f64; 3],
    /// Unit orientation quaternion `[x, y, z, w]`.
    pub rotation: [f64; 4],
}

impl TransformSnapshot {
    /// Converts from an `hg_physics::PhysicsTransform`.
    pub fn from_physics(t: PhysicsTransform) -> Self {
        Self {
            position: [t.position.x, t.position.y, t.position.z],
            rotation: [t.rotation.x, t.rotation.y, t.rotation.z, t.rotation.w],
        }
    }

    /// Validates finiteness and converts back to `hg_physics::PhysicsTransform`.
    pub fn to_physics(self) -> NetworkResult<PhysicsTransform> {
        if !self
            .position
            .iter()
            .chain(self.rotation.iter())
            .all(|v| v.is_finite())
        {
            return Err(NetworkError::MalformedPacket(
                "non-finite transform coordinate".to_owned(),
            ));
        }
        Ok(PhysicsTransform {
            position: Vec3::new(self.position[0], self.position[1], self.position[2]),
            rotation: Quat {
                x: self.rotation[0],
                y: self.rotation[1],
                z: self.rotation[2],
                w: self.rotation[3],
            },
        })
    }

    /// Linearly interpolates position and normalized-lerps rotation (`t` clamped to `[0, 1]`).
    pub fn interpolate(a: Self, b: Self, t: f64) -> Self {
        let s = t.clamp(0.0, 1.0);
        let pos = [
            a.position[0] + (b.position[0] - a.position[0]) * s,
            a.position[1] + (b.position[1] - a.position[1]) * s,
            a.position[2] + (b.position[2] - a.position[2]) * s,
        ];
        // Ensure shortest-path hemisphere sign for rotation nlerp.
        let dot = a.rotation[0] * b.rotation[0]
            + a.rotation[1] * b.rotation[1]
            + a.rotation[2] * b.rotation[2]
            + a.rotation[3] * b.rotation[3];
        let sign = if dot < 0.0 { -1.0 } else { 1.0 };
        let mut r = [
            a.rotation[0] + (b.rotation[0] * sign - a.rotation[0]) * s,
            a.rotation[1] + (b.rotation[1] * sign - a.rotation[1]) * s,
            a.rotation[2] + (b.rotation[2] * sign - a.rotation[2]) * s,
            a.rotation[3] + (b.rotation[3] * sign - a.rotation[3]) * s,
        ];
        let norm = (r[0] * r[0] + r[1] * r[1] + r[2] * r[2] + r[3] * r[3]).sqrt();
        if norm > 1e-12 {
            for c in &mut r {
                *c /= norm;
            }
        } else {
            r = [0.0, 0.0, 0.0, 1.0];
        }
        Self {
            position: pos,
            rotation: r,
        }
    }
}

/// Networked reference to a loaded chunk coordinate (`hg-world`), containing zero OS paths.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChunkSyncRef {
    /// Chunk X/Z coordinate.
    pub coord: ChunkCoord,
    /// Content revision number.
    pub revision: u32,
}

/// Networked reference to a stable content-hashed asset (`hg-resource`), zero path leakage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetSyncRef {
    /// Stable 128-bit `hg_resource::AssetId`.
    pub asset_id: AssetId,
    /// Expected asset version.
    pub version: u64,
}

/// Single replicated entity snapshot emitted at a specific server tick.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntitySnapshot {
    /// Authoritative simulation tick.
    pub tick: u64,
    /// Replicated entity identifier.
    pub net_id: NetEntityId,
    /// Authority assignment.
    pub authority: AuthorityRole,
    /// World transform.
    pub transform: TransformSnapshot,
}

/// Compact delta payload representing a position change relative to a baseline tick.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransformDelta {
    /// Baseline tick referenced by this delta.
    pub base_tick: u64,
    /// Target tick produced when applied.
    pub target_tick: u64,
    /// Replicated entity ID.
    pub net_id: NetEntityId,
    /// Position offset `[dx, dy, dz]`.
    pub delta_pos: [f64; 3],
    /// Updated orientation quaternion.
    pub rotation: [f64; 4],
}

/// Extensible delta encoder/decoder interface for state replication.
pub trait DeltaCodec<State, Delta> {
    /// Encodes the difference between `baseline` and `target`.
    fn encode_delta(&self, baseline: &State, target: &State) -> NetworkResult<Delta>;
    /// Reconstructs `target` from `baseline` and `delta`.
    fn apply_delta(&self, baseline: &State, delta: &Delta) -> NetworkResult<State>;
}

/// Default delta codec for [`EntitySnapshot`] transforms.
#[derive(Debug, Default, Clone, Copy)]
pub struct SnapshotDeltaCodec;

impl DeltaCodec<EntitySnapshot, TransformDelta> for SnapshotDeltaCodec {
    fn encode_delta(
        &self,
        baseline: &EntitySnapshot,
        target: &EntitySnapshot,
    ) -> NetworkResult<TransformDelta> {
        if baseline.net_id != target.net_id {
            return Err(NetworkError::Sync(
                "delta baseline net_id mismatch".to_owned(),
            ));
        }
        Ok(TransformDelta {
            base_tick: baseline.tick,
            target_tick: target.tick,
            net_id: target.net_id,
            delta_pos: [
                target.transform.position[0] - baseline.transform.position[0],
                target.transform.position[1] - baseline.transform.position[1],
                target.transform.position[2] - baseline.transform.position[2],
            ],
            rotation: target.transform.rotation,
        })
    }

    fn apply_delta(
        &self,
        baseline: &EntitySnapshot,
        delta: &TransformDelta,
    ) -> NetworkResult<EntitySnapshot> {
        if baseline.net_id != delta.net_id || baseline.tick != delta.base_tick {
            return Err(NetworkError::Sync(
                "delta baseline tick/id mismatch".to_owned(),
            ));
        }
        let transform = TransformSnapshot {
            position: [
                baseline.transform.position[0] + delta.delta_pos[0],
                baseline.transform.position[1] + delta.delta_pos[1],
                baseline.transform.position[2] + delta.delta_pos[2],
            ],
            rotation: delta.rotation,
        };
        // Validate finiteness before returning.
        let _ = transform.to_physics()?;
        Ok(EntitySnapshot {
            tick: delta.target_tick,
            net_id: baseline.net_id,
            authority: baseline.authority,
            transform,
        })
    }
}

/// Bounded ring buffer supporting smooth snapshot interpolation between ticks.
#[derive(Debug)]
pub struct SnapshotBuffer {
    capacity: usize,
    snapshots: VecDeque<EntitySnapshot>,
}

impl SnapshotBuffer {
    /// Creates a new bounded interpolation buffer (clamped to `2..=128`).
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.clamp(2, 128);
        Self {
            capacity: cap,
            snapshots: VecDeque::with_capacity(cap),
        }
    }

    /// Inserts a snapshot in tick order, dropping duplicates or older-than-window entries.
    pub fn push(&mut self, snap: EntitySnapshot) {
        if let Some(last) = self.snapshots.back() {
            if snap.tick <= last.tick {
                return;
            }
        }
        if self.snapshots.len() >= self.capacity {
            self.snapshots.pop_front();
        }
        self.snapshots.push_back(snap);
    }

    /// Samples an interpolated transform at fractional `render_tick`.
    pub fn sample(&self, render_tick: f64) -> Option<TransformSnapshot> {
        let first = self.snapshots.front()?;
        let last = self.snapshots.back()?;
        if render_tick <= first.tick as f64 {
            return Some(first.transform);
        }
        if render_tick >= last.tick as f64 {
            return Some(last.transform);
        }
        for pair in self.snapshots.iter().zip(self.snapshots.iter().skip(1)) {
            let (a, b) = pair;
            if render_tick >= a.tick as f64 && render_tick <= b.tick as f64 {
                let span = (b.tick - a.tick) as f64;
                let t = if span > 0.0 {
                    (render_tick - a.tick as f64) / span
                } else {
                    0.0
                };
                return Some(TransformSnapshot::interpolate(a.transform, b.transform, t));
            }
        }
        Some(last.transform)
    }

    /// Number of snapshots currently buffered.
    pub fn len(&self) -> usize {
        self.snapshots.len()
    }

    /// Returns `true` when empty.
    pub fn is_empty(&self) -> bool {
        self.snapshots.is_empty()
    }
}

/// Extension point for client-side prediction of local inputs.
pub trait PredictionHook<Input, State> {
    /// Applies one predicted local input step onto `state`.
    fn predict(&mut self, state: &mut State, input: &Input);
}

/// Extension point for server-authoritative reconciliation (accounting for approximate cross-CPU float math).
pub trait ReconciliationHook<State> {
    /// Reconciles local predicted `local_state` against `authoritative_state` if divergence exceeds tolerance.
    fn reconcile(&mut self, local_state: &mut State, authoritative_state: &State) -> bool;
}
