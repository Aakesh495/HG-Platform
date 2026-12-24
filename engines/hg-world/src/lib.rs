//! # `hg-world` — HG World Engine
//!
//! Safe (`#![forbid(unsafe_code)]`), `LGPL-3.0-or-later` voxel/chunk world container integrating:
//! - [`hg_chunk_store`] for optional durable sector-based chunk persistence.
//! - [`hg_entity`] via concrete [`WorldEntityHook`] implementing `hg_entity::WorldContextHook`.
//! - [`hg_physics`] via concrete [`WorldPhysicsHook`] implementing `hg_physics::PhysicsWorldHook`.
//! - [`hg_core`] via [`WorldEngineSubsystem`] implementing `hg_core::Subsystem`.
//!
//! ## Licensing Boundary
//! Licensed under `LGPL-3.0-or-later`. MIT-licensed launcher crates (`apps/hg-launcher`,
//! `crates/*`, `runtimes/hg-native-client`) must never depend on `hg-world`.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod mc_world;

use std::any::Any;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hg_chunk_store::Key as ChunkStoreKey;
use hg_core::{EngineResult, Subsystem, SubsystemContext, SubsystemDescriptor, SubsystemId};
use hg_entity::{EntityResult, EntityWorld, EntityWorldId, WorldContextHook};
use hg_performance::Gauge;
use hg_physics::{PhysicsResult, PhysicsWorld, PhysicsWorldHook, PhysicsWorldId};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Stable [`SubsystemId`] for mounting [`WorldEngineSubsystem`] into `hg-core::Engine`.
pub const WORLD_ENGINE_SUBSYSTEM_ID: SubsystemId = SubsystemId::new("hg_world_engine");

/// Edge dimension of a single cubic chunk section (`16 × 16 × 16 = 4,096` voxels).
pub const CHUNK_SIZE: usize = 16;
/// Total voxels stored in one [`WorldChunk`].
pub const CHUNK_VOLUME: usize = CHUNK_SIZE * CHUNK_SIZE * CHUNK_SIZE;

/// Result alias for HG World Engine operations.
pub type WorldResult<T> = Result<T, WorldError>;

/// Structured world engine errors.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum WorldError {
    /// Local voxel coordinate fell outside `0..CHUNK_SIZE`.
    #[error("Voxel coordinate ({x}, {y}, {z}) out of bounds (0..{CHUNK_SIZE})")]
    VoxelOutOfBounds {
        /// Local X.
        x: usize,
        /// Local Y.
        y: usize,
        /// Local Z.
        z: usize,
    },
    /// Chunk payload byte slice length did not match `CHUNK_VOLUME * 2`.
    #[error("Invalid chunk payload length {got} (expected {expected})")]
    InvalidChunkPayload {
        /// Actual byte length.
        got: usize,
        /// Expected byte length.
        expected: usize,
    },
    /// Attempted to mutate a closed world.
    #[error("World '{0}' is closed")]
    WorldClosed(String),
}

/// Chunk coordinate `(cx, cz)` in world space (compatible with `hg_chunk_store::Key`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ChunkCoord {
    /// Chunk X index.
    pub x: i32,
    /// Chunk Z index.
    pub z: i32,
}

impl ChunkCoord {
    /// Constructs a new chunk coordinate.
    pub const fn new(x: i32, z: i32) -> Self {
        Self { x, z }
    }

    /// Converts to an `hg_chunk_store::Key` using `KIND_PART` section indexing.
    pub const fn to_store_key(self) -> ChunkStoreKey {
        ChunkStoreKey::chunk(self.x, self.z)
    }
}

/// Compact 16-bit voxel block identifier (`0` = air / empty).
pub type VoxelId = u16;

/// Dense cubic `16×16×16` chunk section with lossless little-endian serialization.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorldChunk {
    /// World chunk coordinate.
    pub coord: ChunkCoord,
    /// Voxel data indexed `x + z * 16 + y * 256`.
    voxels: Vec<VoxelId>,
    /// Marks chunks modified since last persistence flush.
    pub dirty: bool,
}

