//! Minecraft Java Edition 26.3 visual block registry, chunk snapshot, player controller
//! (first-person camera + AABB voxel collision), and bounded chunk streamer.
//!
//! Pure Rust, `#![forbid(unsafe_code)]`, zero JVM dependency.
//! Unknown block states are **never** silently converted to air — they map to
//! [`UNKNOWN_BLOCK_VOXEL_ID`] (`11`, magenta/black diagnostic checkerboard in `hg-graphics`)
//! and are recorded explicitly for diagnostics.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde::{Deserialize, Serialize};

use crate::{ChunkCoord, VoxelId, WorldChunk, CHUNK_SIZE};

use super::chunk::{BlockState, McChunk};
use super::extras::McLightSection;
use super::loader::{McDimension, McWorldError, McWorldResult};

/// Sentinel [`VoxelId`] assigned to any unrecognized Minecraft block ID.
///
/// Maps to `hg_graphics::BlockTextureTile::Unknown` (magenta/black diagnostic checkerboard)
/// so missing block definitions remain visibly detectable instead of silently disappearing.
pub const UNKNOWN_BLOCK_VOXEL_ID: VoxelId = 11;

/// Standard player collision box half-width (`0.6 / 2 = 0.3` blocks).
pub const PLAYER_HALF_WIDTH: f32 = 0.3;
/// Standard player collision box height (`1.8` blocks).
pub const PLAYER_HEIGHT: f32 = 1.8;
/// Standard player eye height above feet (`1.62` blocks).
pub const PLAYER_EYE_HEIGHT: f32 = 1.62;
/// Default maximum pending chunk stream requests held in queue.
pub const MAX_PENDING_CHUNKS: usize = 64;

/// Deterministic mapping from Minecraft 26.3 block IDs to `hg-graphics` visual `VoxelId`s.
#[derive(Debug, Clone)]
pub struct McVisualBlockRegistry {
    known: BTreeMap<String, VoxelId>,
    unknown_observed: BTreeSet<String>,
}

impl Default for McVisualBlockRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl McVisualBlockRegistry {
    /// Creates a registry populated with canonical Minecraft 26.3 core terrain mappings.
    pub fn new() -> Self {
        let mut known = BTreeMap::new();
        // Air variants (0)
        for id in ["minecraft:air", "minecraft:cave_air", "minecraft:void_air"] {
            known.insert(id.to_string(), 0);
        }
        // Grass (1)
        known.insert("minecraft:grass_block".to_string(), 1);
        // Dirt variants (2)
        for id in [
            "minecraft:dirt",
            "minecraft:coarse_dirt",
            "minecraft:rooted_dirt",
            "minecraft:podzol",
        ] {
            known.insert(id.to_string(), 2);
        }
        // Stone variants (3)
        for id in [
            "minecraft:stone",
            "minecraft:cobblestone",
            "minecraft:deepslate",
            "minecraft:bedrock",
            "minecraft:granite",
            "minecraft:diorite",
            "minecraft:andesite",
        ] {
            known.insert(id.to_string(), 3);
        }
        // Wood planks / stairs (4) — includes MC 26.3 poplar wood set!
        for id in [
            "minecraft:oak_planks",
            "minecraft:oak_log",
            "minecraft:poplar_planks",
            "minecraft:poplar_log",
            "minecraft:poplar_stairs",
            "minecraft:spruce_planks",
            "minecraft:birch_planks",
        ] {
            known.insert(id.to_string(), 4);
        }
        // Beacon / emissive marker (5)
        for id in [
            "minecraft:glowstone",
            "minecraft:lantern",
            "minecraft:torch",
        ] {
            known.insert(id.to_string(), 5);
        }
        // Lit beacon (6)
        known.insert("minecraft:beacon".to_string(), 6);
        // Sand / sandstone (7)
        for id in ["minecraft:sand", "minecraft:sandstone", "minecraft:gravel"] {
            known.insert(id.to_string(), 7);
        }
        // Water (8 — translucent)
        known.insert("minecraft:water".to_string(), 8);
        // Leaves (9 — includes MC 26.3 dappled forest poplar leaves!)
        for id in [
            "minecraft:oak_leaves",
            "minecraft:poplar_leaves",
            "minecraft:birch_leaves",
            "minecraft:spruce_leaves",
        ] {
            known.insert(id.to_string(), 9);
        }
        // Glass (10 — translucent)
        known.insert("minecraft:glass".to_string(), 10);

        Self {
            known,
            unknown_observed: BTreeSet::new(),
        }
    }

