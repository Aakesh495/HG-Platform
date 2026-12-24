//! Comprehensive Phase 12 integration, security, determinism, physics/entity, scripting,
//! networking, inventory, interaction, and save/load tests for `hg-gameplay-engine`.

use std::collections::BTreeMap;
use std::fs;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hg_core::{Engine, EngineConfig};
use hg_entity::{EntityEngineSubsystem, EntityScheduler, EntityWorld};
use hg_gameplay_engine::{
    AuthoritativeCommandValidator, AuthoritativeStateHeader, GameRulesConfig, GameStateVersion,
    GameplayCommand, GameplayCommandEnvelope, GameplayEngine, GameplayEngineConfig,
    GameplayEngineSubsystem, GameplayError, GameplaySaveData, GameplaySaveStore, GameplayState,
    GameplaySystem, GameplaySystemContext, GameplaySystemId, GameplaySystemRegistry,
    InteractionKind, InteractionOutcome, InteractionPermission, InteractionRequest,
    InteractionTarget, InventoryId, InventoryManager, ItemDefinition, ItemStack, MovementIntent,
    PlayerId, PlayerInputCommand, ReconciliationOutcome, RuleDefinition, RuleValue,
    GAMEPLAY_SAVE_FORMAT_VERSION,
};
use hg_mod_engine::{ModEngineConfig, ModEngineSubsystem};
use hg_networking::AuthorityRole;
use hg_physics::{PhysicsEngineSubsystem, PhysicsWorld, RigidBodyDescriptor, Vec3};
use hg_resource::AssetId;
use hg_scripting_engine::{
    ScriptCapability, ScriptExecutionLimits, ScriptId, ScriptManifest, ScriptMetadata,
    ScriptRuntimeKind, ScriptVersion, ScriptVersionReq, ScriptingEngine, ScriptingEngineConfig,
    ScriptingEngineSubsystem, HG_SCRIPT_HOST_ENGINE_VERSION, SCRIPT_MANIFEST_FORMAT_VERSION,
};

struct RecordingSystem {
    id: &'static str,
    priority: i32,
    deps: Vec<&'static str>,
    log: Arc<Mutex<Vec<String>>>,
    fail_tick: bool,
}

impl GameplaySystem for RecordingSystem {
    fn id(&self) -> GameplaySystemId {
        GameplaySystemId::new(self.id).unwrap()
    }
    fn priority(&self) -> i32 {
        self.priority
    }
    fn dependencies(&self) -> Vec<GameplaySystemId> {
        self.deps
            .iter()
            .map(|d| GameplaySystemId::new(d).unwrap())
            .collect()
    }
    fn init(&mut self, _ctx: &GameplaySystemContext<'_>) -> hg_gameplay_engine::GameplayResult<()> {
        self.log.lock().unwrap().push(format!("init:{}", self.id));
        Ok(())
    }
    fn tick(&mut self, _ctx: &GameplaySystemContext<'_>) -> hg_gameplay_engine::GameplayResult<()> {
        self.log.lock().unwrap().push(format!("tick:{}", self.id));
        if self.fail_tick {
            return Err(GameplayError::InvalidCommand(
                "simulated system fault".to_owned(),
            ));
        }
        Ok(())
    }
    fn shutdown(&mut self) {
        self.log
            .lock()
            .unwrap()
            .push(format!("shutdown:{}", self.id));
    }
}

fn minimal_wasm_trap_on_event() -> Vec<u8> {
    // Imports: none. Exports: hg_script_on_event(i32) -> i32 (executes unreachable).
    vec![
        0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, // header
        0x01, 0x06, 0x01, 0x60, 0x01, 0x7f, 0x01, 0x7f, // type (i32)->i32
        0x03, 0x02, 0x01, 0x00, // func
        0x07, 0x16, 0x01, 0x12, // export len 18: "hg_script_on_event"
        b'h', b'g', b'_', b's', b'c', b'r', b'i', b'p', b't', b'_', b'o', b'n', b'_', b'e', b'v',
        b'e', b'n', b't', 0x00, 0x00, 0x0a, 0x05, 0x01, 0x03, 0x00, 0x00,
        0x0b, // unreachable; end
    ]
}