impl WorldChunk {
    /// Creates an empty air-filled chunk at `coord`.
    pub fn empty(coord: ChunkCoord) -> Self {
        Self {
            coord,
            voxels: vec![0u16; CHUNK_VOLUME],
            dirty: false,
        }
    }

    #[inline]
    fn linear_index(x: usize, y: usize, z: usize) -> WorldResult<usize> {
        if x >= CHUNK_SIZE || y >= CHUNK_SIZE || z >= CHUNK_SIZE {
            return Err(WorldError::VoxelOutOfBounds { x, y, z });
        }
        Ok(x + z * CHUNK_SIZE + y * CHUNK_SIZE * CHUNK_SIZE)
    }

    /// Reads the voxel ID at local `(x, y, z)`.
    pub fn get(&self, x: usize, y: usize, z: usize) -> WorldResult<VoxelId> {
        Ok(self.voxels[Self::linear_index(x, y, z)?])
    }

    /// Sets the voxel ID at local `(x, y, z)` and marks the chunk dirty.
    pub fn set(&mut self, x: usize, y: usize, z: usize, id: VoxelId) -> WorldResult<()> {
        let idx = Self::linear_index(x, y, z)?;
        self.voxels[idx] = id;
        self.dirty = true;
        Ok(())
    }

    /// Returns count of non-air (`!= 0`) voxels.
    pub fn solid_count(&self) -> usize {
        self.voxels.iter().filter(|&&v| v != 0).count()
    }

    /// Encodes voxel data as little-endian bytes for `hg-chunk-store` persistence.
    pub fn encode_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(CHUNK_VOLUME * 2);
        for &v in &self.voxels {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out
    }

    /// Decodes a chunk from little-endian bytes previously produced by [`Self::encode_bytes`].
    pub fn decode_bytes(coord: ChunkCoord, bytes: &[u8]) -> WorldResult<Self> {
        let expected = CHUNK_VOLUME * 2;
        if bytes.len() != expected {
            return Err(WorldError::InvalidChunkPayload {
                got: bytes.len(),
                expected,
            });
        }
        let mut voxels = Vec::with_capacity(CHUNK_VOLUME);
        for pair in bytes.as_chunks::<2>().0 {
            voxels.push(u16::from_le_bytes(*pair));
        }
        Ok(Self {
            coord,
            voxels,
            dirty: false,
        })
    }

    /// Estimated heap bytes held by this chunk.
    pub fn estimated_bytes(&self) -> u64 {
        (self.voxels.capacity() * std::mem::size_of::<VoxelId>()) as u64
    }
}

/// Shared lifecycle event counters recorded by concrete world hooks.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldHookCounters {
    /// Entity world initialized callbacks received.
    pub entity_inits: u64,
    /// Entity world ticked callbacks received.
    pub entity_ticks: u64,
    /// Entity world closed callbacks received.
    pub entity_closes: u64,
    /// Physics world initialized callbacks received.
    pub physics_inits: u64,
    /// Physics world stepped callbacks received.
    pub physics_steps: u64,
    /// Physics world closed callbacks received.
    pub physics_closes: u64,
}

/// Serializable diagnostics snapshot for HG World Engine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldDiagnosticsSnapshot {
    /// Logical world name.
    pub name: String,
    /// Whether the world is open.
    pub active: bool,
    /// Number of currently loaded chunks.
    pub loaded_chunks: usize,
    /// Total solid (non-air) voxels across loaded chunks.
    pub total_solid_voxels: usize,
    /// Lifecycle hook counters from `hg-entity` and `hg-physics`.
    pub hooks: WorldHookCounters,
    /// Estimated heap bytes held by loaded chunks.
    pub estimated_memory_bytes: u64,
}

