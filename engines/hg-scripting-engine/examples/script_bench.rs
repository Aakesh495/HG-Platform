//! Release-mode benchmark for `hg-scripting-engine` measuring initialization, execution,
//! host API calls, scheduler overhead, event dispatch, and hot reload on the target host.
//!
//! Run with:
//! `cargo run -p hg-scripting-engine --example script_bench --release`

use std::collections::BTreeSet;
use std::time::Instant;

use hg_scripting_engine::{
    ScriptCapability, ScriptEvent, ScriptExecutionLimits, ScriptId, ScriptManifest, ScriptMetadata,
    ScriptRuntimeKind, ScriptVersion, ScriptVersionReq, ScriptingEngine, ScriptingEngineConfig,
    HG_SCRIPT_HOST_ENGINE_VERSION, SCRIPT_MANIFEST_FORMAT_VERSION,
};

fn leb_u32(mut v: usize, out: &mut Vec<u8>) {
    loop {
        let mut b = (v & 0x7f) as u8;
        v >>= 7;
        if v != 0 {
            b |= 0x80;
        }
        out.push(b);
        if v == 0 {
            break;
        }
    }
}

fn push_section(wasm: &mut Vec<u8>, id: u8, payload: &[u8]) {
    wasm.push(id);
    leb_u32(payload.len(), wasm);
    wasm.extend_from_slice(payload);
}

fn push_str(out: &mut Vec<u8>, s: &str) {
    leb_u32(s.len(), out);
    out.extend_from_slice(s.as_bytes());
}

fn bench_wasm_module() -> Vec<u8> {
    let mut w = vec![0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00];
    // Types: 0=() -> i32, 1=(i64) -> i32, 2=(i32) -> i32, 3=() -> i64
    let mut ty = vec![0x04];
    ty.extend_from_slice(&[0x60, 0x00, 0x01, 0x7f]);
    ty.extend_from_slice(&[0x60, 0x01, 0x7e, 0x01, 0x7f]);
    ty.extend_from_slice(&[0x60, 0x01, 0x7f, 0x01, 0x7f]);
    ty.extend_from_slice(&[0x60, 0x00, 0x01, 0x7e]);
    push_section(&mut w, 1, &ty);
    // Import hg_script_get_tick() -> i64 (func 0)
    let mut imp = vec![0x01];
    push_str(&mut imp, "hg_script_v1");
    push_str(&mut imp, "hg_script_get_tick");
    imp.extend_from_slice(&[0x00, 0x03]);
    push_section(&mut w, 2, &imp);
    // Defined funcs: 1=init, 2=on_tick, 3=on_event, 4=host_ping
    push_section(&mut w, 3, &[0x04, 0x00, 0x01, 0x02, 0x00]);
    push_section(&mut w, 5, &[0x01, 0x00, 0x01]);
    let mut exp = vec![0x05];
    push_str(&mut exp, "memory");
    exp.extend_from_slice(&[0x02, 0x00]);
    for (n, i) in [
        ("hg_script_init", 1u8),
        ("hg_script_on_tick", 2),
        ("hg_script_on_event", 3),
        ("host_ping", 4),
    ] {
        push_str(&mut exp, n);
        exp.push(0x00);
        exp.push(i);
    }
    push_section(&mut w, 7, &exp);
    let bodies: &[&[u8]] = &[
        &[0x00, 0x41, 0x00, 0x0b],
        &[0x00, 0x41, 0x00, 0x0b],
        &[0x00, 0x41, 0x00, 0x0b],
        &[0x00, 0x10, 0x00, 0xa7, 0x0b],
    ];
    let mut code = Vec::new();
    leb_u32(bodies.len(), &mut code);
    for b in bodies {
        leb_u32(b.len(), &mut code);
        code.extend_from_slice(b);
    }
    push_section(&mut w, 10, &code);
    w
}

