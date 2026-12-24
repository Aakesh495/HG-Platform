//! Reproducible Phase 10 HG Mod Engine benchmark (1 warmup + 5 measured runs).

use std::collections::{BTreeMap, BTreeSet};
use std::hint::black_box;
use std::time::Instant;

use hg_mod_engine::{
    resolve_dependencies, ModCapability, ModDependency, ModEngine, ModEngineConfig, ModEntryPoints,
    ModEvent, ModId, ModManifest, ModMetadata, ModPackage, ModRuntimeKind, ModVersion,
    ModVersionReq, HG_ENGINE_VERSION, MOD_API_VERSION, MOD_PACKAGE_FORMAT_VERSION,
};

fn stats(mut samples: Vec<f64>) -> (f64, f64, f64) {
    samples.sort_by(|a, b| a.total_cmp(b));
    (
        samples[0],
        samples[samples.len() / 2],
        samples[samples.len() - 1],
    )
}

fn make_manifest(id: &str, runtime: ModRuntimeKind, dep: Option<&str>) -> ModManifest {
    let mut deps = Vec::new();
    if let Some(d) = dep {
        deps.push(ModDependency {
            id: ModId::parse(d).unwrap(),
            version: ModVersionReq::parse("^1.0").unwrap(),
            reason: None,
        });
    }
    let mut perms = BTreeSet::new();
    perms.insert(ModCapability::SubscribeEvents);
    perms.insert(ModCapability::Log);
    ModManifest {
        format_version: MOD_PACKAGE_FORMAT_VERSION,
        id: ModId::parse(id).unwrap(),
        version: ModVersion::parse("1.0.0").unwrap(),
        metadata: ModMetadata {
            name: format!("Bench {id}"),
            author: "HG Bench".to_owned(),
            description: "Synthetic benchmark mod".to_owned(),
            license: "MIT".to_owned(),
        },
        engine_version: ModVersionReq::parse(&format!("^{HG_ENGINE_VERSION}")).unwrap(),
        mod_api_version: ModVersionReq::parse(&format!("^{MOD_API_VERSION}")).unwrap(),
        runtime,
        dependencies: deps,
        optional_dependencies: Vec::new(),
        conflicts: Vec::new(),
        permissions: perms,
        assets: Vec::new(),
        entry_points: ModEntryPoints {
            wasm_module: (runtime == ModRuntimeKind::Wasm).then(|| "bin/mod.wasm".to_owned()),
            event_subscriptions: BTreeSet::from(["game.tick".to_owned()]),
            declarative_content: BTreeMap::new(),
        },
        config_schema: None,
        integrity: BTreeMap::new(),
        hot_reloadable: true,
        network_required: true,
    }
}

/// Minimal valid WASM module exporting memory + hg_init() -> 0 + hg_on_event(i32) -> 0.
const BENCH_WASM: &[u8] = &[
    0x00, 0x61, 0x73, 0x6D, 0x01, 0x00, 0x00, 0x00, // header
    0x01, 0x0A, 0x02, 0x60, 0x00, 0x01, 0x7F, 0x60, 0x01, 0x7F, 0x01, 0x7F, // types
    0x03, 0x03, 0x02, 0x00, 0x01, // funcs
    0x05, 0x03, 0x01, 0x00, 0x01, // memory (min=1)
    0x07, 0x22, 0x03, 0x06, b'm', b'e', b'm', b'o', b'r', b'y', 0x02, 0x00, 0x07, b'h', b'g', b'_',
    b'i', b'n', b'i', b't', 0x00, 0x00, 0x0B, b'h', b'g', b'_', b'o', b'n', b'_', b'e', b'v', b'e',
    b'n', b't', 0x00, 0x01, // exports
    0x0A, 0x0B, 0x02, 0x04, 0x00, 0x41, 0x00, 0x0B, 0x04, 0x00, 0x41, 0x00, 0x0B, // code
];

fn main() {
    const RUNS: usize = 5;
    let cfg = ModEngineConfig {
        allow_unsigned_local: true,
        ..ModEngineConfig::default()
    }
    .validate()
    .unwrap();
    let sample_m = make_manifest("bench_alpha", ModRuntimeKind::Declarative, None);
    let sample_json = serde_json::to_vec(&sample_m).unwrap();

    let mut parse_ms = Vec::new();
    let mut resolve_ms = Vec::new();
    let mut wasm_init_ms = Vec::new();
    let mut event_ms = Vec::new();
    let mut reload_ms = Vec::new();

    // Build 32-mod dependency chain for resolver bench
    let mut chain = Vec::with_capacity(32);
    for i in 0..32 {
        let id = format!("bench_mod_{i:02}");
        let dep = (i > 0).then(|| format!("bench_mod_{:02}", i - 1));
        chain.push(make_manifest(
            &id,
            ModRuntimeKind::Declarative,
            dep.as_deref(),
        ));
    }

    let wasm_m = make_manifest("bench_wasm", ModRuntimeKind::Wasm, None);
    let mut wasm_files = BTreeMap::new();
    wasm_files.insert("bin/mod.wasm".to_owned(), BENCH_WASM.to_vec());
    let wasm_pkg = ModPackage::from_parts(wasm_m, wasm_files, &cfg).unwrap();

    for run in 0..=RUNS {
        let t0 = Instant::now();
        for _ in 0..2_000 {
            black_box(ModManifest::from_json_bytes(&sample_json).unwrap());
        }
        let pm = t0.elapsed().as_secs_f64() * 1000.0;

        let t1 = Instant::now();
        for _ in 0..200 {
            black_box(resolve_dependencies(&chain).unwrap());
        }
        let rm = t1.elapsed().as_secs_f64() * 1000.0;

        let t2 = Instant::now();
        let mut engine = ModEngine::new(cfg.clone()).unwrap();
        let wid = engine.register_package(wasm_pkg.clone()).unwrap();
        engine.resolve_all().unwrap();
        assert!(engine.activate_all(None).is_empty());
        let wm = t2.elapsed().as_secs_f64() * 1000.0;

        let t3 = Instant::now();
        for tick in 0..5_000u64 {
            black_box(engine.dispatch_event(&ModEvent::Tick { tick }).unwrap());
        }
        let em = t3.elapsed().as_secs_f64() * 1000.0;

        let t4 = Instant::now();
        for _ in 0..10 {
            black_box(engine.hot_reload(wasm_pkg.clone(), None).unwrap());
        }
        let hrm = t4.elapsed().as_secs_f64() * 1000.0;

        engine.unload_mod(&wid, None).unwrap();

        if run > 0 {
            parse_ms.push(pm);
            resolve_ms.push(rm);
            wasm_init_ms.push(wm);
            event_ms.push(em);
            reload_ms.push(hrm);
        }
    }

    let row = |label: &str, v: Vec<f64>| {
        let (mn, md, mx) = stats(v);
        println!("{label:<32} min {mn:>7.3} / med {md:>7.3} / max {mx:>7.3} ms");
    };
    println!("HG Mod Engine Benchmark (1 warmup + {RUNS} measured runs)");
    row("manifest parse (2,000 ops):", parse_ms);
    row("dep resolve 32-chain (200x):", resolve_ms);
    row("wasm init + activate (1 mod):", wasm_init_ms);
    row("wasm event dispatch (5,000x):", event_ms);
    row("wasm hot reload (10x):", reload_ms);
}