/// Primary HG World container owning loaded voxel chunks and shared hook telemetry.
pub struct WorldEngine {
    name: String,
    active: bool,
    chunks: BTreeMap<ChunkCoord, WorldChunk>,
    hook_counters: Arc<Mutex<WorldHookCounters>>,
}

impl WorldEngine {
    /// Creates a new active world container.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            active: true,
            chunks: BTreeMap::new(),
            hook_counters: Arc::new(Mutex::new(WorldHookCounters::default())),
        }
    }

    /// Returns the world name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns whether the world is open.
    pub const fn is_active(&self) -> bool {
        self.active
    }

    /// Inserts or replaces a chunk at `coord`.
    pub fn insert_chunk(&mut self, chunk: WorldChunk) -> WorldResult<()> {
        if !self.active {
            return Err(WorldError::WorldClosed(self.name.clone()));
        }
        self.chunks.insert(chunk.coord, chunk);
        Ok(())
    }

    /// Returns an immutable reference to a loaded chunk.
    pub fn chunk(&self, coord: ChunkCoord) -> Option<&WorldChunk> {
        self.chunks.get(&coord)
    }

    /// Returns a mutable reference to a loaded chunk.
    pub fn chunk_mut(&mut self, coord: ChunkCoord) -> Option<&mut WorldChunk> {
        self.chunks.get_mut(&coord)
    }

    /// Returns a concrete [`hg_entity::WorldContextHook`] bound to this world.
    pub fn entity_hook(&self, world_id: EntityWorldId) -> WorldEntityHook {
        WorldEntityHook {
            world_id,
            counters: Arc::clone(&self.hook_counters),
        }
    }

    /// Returns a concrete [`hg_physics::PhysicsWorldHook`] bound to this world.
    pub fn physics_hook(&self, world_id: PhysicsWorldId) -> WorldPhysicsHook {
        WorldPhysicsHook {
            world_id,
            counters: Arc::clone(&self.hook_counters),
        }
    }

    /// Unloads all chunks and closes the world.
    pub fn close(&mut self) {
        self.chunks.clear();
        self.active = false;
    }

    /// Estimates heap bytes held by loaded chunks.
    pub fn estimated_bytes(&self) -> u64 {
        self.chunks.values().map(WorldChunk::estimated_bytes).sum()
    }

    /// Exports a serializable [`WorldDiagnosticsSnapshot`].
    pub fn diagnostics_snapshot(&self) -> WorldDiagnosticsSnapshot {
        let hooks = self
            .hook_counters
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        WorldDiagnosticsSnapshot {
            name: self.name.clone(),
            active: self.active,
            loaded_chunks: self.chunks.len(),
            total_solid_voxels: self.chunks.values().map(WorldChunk::solid_count).sum(),
            hooks,
            estimated_memory_bytes: self.estimated_bytes(),
        }
    }
}

/// Concrete [`hg_entity::WorldContextHook`] linking `EntityWorld` lifecycle into [`WorldEngine`].
pub struct WorldEntityHook {
    world_id: EntityWorldId,
    counters: Arc<Mutex<WorldHookCounters>>,
}

impl WorldContextHook for WorldEntityHook {
    fn world_id(&self) -> EntityWorldId {
        self.world_id
    }

    fn on_world_initialized(&mut self, _world: &EntityWorld) -> EntityResult<()> {
        self.counters
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entity_inits += 1;
        Ok(())
    }

    fn on_world_ticked(&mut self, _world: &EntityWorld, _dt_secs: f32) -> EntityResult<()> {
        self.counters
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entity_ticks += 1;
        Ok(())
    }

    fn on_world_closing(&mut self, _world: &EntityWorld) {
        self.counters
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entity_closes += 1;
    }
}

/// Concrete [`hg_physics::PhysicsWorldHook`] linking `PhysicsWorld` lifecycle into [`WorldEngine`].
pub struct WorldPhysicsHook {
    world_id: PhysicsWorldId,
    counters: Arc<Mutex<WorldHookCounters>>,
}