fn test_script_manifest(id: &str) -> ScriptManifest {
    ScriptManifest {
        format_version: SCRIPT_MANIFEST_FORMAT_VERSION,
        id: ScriptId::parse(id).unwrap(),
        version: ScriptVersion::parse("1.0.0").unwrap(),
        metadata: ScriptMetadata {
            name: id.to_owned(),
            author: "HG QA".to_owned(),
            description: "Gameplay callback test".to_owned(),
            license: Some("MIT".to_owned()),
        },
        runtime: ScriptRuntimeKind::Wasm,
        entry_module: "main.wasm".to_owned(),
        engine_version: ScriptVersionReq::parse(&format!(">={HG_SCRIPT_HOST_ENGINE_VERSION}"))
            .unwrap(),
        script_api_version: ScriptVersionReq::parse("^1.0.0").unwrap(),
        permissions: [ScriptCapability::SubscribeEvents].into_iter().collect(),
        event_subscriptions: ["game.tick".to_owned(), "gameplay.interaction".to_owned()]
            .into_iter()
            .collect(),
        resource_dependencies: Default::default(),
        optional_dependencies: Vec::new(),
        execution_limits: ScriptExecutionLimits::default(),
        config_schema: None,
        hot_reloadable: false,
    }
}

#[test]
fn lifecycle_transitions_and_system_registry_ordering_cycles_duplicates() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut eng = GameplayEngine::new(GameplayEngineConfig::default()).unwrap();
    assert_eq!(eng.state(), GameplayState::Uninitialized);
    assert!(eng.start().is_err());
    assert!(eng.tick(None).is_err());

    eng.register_system(RecordingSystem {
        id: "sys_c",
        priority: 1,
        deps: vec!["sys_b"],
        log: Arc::clone(&log),
        fail_tick: false,
    })
    .unwrap();
    eng.register_system(RecordingSystem {
        id: "sys_b",
        priority: 5,
        deps: vec!["sys_a"],
        log: Arc::clone(&log),
        fail_tick: true, // fault must be isolated
    })
    .unwrap();
    eng.register_system(RecordingSystem {
        id: "sys_a",
        priority: 10,
        deps: vec![],
        log: Arc::clone(&log),
        fail_tick: false,
    })
    .unwrap();

    // Duplicate rejected.
    assert!(matches!(
        eng.register_system(RecordingSystem {
            id: "sys_a",
            priority: 1,
            deps: vec![],
            log: Arc::clone(&log),
            fail_tick: false,
        }),
        Err(GameplayError::DuplicateSystem(_))
    ));

    eng.initialize().unwrap();
    eng.start().unwrap();
    let errs = eng.tick(None).unwrap();
    assert_eq!(errs.len(), 1);
    assert_eq!(errs[0].0.as_str(), "sys_b");

    eng.pause().unwrap();
    assert!(eng.tick(None).is_err());
    eng.start().unwrap();
    eng.stop().unwrap();
    eng.stop().unwrap(); // idempotent

    let trace = log.lock().unwrap().clone();
    assert_eq!(
        trace,
        vec![
            "init:sys_a",
            "init:sys_b",
            "init:sys_c",
            "tick:sys_a",
            "tick:sys_b",
            "tick:sys_c",
            "shutdown:sys_c",
            "shutdown:sys_b",
            "shutdown:sys_a",
        ]
    );

    // Cycle detection.
    let mut reg = GameplaySystemRegistry::new(8);
    reg.register(RecordingSystem {
        id: "cyc_a",
        priority: 0,
        deps: vec!["cyc_b"],
        log: Arc::clone(&log),
        fail_tick: false,
    })
    .unwrap();
    reg.register(RecordingSystem {
        id: "cyc_b",
        priority: 0,
        deps: vec!["cyc_a"],
        log,
        fail_tick: false,
    })
    .unwrap();
    assert!(matches!(
        reg.resolve_order(),
        Err(GameplayError::SystemDependencyCycle(_))
    ));
}

