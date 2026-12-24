//! Release-mode benchmark for `hg-gameplay-engine`.
//!
//! Run with:
//! `cargo run -p hg-gameplay-engine --example gameplay_bench --release`

use std::collections::BTreeMap;
use std::time::Instant;

use hg_entity::EntityWorld;
use hg_gameplay_engine::{
    GameplayEngine, GameplayEngineConfig, GameplaySystem, GameplaySystemContext, GameplaySystemId,
    InteractionKind, InteractionPermission, InteractionRequest, InteractionTarget, InventoryId,
    InventoryManager, ItemDefinition, ItemStack, PlayerId, RuleDefinition, RuleValue,
};
use hg_resource::AssetId;

struct NoopSys(GameplaySystemId);

impl GameplaySystem for NoopSys {
    fn id(&self) -> GameplaySystemId {
        self.0.clone()
    }
    fn tick(&mut self, _ctx: &GameplaySystemContext<'_>) -> hg_gameplay_engine::GameplayResult<()> {
        Ok(())
    }
}

fn median_ms(mut samples: Vec<f64>) -> f64 {
    samples.sort_by(|a, b| a.total_cmp(b));
    samples[samples.len() / 2]
}

fn bench<F: FnMut()>(label: &str, runs: usize, mut f: F) {
    f(); // warmup
    let mut samples = Vec::with_capacity(runs);
    for _ in 0..runs {
        let t0 = Instant::now();
        f();
        samples.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    println!(
        "{label}: median {:.3} ms (min {:.3} ms, max {:.3} ms)",
        median_ms(samples.clone()),
        samples.iter().copied().fold(f64::INFINITY, f64::min),
        samples.iter().copied().fold(f64::NEG_INFINITY, f64::max),
    );
}

fn main() {
    println!("HG Gameplay Engine Phase 12 Benchmark (1 warmup + 5 runs)");

    let mut eng = GameplayEngine::new(GameplayEngineConfig {
        interaction_cooldown_ticks: 0,
        ..GameplayEngineConfig::default()
    })
    .unwrap();
    for i in 0..16 {
        eng.register_system(NoopSys(
            GameplaySystemId::new(&format!("sys_{i:02}")).unwrap(),
        ))
        .unwrap();
    }
    eng.rules_mut()
        .register_rule(RuleDefinition {
            key: "rules.speed_scale".to_owned(),
            default_value: RuleValue::Float(1.0),
            description: "Speed".to_owned(),
            min_int: None,
            max_int: None,
            min_float: Some(0.1),
            max_float: Some(4.0),
            max_text_len: None,
        })
        .unwrap();
    eng.initialize().unwrap();
    eng.start().unwrap();

    bench("Tick across 16 gameplay systems (500x)", 5, || {
        for _ in 0..500 {
            let _ = eng.tick(None).unwrap();
        }
    });

    bench("Rule validation + update (5,000x)", 5, || {
        for i in 0..5_000u64 {
            let v = 0.5 + ((i % 20) as f64) * 0.1;
            eng.rules_mut()
                .set_rule("rules.speed_scale", RuleValue::Float(v))
                .unwrap();
        }
    });

    let mut ew = EntityWorld::new();
    let eid = ew.spawn().unwrap();
    let req = InteractionRequest {
        actor: PlayerId(1),
        target: InteractionTarget::Entity { entity_id: eid },
        kind: InteractionKind::Inspect,
        distance_m: 1.0,
        target_available: true,
        permission: InteractionPermission::Anyone,
    };
    bench("Interaction validation + dispatch (5,000x)", 5, || {
        for _ in 0..5_000 {
            let _ = eng.perform_interaction(&req, None).unwrap();
        }
    });

    let mut inv = InventoryManager::new();
    let item = AssetId::from_logical_key("items/stone").unwrap();
    inv.register_item(ItemDefinition {
        id: item,
        display_name: "Stone".to_owned(),
        max_stack: 64,
    })
    .unwrap();
    let a = InventoryId(1);
    let b = InventoryId(2);
    inv.create_inventory(a, Some(PlayerId(1)), 16).unwrap();
    inv.create_inventory(b, Some(PlayerId(1)), 16).unwrap();
    inv.insert_checked(
        PlayerId(1),
        a,
        ItemStack {
            item_id: item,
            quantity: 64,
            metadata: BTreeMap::new(),
        },
    )
    .unwrap();
    bench("Atomic inventory transfer ping-pong (1,000x)", 5, || {
        for _ in 0..500 {
            inv.transfer_atomic(PlayerId(1), a, 0, b, 1).unwrap();
            inv.transfer_atomic(PlayerId(1), b, 0, a, 1).unwrap();
        }
    });

    bench("Save payload JSON serialization (500x)", 5, || {
        for _ in 0..500 {
            let data = eng.export_save_data();
            let _ = serde_json::to_vec(&data).unwrap();
        }
    });
}
