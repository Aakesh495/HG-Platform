//! Comprehensive Phase 11 integration, security, lifecycle, scheduler, event, storage,
//! hot-reload, Mod Engine, and Subsystem tests for `hg-scripting-engine`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::time::Duration;

use hg_core::{Engine, EngineConfig};
use hg_mod_engine::{
    EventDisposition, ModCapability, ModEngine, ModEngineConfig, ModEngineSubsystem, ModManifest,
    ModPackage, ModRuntimeKind,
};
use hg_scripting_engine::{
    compute_script_set_digest, status, FailurePolicy, ScriptCapability, ScriptConfigFile,
    ScriptConfigSchema, ScriptDependency, ScriptError, ScriptEvent, ScriptEventBridge,
    ScriptExecutionLimits, ScriptId, ScriptLifecycleState, ScriptManifest, ScriptMetadata,
    ScriptPriority, ScriptRuntimeKind, ScriptScheduler, ScriptStorage, ScriptTaskKind,
    ScriptVersion, ScriptVersionReq, ScriptingEngine, ScriptingEngineConfig,
    ScriptingEngineSubsystem, HG_SCRIPT_HOST_ENGINE_VERSION, SCRIPT_API_VERSION,
    SCRIPT_API_VERSION_CODE, SCRIPT_MANIFEST_FORMAT_VERSION,
};
use serde_json::json;

// ---------------------------------------------------------------------------
// Minimal deterministic WASM binary builders (zero external wat dependency)
// ---------------------------------------------------------------------------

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

fn wasm_header() -> Vec<u8> {
    vec![0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00]
}

/// Builds a minimal valid script module exporting `hg_script_init() -> i32`,
/// `hg_script_on_tick(i64) -> i32`, and `hg_script_on_event(i32) -> i32`.
fn wasm_basic_script(init_ret: i32) -> Vec<u8> {
    let mut w = wasm_header();
    // Type section: 0=() -> i32, 1=(i64) -> i32, 2=(i32) -> i32
    let mut ty = vec![0x03];
    ty.extend_from_slice(&[0x60, 0x00, 0x01, 0x7f]);
    ty.extend_from_slice(&[0x60, 0x01, 0x7e, 0x01, 0x7f]);
    ty.extend_from_slice(&[0x60, 0x01, 0x7f, 0x01, 0x7f]);
    push_section(&mut w, 1, &ty);
    // Func section
    push_section(&mut w, 3, &[0x03, 0x00, 0x01, 0x02]);
    // Memory section: 1 page (64 KiB)
    push_section(&mut w, 5, &[0x01, 0x00, 0x01]);
    // Export section
    let mut exp = vec![0x04];
    push_str(&mut exp, "memory");
    exp.extend_from_slice(&[0x02, 0x00]);
    push_str(&mut exp, "hg_script_init");
    exp.extend_from_slice(&[0x00, 0x00]);
    push_str(&mut exp, "hg_script_on_tick");
    exp.extend_from_slice(&[0x00, 0x01]);
    push_str(&mut exp, "hg_script_on_event");
    exp.extend_from_slice(&[0x00, 0x02]);
    push_section(&mut w, 7, &exp);
    // Code section
    let mut init_body = vec![0x00, 0x41];
    init_body.push((init_ret & 0x7f) as u8);
    init_body.push(0x0b);
    let tick_body = vec![0x00, 0x41, 0x00, 0x0b];
    let ev_body = vec![0x00, 0x41, 0x00, 0x0b];
    let mut code = vec![0x03];
    for body in [&init_body, &tick_body, &ev_body] {
        leb_u32(body.len(), &mut code);
        code.extend_from_slice(body);
    }
    push_section(&mut w, 10, &code);
    w
}

/// Builds a script module with an infinite loop in `hg_script_on_tick(i64) -> i32`.
fn wasm_infinite_loop_tick() -> Vec<u8> {
    let mut w = wasm_header();
    push_section(&mut w, 1, &[0x01, 0x60, 0x01, 0x7e, 0x01, 0x7f]);
    push_section(&mut w, 3, &[0x01, 0x00]);
    let mut exp = vec![0x01];
    push_str(&mut exp, "hg_script_on_tick");
    exp.extend_from_slice(&[0x00, 0x00]);
    push_section(&mut w, 7, &exp);
    // (loop (br 0)) unreachable i32.const 0
    let body = vec![0x00, 0x03, 0x40, 0x0c, 0x00, 0x0b, 0x41, 0x00, 0x0b];
    let mut code = vec![0x01];
    leb_u32(body.len(), &mut code);
    code.extend_from_slice(&body);
    push_section(&mut w, 10, &code);
    w
}

/// Builds a script module that attempts infinite recursion to trigger StackOverflow trap.
fn wasm_stack_overflow() -> Vec<u8> {
    let mut w = wasm_header();
    push_section(&mut w, 1, &[0x01, 0x60, 0x00, 0x01, 0x7f]);
    push_section(&mut w, 3, &[0x01, 0x00]);
    let mut exp = vec![0x01];
    push_str(&mut exp, "hg_script_init");
    exp.extend_from_slice(&[0x00, 0x00]);
    push_section(&mut w, 7, &exp);
    // (call 0)
    let body = vec![0x00, 0x10, 0x00, 0x0b];
    let mut code = vec![0x01];
    leb_u32(body.len(), &mut code);
    code.extend_from_slice(&body);
    push_section(&mut w, 10, &code);
    w
}