#[test]
fn rules_player_physics_ownership_and_movement_validation() {
    let mut eng = GameplayEngine::new(GameplayEngineConfig::default()).unwrap();
    eng.rules_mut()
        .register_rule(RuleDefinition {
            key: "movement.gravity_scale".to_owned(),
            default_value: RuleValue::Float(1.0),
            description: "Gravity multiplier".to_owned(),
            min_int: None,
            max_int: None,
            min_float: Some(0.1),
            max_float: Some(5.0),
            max_text_len: None,
        })
        .unwrap();
    assert!(eng
        .rules_mut()
        .set_rule("movement.gravity_scale", RuleValue::Float(9.0))
        .is_err());
    assert!(eng
        .rules_mut()
        .set_rule("movement.gravity_scale", RuleValue::Bool(true))
        .is_err());
    eng.rules_mut()
        .set_rule("movement.gravity_scale", RuleValue::Float(1.5))
        .unwrap();

    let mut ew = EntityWorld::new();
    let eid = ew.spawn().unwrap();
    let mut pw = PhysicsWorld::new();
    let body = pw
        .add_body(RigidBodyDescriptor::dynamic_at(Vec3::ZERO, 80.0))
        .unwrap();
    let p1 = PlayerId(1);
    let p2 = PlayerId(2);
    eng.players_mut()
        .register_player(p1, "Alice", eid, Some(body))
        .unwrap();

    let cmd = PlayerInputCommand {
        player_id: p1,
        sequence: 1,
        movement: MovementIntent {
            move_x: 1.0,
            move_z: 0.0,
            jump: true,
            sprint: false,
        },
        yaw_rad: 0.5,
        pitch_rad: 0.1,
    };
    // Ownership check blocks p2 controlling p1.
    assert!(matches!(
        eng.submit_player_input(p2, &cmd, Some(&mut pw)),
        Err(GameplayError::OwnershipDenied { .. })
    ));
    // Valid command updates physics body velocity and jump impulse.
    eng.submit_player_input(p1, &cmd, Some(&mut pw)).unwrap();
    let b = pw.body(body).unwrap();
    assert!(b.linear_velocity.x > 0.0);
    assert!(b.linear_velocity.y > 0.0);
    // Replay of sequence 1 rejected.
    assert!(matches!(
        eng.submit_player_input(p1, &cmd, Some(&mut pw)),
        Err(GameplayError::StaleVersion { .. })
    ));
    // NaN / out-of-range intent rejected.
    let bad = PlayerInputCommand {
        player_id: p1,
        sequence: 2,
        movement: MovementIntent {
            move_x: 5.0,
            move_z: 0.0,
            jump: false,
            sprint: false,
        },
        yaw_rad: 0.0,
        pitch_rad: 0.0,
    };
    assert!(matches!(
        eng.submit_player_input(p1, &bad, None),
        Err(GameplayError::InvalidCommand(_))
    ));
}

#[test]
fn interaction_validation_permissions_cooldown_and_scripting_isolation() {
    let mut eng = GameplayEngine::new(GameplayEngineConfig::default()).unwrap();
    eng.initialize().unwrap();
    eng.start().unwrap();
    let mut ew = EntityWorld::new();
    let target_ent = ew.spawn().unwrap();
    let actor = PlayerId(7);
    let other = PlayerId(8);

    // Out of range rejected.
    let far = InteractionRequest {
        actor,
        target: InteractionTarget::Entity {
            entity_id: target_ent,
        },
        kind: InteractionKind::Use,
        distance_m: 12.0,
        target_available: true,
        permission: InteractionPermission::Anyone,
    };
    assert!(eng.perform_interaction(&far, None).is_err());

    // OwnerOnly denies other actor.
    let locked = InteractionRequest {
        actor: other,
        distance_m: 1.5,
        permission: InteractionPermission::OwnerOnly(actor),
        ..far.clone()
    };
    assert!(eng.perform_interaction(&locked, None).is_err());

    // Valid interaction succeeds and triggers cooldown.
    let ok = InteractionRequest {
        actor,
        distance_m: 1.5,
        permission: InteractionPermission::OwnerOnly(actor),
        ..far
    };
    assert!(matches!(
        eng.perform_interaction(&ok, None).unwrap(),
        InteractionOutcome::Completed { .. }
    ));
    assert!(eng.perform_interaction(&ok, None).is_err()); // cooldown active

    // Advance past cooldown ticks (5).
    for _ in 0..6 {
        let _ = eng.tick(None).unwrap();
    }

    // Trapping script callback is isolated and does NOT crash gameplay interaction!
    let mut script_eng = ScriptingEngine::new(ScriptingEngineConfig::default()).unwrap();
    let sid = script_eng
        .register_script(
            test_script_manifest("gp_trap"),
            minimal_wasm_trap_on_event(),
        )
        .unwrap();
    script_eng.start_script(&sid).unwrap();
    assert!(matches!(
        eng.perform_interaction(&ok, Some(&mut script_eng)).unwrap(),
        InteractionOutcome::Completed { .. }
    ));
    assert!(eng.diagnostics_snapshot().script_callback_failures >= 1);
}