impl PhysicsWorldHook for WorldPhysicsHook {
    fn world_id(&self) -> PhysicsWorldId {
        self.world_id
    }

    fn on_physics_initialized(&mut self, _world: &PhysicsWorld) -> PhysicsResult<()> {
        self.counters
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .physics_inits += 1;
        Ok(())
    }

    fn on_physics_stepped(&mut self, _world: &PhysicsWorld, _dt_secs: f64) -> PhysicsResult<()> {
        self.counters
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .physics_steps += 1;
        Ok(())
    }

    fn on_physics_closing(&mut self, _world: &PhysicsWorld) {
        self.counters
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .physics_closes += 1;
    }
}

struct WorldPerfGauges {
    loaded_chunks: Gauge,
    estimated_memory_bytes: Gauge,
}

/// Managed `hg-core::Subsystem` wrapping [`WorldEngine`].
pub struct WorldEngineSubsystem {
    world: WorldEngine,
    reserved_bytes: u64,
    perf_gauges: Option<WorldPerfGauges>,
}

impl WorldEngineSubsystem {
    /// Creates a new subsystem owning `world`.
    pub fn new(world: WorldEngine) -> Self {
        Self {
            world,
            reserved_bytes: 0,
            perf_gauges: None,
        }
    }

    /// Returns an immutable reference to the owned [`WorldEngine`].
    pub fn world(&self) -> &WorldEngine {
        &self.world
    }

    /// Returns a mutable reference to the owned [`WorldEngine`].
    pub fn world_mut(&mut self) -> &mut WorldEngine {
        &mut self.world
    }

    /// Captures a serializable [`WorldDiagnosticsSnapshot`].
    pub fn diagnostics_snapshot(&self) -> WorldDiagnosticsSnapshot {
        self.world.diagnostics_snapshot()
    }

    fn sync_gauges(&mut self, ctx: &mut SubsystemContext<'_>) {
        if self.perf_gauges.is_none() {
            if let Some(diag) = ctx.diagnostics.as_deref() {
                let reg = diag.registry();
                self.perf_gauges = Some(WorldPerfGauges {
                    loaded_chunks: reg.gauge("hg.world.loaded_chunks", &[]),
                    estimated_memory_bytes: reg.gauge_with_unit(
                        "hg.world.estimated_memory_bytes",
                        &[],
                        "bytes",
                    ),
                });
            }
        }
        if let Some(g) = self.perf_gauges.as_ref() {
            let snap = self.world.diagnostics_snapshot();
            g.loaded_chunks.set(snap.loaded_chunks as f64);
            g.estimated_memory_bytes
                .set(snap.estimated_memory_bytes as f64);
        }
    }

    fn refresh_budget(&mut self, ctx: &SubsystemContext<'_>) {
        if let Some(memory) = ctx.memory {
            if self.reserved_bytes > 0 {
                memory.release_raw(WORLD_ENGINE_SUBSYSTEM_ID, self.reserved_bytes);
                self.reserved_bytes = 0;
            }
            let bytes = self.world.estimated_bytes();
            if bytes > 0
                && memory
                    .try_reserve_raw(WORLD_ENGINE_SUBSYSTEM_ID, bytes)
                    .is_ok()
            {
                self.reserved_bytes = bytes;
            }
        }
    }
}