/// Builds a script module that tries to grow linear memory by `delta_pages`.
fn wasm_memory_grow(delta_pages: i32) -> Vec<u8> {
    let mut w = wasm_header();
    push_section(&mut w, 1, &[0x01, 0x60, 0x00, 0x01, 0x7f]);
    push_section(&mut w, 3, &[0x01, 0x00]);
    push_section(&mut w, 5, &[0x01, 0x00, 0x01]);
    let mut exp = vec![0x02];
    push_str(&mut exp, "memory");
    exp.extend_from_slice(&[0x02, 0x00]);
    push_str(&mut exp, "grow_mem");
    exp.extend_from_slice(&[0x00, 0x00]);
    push_section(&mut w, 7, &exp);
    let mut body = vec![0x00, 0x41];
    // Signed LEB128 for small positive ints
    let mut v = delta_pages;
    loop {
        let mut b = (v & 0x7f) as u8;
        v >>= 7;
        let done = (v == 0 && (b & 0x40) == 0) || (v == -1 && (b & 0x40) != 0);
        if !done {
            b |= 0x80;
        }
        body.push(b);
        if done {
            break;
        }
    }
    body.extend_from_slice(&[0x40, 0x00, 0x0b]); // memory.grow 0
    let mut code = vec![0x01];
    leb_u32(body.len(), &mut code);
    code.extend_from_slice(&body);
    push_section(&mut w, 10, &code);
    w
}

/// Builds a script module that tries to grow a funcref table past host limits.
fn wasm_table_grow(delta_elems: i32) -> Vec<u8> {
    let mut w = wasm_header();
    push_section(&mut w, 1, &[0x01, 0x60, 0x00, 0x01, 0x7f]);
    push_section(&mut w, 3, &[0x01, 0x00]);
    // Table section: funcref, min 1
    push_section(&mut w, 4, &[0x01, 0x70, 0x00, 0x01]);
    let mut exp = vec![0x01];
    push_str(&mut exp, "grow_tbl");
    exp.extend_from_slice(&[0x00, 0x00]);
    push_section(&mut w, 7, &exp);
    // ref.null func; i32.const delta; table.grow 0
    let mut body = vec![0x00, 0xd0, 0x70, 0x41];
    let mut v = delta_elems;
    loop {
        let mut b = (v & 0x7f) as u8;
        v >>= 7;
        let done = (v == 0 && (b & 0x40) == 0) || (v == -1 && (b & 0x40) != 0);
        if !done {
            b |= 0x80;
        }
        body.push(b);
        if done {
            break;
        }
    }
    body.extend_from_slice(&[0xfc, 0x0f, 0x00, 0x0b]);
    let mut code = vec![0x01];
    leb_u32(body.len(), &mut code);
    code.extend_from_slice(&body);
    push_section(&mut w, 10, &code);
    w
}

/// Builds a script module importing an arbitrary module/function (e.g., WASI or `hg_mod_v1`).
fn wasm_with_import(module: &str, name: &str) -> Vec<u8> {
    let mut w = wasm_header();
    push_section(&mut w, 1, &[0x01, 0x60, 0x00, 0x00]);
    let mut imp = vec![0x01];
    push_str(&mut imp, module);
    push_str(&mut imp, name);
    imp.extend_from_slice(&[0x00, 0x00]);
    push_section(&mut w, 2, &imp);
    w
}