    /// Resolves a Minecraft block state to a visual [`VoxelId`].
    ///
    /// Unknown blocks map to [`UNKNOWN_BLOCK_VOXEL_ID`] (`11`) and are recorded inside
    /// [`Self::unknown_blocks`]. Never silently converts unknown blocks into air.
    pub fn resolve_visual_id(&mut self, state: &BlockState) -> VoxelId {
        if let Some(&id) = self.known.get(&state.id) {
            id
        } else {
            self.unknown_observed.insert(state.id.clone());
            UNKNOWN_BLOCK_VOXEL_ID
        }
    }

    /// Returns `true` if `voxel_id` is physically solid for player AABB collision.
    ///
    /// Air (`0`) and water (`8`) are non-solid; unknown sentinel blocks (`11`) remain solid
    /// so players do not fall through unrecognized terrain blocks.
    pub const fn is_solid_for_collision(voxel_id: VoxelId) -> bool {
        voxel_id != 0 && voxel_id != 8
    }

    /// Returns all unrecognized block IDs encountered so far (sorted deterministically).
    pub fn unknown_blocks(&self) -> &BTreeSet<String> {
        &self.unknown_observed
    }

    /// Registers an explicit mapping override (e.g. from a future verified resource pack).
    pub fn register_override(&mut self, block_id: impl Into<String>, voxel_id: VoxelId) {
        self.known.insert(block_id.into(), voxel_id);
    }
}

/// Preserved section snapshot ready for chunk meshing and collision queries.
#[derive(Debug, Clone)]
pub struct McRenderChunk {
    /// Dimension containing this chunk.
    pub dimension: McDimension,
    /// Horizontal chunk coordinate `(cx, cz)`.
    pub coord: ChunkCoord,
    /// Vertical section index (`world_y_base = section_y * 16`).
    pub section_y: i8,
    /// Converted `16×16×16` voxel section containing visual `VoxelId`s (`11` = unknown sentinel).
    pub voxels: WorldChunk,
    /// Optional stored `BlockLight` nibble array (`2,048` bytes).
    pub block_light: Option<McLightSection>,
    /// Optional stored `SkyLight` nibble array (`2,048` bytes).
    pub sky_light: Option<McLightSection>,
    /// Distinct biome IDs observed in this section (deterministic sorted order).
    pub biomes: Vec<String>,
    /// Preserved block-state properties for any palette entry with non-empty properties.
    pub state_properties: BTreeMap<String, BTreeMap<String, String>>,
    /// Monotonic revision bumped whenever this chunk is reloaded.
    pub revision: u64,
}

impl McRenderChunk {
    /// Converts a decoded [`McChunk`] section into an [`McRenderChunk`] using `registry`.
    pub fn from_mc_chunk(
        dimension: McDimension,
        chunk: &McChunk,
        section_y: i8,
        registry: &mut McVisualBlockRegistry,
        revision: u64,
    ) -> McWorldResult<Self> {
        let section = chunk.sections.get(&section_y).ok_or_else(|| {
            McWorldError::InvalidChunk(format!(
                "chunk ({}, {}) missing section Y={section_y}",
                chunk.x_pos, chunk.z_pos
            ))
        })?;
        let mut voxels = WorldChunk::empty(chunk.coord());
        let mut state_properties = BTreeMap::new();
        if let Some(bs) = section.block_states.as_ref() {
            let mut palette_ids = Vec::with_capacity(bs.palette.len());
            for state in &bs.palette {
                palette_ids.push(registry.resolve_visual_id(state));
                if !state.properties.is_empty() {
                    state_properties.insert(state.id.clone(), state.properties.clone());
                }
            }
            for y in 0..CHUNK_SIZE {
                for z in 0..CHUNK_SIZE {
                    for x in 0..CHUNK_SIZE {
                        let linear = x + z * CHUNK_SIZE + y * CHUNK_SIZE * CHUNK_SIZE;
                        let pal_idx = usize::from(bs.indices[linear]);
                        let vid = palette_ids[pal_idx];
                        if vid != 0 {
                            voxels
                                .set(x, y, z, vid)
                                .map_err(|e| McWorldError::InvalidChunk(e.to_string()))?;
                        }
                    }
                }
            }
        }
        let biomes = section
            .biomes
            .as_ref()
            .map(|b| b.palette.clone())
            .unwrap_or_default();
        Ok(Self {
            dimension,
            coord: chunk.coord(),
            section_y,
            voxels,
            block_light: section.block_light.clone(),
            sky_light: section.sky_light.clone(),
            biomes,
            state_properties,
            revision,
        })
    }

