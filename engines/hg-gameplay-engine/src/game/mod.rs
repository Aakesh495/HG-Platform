//! Top-level [`GameplayEngine`] orchestrator and `hg-core::Subsystem` integration.

use std::any::Any;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use hg_core::{EngineResult, Subsystem, SubsystemContext, SubsystemDescriptor, SubsystemId};
use hg_networking::AuthorityRole;
use hg_performance::Gauge;
use hg_physics::PhysicsWorld;
use hg_scripting_engine::ScriptingEngine;
use serde::{Deserialize, Serialize};

use crate::diagnostics::GameplayDiagnosticsSnapshot;
use crate::error::{GameplayError, GameplayResult};
use crate::events::{GameplayEvent, GameplayEventQueue};
use crate::interaction::{InteractionManager, InteractionOutcome, InteractionRequest};
use crate::inventory::InventoryManager;
use crate::networking::{AuthoritativeCommandValidator, GameplayCommandEnvelope};
use crate::player::{PlayerId, PlayerInputCommand, PlayerRegistry};
use crate::rules::GameRulesRegistry;
use crate::save::{
    GameplaySaveData, GameplaySaveStore, SaveMigrator, GAMEPLAY_SAVE_FORMAT_VERSION,
};
use crate::scripting::GameplayScriptBridge;
use crate::state::{GameStateVersion, GameplaySnapshot, GameplayState};
use crate::systems::{GameplaySystem, GameplaySystemContext, GameplaySystemRegistry};

/// Stable [`SubsystemId`] used when mounting [`GameplayEngineSubsystem`] into `hg-core::Engine`.
pub const GAMEPLAY_ENGINE_SUBSYSTEM_ID: SubsystemId = SubsystemId::new("hg_gameplay_engine");

const GAMEPLAY_DEPS: &[SubsystemId] = &[
    hg_entity::ENTITY_ENGINE_SUBSYSTEM_ID,
    hg_physics::PHYSICS_ENGINE_SUBSYSTEM_ID,
    hg_scripting_engine::SCRIPTING_ENGINE_SUBSYSTEM_ID,
];

/// Validated configuration for [`GameplayEngine`].
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameplayEngineConfig {
    /// Fixed simulation timestep in seconds (`> 0`).
    pub fixed_dt_secs: f64,
    /// Maximum registered gameplay systems.
    pub max_systems: usize,
    /// Bounded gameplay event queue depth.
    pub event_queue_capacity: usize,
    /// Maximum gameplay events forwarded to scripting per tick.
    pub max_script_events_per_tick: usize,
    /// Maximum allowed interaction range in meters.
    pub max_interaction_range_m: f64,
    /// Default interaction cooldown in simulation ticks.
    pub interaction_cooldown_ticks: u64,
    /// Authority role assigned to the networking command validator.
    pub authority_role: AuthorityRole,
    /// Maximum tolerated state-version lag for incoming commands.
    pub max_command_version_lag: u64,
    /// Optional confined root directory for atomic save slots.
    pub save_root: Option<PathBuf>,
}

impl Default for GameplayEngineConfig {
    fn default() -> Self {
        Self {
            fixed_dt_secs: 1.0 / 60.0,
            max_systems: 64,
            event_queue_capacity: 256,
            max_script_events_per_tick: 32,
            max_interaction_range_m: 6.0,
            interaction_cooldown_ticks: 5,
            authority_role: AuthorityRole::ServerAuthoritative,
            max_command_version_lag: 120,
            save_root: None,
        }
    }
}

impl GameplayEngineConfig {
    /// Validates all configuration bounds.
    pub fn validate(self) -> GameplayResult<Self> {
        if !self.fixed_dt_secs.is_finite() || self.fixed_dt_secs <= 0.0 || self.fixed_dt_secs > 1.0
        {
            return Err(GameplayError::InvalidConfig {
                field: "fixed_dt_secs",
                message: "must be finite and within (0.0, 1.0]".to_owned(),
            });
        }
        if self.max_systems == 0 || self.max_systems > 512 {
            return Err(GameplayError::InvalidConfig {
                field: "max_systems",
                message: "must be within 1..=512".to_owned(),
            });
        }
        if self.event_queue_capacity == 0 || self.event_queue_capacity > 65_536 {
            return Err(GameplayError::InvalidConfig {
                field: "event_queue_capacity",
                message: "must be within 1..=65536".to_owned(),
            });
        }
        Ok(self)
    }
}