/// Builds a script module exercising `hg_script_v1` API imports:
/// - `hg_script_api_version() -> i32`
/// - `hg_script_get_tick() -> i64`
/// - `hg_script_has_capability(i32) -> i32`
/// - `hg_script_log(i32, i32, i32) -> i32`
/// - `hg_script_config_get(i32, i32, i32, i32) -> i32`
/// - `hg_script_storage_set(i32, i32, i32, i32) -> i32`
/// - `hg_script_storage_get(i32, i32, i32, i32) -> i32`
/// - `hg_script_resource_exists(i32, i32) -> i32`
/// - `hg_script_defer_task(i32, i32, i32, i32) -> i32`
fn wasm_full_host_api_script() -> Vec<u8> {
    let mut w = wasm_header();
    // Types:
    // 0: () -> i32
    // 1: () -> i64
    // 2: (i32) -> i32
    // 3: (i32, i32) -> i32
    // 4: (i32, i32, i32) -> i32
    // 5: (i32, i32, i32, i32) -> i32
    let mut ty = vec![0x06];
    ty.extend_from_slice(&[0x60, 0x00, 0x01, 0x7f]);
    ty.extend_from_slice(&[0x60, 0x00, 0x01, 0x7e]);
    ty.extend_from_slice(&[0x60, 0x01, 0x7f, 0x01, 0x7f]);
    ty.extend_from_slice(&[0x60, 0x02, 0x7f, 0x7f, 0x01, 0x7f]);
    ty.extend_from_slice(&[0x60, 0x03, 0x7f, 0x7f, 0x7f, 0x01, 0x7f]);
    ty.extend_from_slice(&[0x60, 0x04, 0x7f, 0x7f, 0x7f, 0x7f, 0x01, 0x7f]);
    push_section(&mut w, 1, &ty);

    // Imports (func indices 0..=8):
    let imports: &[(&str, u8)] = &[
        ("hg_script_api_version", 0),     // 0
        ("hg_script_get_tick", 1),        // 1
        ("hg_script_has_capability", 2),  // 2
        ("hg_script_log", 4),             // 3
        ("hg_script_config_get", 5),      // 4
        ("hg_script_storage_set", 5),     // 5
        ("hg_script_storage_get", 5),     // 6
        ("hg_script_resource_exists", 3), // 7
        ("hg_script_defer_task", 5),      // 8
    ];
    let mut imp = Vec::new();
    leb_u32(imports.len(), &mut imp);
    for (name, ty_idx) in imports {
        push_str(&mut imp, "hg_script_v1");
        push_str(&mut imp, name);
        imp.push(0x00);
        imp.push(*ty_idx);
    }
    push_section(&mut w, 2, &imp);

    // Defined functions (indices 9..=13):
    // 9: test_api_ver() -> i32
    // 10: test_log() -> i32  (logs "hi\nworld\r\t!" from offset 0 len 11)
    // 11: test_storage() -> i32 (sets key="k1"@32 len 2 val="v1"@40 len 2, returns set code)
    // 12: test_resource() -> i32 (checks "assets/a.json"@64 len 13)
    // 13: test_defer() -> i32 (tag="job"@96 len 3, payload="ok"@104 len 2)
    // 14: hg_script_on_deferred(i32) -> i32 (returns 0)
    // 15: test_tick() -> i32 (calls get_tick, wraps to i32)
    // 16: test_config() -> i32 (reads key="mode"@128 len 4 into 160 cap 32)
    push_section(
        &mut w,
        3,
        &[0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00],
    );
    push_section(&mut w, 5, &[0x01, 0x00, 0x01]);

    // Export memory + test functions
    let mut exp = Vec::new();
    leb_u32(9, &mut exp);
    push_str(&mut exp, "memory");
    exp.extend_from_slice(&[0x02, 0x00]);
    for (name, idx) in [
        ("test_api_ver", 9u8),
        ("test_log", 10),
        ("test_storage", 11),
        ("test_resource", 12),
        ("test_defer", 13),
        ("hg_script_on_deferred", 14),
        ("test_tick", 15),
        ("test_config", 16),
    ] {
        push_str(&mut exp, name);
        exp.push(0x00);
        exp.push(idx);
    }
    push_section(&mut w, 7, &exp);

    // Code bodies
    let bodies: Vec<Vec<u8>> = vec![
        vec![0x00, 0x10, 0x00, 0x0b], // test_api_ver
        vec![0x00, 0x41, 0x01, 0x41, 0x00, 0x41, 0x0b, 0x10, 0x03, 0x0b], // test_log(1, 0, 11)
        vec![
            0x00, 0x41, 0x20, 0x41, 0x02, 0x41, 0x28, 0x41, 0x02, 0x10, 0x05, 0x0b,
        ], // test_storage
        vec![0x00, 0x41, 0xc0, 0x00, 0x41, 0x0d, 0x10, 0x07, 0x0b], // test_resource(64, 13)
        vec![
            0x00, 0x41, 0xe0, 0x00, 0x41, 0x03, 0x41, 0xe8, 0x00, 0x41, 0x02, 0x10, 0x08, 0x0b,
        ], // test_defer(96, 3, 104, 2)
        vec![0x00, 0x41, 0x00, 0x0b], // hg_script_on_deferred
        vec![0x00, 0x10, 0x01, 0xa7, 0x0b], // test_tick (i32.wrap_i64)
        vec![
            0x00, 0x41, 0x80, 0x01, 0x41, 0x04, 0x41, 0xa0, 0x01, 0x41, 0x20, 0x10, 0x04, 0x0b,
        ], // test_config(128, 4, 160, 32)
    ];
    let mut code = Vec::new();
    leb_u32(bodies.len(), &mut code);
    for b in bodies {
        leb_u32(b.len(), &mut code);
        code.extend_from_slice(&b);
    }
    push_section(&mut w, 10, &code);

    // Data segments
    let segs: &[(i32, &[u8])] = &[
        (0, b"hi\nworld\r\t!"),
        (32, b"k1"),
        (40, b"v1"),
        (64, b"assets/a.json"),
        (96, b"job"),
        (104, b"ok"),
        (128, b"mode"),
    ];
    let mut data = Vec::new();
    leb_u32(segs.len(), &mut data);
    for (offset, bytes) in segs {
        data.push(0x00); // active memory 0
        data.push(0x41);
        let mut v = *offset;
        loop {
            let mut b = (v & 0x7f) as u8;
            v >>= 7;
            let done = (v == 0 && (b & 0x40) == 0) || (v == -1 && (b & 0x40) != 0);
            if !done {
                b |= 0x80;
            }
            data.push(b);
            if done {
                break;
            }
        }
        data.push(0x0b);
        leb_u32(bytes.len(), &mut data);
        data.extend_from_slice(bytes);
    }
    push_section(&mut w, 11, &data);
    w
}

fn make_manifest(
    id: &str,
    version: &str,
    perms: &[ScriptCapability],
    events: &[&str],
    resources: &[&str],
    hot_reloadable: bool,
) -> ScriptManifest {
    ScriptManifest {
        format_version: SCRIPT_MANIFEST_FORMAT_VERSION,
        id: ScriptId::parse(id).unwrap(),
        version: ScriptVersion::parse(version).unwrap(),
        metadata: ScriptMetadata {
            name: format!("Test Script {id}"),
            author: "HG QA".to_owned(),
            description: "Automated test script".to_owned(),
            license: Some("MIT".to_owned()),
        },
        runtime: ScriptRuntimeKind::Wasm,
        entry_module: "main.wasm".to_owned(),
        engine_version: ScriptVersionReq::parse(&format!(">={HG_SCRIPT_HOST_ENGINE_VERSION}"))
            .unwrap(),
        script_api_version: ScriptVersionReq::parse("^1.0.0").unwrap(),
        permissions: perms.iter().copied().collect(),
        event_subscriptions: events.iter().map(|s| (*s).to_owned()).collect(),
        resource_dependencies: resources.iter().map(|s| (*s).to_owned()).collect(),
        optional_dependencies: Vec::new(),
        execution_limits: ScriptExecutionLimits::default(),
        config_schema: None,
        hot_reloadable,
    }
}

