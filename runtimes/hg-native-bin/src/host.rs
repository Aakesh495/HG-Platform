//! Central [`HostOrchestrator`] coordinating all HG Platform engines inside a single
//! ownership domain (resolving Phase 13's sibling-subsystem borrow limitation).
//!
//! Coordinates:
//! `World → Physics → Entity → Gameplay → Input → Interaction → Scripting → Resources → Graphics → Save/Load → Shutdown`

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Instant;

use hg_entity::{EntityId, EntityTransform, EntityWorld};
use hg_gameplay_engine::{
    GameplayEngine, GameplayEngineConfig, GameplaySaveData, GameplayState, InteractionKind,
    InteractionOutcome, InteractionPermission, InteractionRequest, InteractionTarget, InventoryId,
    ItemDefinition, ItemStack, MovementIntent, PlayerId, PlayerInputCommand, RuleDefinition,
    RuleValue,
};
use hg_graphics::{
    CameraState, ColorRgba, DebugLine, DrawCommand, FramePacket, GraphicsBackend,
    HeadlessGraphicsBackend, MeshId,
};
use hg_mod_engine::{ModEngine, ModEngineConfig};
use hg_physics::{
    BodyId, ColliderDescriptor, CollisionFilter, PhysicsMaterial, PhysicsWorld,
    RigidBodyDescriptor, Shape, Vec3,
};
use hg_resource::{AssetId, ResourceKind, ResourceRegistry, DEFAULT_CACHE_BUDGET_BYTES};
use hg_scripting_engine::{ScriptingEngine, ScriptingEngineConfig};
use hg_world::{ChunkCoord, WorldChunk, WorldEngine};
use serde::{Deserialize, Serialize};
use serde_json::json;

/// Explicit lifecycle state for [`HostOrchestrator`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostLifecycleState {
    /// Orchestrator constructed; no session loaded.
    Created,
    /// Initializing world, physics, entities, resources, gameplay, and graphics.
    Initializing,
    /// Vertical-slice session ready to start simulation.
    Ready,
    /// Actively ticking gameplay/physics/script/render loop.
    Running,
    /// Paused; simulation ticks skipped while state remains intact.
    Paused,
    /// Tearing down active scene and owned resources.
    Stopping,
    /// Cleanly stopped.
    Stopped,
    /// Initialization failed cleanly with rollback.
    Failed,
}

/// Complete snapshot of the playable vertical-slice state exported over IPC or to a renderer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSnapshot {
    /// Orchestrator lifecycle state.
    pub lifecycle: HostLifecycleState,
    /// Active scene identifier.
    pub scene_id: String,
    /// Authoritative simulation tick count.
    pub simulation_tick: u64,
    /// Authoritative state version.
    pub state_version: u64,
    /// Player world position `(x, y, z)` driven by `hg-physics`.
    pub player_position: [f64; 3],
    /// Player linear velocity `(x, y, z)`.
    pub player_velocity: [f64; 3],
    /// Whether the beacon object has been activated via interaction.
    pub beacon_activated: bool,
    /// Beacon world position `(x, y, z)`.
    pub beacon_position: [f64; 3],
    /// Total `items/beacon_shard` reward items in the player's inventory.
    pub reward_item_count: u64,
    /// Distance between player and beacon in meters.
    pub beacon_distance_m: f64,
    /// Active entity count.
    pub entity_count: usize,
    /// Active physics body count.
    pub body_count: usize,
    /// Frames submitted to the graphics backend.
    pub frames_submitted: u64,
    /// Last simulation step duration in microseconds.
    pub last_step_us: u64,
    /// Active graphics backend name.
    pub graphics_backend: String,
}

/// Owns all live engine instances for a playable HG Native Runtime game session.
pub struct HostOrchestrator {
    lifecycle: HostLifecycleState,
    scene_id: String,
    save_dir: Option<PathBuf>,
    world: WorldEngine,
    physics: PhysicsWorld,
    entities: EntityWorld,
    resources: ResourceRegistry,
    mods: ModEngine,
    scripting: ScriptingEngine,
    gameplay: GameplayEngine,
    graphics: Box<dyn GraphicsBackend>,
    fixed_dt_secs: f64,
    // Vertical slice handles
    player_id: PlayerId,
    player_inventory: InventoryId,
    reward_item_id: AssetId,
    player_entity: Option<EntityId>,
    player_body: Option<BodyId>,
    beacon_entity: Option<EntityId>,
    beacon_body: Option<BodyId>,
    pillar_positions: Vec<[f64; 3]>,
    ground_mesh: MeshId,
    player_mesh: MeshId,
    beacon_mesh: MeshId,
    pillar_mesh: MeshId,
    frames_submitted: u64,
    last_step_us: u64,
    last_error: Option<String>,
}