/// Core generic HG Gameplay Engine coordinating lifecycle, systems, rules, players,
/// interactions, inventories, bounded events, scripting bridge, networking validation,
/// and confined save/load persistence.
pub struct GameplayEngine {
    config: GameplayEngineConfig,
    state: GameplayState,
    simulation_tick: u64,
    state_version: GameStateVersion,
    last_tick_duration_us: u64,
    rules: GameRulesRegistry,
    systems: GameplaySystemRegistry,
    players: PlayerRegistry,
    interactions: InteractionManager,
    inventories: InventoryManager,
    events: GameplayEventQueue,
    script_bridge: GameplayScriptBridge,
    net_validator: AuthoritativeCommandValidator,
    save_store: Option<GameplaySaveStore>,
    rejected_commands: u64,
}

impl GameplayEngine {
    /// Creates a new uninitialized [`GameplayEngine`].
    pub fn new(config: GameplayEngineConfig) -> GameplayResult<Self> {
        let cfg = config.validate()?;
        let save_store = if let Some(ref root) = cfg.save_root {
            Some(GameplaySaveStore::new(root)?)
        } else {
            None
        };
        Ok(Self {
            systems: GameplaySystemRegistry::new(cfg.max_systems),
            events: GameplayEventQueue::new(cfg.event_queue_capacity),
            script_bridge: GameplayScriptBridge::new(cfg.max_script_events_per_tick),
            interactions: InteractionManager::new(
                cfg.max_interaction_range_m,
                cfg.interaction_cooldown_ticks,
            ),
            net_validator: AuthoritativeCommandValidator::new(
                cfg.authority_role,
                cfg.max_command_version_lag,
            ),
            config: cfg,
            state: GameplayState::Uninitialized,
            simulation_tick: 0,
            state_version: GameStateVersion(1),
            last_tick_duration_us: 0,
            rules: GameRulesRegistry::new(1),
            players: PlayerRegistry::new(),
            inventories: InventoryManager::new(),
            save_store,
            rejected_commands: 0,
        })
    }

    /// Current lifecycle state.
    pub const fn state(&self) -> GameplayState {
        self.state
    }

    /// Current monotonic simulation tick.
    pub const fn simulation_tick(&self) -> u64 {
        self.simulation_tick
    }

    /// Current authoritative state version.
    pub const fn state_version(&self) -> GameStateVersion {
        self.state_version
    }

    /// Immutable reference to the game rules registry.
    pub const fn rules(&self) -> &GameRulesRegistry {
        &self.rules
    }

    /// Mutable reference to the game rules registry.
    pub fn rules_mut(&mut self) -> &mut GameRulesRegistry {
        &mut self.rules
    }

    /// Immutable reference to the player registry.
    pub const fn players(&self) -> &PlayerRegistry {
        &self.players
    }

    /// Mutable reference to the player registry.
    pub fn players_mut(&mut self) -> &mut PlayerRegistry {
        &mut self.players
    }

    /// Immutable reference to the inventory manager.
    pub const fn inventories(&self) -> &InventoryManager {
        &self.inventories
    }

    /// Mutable reference to the inventory manager.
    pub fn inventories_mut(&mut self) -> &mut InventoryManager {
        &mut self.inventories
    }