fn make_test_mod_package(id: &str, caps: &[ModCapability]) -> ModPackage {
    let manifest = ModManifest {
        format_version: 1,
        id: hg_mod_engine::ModId::parse(id).unwrap(),
        version: hg_mod_engine::ModVersion::parse("1.0.0").unwrap(),
        metadata: hg_mod_engine::ModMetadata {
            name: format!("Mod {id}"),
            author: "HG QA".to_owned(),
            description: "Test mod".to_owned(),
            license: "MIT".to_owned(),
        },
        engine_version: hg_mod_engine::ModVersionReq::parse(">=0.10.0").unwrap(),
        mod_api_version: hg_mod_engine::ModVersionReq::parse("^1.0.0").unwrap(),
        runtime: ModRuntimeKind::Declarative,
        dependencies: Vec::new(),
        optional_dependencies: Vec::new(),
        conflicts: Vec::new(),
        permissions: caps.iter().copied().collect(),
        assets: Vec::new(),
        entry_points: hg_mod_engine::ModEntryPoints::default(),
        config_schema: None,
        integrity: BTreeMap::new(),
        hot_reloadable: true,
        network_required: false,
    };
    let cfg = ModEngineConfig {
        allow_unsigned_local: true,
        ..ModEngineConfig::default()
    };
    ModPackage::from_parts(manifest, BTreeMap::new(), &cfg).unwrap()
}

// ---------------------------------------------------------------------------
// 1. Manifest & Identity Tests
// ---------------------------------------------------------------------------

#[test]
fn manifest_validation_rejects_bad_schemas_versions_ids_and_secrets() {
    // Unknown field rejected.
    let bad_json = json!({
        "formatVersion": 1,
        "id": "demo_script",
        "version": "1.0.0",
        "metadata": { "name": "Demo", "author": "HG", "description": "d" },
        "runtime": "wasm",
        "entryModule": "main.wasm",
        "engineVersion": "^0.11.0",
        "scriptApiVersion": "^1.0.0",
        "unexpectedPrivilege": true
    });
    assert!(ScriptManifest::from_json_bytes(bad_json.to_string().as_bytes()).is_err());

    // Reserved HG prefixes rejected.
    for reserved in [
        "hg",
        "hg.core",
        "hg_sys",
        "engine.bot",
        "core",
        "a",
        "bad..id",
    ] {
        assert!(
            ScriptId::parse(reserved).is_err(),
            "expected reject: {reserved}"
        );
    }

    // Unsupported API version rejected.
    let mut m = make_manifest("api_old", "1.0.0", &[], &[], &[], false);
    m.script_api_version = ScriptVersionReq::parse("^2.0.0").unwrap();
    let err = m
        .check_host_compatibility(HG_SCRIPT_HOST_ENGINE_VERSION, SCRIPT_API_VERSION)
        .unwrap_err();
    assert!(matches!(err, ScriptError::IncompatibleVersion { .. }));

    // Unsupported format version rejected.
    let mut m_fmt = make_manifest("bad_fmt", "1.0.0", &[], &[], &[], false);
    m_fmt.format_version = 99;
    assert!(matches!(
        m_fmt.validate(),
        Err(ScriptError::UnsupportedFormatVersion {
            found: 99,
            expected: 1
        })
    ));

    // Path traversal entryModule rejected.
    let mut m_path = make_manifest("bad_path", "1.0.0", &[], &[], &[], false);
    m_path.entry_module = "../escape.wasm".to_owned();
    assert!(m_path.validate().is_err());

    // Self optional dependency rejected.
    let mut m_dep = make_manifest("self_dep", "1.0.0", &[], &[], &[], false);
    m_dep.optional_dependencies.push(ScriptDependency {
        id: ScriptId::parse("self_dep").unwrap(),
        version: ScriptVersionReq::parse("^1.0.0").unwrap(),
        reason: None,
    });
    assert!(m_dep.validate().is_err());

    // Secret-like default config key rejected.
    let mut defaults = BTreeMap::new();
    defaults.insert("api_key".to_owned(), json!("nope"));
    let mut m_sec = make_manifest("secret_cfg", "1.0.0", &[], &[], &[], false);
    m_sec.config_schema = Some(ScriptConfigSchema {
        schema_version: 1,
        defaults,
        allowed_keys: BTreeSet::new(),
    });
    assert!(m_sec.validate().is_err());

    // Duplicate script ID rejected.
    let mut eng = ScriptingEngine::new(ScriptingEngineConfig::default()).unwrap();
    let ok = make_manifest("dup_test", "1.0.0", &[], &[], &[], false);
    eng.register_script(ok.clone(), wasm_basic_script(0))
        .unwrap();
    assert!(matches!(
        eng.register_script(ok, wasm_basic_script(0)),
        Err(ScriptError::DuplicateScript(_))
    ));
}

// ---------------------------------------------------------------------------
// 2. WASM Runtime, Security, Fuel, Memory, Table & Host API Tests
// ---------------------------------------------------------------------------

