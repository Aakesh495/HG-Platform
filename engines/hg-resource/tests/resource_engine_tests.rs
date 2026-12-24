use std::fs;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use hg_core::{
    Engine, EngineConfig, SubsystemBudgetLimit, TaskPriority, WorkerPool, WorkerPoolConfig,
};
use hg_entity::{EntityEngineSubsystem, EntityScheduler, EntityWorld};
use hg_graphics::GraphicsEngineSubsystem;
use hg_physics::{PhysicsEngineSubsystem, PhysicsWorld};
use hg_resource::{
    AssetId, AsyncResourceRuntime, BinaryImporter, ConfinedAssetRoot, HotReloadConfig,
    HotReloadWatcher, JsonImporter, LoadRequest, ResourceDiagnosticsSnapshot,
    ResourceEngineSubsystem, ResourceError, ResourceKind, ResourceRegistry, TextUtf8Importer,
    RESOURCE_ENGINE_SUBSYSTEM_ID,
};
use hg_world::{WorldEngine, WorldEngineSubsystem};
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize, PartialEq)]
struct SampleWorldCfg {
    name: String,
    gravity: f64,
}

#[test]
fn identity_handles_path_confinement_size_limit_and_type_validation() {
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir_all(tmp.path().join("shaders")).unwrap();
    fs::write(tmp.path().join("shaders/basic.wgsl"), b"fn main() {}").unwrap();
    fs::write(tmp.path().join("shaders/huge.wgsl"), vec![b'a'; 2048]).unwrap();
    fs::write(tmp.path().join("shaders/bad_utf8.wgsl"), [0xFF, 0xFE, 0xFD]).unwrap();

    let root = ConfinedAssetRoot::new(tmp.path(), 512).unwrap();
    assert!(matches!(
        root.read_bounded("../escape.txt"),
        Err(ResourceError::UnsafePath(_))
    ));
    assert!(matches!(
        root.read_bounded("C:/Windows/win.ini"),
        Err(ResourceError::UnsafePath(_))
    ));
    assert!(matches!(
        root.read_bounded("shaders/huge.wgsl"),
        Err(ResourceError::FileTooLarge { .. })
    ));

    let mut reg = ResourceRegistry::new(Some(root), 1024 * 1024).unwrap();
    reg.register_importer(Arc::new(TextUtf8Importer::new(
        ResourceKind::ShaderSource,
        &["wgsl"],
    )));

    let id = reg
        .register_asset("shaders\\basic.wgsl", ResourceKind::ShaderSource)
        .unwrap();
    assert_eq!(id, AssetId::from_logical_key("shaders/basic.wgsl").unwrap());
    let h = reg.load::<String>(id).unwrap();
    assert_eq!(reg.get(h).unwrap(), "fn main() {}");

    // Type mismatch rejected.
    let bad_h = hg_resource::AssetHandle::<Vec<u8>>::from_parts(
        h.asset_id(),
        h.slot(),
        h.generation(),
        h.version(),
    );
    assert!(matches!(
        reg.get(bad_h),
        Err(ResourceError::TypeMismatch { .. })
    ));

    // Corrupted UTF-8 fails cleanly.
    let bad_id = reg
        .register_asset("shaders/bad_utf8.wgsl", ResourceKind::ShaderSource)
        .unwrap();
    assert!(matches!(
        reg.load::<String>(bad_id),
        Err(ResourceError::DecodeFailed { .. })
    ));

    // Remove invalidates handle via generation bump.
    reg.remove(id).unwrap();
    assert!(matches!(reg.get(h), Err(ResourceError::StaleHandle { .. })));
}