    /// Registers a gameplay system prior to initialization.
    pub fn register_system<S: GameplaySystem + 'static>(
        &mut self,
        system: S,
    ) -> GameplayResult<()> {
        if !matches!(
            self.state,
            GameplayState::Uninitialized | GameplayState::Stopped
        ) {
            return Err(GameplayError::InvalidTransition {
                from: self.state,
                to: GameplayState::Initializing,
            });
        }
        self.systems.register(system)
    }

    /// Resolves system dependencies and initializes (`Uninitialized/Stopped → Initializing → Ready`).
    pub fn initialize(&mut self) -> GameplayResult<()> {
        self.state = self.state.transition(GameplayState::Initializing)?;
        let ctx = GameplaySystemContext {
            simulation_tick: self.simulation_tick,
            fixed_dt_secs: self.config.fixed_dt_secs,
            rules: &self.rules,
        };
        if let Err(err) = self.systems.init_all(&ctx) {
            self.state = GameplayState::Failed;
            return Err(err);
        }
        self.state = self.state.transition(GameplayState::Ready)?;
        Ok(())
    }

    /// Starts or resumes simulation (`Ready/Paused → Running`).
    pub fn start(&mut self) -> GameplayResult<()> {
        self.state = self.state.transition(GameplayState::Running)?;
        Ok(())
    }

    /// Pauses simulation (`Running → Paused`).
    pub fn pause(&mut self) -> GameplayResult<()> {
        self.state = self.state.transition(GameplayState::Paused)?;
        Ok(())
    }

    /// Orderly shutdown in reverse system order (`→ Stopping → Stopped`).
    pub fn stop(&mut self) -> GameplayResult<()> {
        if self.state == GameplayState::Stopped {
            return Ok(());
        }
        self.state = self.state.transition(GameplayState::Stopping)?;
        self.systems.shutdown_all();
        while self.events.pop().is_some() {}
        self.state = self.state.transition(GameplayState::Stopped)?;
        Ok(())
    }

    /// Advances simulation by one deterministic fixed tick, optionally forwarding queued
    /// events to `scripting` with bounded work and full error isolation.
    pub fn tick(
        &mut self,
        scripting: Option<&mut ScriptingEngine>,
    ) -> GameplayResult<Vec<(crate::systems::GameplaySystemId, String)>> {
        if self.state != GameplayState::Running {
            return Err(GameplayError::InvalidTransition {
                from: self.state,
                to: GameplayState::Running,
            });
        }
        let start = Instant::now();
        self.simulation_tick = self.simulation_tick.saturating_add(1);
        let ctx = GameplaySystemContext {
            simulation_tick: self.simulation_tick,
            fixed_dt_secs: self.config.fixed_dt_secs,
            rules: &self.rules,
        };
        let (_run, errors) = self.systems.tick_all(&ctx);
        let _ = self.events.push(GameplayEvent::Tick {
            tick: self.simulation_tick,
        });

        let batch = self
            .events
            .drain_bounded(self.config.max_script_events_per_tick);
        if let Some(script_eng) = scripting {
            let _ = self.script_bridge.forward_batch(script_eng, &batch);
        }
        self.last_tick_duration_us = start.elapsed().as_micros() as u64;
        Ok(errors)
    }

    /// Validates and applies a player input command (optionally updating `physics_world`).
    pub fn submit_player_input(
        &mut self,
        caller: PlayerId,
        cmd: &PlayerInputCommand,
        physics: Option<&mut PhysicsWorld>,
    ) -> GameplayResult<()> {
        if let Err(err) = self.players.apply_input_command(caller, cmd, physics) {
            self.rejected_commands = self.rejected_commands.saturating_add(1);
            return Err(err);
        }
        self.state_version = self.state_version.next();
        Ok(())
    }

    /// Validates a remote command envelope before accepting it for gameplay application.
    pub fn validate_remote_command(
        &mut self,
        authenticated_player: PlayerId,
        env: &GameplayCommandEnvelope,
    ) -> GameplayResult<()> {
        if let Err(err) = self
            .net_validator
            .validate(authenticated_player, self.state_version, env)
        {
            self.rejected_commands = self.rejected_commands.saturating_add(1);
            return Err(err);
        }
        Ok(())
    }

    /// Performs a validated interaction with optional Phase 11 script cancellation hook.
    pub fn perform_interaction(
        &mut self,
        req: &InteractionRequest,
        scripting: Option<&mut ScriptingEngine>,
    ) -> GameplayResult<InteractionOutcome> {
        let cancel_reason = if let Some(script_eng) = scripting {
            let ev = GameplayEvent::InteractionPerformed {
                actor: req.actor,
                kind: req.kind,
            };
            let summary = self.script_bridge.forward_event(script_eng, &ev);
            summary
                .cancelled
                .then(|| "cancelled by authorized script hook".to_owned())
        } else {
            None
        };
        let outcome = self
            .interactions
            .execute(req, self.simulation_tick, cancel_reason)?;
        if matches!(outcome, InteractionOutcome::Completed { .. }) {
            let _ = self.events.push(GameplayEvent::InteractionPerformed {
                actor: req.actor,
                kind: req.kind,
            });
            self.state_version = self.state_version.next();
        }
        Ok(outcome)
    }

    /// Builds a serializable save payload capturing current rules, players, and inventories.
    pub fn export_save_data(&self) -> GameplaySaveData {
        GameplaySaveData {
            format_version: GAMEPLAY_SAVE_FORMAT_VERSION,
            simulation_tick: self.simulation_tick,
            state_version: self.state_version,
            rules: self.rules.snapshot(),
            players: self.players.snapshot(),
            inventories: self.inventories.snapshot(),
        }
    }

    /// Atomically saves current gameplay state to `slot_name`.
    pub fn save_slot(&mut self, slot_name: &str) -> GameplayResult<()> {
        let data = self.export_save_data();
        let store = self
            .save_store
            .as_mut()
            .ok_or_else(|| GameplayError::SaveError("save_root is not configured".to_owned()))?;
        store.save_atomic(slot_name, &data)
    }

    /// Loads and verifies a save slot, applying rules atomically on success.
    pub fn load_slot(
        &mut self,
        slot_name: &str,
        migrator: Option<&SaveMigrator>,
    ) -> GameplayResult<bool> {
        let store = self
            .save_store
            .as_mut()
            .ok_or_else(|| GameplayError::SaveError("save_root is not configured".to_owned()))?;
        let (maybe_data, recovered) = store.load_verified(slot_name, migrator)?;
        if let Some(data) = maybe_data {
            self.rules.apply_snapshot(&data.rules)?;
            self.simulation_tick = data.simulation_tick;
            self.state_version = data.state_version;
        }
        Ok(recovered)
    }

    /// Lightweight deterministic state snapshot.
    pub fn snapshot(&self) -> GameplaySnapshot {
        GameplaySnapshot {
            state: self.state,
            simulation_tick: self.simulation_tick,
            state_version: self.state_version,
            active_systems: self.systems.active_count(),
            player_count: self.players.len(),
            inventory_count: self.inventories.len(),
            rules_version: self.rules.rules_version(),
        }
    }

    /// Secret-redacted diagnostics snapshot under `hg.gameplay.*`.
    pub fn diagnostics_snapshot(&self) -> GameplayDiagnosticsSnapshot {
        GameplayDiagnosticsSnapshot {
            state: self.state,
            simulation_tick: self.simulation_tick,
            state_version: self.state_version,
            active_systems: self.systems.active_count(),
            last_tick_duration_us: self.last_tick_duration_us,
            interaction_requests_completed: self.interactions.completed_count(),
            interaction_requests_rejected: self.interactions.rejected_count(),
            rejected_commands: self.rejected_commands,
            inventory_tx_failures: self.inventories.transaction_failures(),
            script_callback_failures: self.script_bridge.callback_errors(),
            save_load_failures: self
                .save_store
                .as_ref()
                .map(|s| s.failure_count())
                .unwrap_or(0),
            event_queue_depth: self.events.len(),
            systems: self.systems.diagnostics(),
        }
    }
}