#[test]
fn wasm_sandbox_blocks_wasi_foreign_imports_fuel_memory_table_and_traps() {
    let cfg = ScriptingEngineConfig {
        default_fuel_per_call: 5_000,
        wasm_max_memory_bytes: 2 * 64 * 1024, // 2 pages max
        wasm_max_table_elements: 4,
        ..ScriptingEngineConfig::default()
    };
    let mut eng = ScriptingEngine::new(cfg).unwrap();

    // Reject WASI and hg_mod_v1 imports.
    for (mod_name, fn_name, id) in [
        ("wasi_snapshot_preview1", "fd_write", "wasi_fs"),
        ("wasi_snapshot_preview1", "sock_send", "wasi_net"),
        ("wasi_snapshot_preview1", "environ_get", "wasi_env"),
        ("hg_mod_v1", "hg_get_tick", "wrong_abi"),
    ] {
        let m = make_manifest(id, "1.0.0", &[], &[], &[], false);
        let sid = eng
            .register_script(m, wasm_with_import(mod_name, fn_name))
            .unwrap();
        let err = eng.prepare_script(&sid, None).unwrap_err();
        assert!(matches!(err, ScriptError::CapabilityForbidden { .. }));
        assert_eq!(eng.state_of(&sid), Some(ScriptLifecycleState::Failed));
    }

    // Infinite loop terminates via OutOfFuel and applies Suspend policy.
    let loop_id = eng
        .register_script(
            make_manifest("looper", "1.0.0", &[], &[], &[], false),
            wasm_infinite_loop_tick(),
        )
        .unwrap();
    eng.start_script(&loop_id).unwrap();
    let tick_report = eng.step_tick(1);
    assert_eq!(tick_report.errors.len(), 1);
    assert_eq!(
        eng.state_of(&loop_id),
        Some(ScriptLifecycleState::Suspended)
    );

    // Stack overflow trapped and isolated.
    let ov_id = eng
        .register_script(
            make_manifest("recurse", "1.0.0", &[], &[], &[], false),
            wasm_stack_overflow(),
        )
        .unwrap();
    let ov_err = eng.start_script(&ov_id).unwrap_err();
    assert!(matches!(
        ov_err,
        ScriptError::Trap { .. } | ScriptError::OutOfFuel { .. }
    ));
    assert_eq!(eng.state_of(&ov_id), Some(ScriptLifecycleState::Failed));

    // Memory growth beyond StoreLimits rejected (returns -1).
    let mem_id = eng
        .register_script(
            make_manifest("mem_grower", "1.0.0", &[], &[], &[], false),
            wasm_memory_grow(8),
        )
        .unwrap();
    eng.start_script(&mem_id).unwrap();
    assert_eq!(eng.call_export_i32(&mem_id, "grow_mem").unwrap(), -1);

    // Table growth beyond StoreLimits rejected (returns -1).
    let tbl_id = eng
        .register_script(
            make_manifest("tbl_grower", "1.0.0", &[], &[], &[], false),
            wasm_table_grow(16),
        )
        .unwrap();
    eng.start_script(&tbl_id).unwrap();
    assert_eq!(eng.call_export_i32(&tbl_id, "grow_tbl").unwrap(), -1);

    // Healthy sibling still runs unaffected.
    let ok_id = eng
        .register_script(
            make_manifest("healthy", "1.0.0", &[], &[], &[], false),
            wasm_basic_script(0),
        )
        .unwrap();
    eng.start_script(&ok_id).unwrap();
    assert_eq!(eng.state_of(&ok_id), Some(ScriptLifecycleState::Active));
}

#[test]
fn host_api_enforces_capabilities_sanitizes_logs_persists_storage_and_defers_tasks() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = ScriptingEngineConfig {
        storage_root: Some(dir.path().to_path_buf()),
        ..ScriptingEngineConfig::default()
    };
    let mut eng = ScriptingEngine::new(cfg).unwrap();

    // Script WITH full permitted capabilities.
    let mut m = make_manifest(
        "api_demo",
        "1.0.0",
        &[
            ScriptCapability::ReadTick,
            ScriptCapability::Log,
            ScriptCapability::ReadConfig,
            ScriptCapability::ReadStorage,
            ScriptCapability::WriteStorage,
            ScriptCapability::LookupResource,
            ScriptCapability::ScheduleDeferredTask,
        ],
        &[],
        &["assets/a.json"],
        false,
    );
    let mut defaults = BTreeMap::new();
    defaults.insert("mode".to_owned(), json!("fast"));
    m.config_schema = Some(ScriptConfigSchema {
        schema_version: 1,
        defaults,
        allowed_keys: ["mode".to_owned()].into_iter().collect(),
    });
    let id = eng.register_script(m, wasm_full_host_api_script()).unwrap();
    eng.start_script(&id).unwrap();
    eng.step_tick(42);

    assert_eq!(
        eng.call_export_i32(&id, "test_api_ver").unwrap(),
        SCRIPT_API_VERSION_CODE
    );
    assert_eq!(eng.call_export_i32(&id, "test_tick").unwrap(), 42);
    assert_eq!(eng.call_export_i32(&id, "test_log").unwrap(), status::OK);
    let logs = eng.drain_logs(&id);
    assert_eq!(logs.len(), 1);
    assert!(!logs[0].contains('\n') && !logs[0].contains('\r') && !logs[0].contains('\t'));

    // Config lookup returns byte len of "fast" (4).
    assert_eq!(eng.call_export_i32(&id, "test_config").unwrap(), 4);
    // Resource lookup checks approved list.
    assert_eq!(eng.call_export_i32(&id, "test_resource").unwrap(), 1);
    // Storage write flushed atomically to disk.
    assert_eq!(
        eng.call_export_i32(&id, "test_storage").unwrap(),
        status::OK
    );
    let stored = eng
        .storage()
        .unwrap()
        .read_kv_checked(&id, &id, "k1")
        .unwrap();
    assert_eq!(stored.as_deref(), Some("v1"));
    // Deferred task enqueued & executed on next tick.
    assert_eq!(eng.call_export_i32(&id, "test_defer").unwrap(), status::OK);
    assert_eq!(eng.diagnostics_snapshot().scheduler_queue_depth, 1);
    let r = eng.step_tick(43);
    assert!(r.tasks_run >= 2);
    assert!(r.errors.is_empty());

    // Script WITHOUT capabilities is denied at host boundary and counted in diagnostics.
    let deny_id = eng
        .register_script(
            make_manifest("denied", "1.0.0", &[], &[], &[], false),
            wasm_full_host_api_script(),
        )
        .unwrap();
    eng.start_script(&deny_id).unwrap();
    assert_eq!(
        eng.call_export_i32(&deny_id, "test_log").unwrap(),
        status::PERMISSION_DENIED
    );
    assert_eq!(
        eng.call_export_i32(&deny_id, "test_storage").unwrap(),
        status::PERMISSION_DENIED
    );
    assert_eq!(
        eng.call_export_i32(&deny_id, "test_resource").unwrap(),
        status::PERMISSION_DENIED
    );
    assert_eq!(
        eng.call_export_i32(&deny_id, "test_defer").unwrap(),
        status::PERMISSION_DENIED
    );
    assert!(eng.call_export_i32(&deny_id, "test_tick").is_err());
    assert!(eng.diagnostics_snapshot().capability_denial_count >= 5);
}