impl HostOrchestrator {
    /// Creates a new uninitialized [`HostOrchestrator`] using fail-closed defaults
    /// (`ModEngineConfig::default().allow_unsigned_local == false`) and a shared `wasmi::Engine`.
    pub fn new(save_dir: Option<PathBuf>) -> Result<Self, String> {
        Self::with_graphics(save_dir, Box::new(HeadlessGraphicsBackend::new()))
    }

    /// Creates a new [`HostOrchestrator`] with an explicit [`GraphicsBackend`].
    #[allow(dead_code)]
    pub fn with_graphics(
        save_dir: Option<PathBuf>,
        graphics: Box<dyn GraphicsBackend>,
    ) -> Result<Self, String> {
        let mods = ModEngine::new(ModEngineConfig::default()).map_err(|e| e.to_string())?;
        let scripting =
            ScriptingEngine::with_shared_mod_wasm_engine(ScriptingEngineConfig::default(), &mods)
                .map_err(|e| e.to_string())?;
        let gp_cfg = GameplayEngineConfig {
            save_root: save_dir.clone(),
            max_interaction_range_m: 4.5,
            interaction_cooldown_ticks: 0,
            ..GameplayEngineConfig::default()
        };
        let gameplay = GameplayEngine::new(gp_cfg).map_err(|e| e.to_string())?;
        let resources =
            ResourceRegistry::new(None, DEFAULT_CACHE_BUDGET_BYTES).map_err(|e| e.to_string())?;
        let reward_item_id =
            AssetId::from_logical_key("items/beacon_shard").map_err(|e| e.to_string())?;

        Ok(Self {
            lifecycle: HostLifecycleState::Created,
            scene_id: String::new(),
            save_dir,
            world: WorldEngine::new("hg-vertical-slice"),
            physics: PhysicsWorld::new(),
            entities: EntityWorld::new(),
            resources,
            mods,
            scripting,
            gameplay,
            graphics,
            fixed_dt_secs: 1.0 / 60.0,
            player_id: PlayerId(1),
            player_inventory: InventoryId(1),
            reward_item_id,
            player_entity: None,
            player_body: None,
            beacon_entity: None,
            beacon_body: None,
            pillar_positions: vec![[-4.0, 1.0, -3.0], [4.0, 1.0, -3.0]],
            ground_mesh: MeshId(0, std::num::NonZeroU32::MIN),
            player_mesh: MeshId(1, std::num::NonZeroU32::MIN),
            beacon_mesh: MeshId(2, std::num::NonZeroU32::MIN),
            pillar_mesh: MeshId(3, std::num::NonZeroU32::MIN),
            frames_submitted: 0,
            last_step_us: 0,
            last_error: None,
        })
    }

    /// Current orchestrator lifecycle state.
    #[allow(dead_code)]
    pub const fn lifecycle(&self) -> HostLifecycleState {
        self.lifecycle
    }

    /// Last recorded error string (if any).
    #[allow(dead_code)]
    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    /// Initializes the vertical-slice scene across World, Physics, Entity, Resource, Gameplay,
    /// Scripting, Mod, and Graphics subsystems.
    pub fn initialize_scene(&mut self, scene_id: &str) -> Result<SessionSnapshot, String> {
        if !matches!(
            self.lifecycle,
            HostLifecycleState::Created | HostLifecycleState::Stopped | HostLifecycleState::Failed
        ) {
            return Err(format!(
                "cannot initialize scene while in state {:?}",
                self.lifecycle
            ));
        }
        self.lifecycle = HostLifecycleState::Initializing;
        if let Err(err) = self.build_vertical_slice(scene_id) {
            self.last_error = Some(err.clone());
            self.lifecycle = HostLifecycleState::Failed;
            self.cleanup_scene_state();
            return Err(err);
        }
        self.last_error = None;
        self.lifecycle = HostLifecycleState::Ready;
        Ok(self.snapshot())
    }