#[test]
fn inventory_atomic_transfers_capacity_duplication_prevention_and_metadata() {
    let mut mgr = InventoryManager::new();
    let item = AssetId::from_logical_key("items/iron_ingot").unwrap();
    mgr.register_item(ItemDefinition {
        id: item,
        display_name: "Iron Ingot".to_owned(),
        max_stack: 10,
    })
    .unwrap();

    let p1 = PlayerId(1);
    let p2 = PlayerId(2);
    let inv_a = InventoryId(1);
    let inv_b = InventoryId(2);
    mgr.create_inventory(inv_a, Some(p1), 2).unwrap();
    mgr.create_inventory(inv_b, Some(p1), 1).unwrap();

    // Secret-like metadata key rejected.
    let mut bad_meta = BTreeMap::new();
    bad_meta.insert("api_key".to_owned(), "secret".to_owned());
    assert!(mgr
        .insert_checked(
            p1,
            inv_a,
            ItemStack {
                item_id: item,
                quantity: 1,
                metadata: bad_meta,
            }
        )
        .is_err());

    // Insert 8 items into A, 10 items into B (B is full).
    mgr.insert_checked(
        p1,
        inv_a,
        ItemStack {
            item_id: item,
            quantity: 8,
            metadata: BTreeMap::new(),
        },
    )
    .unwrap();
    mgr.insert_checked(
        p1,
        inv_b,
        ItemStack {
            item_id: item,
            quantity: 10,
            metadata: BTreeMap::new(),
        },
    )
    .unwrap();

    // Transfer to full B fails atomically — ZERO item loss or duplication.
    assert!(mgr.transfer_atomic(p1, inv_a, 0, inv_b, 3).is_err());
    assert_eq!(mgr.get(inv_a).unwrap().total_quantity(item), 8);
    assert_eq!(mgr.get(inv_b).unwrap().total_quantity(item), 10);

    // Ownership denied for p2.
    assert!(mgr.transfer_atomic(p2, inv_a, 0, inv_b, 1).is_err());

    // Free space in B and perform valid transfer conserving total quantity (18).
    let inv_c = InventoryId(3);
    mgr.create_inventory(inv_c, Some(p1), 2).unwrap();
    mgr.transfer_atomic(p1, inv_a, 0, inv_c, 5).unwrap();
    assert_eq!(mgr.get(inv_a).unwrap().total_quantity(item), 3);
    assert_eq!(mgr.get(inv_c).unwrap().total_quantity(item), 5);
    assert_eq!(
        mgr.get(inv_a).unwrap().total_quantity(item)
            + mgr.get(inv_b).unwrap().total_quantity(item)
            + mgr.get(inv_c).unwrap().total_quantity(item),
        18
    );
}