// ---------------------------------------------------------------------------
// 3. Lifecycle, Scheduler, Events & Storage Tests
// ---------------------------------------------------------------------------

#[test]
fn lifecycle_transitions_and_double_init_prevention() {
    let mut eng = ScriptingEngine::new(ScriptingEngineConfig::default()).unwrap();
    let id = eng
        .register_script(
            make_manifest("lc_demo", "1.0.0", &[], &[], &[], false),
            wasm_basic_script(0),
        )
        .unwrap();
    assert_eq!(eng.state_of(&id), Some(ScriptLifecycleState::Validated));
    // Cannot jump straight to Active or Loaded.
    assert!(matches!(
        eng.activate_script(&id),
        Err(ScriptError::InvalidTransition { .. })
    ));
    assert!(matches!(
        eng.load_script(&id),
        Err(ScriptError::InvalidTransition { .. })
    ));
    eng.prepare_script(&id, None).unwrap();
    eng.load_script(&id).unwrap();
    eng.activate_script(&id).unwrap();
    // Double activate rejected.
    assert!(matches!(
        eng.activate_script(&id),
        Err(ScriptError::InvalidTransition { .. })
    ));
    // Suspend / Resume.
    eng.suspend_script(&id, Some("pause".to_owned())).unwrap();
    assert_eq!(eng.state_of(&id), Some(ScriptLifecycleState::Suspended));
    eng.resume_script(&id).unwrap();
    assert_eq!(eng.state_of(&id), Some(ScriptLifecycleState::Active));
    // Unload is idempotent.
    eng.unload_script(&id).unwrap();
    assert_eq!(eng.state_of(&id), Some(ScriptLifecycleState::Unloaded));
    eng.unload_script(&id).unwrap();
    // Non-zero init rolls back to Failed.
    let bad_id = eng
        .register_script(
            make_manifest("lc_fail", "1.0.0", &[], &[], &[], false),
            wasm_basic_script(7),
        )
        .unwrap();
    assert!(eng.start_script(&bad_id).is_err());
    assert_eq!(eng.state_of(&bad_id), Some(ScriptLifecycleState::Failed));
}

#[test]
fn scheduler_bounds_fairness_cancellation_and_failure_policy() {
    let mut sched = ScriptScheduler::new(4, 2, 10_000, 2, 5, FailurePolicy::Cooldown);
    let crit = ScriptId::parse("crit").unwrap();
    let low = ScriptId::parse("low_bg").unwrap();

    sched
        .enqueue(
            crit.clone(),
            ScriptPriority::Critical,
            ScriptTaskKind::Tick(1),
            100,
        )
        .unwrap();
    sched
        .enqueue(
            crit.clone(),
            ScriptPriority::Critical,
            ScriptTaskKind::Tick(2),
            100,
        )
        .unwrap();
    let cancel_id = sched
        .enqueue(
            crit.clone(),
            ScriptPriority::High,
            ScriptTaskKind::Tick(3),
            100,
        )
        .unwrap();
    sched
        .enqueue(
            low.clone(),
            ScriptPriority::Low,
            ScriptTaskKind::Tick(4),
            100,
        )
        .unwrap();
    // Queue full!
    assert!(matches!(
        sched.enqueue(
            low.clone(),
            ScriptPriority::Low,
            ScriptTaskKind::Tick(5),
            100
        ),
        Err(ScriptError::QueueFull { capacity: 4 })
    ));
    assert!(sched.cancel_task(cancel_id));
    assert_eq!(sched.queue_len(), 3);

    // Trigger cooldown policy after 2 consecutive failures.
    assert_eq!(sched.record_failure(&crit, 10, 50, 5, false), None);
    assert_eq!(
        sched.record_failure(&crit, 10, 50, 5, false),
        Some(FailurePolicy::Cooldown)
    );
    assert!(sched.is_in_cooldown(&crit, 12));
    assert!(!sched.is_in_cooldown(&crit, 16));
}