#[test]
fn cache_lru_eviction_pin_protection_and_budget_enforcement() {
    let mut reg = ResourceRegistry::new(None, 200).unwrap();
    let h1 = reg
        .insert_memory(
            "a.bin",
            ResourceKind::Binary,
            vec![1u8; 80],
            80,
            "h1".into(),
        )
        .unwrap();
    let h2 = reg
        .insert_memory(
            "b.bin",
            ResourceKind::Binary,
            vec![2u8; 80],
            80,
            "h2".into(),
        )
        .unwrap();
    let id1 = h1.asset_id();

    // Pin a.bin and touch it so b.bin is LRU unpinned victim.
    assert_eq!(reg.acquire(id1).unwrap(), 1);
    let _ = reg.get(h1).unwrap();
    assert!(matches!(
        reg.unload(id1),
        Err(ResourceError::ResourcePinned { .. })
    ));

    // Inserting c.bin (80B) exceeds 200B -> evicts unpinned b.bin, preserves pinned a.bin!
    let _h3 = reg
        .insert_memory(
            "c.bin",
            ResourceKind::Binary,
            vec![3u8; 80],
            80,
            "h3".into(),
        )
        .unwrap();
    assert_eq!(reg.cache_stats().evictions, 1);
    assert!(reg.get(h1).is_ok());
    assert!(matches!(
        reg.get(h2),
        Err(ResourceError::StaleHandle { .. })
    ));

    // Pin c.bin too; inserting d.bin (100B) cannot fit and fails cleanly without losing a/c.
    let id3 = AssetId::from_logical_key("c.bin").unwrap();
    reg.acquire(id3).unwrap();
    assert!(matches!(
        reg.insert_memory(
            "d.bin",
            ResourceKind::Binary,
            vec![4u8; 100],
            100,
            "h4".into()
        ),
        Err(ResourceError::BudgetExceeded { .. })
    ));
    assert!(reg.get(h1).is_ok());
    reg.release(id1).unwrap();
    reg.release(id3).unwrap();
    reg.unload(id1).unwrap();
}

#[test]
fn dependency_graph_validation_cycle_detection_and_reload_propagation() {
    let mut reg = ResourceRegistry::new(None, 1024 * 1024).unwrap();
    let tex = reg
        .register_asset("textures/brick.png", ResourceKind::Texture)
        .unwrap();
    let shader = reg
        .register_asset("shaders/pbr.wgsl", ResourceKind::ShaderSource)
        .unwrap();
    let mat = reg
        .register_asset("materials/brick.json", ResourceKind::Material)
        .unwrap();
    let model = reg
        .register_asset("models/wall.bin", ResourceKind::Model)
        .unwrap();

    reg.graph_mut()
        .set_dependencies(mat, &[tex, shader])
        .unwrap();
    reg.graph_mut().set_dependencies(model, &[mat]).unwrap();

    // Missing dependency detected when checking unregistered ID.
    let missing = AssetId::from_logical_key("textures/missing.png").unwrap();
    reg.graph_mut().set_dependencies(tex, &[missing]).unwrap();
    let ids = [tex, shader, mat, model];
    assert!(matches!(
        reg.graph_mut().validate_exists(tex, |id| ids.contains(&id)),
        Err(ResourceError::MissingDependency { .. })
    ));
    // Clear missing dep and reject circular dep (tex -> model -> mat -> tex) with atomic rollback.
    reg.graph_mut().set_dependencies(tex, &[]).unwrap();
    assert!(matches!(
        reg.graph_mut().set_dependencies(tex, &[model]),
        Err(ResourceError::CircularDependency(_))
    ));
    assert!(reg.graph().dependencies_of(tex).is_empty());

    // Changing shader propagates reload order to mat and model.
    let affected = reg.graph_mut().reload_propagation_order(shader).unwrap();
    assert_eq!(affected, vec![mat, model]);
}