    fn build_vertical_slice(&mut self, scene_id: &str) -> Result<(), String> {
        // 1. Graphics backend initialization.
        self.graphics.initialize().map_err(|e| e.to_string())?;

        // 2. World chunk ground layer (voxel floor at y = 0).
        self.world = WorldEngine::new(format!("scene:{scene_id}"));
        let mut chunk = WorldChunk::empty(ChunkCoord::new(0, 0));
        for x in 0..16 {
            for z in 0..16 {
                chunk.set(x, 0, z, 1).map_err(|e| e.to_string())?;
            }
        }
        self.world.insert_chunk(chunk).map_err(|e| e.to_string())?;

        // 3. Protected core scene resource registration.
        self.resources
            .insert_owned_memory(
                "hg_core",
                "scenes/vertical_slice.meta",
                ResourceKind::WorldConfig,
                format!(r#"{{"scene":"{scene_id}"}}"#).into_bytes(),
                scene_id.len() as u64 + 12,
                hg_mod_engine::sha256_hex(scene_id.as_bytes()),
            )
            .map_err(|e| e.to_string())?;

        // 4. EntityWorld + PhysicsWorld (ground slab + controllable player + interactable beacon).
        self.entities = EntityWorld::new();
        self.entities
            .register_component::<EntityTransform>()
            .map_err(|e| e.to_string())?;
        self.physics = PhysicsWorld::new();
        self.physics.initialize().map_err(|e| e.to_string())?;

        let ground_body = self
            .physics
            .add_body(RigidBodyDescriptor::static_at(Vec3::new(0.0, -0.5, 0.0)))
            .map_err(|e| e.to_string())?;
        self.physics
            .add_collider(ColliderDescriptor {
                body: ground_body,
                shape: Shape::Aabb {
                    half_extents: Vec3::new(32.0, 0.5, 32.0),
                },
                local_offset: Vec3::ZERO,
                material: PhysicsMaterial::default(),
                filter: CollisionFilter::ALL,
                is_sensor: false,
            })
            .map_err(|e| e.to_string())?;

        let player_ent = self.entities.spawn().map_err(|e| e.to_string())?;
        self.entities
            .insert(
                player_ent,
                EntityTransform {
                    x: 0.0,
                    y: 1.0,
                    z: 0.0,
                },
            )
            .map_err(|e| e.to_string())?;
        let player_body = self
            .physics
            .add_body(RigidBodyDescriptor {
                can_sleep: false,
                ..RigidBodyDescriptor::dynamic_at(Vec3::new(0.0, 1.0, 0.0), 75.0)
            })
            .map_err(|e| e.to_string())?;
        self.physics
            .add_collider(ColliderDescriptor {
                body: player_body,
                shape: Shape::Sphere { radius: 0.5 },
                local_offset: Vec3::ZERO,
                material: PhysicsMaterial::default(),
                filter: CollisionFilter::ALL,
                is_sensor: false,
            })
            .map_err(|e| e.to_string())?;

        let beacon_ent = self.entities.spawn().map_err(|e| e.to_string())?;
        self.entities
            .insert(
                beacon_ent,
                EntityTransform {
                    x: 2.0,
                    y: 0.5,
                    z: 0.0,
                },
            )
            .map_err(|e| e.to_string())?;
        let beacon_body = self
            .physics
            .add_body(RigidBodyDescriptor::static_at(Vec3::new(2.0, 0.5, 0.0)))
            .map_err(|e| e.to_string())?;
        self.physics
            .add_collider(ColliderDescriptor {
                body: beacon_body,
                shape: Shape::Aabb {
                    half_extents: Vec3::new(0.5, 0.5, 0.5),
                },
                local_offset: Vec3::ZERO,
                material: PhysicsMaterial::default(),
                filter: CollisionFilter::ALL,
                is_sensor: false,
            })
            .map_err(|e| e.to_string())?;

        // 5. Gameplay rules, player, and inventory setup.
        let gp_cfg = GameplayEngineConfig {
            save_root: self.save_dir.clone(),
            max_interaction_range_m: 4.5,
            interaction_cooldown_ticks: 0,
            ..GameplayEngineConfig::default()
        };
        self.gameplay = GameplayEngine::new(gp_cfg).map_err(|e| e.to_string())?;
        self.gameplay
            .rules_mut()
            .register_rule(RuleDefinition {
                key: "beacon.activated".to_owned(),
                default_value: RuleValue::Bool(false),
                description: "Vertical-slice beacon activation state".to_owned(),
                min_int: None,
                max_int: None,
                min_float: None,
                max_float: None,
                max_text_len: None,
            })
            .map_err(|e| e.to_string())?;
        self.gameplay
            .players_mut()
            .register_player(self.player_id, "PlayerOne", player_ent, Some(player_body))
            .map_err(|e| e.to_string())?;
        self.gameplay
            .inventories_mut()
            .register_item(ItemDefinition {
                id: self.reward_item_id,
                display_name: "Beacon Shard".to_owned(),
                max_stack: 16,
            })
            .map_err(|e| e.to_string())?;
        self.gameplay
            .inventories_mut()
            .create_inventory(self.player_inventory, Some(self.player_id), 8)
            .map_err(|e| e.to_string())?;
        self.gameplay.initialize().map_err(|e| e.to_string())?;

        // 6. Mod Engine resolution (zero unsigned packages accepted by default).
        let _ = self.mods.resolve_all();

        self.scene_id = scene_id.to_owned();
        self.player_entity = Some(player_ent);
        self.player_body = Some(player_body);
        self.beacon_entity = Some(beacon_ent);
        self.beacon_body = Some(beacon_body);
        self.frames_submitted = 0;
        Ok(())
    }

    /// Transitions `Ready/Paused → Running`.
    pub fn start(&mut self) -> Result<(), String> {
        match self.lifecycle {
            HostLifecycleState::Ready | HostLifecycleState::Paused => {
                if matches!(
                    self.gameplay.state(),
                    GameplayState::Ready | GameplayState::Paused
                ) {
                    self.gameplay.start().map_err(|e| e.to_string())?;
                }
                self.lifecycle = HostLifecycleState::Running;
                Ok(())
            }
            other => Err(format!("cannot start orchestrator from state {other:?}")),
        }
    }

    /// Transitions `Running → Paused`.
    #[allow(dead_code)]
    pub fn pause(&mut self) -> Result<(), String> {
        if self.lifecycle != HostLifecycleState::Running {
            return Err(format!("cannot pause from state {:?}", self.lifecycle));
        }
        let _ = self.gameplay.pause();
        self.lifecycle = HostLifecycleState::Paused;
        Ok(())
    }

    /// Validates and applies a player input command directly to `PhysicsWorld` via `GameplayEngine`.
    pub fn submit_player_input(&mut self, cmd: &PlayerInputCommand) -> Result<(), String> {
        if self.lifecycle != HostLifecycleState::Running {
            return Err(format!(
                "cannot accept input while in state {:?}",
                self.lifecycle
            ));
        }
        self.gameplay
            .submit_player_input(cmd.player_id, cmd, Some(&mut self.physics))
            .map_err(|e| e.to_string())
    }

    /// Advances simulation by `steps` fixed ticks (`Physics → Entity → Gameplay → Scripting → Graphics`).
    pub fn step_simulation(&mut self, steps: u32) -> Result<SessionSnapshot, String> {
        if self.lifecycle != HostLifecycleState::Running {
            return Err(format!(
                "cannot step simulation while in state {:?}",
                self.lifecycle
            ));
        }
        let clamped = steps.clamp(1, 60);
        let t0 = Instant::now();
        for _ in 0..clamped {
            self.physics.step_fixed(self.fixed_dt_secs);

            // Synchronize EntityWorld transforms from authoritative PhysicsWorld bodies.
            if let (Some(pe), Some(pb)) = (self.player_entity, self.player_body) {
                if let Ok(body) = self.physics.body(pb) {
                    let _ = self.entities.insert(
                        pe,
                        EntityTransform {
                            x: body.position.x,
                            y: body.position.y,
                            z: body.position.z,
                        },
                    );
                    if let Some(p) = self.gameplay.players_mut().get_mut(self.player_id) {
                        p.grounded = body.position.y <= 0.65 && body.linear_velocity.y.abs() < 0.5;
                    }
                }
            }

            let _ = self
                .gameplay
                .tick(Some(&mut self.scripting))
                .map_err(|e| e.to_string())?;
        }

        // Submit one real frame packet built exclusively from live engine state.
        let packet = self.build_frame_packet();
        self.graphics
            .submit_frame(&packet)
            .map_err(|e| e.to_string())?;
        self.frames_submitted = self.frames_submitted.saturating_add(1);
        self.last_step_us = t0.elapsed().as_micros() as u64;
        Ok(self.snapshot())
    }

    /// Attempts to interact with the scene beacon from `player_id`'s authoritative physics position.
    pub fn trigger_interact(&mut self, actor: PlayerId) -> Result<InteractionOutcome, String> {
        if self.lifecycle != HostLifecycleState::Running {
            return Err(format!(
                "cannot interact while in state {:?}",
                self.lifecycle
            ));
        }
        let (Some(beacon_ent), Some(beacon_body), Some(player_body)) =
            (self.beacon_entity, self.beacon_body, self.player_body)
        else {
            return Err("vertical-slice entities not initialized".to_owned());
        };
        let p_pos = self
            .physics
            .body(player_body)
            .map_err(|e| e.to_string())?
            .position;
        let b_pos = self
            .physics
            .body(beacon_body)
            .map_err(|e| e.to_string())?
            .position;
        let dx = p_pos.x - b_pos.x;
        let dy = p_pos.y - b_pos.y;
        let dz = p_pos.z - b_pos.z;
        let dist = (dx * dx + dy * dy + dz * dz).sqrt();

        let req = InteractionRequest {
            actor,
            target: InteractionTarget::Entity {
                entity_id: beacon_ent,
            },
            kind: InteractionKind::Use,
            distance_m: dist,
            target_available: true,
            permission: InteractionPermission::Anyone,
        };
        let outcome = self
            .gameplay
            .perform_interaction(&req, Some(&mut self.scripting))
            .map_err(|e| e.to_string())?;

        if matches!(outcome, InteractionOutcome::Completed { .. }) {
            let was_active = self
                .gameplay
                .rules()
                .get_bool("beacon.activated")
                .unwrap_or(false);
            if !was_active {
                self.gameplay
                    .rules_mut()
                    .set_rule("beacon.activated", RuleValue::Bool(true))
                    .map_err(|e| e.to_string())?;
                self.gameplay
                    .inventories_mut()
                    .insert_checked(
                        actor,
                        self.player_inventory,
                        ItemStack {
                            item_id: self.reward_item_id,
                            quantity: 1,
                            metadata: BTreeMap::new(),
                        },
                    )
                    .map_err(|e| e.to_string())?;
            }
        }
        Ok(outcome)
    }

    /// Saves the active session state atomically to `slot`.
    pub fn save_session(&mut self, slot: &str) -> Result<(), String> {
        self.gameplay.save_slot(slot).map_err(|e| e.to_string())
    }

    /// Loads and verifies `slot`, restoring rules/tick/version (and returning recovery flag).
    pub fn load_session(&mut self, slot: &str) -> Result<bool, String> {
        self.gameplay
            .load_slot(slot, None)
            .map_err(|e| e.to_string())
    }

    /// Exports raw [`GameplaySaveData`] for inspection/tests.
    #[allow(dead_code)]
    pub fn export_save_data(&self) -> GameplaySaveData {
        self.gameplay.export_save_data()
    }

    /// Builds a [`FramePacket`] derived solely from authoritative engine state.
    pub fn build_frame_packet(&self) -> FramePacket {
        let p_pos = self.player_pos();
        let b_pos = self.beacon_pos();
        let activated = self
            .gameplay
            .rules()
            .get_bool("beacon.activated")
            .unwrap_or(false);
        let mut draws = vec![
            DrawCommand {
                mesh: self.ground_mesh,
                position: [0.0, 0.0, 0.0],
            },
            DrawCommand {
                mesh: self.player_mesh,
                position: p_pos,
            },
            DrawCommand {
                mesh: self.beacon_mesh,
                position: b_pos,
            },
        ];
        for pos in &self.pillar_positions {
            draws.push(DrawCommand {
                mesh: self.pillar_mesh,
                position: *pos,
            });
        }
        let beacon_color = if activated {
            ColorRgba::new(0.1, 1.0, 0.4, 1.0)
        } else {
            ColorRgba::new(1.0, 0.65, 0.1, 1.0)
        };
        FramePacket {
            camera: CameraState {
                position: [p_pos[0], p_pos[1] + 5.0, p_pos[2] + 9.0],
                target: p_pos,
                ..CameraState::default()
            },
            draws,
            debug_lines: vec![DebugLine {
                start: p_pos,
                end: b_pos,
                color: beacon_color,
            }],
        }
    }

    /// Returns a redacted snapshot of the live session.
    pub fn snapshot(&self) -> SessionSnapshot {
        let p_pos = self.player_pos();
        let p_vel = self
            .player_body
            .and_then(|b| self.physics.body(b).ok())
            .map(|b| {
                [
                    b.linear_velocity.x,
                    b.linear_velocity.y,
                    b.linear_velocity.z,
                ]
            })
            .unwrap_or([0.0; 3]);
        let b_pos = self.beacon_pos();
        let dx = p_pos[0] - b_pos[0];
        let dy = p_pos[1] - b_pos[1];
        let dz = p_pos[2] - b_pos[2];
        let reward_item_count = self
            .gameplay
            .inventories()
            .get(self.player_inventory)
            .map(|inv| inv.total_quantity(self.reward_item_id))
            .unwrap_or(0);
        SessionSnapshot {
            lifecycle: self.lifecycle,
            scene_id: self.scene_id.clone(),
            simulation_tick: self.gameplay.simulation_tick(),
            state_version: self.gameplay.state_version().0,
            player_position: p_pos,
            player_velocity: p_vel,
            beacon_activated: self
                .gameplay
                .rules()
                .get_bool("beacon.activated")
                .unwrap_or(false),
            beacon_position: b_pos,
            reward_item_count,
            beacon_distance_m: (dx * dx + dy * dy + dz * dz).sqrt(),
            entity_count: self
                .entities
                .diagnostics_snapshot(0, 0, Vec::new())
                .active_entities,
            body_count: self.physics.diagnostics_snapshot().body_count,
            frames_submitted: self.frames_submitted,
            last_step_us: self.last_step_us,
            graphics_backend: self.graphics.name().to_owned(),
        }
    }

    /// Redacted host diagnostics JSON across all coordinated subsystems.
    pub fn diagnostics_json(&self) -> serde_json::Value {
        json!({
            "session": self.snapshot(),
            "mods": self.mods.diagnostics_snapshot(),
            "scripting": self.scripting.diagnostics_snapshot(),
            "gameplay": self.gameplay.diagnostics_snapshot(),
            "lastError": self.last_error,
        })
    }

    /// Graceful shutdown releasing scripts, mods, gameplay, physics, entities, world, and graphics.
    pub fn shutdown(&mut self) {
        if self.lifecycle == HostLifecycleState::Stopped {
            return;
        }
        self.lifecycle = HostLifecycleState::Stopping;
        self.cleanup_scene_state();
        self.lifecycle = HostLifecycleState::Stopped;
    }

    fn cleanup_scene_state(&mut self) {
        let _ = self.gameplay.stop();
        self.scripting.shutdown_all();
        self.mods.shutdown_all(Some(&mut self.resources));
        self.physics.shutdown();
        self.entities.close();
        self.world.close();
        self.graphics.shutdown();
        self.player_entity = None;
        self.player_body = None;
        self.beacon_entity = None;
        self.beacon_body = None;
    }

    fn player_pos(&self) -> [f64; 3] {
        self.player_body
            .and_then(|b| self.physics.body(b).ok())
            .map(|b| [b.position.x, b.position.y, b.position.z])
            .unwrap_or([0.0; 3])
    }

    fn beacon_pos(&self) -> [f64; 3] {
        self.beacon_body
            .and_then(|b| self.physics.body(b).ok())
            .map(|b| [b.position.x, b.position.y, b.position.z])
            .unwrap_or([0.0; 3])
    }

    /// Helper constructing a `PlayerInputCommand` from IPC fixed-point milli-units.
    #[allow(clippy::too_many_arguments)]
    pub fn command_from_milli(
        player_id: u64,
        sequence: u64,
        move_x_milli: i32,
        move_z_milli: i32,
        jump: bool,
        sprint: bool,
        yaw_milli_rad: i32,
        pitch_milli_rad: i32,
    ) -> PlayerInputCommand {
        PlayerInputCommand {
            player_id: PlayerId(player_id),
            sequence,
            movement: MovementIntent {
                move_x: f64::from(move_x_milli) / 1000.0,
                move_z: f64::from(move_z_milli) / 1000.0,
                jump,
                sprint,
            },
            yaw_rad: f64::from(yaw_milli_rad) / 1000.0,
            pitch_rad: f64::from(pitch_milli_rad) / 1000.0,
        }
    }
}

impl Drop for HostOrchestrator {
    fn drop(&mut self) {
        self.shutdown();
    }
}