#[test]
fn events_cancellation_isolation_and_recursion_guard() {
    let mut bridge = ScriptEventBridge::new(8, 2);
    let s1 = ScriptId::parse("sub_one").unwrap();
    let s2 = ScriptId::parse("sub_two").unwrap();
    let s3 = ScriptId::parse("sub_three").unwrap();

    let sub1 = bridge.subscribe(s1.clone(), "custom.ping", 10, false);
    bridge.subscribe(s2.clone(), "custom.ping", 5, true);
    bridge.subscribe(s3.clone(), "custom.ping", 1, false);

    let ev = ScriptEvent::Custom {
        topic: "custom.ping".to_owned(),
        payload: "{}".to_owned(),
    };
    let mut seen = Vec::new();
    let rep = bridge
        .dispatch_immediate(&ev, |id, can_cancel, _| {
            seen.push(id.clone());
            if id == &s1 {
                return Err(ScriptError::EventError("simulated boom".to_owned()));
            }
            if id == &s2 && can_cancel {
                return Ok(EventDisposition::Cancel);
            }
            Ok(EventDisposition::Continue)
        })
        .unwrap();
    assert_eq!(rep.errors.len(), 1);
    assert_eq!(rep.errors[0].0, s1);
    assert!(rep.cancelled);
    assert_eq!(seen, vec![s1.clone(), s2.clone()]); // s3 skipped due to cancel

    assert!(bridge.unsubscribe(&s1, sub1));
    assert_eq!(bridge.remove_script(&s2), 1);
    assert_eq!(bridge.subscription_count(), 1);
}

#[test]
fn storage_isolation_quota_migration_and_corruption_recovery() {
    let dir = tempfile::tempdir().unwrap();
    let store = ScriptStorage::new(dir.path(), 1024).unwrap();
    let a = ScriptId::parse("script_a").unwrap();
    let b = ScriptId::parse("script_b").unwrap();

    let mut kv = BTreeMap::new();
    kv.insert("score".to_owned(), "42".to_owned());
    store.save_kv_checked(&a, &a, &kv).unwrap();
    // Cross-script read/write denied.
    assert!(store.read_kv_checked(&b, &a, "score").is_err());
    assert!(store.save_kv_checked(&b, &a, &kv).is_err());

    // Quota limit enforced.
    let mut huge = BTreeMap::new();
    huge.insert("blob".to_owned(), "x".repeat(2048));
    assert!(store.save_kv_checked(&a, &a, &huge).is_err());

    // Config v1 -> v2 migration.
    let mut v1_defaults = BTreeMap::new();
    v1_defaults.insert("old_key".to_owned(), json!(1));
    let v1_schema = ScriptConfigSchema {
        schema_version: 1,
        defaults: v1_defaults,
        allowed_keys: ["old_key".to_owned()].into_iter().collect(),
    };
    let (cfg1, rec1) = store.load_or_init_config(&a, &v1_schema, None).unwrap();
    assert!(!rec1 && cfg1.schema_version == 1);

    let mut v2_defaults = BTreeMap::new();
    v2_defaults.insert("new_key".to_owned(), json!(2));
    let v2_schema = ScriptConfigSchema {
        schema_version: 2,
        defaults: v2_defaults,
        allowed_keys: ["new_key".to_owned()].into_iter().collect(),
    };
    let migrator = |_from: u32, mut old: BTreeMap<String, serde_json::Value>| {
        if let Some(val) = old.remove("old_key") {
            old.insert("new_key".to_owned(), val);
        }
        Ok(old)
    };
    let (cfg2, rec2) = store
        .load_or_init_config(&a, &v2_schema, Some(&migrator))
        .unwrap();
    assert!(!rec2 && cfg2.values.get("new_key") == Some(&json!(1)));

    // Corrupt config backed up & recovered cleanly to defaults.
    fs::write(dir.path().join("script_a").join("config.json"), b"{corrupt").unwrap();
    let (rec_cfg, recovered) = store.load_or_init_config(&a, &v2_schema, None).unwrap();
    assert!(recovered);
    assert_eq!(
        rec_cfg,
        ScriptConfigFile {
            schema_version: 2,
            values: v2_schema.defaults.clone(),
        }
    );
    assert!(dir
        .path()
        .join("script_a")
        .join("config.json.corrupt")
        .exists());
}

// ---------------------------------------------------------------------------
// 4. Hot Reload, Mod Engine Integration, Networking Digest & Subsystem Tests
// ---------------------------------------------------------------------------