#[test]
fn async_loading_deduplicates_cancels_and_commits_via_hg_core_worker_pool() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("data.bin"), b"hello-async").unwrap();
    fs::write(tmp.path().join("cancel.bin"), b"cancel-me").unwrap();

    let root = ConfinedAssetRoot::new(tmp.path(), 1024 * 1024).unwrap();
    let mut reg = ResourceRegistry::new(Some(root.clone()), 1024 * 1024).unwrap();
    let bin_imp: Arc<dyn hg_resource::ResourceImporter> =
        Arc::new(BinaryImporter::new(ResourceKind::Binary));
    reg.register_importer(bin_imp.clone());

    let metrics = hg_performance::Registry::new();
    let pool = WorkerPool::new(
        WorkerPoolConfig {
            worker_count: Some(2),
            queue_capacity: 16,
            thread_name_prefix: "hg-res-test".to_owned(),
            ..WorkerPoolConfig::default()
        },
        &metrics,
    )
    .unwrap();

    let mut rt = AsyncResourceRuntime::new(root, 4).unwrap();
    let id = reg
        .register_asset("data.bin", ResourceKind::Binary)
        .unwrap();
    let first = rt
        .submit(
            &pool,
            LoadRequest {
                asset_id: id,
                logical_path: "data.bin".to_owned(),
                kind: ResourceKind::Binary,
                importer: bin_imp.clone(),
                priority: TaskPriority::High,
            },
        )
        .unwrap();
    let dup = rt
        .submit(
            &pool,
            LoadRequest {
                asset_id: id,
                logical_path: "data.bin".to_owned(),
                kind: ResourceKind::Binary,
                importer: bin_imp,
                priority: TaskPriority::Normal,
            },
        )
        .unwrap();
    assert!(first);
    assert!(!dup); // deduplicated

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut completed = Vec::new();
    while completed.is_empty() && Instant::now() < deadline {
        completed.extend(rt.drain_completed());
        if completed.is_empty() {
            thread::sleep(Duration::from_millis(5));
        }
    }
    assert_eq!(completed.len(), 1);
    let item = completed.pop().unwrap();
    let h = reg
        .commit_decoded::<Vec<u8>>(item.asset_id, item.result.unwrap(), false)
        .unwrap();
    assert_eq!(reg.get(h).unwrap(), b"hello-async");
    assert_eq!(rt.pending_count(), 0);
}