    /// Returns the combined stored light level (`max(block_light, sky_light)`) at local `(x,y,z)`,
    /// or `None` when neither lighting array is present in the source chunk.
    pub fn combined_light_at(&self, x: usize, y: usize, z: usize) -> Option<u8> {
        let bl = self
            .block_light
            .as_ref()
            .and_then(|l| l.level_at(x, y, z).ok());
        let sl = self
            .sky_light
            .as_ref()
            .and_then(|l| l.level_at(x, y, z).ok());
        match (bl, sl) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        }
    }
}

/// Active player movement input state for one simulation step.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct McPlayerInput {
    /// Forward/backward input (`+1.0` = forward/W, `-1.0` = back/S).
    pub forward: f32,
    /// Strafe input (`+1.0` = right/D, `-1.0` = left/A).
    pub strafe: f32,
    /// Jump requested.
    pub jump: bool,
    /// Sprint modifier.
    pub sprint: bool,
    /// Accumulated mouse delta X (pixels) since last step.
    pub mouse_dx: f32,
    /// Accumulated mouse delta Y (pixels) since last step.
    pub mouse_dy: f32,
}

impl McPlayerInput {
    /// Clears all movement and look inputs (used on window focus loss).
    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

/// Serializable snapshot linking [`McPlayerController`] into `hg-entity` and `hg-gameplay-engine`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McPlayerEntityState {
    /// Player identifier.
    pub player_name: String,
    /// Dimension occupied by the player.
    pub dimension: McDimension,
    /// Feet world position `[x, y, z]`.
    pub position: [f32; 3],
    /// Velocity `[vx, vy, vz]` in blocks/second.
    pub velocity: [f32; 3],
    /// Horizontal yaw in radians.
    pub yaw_rad: f32,
    /// Vertical pitch in radians (`[-89°, +89°]`).
    pub pitch_rad: f32,
    /// True when resting on a solid voxel surface.
    pub grounded: bool,
    /// True when last move was clamped by a missing/unloaded chunk boundary.
    pub clamped_at_unloaded_chunk: bool,
}

/// First-person Minecraft player controller with frame-rate-independent movement,
/// gravity, jumping, and deterministic AABB collision against loaded Minecraft voxels.
#[derive(Debug, Clone)]
pub struct McPlayerController {
    /// Player display identifier.
    pub player_name: String,
    /// Active dimension.
    pub dimension: McDimension,
    /// Feet world position `[x, y, z]`.
    pub position: [f32; 3],
    /// Current velocity `[vx, vy, vz]` (blocks/s).
    pub velocity: [f32; 3],
    /// Yaw angle in radians (`0` faces `-Z`).
    pub yaw_rad: f32,
    /// Pitch angle in radians (clamped to `[-89°, +89°]`).
    pub pitch_rad: f32,
    /// Mouse-look sensitivity (radians per pixel).
    pub mouse_sensitivity: f32,
    /// True when resting on solid ground.
    pub grounded: bool,
    /// True when movement was halted by an unloaded chunk boundary.
    pub clamped_at_unloaded_chunk: bool,
}

impl McPlayerController {
    /// Creates a new player controller spawned at feet position `spawn`.
    pub fn new(player_name: impl Into<String>, dimension: McDimension, spawn: [f32; 3]) -> Self {
        Self {
            player_name: player_name.into(),
            dimension,
            position: spawn,
            velocity: [0.0; 3],
            yaw_rad: 0.0,
            pitch_rad: 0.0,
            mouse_sensitivity: 0.0025,
            grounded: false,
            clamped_at_unloaded_chunk: false,
        }
    }

    /// Returns camera eye world position.
    pub fn eye_position(&self) -> [f32; 3] {
        [
            self.position[0],
            self.position[1] + PLAYER_EYE_HEIGHT,
            self.position[2],
        ]
    }

    /// Returns normalized unit look direction vector.
    pub fn look_direction(&self) -> [f32; 3] {
        let cp = self.pitch_rad.cos();
        [
            self.yaw_rad.sin() * cp,
            self.pitch_rad.sin(),
            -self.yaw_rad.cos() * cp,
        ]
    }

    /// Returns camera look target point one unit ahead of the eye.
    pub fn look_target(&self) -> [f32; 3] {
        let e = self.eye_position();
        let d = self.look_direction();
        [e[0] + d[0], e[1] + d[1], e[2] + d[2]]
    }