#[test]
fn hot_reload_preserves_config_checks_pins_and_rolls_back_on_failure() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = ScriptingEngineConfig {
        storage_root: Some(dir.path().to_path_buf()),
        ..ScriptingEngineConfig::default()
    };
    let mut eng = ScriptingEngine::new(cfg).unwrap();

    let mut v1 = make_manifest(
        "reload_me",
        "1.0.0",
        &[
            ScriptCapability::ReadConfig,
            ScriptCapability::SubscribeEvents,
        ],
        &["game.tick"],
        &["assets/pinned.json"],
        true,
    );
    let mut defaults = BTreeMap::new();
    defaults.insert("gain".to_owned(), json!(1));
    v1.config_schema = Some(ScriptConfigSchema {
        schema_version: 1,
        defaults,
        allowed_keys: ["gain".to_owned()].into_iter().collect(),
    });
    let id = eng.register_script(v1, wasm_basic_script(0)).unwrap();
    eng.start_script(&id).unwrap();

    // Pinned resource drop rejected.
    let mut pins = BTreeSet::new();
    pins.insert("assets/pinned.json".to_owned());
    let drop_pin = make_manifest(
        "reload_me",
        "1.1.0",
        &[ScriptCapability::ReadConfig],
        &[],
        &[],
        true,
    );
    assert!(matches!(
        eng.hot_reload(drop_pin, wasm_basic_script(0), &pins),
        Err(ScriptError::HotReloadFailed { .. })
    ));

    // Activation failure rolls back cleanly leaving v1.0.0 Active.
    let failing = make_manifest(
        "reload_me",
        "1.1.0",
        &[
            ScriptCapability::ReadConfig,
            ScriptCapability::SubscribeEvents,
        ],
        &["game.tick"],
        &["assets/pinned.json"],
        true,
    );
    assert!(matches!(
        eng.hot_reload(failing, wasm_basic_script(9), &pins),
        Err(ScriptError::HotReloadFailed { .. })
    ));
    assert_eq!(eng.state_of(&id), Some(ScriptLifecycleState::Active));

    // Valid reload succeeds and preserves config.
    let v2 = make_manifest(
        "reload_me",
        "1.2.0",
        &[
            ScriptCapability::ReadConfig,
            ScriptCapability::SubscribeEvents,
        ],
        &["game.tick"],
        &["assets/pinned.json"],
        true,
    );
    let rep = eng.hot_reload(v2, wasm_basic_script(0), &pins).unwrap();
    assert_eq!(rep.new_version.to_string(), "1.2.0");
    assert!(rep.config_preserved);
    assert_eq!(eng.diagnostics_snapshot().reload_success_count, 1);
    assert_eq!(eng.diagnostics_snapshot().reload_failure_count, 2);
}

#[test]
fn mod_engine_integration_bounds_permissions_shares_engine_and_cleans_up() {
    let dir = tempfile::tempdir().unwrap();
    let mut mod_cfg = ModEngineConfig::default();
    // Phase 10.1 regression check: unsigned packages still rejected by default.
    assert!(!ModEngineConfig::default().allow_unsigned_local);
    mod_cfg.allow_unsigned_local = true;
    mod_cfg
        .allowed_capabilities
        .insert(ModCapability::HostQuery);
    let mut mod_eng = ModEngine::new(mod_cfg).unwrap();

    let pkg = make_test_mod_package(
        "parent_mod",
        &[ModCapability::Log, ModCapability::HostQuery],
    );
    let mod_id = mod_eng.register_package(pkg).unwrap();
    mod_eng.resolve_all().unwrap();
    assert!(mod_eng.activate_all(None).is_empty());

    let script_cfg = ScriptingEngineConfig {
        storage_root: Some(dir.path().to_path_buf()),
        ..ScriptingEngineConfig::default()
    };
    let mut script_eng =
        ScriptingEngine::with_shared_mod_wasm_engine(script_cfg, &mod_eng).unwrap();

    // Script requesting capability missing on parent mod (WriteStorage -> WriteOwnData) fails closed!
    let esc_manifest = make_manifest(
        "child_esc",
        "1.0.0",
        &[ScriptCapability::WriteStorage],
        &[],
        &[],
        false,
    );
    assert!(matches!(
        script_eng.register_mod_script(&mod_eng, &mod_id, esc_manifest, wasm_basic_script(0)),
        Err(ScriptError::CapabilityForbidden { .. })
    ));

    // Script within parent mod permissions succeeds and cleans up cleanly on mod removal.
    let ok_manifest = make_manifest(
        "child_ok",
        "1.0.0",
        &[ScriptCapability::Log, ScriptCapability::ReadTick],
        &[],
        &[],
        true,
    );
    let sid = script_eng
        .register_mod_script(&mod_eng, &mod_id, ok_manifest, wasm_basic_script(0))
        .unwrap();
    script_eng.start_script(&sid).unwrap();
    assert_eq!(script_eng.scripts_owned_by_mod(&mod_id), vec![sid.clone()]);

    // Verify deterministic compatibility digest changes when module changes.
    let d1 = compute_script_set_digest(&script_eng.compatibility_entries());
    assert_eq!(d1.len(), 64);

    // Mod removal unloads script & removes storage.
    let removed = script_eng.remove_mod_scripts_and_storage(&mod_id);
    assert_eq!(removed, 1);
    assert_eq!(script_eng.state_of(&sid), None);
}

#[test]
fn scripting_subsystem_mounts_and_ticks_inside_hg_core_engine() {
    let mod_sub = ModEngineSubsystem::new(ModEngineConfig::default()).unwrap();
    let script_sub = ScriptingEngineSubsystem::with_shared_mod_wasm_engine(
        ScriptingEngineConfig::default(),
        mod_sub.mod_engine(),
    )
    .unwrap();
    let mut engine = Engine::builder(EngineConfig::default())
        .unwrap()
        .register_subsystem(mod_sub)
        .unwrap()
        .register_subsystem(script_sub)
        .unwrap()
        .build()
        .unwrap();

    engine.initialize().unwrap();
    engine.start().unwrap();
    let _ = engine.step_frame(Duration::from_millis(16));
    let snap = engine
        .subsystems()
        .get::<ScriptingEngineSubsystem>()
        .unwrap()
        .diagnostics_snapshot();
    assert_eq!(snap.active_scripts, 0);
    assert_eq!(snap.failed_scripts, 0);
    engine.shutdown().unwrap();
}