impl Subsystem for WorldEngineSubsystem {
    fn descriptor(&self) -> SubsystemDescriptor {
        SubsystemDescriptor {
            id: WORLD_ENGINE_SUBSYSTEM_ID,
            dependencies: &[],
            update_priority: 15,
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn init(&mut self, ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
        self.refresh_budget(ctx);
        self.sync_gauges(ctx);
        Ok(())
    }

    fn fixed_update(&mut self, ctx: &mut SubsystemContext<'_>, _dt: Duration) -> EngineResult<()> {
        self.refresh_budget(ctx);
        self.sync_gauges(ctx);
        Ok(())
    }

    fn shutdown(&mut self, ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
        self.world.close();
        if let Some(g) = self.perf_gauges.as_ref() {
            g.loaded_chunks.set(0.0);
            g.estimated_memory_bytes.set(0.0);
        }
        if let Some(memory) = ctx.memory {
            if self.reserved_bytes > 0 {
                memory.release_raw(WORLD_ENGINE_SUBSYSTEM_ID, self.reserved_bytes);
                self.reserved_bytes = 0;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hg_core::{Engine, EngineConfig, SubsystemBudgetLimit};
    use hg_entity::{EntityEngineSubsystem, EntityScheduler, EntityWorld};
    use hg_graphics::GraphicsEngineSubsystem;
    use hg_physics::{PhysicsEngineSubsystem, PhysicsWorld};

    #[test]
    fn chunk_encode_decode_roundtrip_and_full_four_engine_integration() {
        let coord = ChunkCoord::new(2, -3);
        let mut chunk = WorldChunk::empty(coord);
        chunk.set(1, 2, 3, 42).unwrap();
        chunk.set(15, 15, 15, 7).unwrap();
        assert_eq!(chunk.solid_count(), 2);
        let encoded = chunk.encode_bytes();
        let decoded = WorldChunk::decode_bytes(coord, &encoded).unwrap();
        assert_eq!(decoded.get(1, 2, 3).unwrap(), 42);
        assert_eq!(decoded.get(15, 15, 15).unwrap(), 7);
        assert_eq!(coord.to_store_key().x, 2);

        // Mount all four engines (World + Physics + Entity + Graphics) inside hg_core::Engine.
        let mut world = WorldEngine::new("integration_world");
        world.insert_chunk(decoded).unwrap();

        let ew = EntityWorld::new();
        let pw = PhysicsWorld::new();
        let mut esub = EntityEngineSubsystem::new(ew, EntityScheduler::new());
        let mut psub = PhysicsEngineSubsystem::new(pw);
        esub.set_world_hook(Box::new(world.entity_hook(esub.world().world_id())));
        psub.set_world_hook(Box::new(world.physics_hook(psub.world().world_id())));

        let wsub = WorldEngineSubsystem::new(world);
        let gsub = GraphicsEngineSubsystem::headless();

        let mut engine = Engine::builder(EngineConfig::default())
            .unwrap()
            .register_subsystem(psub)
            .unwrap()
            .register_subsystem(wsub)
            .unwrap()
            .register_subsystem(esub)
            .unwrap()
            .register_subsystem(gsub)
            .unwrap()
            .build()
            .unwrap();
        engine
            .register_budget_subsystem(
                WORLD_ENGINE_SUBSYSTEM_ID,
                SubsystemBudgetLimit {
                    soft_limit_bytes: 512 * 1024,
                    hard_limit_bytes: 2 * 1024 * 1024,
                },
            )
            .unwrap();

        engine.initialize().unwrap();
        engine.start().unwrap();
        let _ = engine.step_frame(Duration::from_millis(20)).unwrap();

        let snap = engine
            .subsystems()
            .get::<WorldEngineSubsystem>()
            .unwrap()
            .diagnostics_snapshot();
        assert_eq!(snap.loaded_chunks, 1);
        assert_eq!(snap.total_solid_voxels, 2);
        assert_eq!(snap.hooks.entity_inits, 1);
        assert_eq!(snap.hooks.physics_inits, 1);
        assert!(snap.hooks.entity_ticks >= 1);
        assert!(snap.hooks.physics_steps >= 1);

        engine.shutdown().unwrap();
        let after = engine
            .subsystems()
            .get::<WorldEngineSubsystem>()
            .unwrap()
            .diagnostics_snapshot();
        assert_eq!(after.hooks.entity_closes, 1);
        assert_eq!(after.hooks.physics_closes, 1);
    }
}