struct GameplayPerfGauges {
    active_systems: Gauge,
    last_tick_duration_us: Gauge,
    interactions_rejected: Gauge,
    rejected_commands: Gauge,
    inventory_tx_failures: Gauge,
    script_callback_failures: Gauge,
    save_load_failures: Gauge,
    event_queue_depth: Gauge,
}

/// Managed `hg-core::Subsystem` wrapping [`GameplayEngine`].
pub struct GameplayEngineSubsystem {
    engine: GameplayEngine,
    perf_gauges: Option<GameplayPerfGauges>,
}

impl GameplayEngineSubsystem {
    /// Creates a new subsystem with validated `config`.
    pub fn new(config: GameplayEngineConfig) -> GameplayResult<Self> {
        Ok(Self {
            engine: GameplayEngine::new(config)?,
            perf_gauges: None,
        })
    }

    /// Immutable reference to the inner [`GameplayEngine`].
    pub const fn gameplay(&self) -> &GameplayEngine {
        &self.engine
    }

    /// Mutable reference to the inner [`GameplayEngine`].
    pub fn gameplay_mut(&mut self) -> &mut GameplayEngine {
        &mut self.engine
    }

    /// Redacted [`GameplayDiagnosticsSnapshot`].
    pub fn diagnostics_snapshot(&self) -> GameplayDiagnosticsSnapshot {
        self.engine.diagnostics_snapshot()
    }