fn manifest(id: &str, version: &str) -> ScriptManifest {
    ScriptManifest {
        format_version: SCRIPT_MANIFEST_FORMAT_VERSION,
        id: ScriptId::parse(id).unwrap(),
        version: ScriptVersion::parse(version).unwrap(),
        metadata: ScriptMetadata {
            name: id.to_owned(),
            author: "HG Bench".to_owned(),
            description: "Phase 11 benchmark script".to_owned(),
            license: Some("MIT".to_owned()),
        },
        runtime: ScriptRuntimeKind::Wasm,
        entry_module: "main.wasm".to_owned(),
        engine_version: ScriptVersionReq::parse(&format!(">={HG_SCRIPT_HOST_ENGINE_VERSION}"))
            .unwrap(),
        script_api_version: ScriptVersionReq::parse("^1.0.0").unwrap(),
        permissions: [
            ScriptCapability::ReadTick,
            ScriptCapability::SubscribeEvents,
        ]
        .into_iter()
        .collect(),
        event_subscriptions: ["game.tick".to_owned()].into_iter().collect(),
        resource_dependencies: BTreeSet::new(),
        optional_dependencies: Vec::new(),
        execution_limits: ScriptExecutionLimits::default(),
        config_schema: None,
        hot_reloadable: true,
    }
}

fn median_ms(mut samples: Vec<f64>) -> f64 {
    samples.sort_by(|a, b| a.total_cmp(b));
    samples[samples.len() / 2]
}

fn bench<F: FnMut()>(name: &str, runs: usize, mut f: F) {
    // 1 warmup
    f();
    let mut samples = Vec::with_capacity(runs);
    for _ in 0..runs {
        let t0 = Instant::now();
        f();
        samples.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    println!(
        "{name}: median {:.3} ms (min {:.3} ms, max {:.3} ms)",
        median_ms(samples.clone()),
        samples.iter().copied().fold(f64::INFINITY, f64::min),
        samples.iter().copied().fold(f64::NEG_INFINITY, f64::max),
    );
}

fn main() {
    let wasm = bench_wasm_module();
    println!("HG Scripting Engine Phase 11 Benchmark (1 warmup + 5 runs)");

    bench("Init + Activate (1 script)", 5, || {
        let mut eng = ScriptingEngine::new(ScriptingEngineConfig::default()).unwrap();
        let id = eng
            .register_script(manifest("b_one", "1.0.0"), wasm.clone())
            .unwrap();
        eng.start_script(&id).unwrap();
    });

    let mut eng = ScriptingEngine::new(ScriptingEngineConfig::default()).unwrap();
    let id = eng
        .register_script(manifest("b_hot", "1.0.0"), wasm.clone())
        .unwrap();
    eng.start_script(&id).unwrap();

    bench("Host API call hg_script_get_tick (2,000x)", 5, || {
        for _ in 0..2_000 {
            let _ = eng.call_export_i32(&id, "host_ping").unwrap();
        }
    });

    bench("Event dispatch game.tick (2,000x)", 5, || {
        let ev = ScriptEvent::Tick { tick: 1 };
        for _ in 0..2_000 {
            let _ = eng.dispatch_event(&ev).unwrap();
        }
    });

    let mut ver = 1u64;
    bench("Controlled hot reload (10x)", 5, || {
        for _ in 0..10 {
            ver += 1;
            let m = manifest("b_hot", &format!("1.{ver}.0"));
            eng.hot_reload(m, wasm.clone(), &BTreeSet::new()).unwrap();
        }
    });

    let mut multi = ScriptingEngine::new(ScriptingEngineConfig::default()).unwrap();
    for i in 0..16 {
        let sid = multi
            .register_script(manifest(&format!("b_m{i:02}"), "1.0.0"), wasm.clone())
            .unwrap();
        multi.start_script(&sid).unwrap();
    }
    bench(
        "Scheduler step_tick across 16 active scripts (100 ticks)",
        5,
        || {
            for t in 0..100 {
                let _ = multi.step_tick(t);
            }
        },
    );

    let snap = multi.diagnostics_snapshot();
    println!(
        "16-script snapshot: active={}, logical_mem_est={} B, total_fuel={}",
        snap.active_scripts, snap.total_logical_memory_bytes_estimate, snap.total_fuel_consumed
    );
}