#[test]
fn networking_validation_stale_rejection_and_packet_roundtrip() {
    let mut validator = AuthoritativeCommandValidator::new(AuthorityRole::ServerAuthoritative, 5);
    let p1 = PlayerId(1);
    let p2 = PlayerId(2);
    let env = GameplayCommandEnvelope {
        base_state_version: GameStateVersion(10),
        sender: p1,
        command: GameplayCommand::PlayerInput(PlayerInputCommand {
            player_id: p1,
            sequence: 3,
            movement: MovementIntent::default(),
            yaw_rad: 0.0,
            pitch_rad: 0.0,
        }),
    };
    let pkt = AuthoritativeCommandValidator::encode_command_packet(42, &env).unwrap();
    let decoded = AuthoritativeCommandValidator::decode_command_packet(&pkt).unwrap();
    assert_eq!(decoded, env);

    // Valid command passes.
    assert!(validator
        .validate(p1, GameStateVersion(12), &decoded)
        .is_ok());
    // Spoofed sender rejected.
    assert!(matches!(
        validator.validate(p2, GameStateVersion(12), &decoded),
        Err(GameplayError::OwnershipDenied { .. })
    ));
    // Stale base state version rejected (lag 10 > max 5).
    assert!(matches!(
        validator.validate(p1, GameStateVersion(20), &decoded),
        Err(GameplayError::StaleVersion { .. })
    ));

    // Reconciliation checks.
    assert_eq!(
        AuthoritativeCommandValidator::evaluate_reconciliation(
            GameStateVersion(10),
            &AuthoritativeStateHeader {
                simulation_tick: 5,
                state_version: GameStateVersion(8),
                ack_input_sequence: 2,
            }
        ),
        ReconciliationOutcome::StaleIgnored
    );
    assert_eq!(
        AuthoritativeCommandValidator::evaluate_reconciliation(
            GameStateVersion(10),
            &AuthoritativeStateHeader {
                simulation_tick: 6,
                state_version: GameStateVersion(12),
                ack_input_sequence: 4,
            }
        ),
        ReconciliationOutcome::ReconcileRequired {
            target_version: GameStateVersion(12)
        }
    );
}

#[test]
fn save_load_roundtrip_path_confinement_and_corrupt_recovery() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = GameplaySaveStore::new(dir.path()).unwrap();
    let data = GameplaySaveData {
        format_version: GAMEPLAY_SAVE_FORMAT_VERSION,
        simulation_tick: 99,
        state_version: GameStateVersion(14),
        rules: GameRulesConfig {
            rules_version: 1,
            values: BTreeMap::new(),
        },
        players: Vec::new(),
        inventories: Vec::new(),
    };
    store.save_atomic("slot_1", &data).unwrap();
    let (loaded, recovered) = store.load_verified("slot_1", None).unwrap();
    assert!(!recovered);
    assert_eq!(loaded, Some(data));

    // Path traversal slot name rejected.
    assert!(store.load_verified("../escape", None).is_err());

    // Tampered save quarantined & recovered cleanly.
    fs::write(
        dir.path().join("slot_1.hgsave"),
        b"{\"formatVersion\":1,\"sha256\":\"bad\",\"payloadJson\":\"{}\"}",
    )
    .unwrap();
    let (after_tamper, recovered_tamper) = store.load_verified("slot_1", None).unwrap();
    assert!(recovered_tamper);
    assert!(after_tamper.is_none());
    assert!(dir.path().join("slot_1.hgsave.corrupt").exists());
}

#[test]
fn gameplay_subsystem_mounts_inside_hg_core_engine() {
    let esub = EntityEngineSubsystem::new(EntityWorld::new(), EntityScheduler::new());
    let psub = PhysicsEngineSubsystem::new(PhysicsWorld::new());
    let msub = ModEngineSubsystem::new(ModEngineConfig::default()).unwrap();
    let ssub = ScriptingEngineSubsystem::with_shared_mod_wasm_engine(
        ScriptingEngineConfig::default(),
        msub.mod_engine(),
    )
    .unwrap();
    let gsub = GameplayEngineSubsystem::new(GameplayEngineConfig::default()).unwrap();

    let mut engine = Engine::builder(EngineConfig::default())
        .unwrap()
        .register_subsystem(esub)
        .unwrap()
        .register_subsystem(psub)
        .unwrap()
        .register_subsystem(msub)
        .unwrap()
        .register_subsystem(ssub)
        .unwrap()
        .register_subsystem(gsub)
        .unwrap()
        .build()
        .unwrap();

    engine.initialize().unwrap();
    engine.start().unwrap();
    let _ = engine.step_frame(Duration::from_millis(20)).unwrap();
    let snap = engine
        .subsystems()
        .get::<GameplayEngineSubsystem>()
        .unwrap()
        .diagnostics_snapshot();
    assert_eq!(snap.state, GameplayState::Running);
    assert!(snap.simulation_tick >= 1);
    engine.shutdown().unwrap();
}