    fn sync_gauges(&mut self, ctx: &mut SubsystemContext<'_>) {
        if self.perf_gauges.is_none() {
            if let Some(diag) = ctx.diagnostics.as_deref() {
                let reg = diag.registry();
                self.perf_gauges = Some(GameplayPerfGauges {
                    active_systems: reg.gauge("hg.gameplay.active_systems", &[]),
                    last_tick_duration_us: reg.gauge_with_unit(
                        "hg.gameplay.tick_duration_us",
                        &[],
                        "us",
                    ),
                    interactions_rejected: reg.gauge("hg.gameplay.interactions_rejected", &[]),
                    rejected_commands: reg.gauge("hg.gameplay.rejected_commands", &[]),
                    inventory_tx_failures: reg.gauge("hg.gameplay.inventory_tx_failures", &[]),
                    script_callback_failures: reg
                        .gauge("hg.gameplay.script_callback_failures", &[]),
                    save_load_failures: reg.gauge("hg.gameplay.save_load_failures", &[]),
                    event_queue_depth: reg.gauge("hg.gameplay.event_queue_depth", &[]),
                });
            }
        }
        if let Some(g) = self.perf_gauges.as_ref() {
            let snap = self.engine.diagnostics_snapshot();
            g.active_systems.set(snap.active_systems as f64);
            g.last_tick_duration_us
                .set(snap.last_tick_duration_us as f64);
            g.interactions_rejected
                .set(snap.interaction_requests_rejected as f64);
            g.rejected_commands.set(snap.rejected_commands as f64);
            g.inventory_tx_failures
                .set(snap.inventory_tx_failures as f64);
            g.script_callback_failures
                .set(snap.script_callback_failures as f64);
            g.save_load_failures.set(snap.save_load_failures as f64);
            g.event_queue_depth.set(snap.event_queue_depth as f64);
        }
    }
}

impl Subsystem for GameplayEngineSubsystem {
    fn descriptor(&self) -> SubsystemDescriptor {
        SubsystemDescriptor {
            id: GAMEPLAY_ENGINE_SUBSYSTEM_ID,
            dependencies: GAMEPLAY_DEPS,
            update_priority: 32,
        }
    }

    fn init(&mut self, ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
        self.engine
            .initialize()
            .map_err(|e| hg_core::EngineError::Failed {
                message: e.to_string(),
            })?;
        self.sync_gauges(ctx);
        Ok(())
    }

    fn start(&mut self, ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
        self.engine
            .start()
            .map_err(|e| hg_core::EngineError::Failed {
                message: e.to_string(),
            })?;
        self.sync_gauges(ctx);
        Ok(())
    }

    fn pause(&mut self, ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
        if self.engine.state() == GameplayState::Running {
            let _ = self.engine.pause();
        }
        self.sync_gauges(ctx);
        Ok(())
    }

    fn resume(&mut self, ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
        if self.engine.state() == GameplayState::Paused {
            let _ = self.engine.start();
        }
        self.sync_gauges(ctx);
        Ok(())
    }

    fn fixed_update(&mut self, ctx: &mut SubsystemContext<'_>, _dt: Duration) -> EngineResult<()> {
        if self.engine.state() == GameplayState::Running {
            let _ = self.engine.tick(None);
        }
        self.sync_gauges(ctx);
        Ok(())
    }

    fn shutdown(&mut self, ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
        let _ = self.engine.stop();
        self.sync_gauges(ctx);
        Ok(())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