    /// Advances the player by `dt_secs` (clamped to `[0.0, 0.1]` for numerical stability)
    /// using `voxel_query(wx, wy, wz) -> Option<VoxelId>` (`None` indicates an unloaded chunk).
    pub fn step<F>(&mut self, input: &McPlayerInput, dt_secs: f32, voxel_query: F)
    where
        F: Fn(i32, i32, i32) -> Option<VoxelId>,
    {
        let dt = dt_secs.clamp(0.0, 0.1);
        self.clamped_at_unloaded_chunk = false;

        // 1. Apply mouse look with pitch clamping.
        let max_pitch = 89.0_f32.to_radians();
        self.yaw_rad += input.mouse_dx * self.mouse_sensitivity;
        self.pitch_rad =
            (self.pitch_rad - input.mouse_dy * self.mouse_sensitivity).clamp(-max_pitch, max_pitch);

        // 2. Compute horizontal movement intent from yaw.
        let forward = [self.yaw_rad.sin(), -self.yaw_rad.cos()];
        let right = [self.yaw_rad.cos(), self.yaw_rad.sin()];
        let mut dir_x = forward[0] * input.forward + right[0] * input.strafe;
        let mut dir_z = forward[1] * input.forward + right[1] * input.strafe;
        let len = (dir_x * dir_x + dir_z * dir_z).sqrt();
        if len > 1e-4 {
            dir_x /= len;
            dir_z /= len;
        }
        let speed = if input.sprint { 5.6 } else { 4.3 };
        self.velocity[0] = dir_x * speed;
        self.velocity[2] = dir_z * speed;

        // 3. Apply jump & gravity.
        if input.jump && self.grounded {
            self.velocity[1] = 8.5;
            self.grounded = false;
        }
        self.velocity[1] = (self.velocity[1] - 28.0 * dt).max(-45.0);

        // 4. Separate-axis AABB swept resolution against real voxel world.
        let dx = self.velocity[0] * dt;
        let dy = self.velocity[1] * dt;
        let dz = self.velocity[2] * dt;

        self.move_axis(0, dx, &voxel_query);
        self.move_axis(2, dz, &voxel_query);
        let hit_y = self.move_axis(1, dy, &voxel_query);
        if hit_y {
            if dy < 0.0 {
                self.grounded = true;
            }
            self.velocity[1] = 0.0;
        } else {
            self.grounded = false;
        }
    }

    fn move_axis<F>(&mut self, axis: usize, delta: f32, voxel_query: &F) -> bool
    where
        F: Fn(i32, i32, i32) -> Option<VoxelId>,
    {
        if delta.abs() < 1e-6 {
            return false;
        }
        let mut candidate = self.position;
        candidate[axis] += delta;

        if self.collides_or_unloaded(candidate, voxel_query) {
            // Sub-step binary refinement for tight contact without tunneling.
            let mut lo = 0.0_f32;
            let mut hi = 1.0_f32;
            for _ in 0..8 {
                let mid = (lo + hi) * 0.5;
                let mut probe = self.position;
                probe[axis] += delta * mid;
                if self.collides_or_unloaded(probe, voxel_query) {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            self.position[axis] += delta * lo;
            return true;
        }
        self.position = candidate;
        false
    }

    fn collides_or_unloaded<F>(&mut self, feet: [f32; 3], voxel_query: &F) -> bool
    where
        F: Fn(i32, i32, i32) -> Option<VoxelId>,
    {
        let eps = 1e-4;
        let min_x = (feet[0] - PLAYER_HALF_WIDTH + eps).floor() as i32;
        let max_x = (feet[0] + PLAYER_HALF_WIDTH - eps).floor() as i32;
        let min_y = (feet[1] + eps).floor() as i32;
        let max_y = (feet[1] + PLAYER_HEIGHT - eps).floor() as i32;
        let min_z = (feet[2] - PLAYER_HALF_WIDTH + eps).floor() as i32;
        let max_z = (feet[2] + PLAYER_HALF_WIDTH - eps).floor() as i32;

        for y in min_y..=max_y {
            for z in min_z..=max_z {
                for x in min_x..=max_x {
                    match voxel_query(x, y, z) {
                        Some(v) if McVisualBlockRegistry::is_solid_for_collision(v) => return true,
                        Some(_) => {}
                        None => {
                            // Unloaded chunk: halt motion safely instead of falling into void.
                            self.clamped_at_unloaded_chunk = true;
                            return true;
                        }
                    }
                }
            }
        }
        false
    }

    /// Exports a serializable entity state snapshot for `hg-entity` / `hg-gameplay-engine`.
    pub fn snapshot(&self) -> McPlayerEntityState {
        McPlayerEntityState {
            player_name: self.player_name.clone(),
            dimension: self.dimension,
            position: self.position,
            velocity: self.velocity,
            yaw_rad: self.yaw_rad,
            pitch_rad: self.pitch_rad,
            grounded: self.grounded,
            clamped_at_unloaded_chunk: self.clamped_at_unloaded_chunk,
        }
    }
}

/// Ticket pairing a queued chunk coordinate with its streaming generation token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChunkStreamTicket {
    /// Target chunk coordinate.
    pub coord: ChunkCoord,
    /// Monotonic generation token used to reject stale async mesh completions.
    pub generation: u64,
}

/// Bounded, deduplicated chunk-streaming lifecycle controller.
///
/// Keeps chunk load/unload scheduling separate from GPU mesh upload and rejects stale
/// results whenever a chunk is unloaded or reloaded.
#[derive(Debug)]
pub struct McChunkStreamer {
    render_distance: i32,
    max_pending: usize,
    generation_counter: u64,
    active_generations: BTreeMap<ChunkCoord, u64>,
    pending_queue: VecDeque<ChunkStreamTicket>,
}

impl McChunkStreamer {
    /// Creates a new streamer with conservative `render_distance` (in chunks).
    pub fn new(render_distance: i32) -> Self {
        Self {
            render_distance: render_distance.clamp(1, 16),
            max_pending: MAX_PENDING_CHUNKS,
            generation_counter: 1,
            active_generations: BTreeMap::new(),
            pending_queue: VecDeque::new(),
        }
    }