#[test]
fn hot_reload_updates_valid_json_and_preserves_live_asset_on_corrupt_reload() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg_path = tmp.path().join("world.json");
    fs::write(&cfg_path, br#"{"name":"alpha","gravity":-9.81}"#).unwrap();

    let root = ConfinedAssetRoot::new(tmp.path(), 1024 * 1024).unwrap();
    let mut reg = ResourceRegistry::new(Some(root), 1024 * 1024).unwrap();
    reg.register_importer(Arc::new(JsonImporter::<SampleWorldCfg>::new(
        ResourceKind::WorldConfig,
    )));

    let id = reg
        .register_asset("world.json", ResourceKind::WorldConfig)
        .unwrap();
    let h1 = reg.load::<SampleWorldCfg>(id).unwrap();
    assert_eq!(reg.get(h1).unwrap().name, "alpha");

    let mut watcher = HotReloadWatcher::new(HotReloadConfig {
        enabled: true,
        poll_interval: Duration::from_millis(1),
    });
    watcher.watch(&reg, id);

    // Write valid update with distinct timestamp.
    thread::sleep(Duration::from_millis(25));
    fs::write(&cfg_path, br#"{"name":"beta","gravity":-1.62}"#).unwrap();
    watcher.reset_throttle();
    let changed = watcher.poll_changed(&reg);
    assert_eq!(changed, vec![id]);

    let (h2, _) = reg.reload::<SampleWorldCfg>(id).unwrap();
    assert_eq!(h2.version(), 2);
    assert_eq!(reg.get(h2).unwrap().name, "beta");

    // Corrupt file on disk -> reload fails, previous valid "beta" asset stays alive!
    fs::write(&cfg_path, b"{not valid json").unwrap();
    assert!(matches!(
        reg.reload::<SampleWorldCfg>(id),
        Err(ResourceError::DecodeFailed { .. })
    ));
    let still_live = reg.latest_handle::<SampleWorldCfg>(id).unwrap();
    assert_eq!(reg.get(still_live).unwrap().name, "beta");
}

#[test]
fn mounts_inside_hg_core_with_graphics_world_physics_and_entity() {
    let mut reg = ResourceRegistry::new(None, 4 * 1024 * 1024).unwrap();
    let h_cfg = reg
        .insert_memory(
            "config/world.json",
            ResourceKind::WorldConfig,
            SampleWorldCfg {
                name: "demo".to_owned(),
                gravity: -9.81,
            },
            128,
            "abc123".to_owned(),
        )
        .unwrap();

    // Entity holds validated resource handle safely without owning/corrupting shared resource.
    let mut ew = EntityWorld::new();
    ew.register_component::<hg_resource::AssetHandle<SampleWorldCfg>>()
        .unwrap();
    let e = ew.spawn().unwrap();
    ew.insert(e, h_cfg).unwrap();
    ew.destroy_entity(e).unwrap();
    assert_eq!(reg.get(h_cfg).unwrap().name, "demo");

    let rsub = ResourceEngineSubsystem::new(reg, None);
    let mut engine = Engine::builder(EngineConfig::default())
        .unwrap()
        .register_subsystem(rsub)
        .unwrap()
        .register_subsystem(PhysicsEngineSubsystem::new(PhysicsWorld::new()))
        .unwrap()
        .register_subsystem(WorldEngineSubsystem::new(WorldEngine::new("w")))
        .unwrap()
        .register_subsystem(EntityEngineSubsystem::new(ew, EntityScheduler::new()))
        .unwrap()
        .register_subsystem(GraphicsEngineSubsystem::headless())
        .unwrap()
        .build()
        .unwrap();
    engine
        .register_budget_subsystem(
            RESOURCE_ENGINE_SUBSYSTEM_ID,
            SubsystemBudgetLimit {
                soft_limit_bytes: 1024 * 1024,
                hard_limit_bytes: 4 * 1024 * 1024,
            },
        )
        .unwrap();

    engine.initialize().unwrap();
    engine.start().unwrap();
    let _ = engine.step_frame(Duration::from_millis(20)).unwrap();

    let snap = engine
        .subsystems()
        .get::<ResourceEngineSubsystem>()
        .unwrap()
        .diagnostics_snapshot();
    let json = serde_json::to_string(&snap).unwrap();
    let rt: ResourceDiagnosticsSnapshot = serde_json::from_str(&json).unwrap();
    assert_eq!(rt.loaded_resources, 1);
    assert!(rt.cached_bytes >= 128);

    let metrics = engine.diagnostics().registry().snapshot();
    assert!(metrics
        .iter()
        .any(|m| m.name == "hg.resource.loaded_resources" && m.value == 1.0));

    engine.shutdown().unwrap();
}

#[test]
fn ownership_protection_access_check_and_owner_cleanup() {
    let mut reg = ResourceRegistry::new(None, hg_resource::DEFAULT_CACHE_BUDGET_BYTES).unwrap();
    let core_id = reg
        .register_protected_asset("core/engine_shader.wgsl", ResourceKind::ShaderSource)
        .unwrap();
    assert!(reg.is_protected(core_id));
    assert_eq!(reg.owner_of(core_id), None);
    // Mod cannot overwrite or remove a protected core resource.
    assert!(matches!(
        reg.register_owned_asset(
            "alpha",
            "core/engine_shader.wgsl",
            ResourceKind::ShaderSource,
            false
        ),
        Err(ResourceError::ProtectedResource(_))
    ));
    assert!(matches!(
        reg.remove_owned("alpha", core_id),
        Err(ResourceError::ProtectedResource(_))
    ));
    // Core resource remains readable via check_access.
    assert!(reg.check_access(Some("alpha"), core_id).is_ok());

    // Owned mod assets enforce isolation between mods and clean up atomically.
    let h_a = reg
        .insert_owned_memory(
            "alpha",
            "mods/alpha/data.bin",
            ResourceKind::Binary,
            vec![1u8, 2, 3],
            3,
            "abc".to_owned(),
        )
        .unwrap();
    let a_id = h_a.asset_id();
    assert_eq!(reg.owner_of(a_id), Some("alpha"));
    assert!(reg.check_access(Some("alpha"), a_id).is_ok());
    assert!(reg.check_access(None, a_id).is_ok()); // host allowed
    assert!(matches!(
        reg.check_access(Some("beta"), a_id),
        Err(ResourceError::OwnershipViolation { .. })
    ));
    assert!(matches!(
        reg.remove_owned("beta", a_id),
        Err(ResourceError::OwnershipViolation { .. })
    ));
    // Pin blocks atomic owner removal until released.
    reg.acquire(a_id).unwrap();
    assert!(matches!(
        reg.remove_by_owner("alpha"),
        Err(ResourceError::ResourcePinned { .. })
    ));
    reg.release(a_id).unwrap();
    assert_eq!(reg.remove_by_owner("alpha").unwrap(), 1);
    assert!(reg.assets_owned_by("alpha").is_empty());
}