    /// Updates streaming around `center` chunk, returning newly queued tickets and
    /// coordinates to unload immediately.
    pub fn update_center(
        &mut self,
        center: ChunkCoord,
    ) -> (Vec<ChunkStreamTicket>, Vec<ChunkCoord>) {
        // 1. Unload distant chunks beyond `render_distance`.
        let rd = self.render_distance;
        let to_unload: Vec<ChunkCoord> = self
            .active_generations
            .keys()
            .copied()
            .filter(|c| (c.x - center.x).abs() > rd || (c.z - center.z).abs() > rd)
            .collect();
        for c in &to_unload {
            self.active_generations.remove(c);
        }
        self.pending_queue
            .retain(|t| (t.coord.x - center.x).abs() <= rd && (t.coord.z - center.z).abs() <= rd);

        // 2. Enqueue missing nearby chunks deterministically (closest first), bounded by queue cap.
        let mut candidates = Vec::new();
        for dz in -rd..=rd {
            for dx in -rd..=rd {
                let c = ChunkCoord::new(center.x + dx, center.z + dz);
                if !self.active_generations.contains_key(&c) {
                    candidates.push((dx * dx + dz * dz, c));
                }
            }
        }
        candidates.sort_unstable_by_key(|&(d2, c)| (d2, c));

        let mut queued = Vec::new();
        for (_, coord) in candidates {
            if self.pending_queue.len() >= self.max_pending {
                break;
            }
            let generation = self.generation_counter;
            self.generation_counter = self.generation_counter.saturating_add(1);
            self.active_generations.insert(coord, generation);
            let ticket = ChunkStreamTicket { coord, generation };
            self.pending_queue.push_back(ticket);
            queued.push(ticket);
        }
        (queued, to_unload)
    }

    /// Pops the next queued chunk stream ticket.
    pub fn pop_next(&mut self) -> Option<ChunkStreamTicket> {
        self.pending_queue.pop_front()
    }

    /// Validates whether a completed async mesh/load ticket is still current.
    pub fn is_ticket_current(&self, ticket: ChunkStreamTicket) -> bool {
        self.active_generations.get(&ticket.coord) == Some(&ticket.generation)
    }

    /// Marks an already-loaded chunk dirty for reload, issuing a new generation token
    /// that invalidates any in-flight work for the previous revision.
    pub fn request_reload(&mut self, coord: ChunkCoord) -> Option<ChunkStreamTicket> {
        if self.pending_queue.len() >= self.max_pending {
            return None;
        }
        let generation = self.generation_counter;
        self.generation_counter = self.generation_counter.saturating_add(1);
        self.active_generations.insert(coord, generation);
        let ticket = ChunkStreamTicket { coord, generation };
        self.pending_queue.push_back(ticket);
        Some(ticket)
    }

    /// Current bounded pending queue depth.
    pub fn queue_depth(&self) -> usize {
        self.pending_queue.len()
    }

    /// Number of currently tracked active chunks.
    pub fn active_count(&self) -> usize {
        self.active_generations.len()
    }
}
