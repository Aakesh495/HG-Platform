//! Comprehensive Phase 10 HG Mod Engine integration, security, sandbox, and rollback tests.
//!
//! Uses isolated temporary directories and a tiny pure-Rust WASM binary builder (zero extra
//! test dependencies) so all tests run deterministically offline.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use std::time::Duration;

use hg_core::{Engine, EngineConfig, SubsystemBudgetLimit};
use hg_mod_engine::{
    check_mod_asset_access, discover_packages, install_archive, namespaced_asset_key,
    register_package_assets, resolve_dependencies, sha256_hex, uninstall_mod,
    unregister_mod_assets, validate_relative_package_path, ConfigMigrator, EventDisposition,
    ModAssetDeclaration, ModCapability, ModCompatibilityList, ModCompatibilityVerdict,
    ModConfigSchema, ModDependency, ModEngine, ModEngineConfig, ModEngineSubsystem, ModEntryPoints,
    ModError, ModEvent, ModEventDispatcher, ModId, ModManifest, ModMetadata, ModPackage,
    ModPermissions, ModRuntimeKind, ModState, ModStorage, ModVersion, ModVersionReq,
    HG_ENGINE_VERSION, MANIFEST_FILENAME, MOD_API_VERSION, MOD_ENGINE_SUBSYSTEM_ID,
    MOD_PACKAGE_FORMAT_VERSION,
};
use hg_networking::{DeliveryMode, MessageType, Packet, PROTOCOL_VERSION};
use hg_resource::{ResourceKind, ResourceRegistry, DEFAULT_CACHE_BUDGET_BYTES};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

// ---------------------------------------------------------------------------
// Helpers: manifests, ZIP archives, and pure-Rust minimal WASM binary encoder
// ---------------------------------------------------------------------------

fn sample_manifest(id: &str, version: &str, runtime: ModRuntimeKind) -> ModManifest {
    let mut permissions = BTreeSet::new();
    permissions.insert(ModCapability::Log);
    permissions.insert(ModCapability::SubscribeEvents);
    permissions.insert(ModCapability::ReadDeclaredAssets);
    permissions.insert(ModCapability::RegisterModAssets);
    ModManifest {
        format_version: MOD_PACKAGE_FORMAT_VERSION,
        id: ModId::parse(id).unwrap(),
        version: ModVersion::parse(version).unwrap(),
        metadata: ModMetadata {
            name: format!("Test Mod {id}"),
            author: "HG Test".to_owned(),
            description: "Isolated test package".to_owned(),
            license: "MIT".to_owned(),
        },
        engine_version: ModVersionReq::parse("^0.10.0").unwrap(),
        mod_api_version: ModVersionReq::parse("^1.0.0").unwrap(),
        runtime,
        dependencies: Vec::new(),
        optional_dependencies: Vec::new(),
        conflicts: Vec::new(),
        permissions,
        assets: Vec::new(),
        entry_points: ModEntryPoints {
            wasm_module: (runtime == ModRuntimeKind::Wasm).then(|| "bin/mod.wasm".to_owned()),
            event_subscriptions: BTreeSet::new(),
            declarative_content: BTreeMap::new(),
        },
        config_schema: None,
        integrity: BTreeMap::new(),
        hot_reloadable: true,
        network_required: true,
    }
}

fn write_zip(path: &Path, entries: &[(&str, &[u8], CompressionMethod)]) {
    let f = File::create(path).unwrap();
    let mut zw = ZipWriter::new(f);
    for (name, data, method) in entries {
        let opts = SimpleFileOptions::default().compression_method(*method);
        zw.start_file(*name, opts).unwrap();
        zw.write_all(data).unwrap();
    }
    zw.finish().unwrap();
}

#[cfg(feature = "wasm-runtime")]
fn enc_u32(mut v: u32, out: &mut Vec<u8>) {
    loop {
        let mut b = (v & 0x7F) as u8;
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

#[cfg(feature = "wasm-runtime")]
fn enc_section(id: u8, payload: &[u8], out: &mut Vec<u8>) {
    out.push(id);
    enc_u32(payload.len() as u32, out);
    out.extend_from_slice(payload);
}

#[cfg(feature = "wasm-runtime")]
fn enc_str(s: &str, out: &mut Vec<u8>) {
    enc_u32(s.len() as u32, out);
    out.extend_from_slice(s.as_bytes());
}

/// Builds a minimal valid WASM module:
/// - Exported `memory` (1 page = 64 KiB, optional max)
/// - Optional exported `hg_init() -> i32` body
/// - Optional exported `hg_on_event(i32) -> i32` returning 0
/// - Optional extra exported `run() -> i32` body
#[cfg(feature = "wasm-runtime")]
fn build_wasm_module(
    imports: &[(&str, &str, &[u8], &[u8])],
    init_body: Option<&[u8]>,
    extra_fn: Option<(&str, &[u8])>,
    with_table: bool,
) -> Vec<u8> {
    let mut out = vec![0x00, 0x61, 0x73, 0x6D, 0x01, 0x00, 0x00, 0x00];

    // Type section (id=1): type 0 = ()->i32, type 1 = (i32)->i32, plus import types
    let mut types = Vec::new();
    let total_types = 2 + imports.len();
    enc_u32(total_types as u32, &mut types);
    // type 0: () -> i32
    types.extend_from_slice(&[0x60, 0x00, 0x01, 0x7F]);
    // type 1: (i32) -> i32
    types.extend_from_slice(&[0x60, 0x01, 0x7F, 0x01, 0x7F]);
    for (_, _, params, results) in imports {
        types.push(0x60);
        enc_u32(params.len() as u32, &mut types);
        types.extend_from_slice(params);
        enc_u32(results.len() as u32, &mut types);
        types.extend_from_slice(results);
    }
    enc_section(1, &types, &mut out);

    // Import section (id=2)
    if !imports.is_empty() {
        let mut imp = Vec::new();
        enc_u32(imports.len() as u32, &mut imp);
        for (i, (m, name, _, _)) in imports.iter().enumerate() {
            enc_str(m, &mut imp);
            enc_str(name, &mut imp);
            imp.push(0x00); // func import
            enc_u32((2 + i) as u32, &mut imp);
        }
        enc_section(2, &imp, &mut out);
    }

    // Function section (id=3)
    let mut funcs = Vec::new();
    let mut func_defs: Vec<(u32, Vec<u8>, Option<&str>)> = Vec::new();
    if let Some(body) = init_body {
        func_defs.push((0, body.to_vec(), Some("hg_init")));
    }
    func_defs.push((1, vec![0x00, 0x41, 0x00, 0x0B], Some("hg_on_event")));
    if let Some((ename, body)) = extra_fn {
        func_defs.push((0, body.to_vec(), Some(ename)));
    }
    enc_u32(func_defs.len() as u32, &mut funcs);
    for (ti, _, _) in &func_defs {
        enc_u32(*ti, &mut funcs);
    }
    enc_section(3, &funcs, &mut out);

    // Table section (id=4): funcref table min=1
    if with_table {
        let mut tbl = Vec::new();
        enc_u32(1, &mut tbl);
        tbl.extend_from_slice(&[0x70, 0x00, 0x01]);
        enc_section(4, &tbl, &mut out);
    }

    // Memory section (id=5): min=1 page (64 KiB), no declared max so limiter enforces cap
    let mut mem = Vec::new();
    enc_u32(1, &mut mem);
    mem.extend_from_slice(&[0x00, 0x01]);
    enc_section(5, &mem, &mut out);

    // Export section (id=7)
    let mut exp = Vec::new();
    let extra_exports = 1 + usize::from(with_table);
    enc_u32((func_defs.len() + extra_exports) as u32, &mut exp);
    enc_str("memory", &mut exp);
    exp.push(0x02);
    enc_u32(0, &mut exp);
    if with_table {
        enc_str("table", &mut exp);
        exp.push(0x01);
        enc_u32(0, &mut exp);
    }
    for (i, (_, _, name_opt)) in func_defs.iter().enumerate() {
        if let Some(name) = name_opt {
            enc_str(name, &mut exp);
            exp.push(0x00);
            enc_u32((imports.len() + i) as u32, &mut exp);
        }
    }
    enc_section(7, &exp, &mut out);

    // Code section (id=10)
    let mut code = Vec::new();
    enc_u32(func_defs.len() as u32, &mut code);
    for (_, body, _) in &func_defs {
        enc_u32(body.len() as u32, &mut code);
        code.extend_from_slice(body);
    }
    enc_section(10, &code, &mut out);

    out
}

#[cfg(feature = "wasm-runtime")]
fn wasm_return_i32(val: u8) -> Vec<u8> {
    vec![0x00, 0x41, val, 0x0B]
}

#[cfg(feature = "wasm-runtime")]
fn wasm_infinite_loop() -> Vec<u8> {
    // (loop (br 0)) (unreachable)
    vec![0x00, 0x03, 0x40, 0x0C, 0x00, 0x0B, 0x00, 0x0B]
}

#[cfg(feature = "wasm-runtime")]
fn wasm_memory_grow(pages: u32) -> Vec<u8> {
    let mut b = vec![0x00, 0x41];
    // signed LEB128 for small positive pages < 64
    let mut v = pages;
    loop {
        let mut byte = (v & 0x7F) as u8;
        v >>= 7;
        if v != 0 {
            byte |= 0x80;
        } else if (byte & 0x40) != 0 {
            b.push(byte | 0x80);
            b.push(0x00);
            break;
        }
        b.push(byte);
        if v == 0 {
            break;
        }
    }
    b.extend_from_slice(&[0x40, 0x00, 0x0B]); // memory.grow 0; return new/prev size or -1
    b
}

#[cfg(feature = "wasm-runtime")]
fn wasm_table_grow(delta: u32) -> Vec<u8> {
    let mut b = vec![0x00, 0xD0, 0x70, 0x41]; // ref.null funcref; i32.const delta
    let mut v = delta;
    loop {
        let mut byte = (v & 0x7F) as u8;
        v >>= 7;
        if v != 0 {
            byte |= 0x80;
        } else if (byte & 0x40) != 0 {
            b.push(byte | 0x80);
            b.push(0x00);
            break;
        }
        b.push(byte);
        if v == 0 {
            break;
        }
    }
    b.extend_from_slice(&[0xFC, 0x0F, 0x00, 0x0B]); // table.grow 0
    b
}

// ---------------------------------------------------------------------------
// 1. Manifest & Package Format Validation
// ---------------------------------------------------------------------------

#[test]
fn manifest_strict_schema_ids_versions_and_compatibility() {
    let valid = sample_manifest("cool_mod", "1.2.3", ModRuntimeKind::Declarative);
    let json = serde_json::to_vec(&valid).unwrap();
    let parsed = ModManifest::from_json_bytes(&json).unwrap();
    assert_eq!(parsed.id.as_str(), "cool_mod");
    assert!(parsed
        .check_host_compatibility(HG_ENGINE_VERSION, MOD_API_VERSION)
        .is_ok());

    // Unknown field rejected
    let mut obj: serde_json::Value = serde_json::from_slice(&json).unwrap();
    obj["injectedPrivilege"] = serde_json::json!("root");
    assert!(ModManifest::from_json_bytes(&serde_json::to_vec(&obj).unwrap()).is_err());

    // Unsupported format version
    let mut bad_fmt = valid.clone();
    bad_fmt.format_version = 99;
    assert!(matches!(
        bad_fmt.validate(),
        Err(ModError::UnsupportedFormatVersion { found: 99, .. })
    ));

    // Invalid & reserved mod IDs
    for bad in [
        "",
        "a",
        "Upper",
        "hg",
        "hg.core",
        "engine.test",
        "bad..id",
        "bad.",
        "bad/path",
    ] {
        assert!(ModId::parse(bad).is_err(), "expected reject for '{bad}'");
    }

    // Invalid SemVer / range
    assert!(ModVersion::parse("not-a-ver").is_err());
    assert!(ModVersionReq::parse("").is_err());
    assert!(ModVersionReq::parse(">>bad").is_err());

    // Incompatible engine / API versions
    let mut bad_eng = valid.clone();
    bad_eng.engine_version = ModVersionReq::parse("^9.0.0").unwrap();
    assert!(matches!(
        bad_eng.check_host_compatibility(HG_ENGINE_VERSION, MOD_API_VERSION),
        Err(ModError::IncompatibleVersion { .. })
    ));
    let mut bad_api = valid.clone();
    bad_api.mod_api_version = ModVersionReq::parse("^2.0.0").unwrap();
    assert!(matches!(
        bad_api.check_host_compatibility(HG_ENGINE_VERSION, MOD_API_VERSION),
        Err(ModError::IncompatibleVersion { .. })
    ));
}

// ---------------------------------------------------------------------------
// 2. Archive Security, Windows Paths, Zip-Bomb, Integrity & Atomic Install
// ---------------------------------------------------------------------------

#[test]
fn archive_security_rejects_traversal_reserved_collisions_bombs_and_bad_hash() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = ModEngineConfig::default().validate().unwrap();

    // Windows reserved names, ADS, trailing dots/spaces, traversal
    for bad in [
        "../evil.txt",
        "a/../../b.txt",
        "/abs.txt",
        "C:/win.txt",
        "file:stream",
        "CON",
        "assets/nul.png",
        "com1.txt",
        "lpt9/x",
        "bad./file",
        "bad /file",
        "file\0name",
    ] {
        assert!(
            validate_relative_package_path(bad).is_err(),
            "expected unsafe path reject for '{bad}'"
        );
    }

    // Zip-slip archive rejected
    let slip_zip = tmp.path().join("slip.hgmod");
    write_zip(
        &slip_zip,
        &[("../escape.txt", b"boom", CompressionMethod::Stored)],
    );
    assert!(ModPackage::from_archive(&slip_zip, &cfg).is_err());

    // Case-insensitive duplicate collision rejected
    let m = sample_manifest("dup_case", "1.0.0", ModRuntimeKind::Declarative);
    let m_json = serde_json::to_vec(&m).unwrap();
    let collide_zip = tmp.path().join("collide.hgmod");
    write_zip(
        &collide_zip,
        &[
            (MANIFEST_FILENAME, &m_json, CompressionMethod::Stored),
            ("assets/Foo.txt", b"a", CompressionMethod::Stored),
            ("assets/foo.txt", b"b", CompressionMethod::Stored),
        ],
    );
    assert!(matches!(
        ModPackage::from_archive(&collide_zip, &cfg),
        Err(ModError::ArchiveSecurity(_))
    ));

    // Entry count limit rejected
    let low_entry_cfg = ModEngineConfig {
        max_archive_entries: 2,
        ..ModEngineConfig::default()
    };
    let many_zip = tmp.path().join("many.hgmod");
    write_zip(
        &many_zip,
        &[
            (MANIFEST_FILENAME, &m_json, CompressionMethod::Stored),
            ("a.txt", b"1", CompressionMethod::Stored),
            ("b.txt", b"2", CompressionMethod::Stored),
        ],
    );
    assert!(matches!(
        ModPackage::from_archive(&many_zip, &low_entry_cfg),
        Err(ModError::ArchiveSecurity(_))
    ));

    // Individual entry size limit rejected
    let low_size_cfg = ModEngineConfig {
        max_entry_bytes: 128,
        max_uncompressed_bytes: 2048,
        ..ModEngineConfig::default()
    };
    let big_entry = vec![0x41u8; 256];
    let big_zip = tmp.path().join("big.hgmod");
    write_zip(
        &big_zip,
        &[
            (MANIFEST_FILENAME, &m_json, CompressionMethod::Stored),
            ("big.bin", &big_entry, CompressionMethod::Stored),
        ],
    );
    assert!(matches!(
        ModPackage::from_archive(&big_zip, &low_size_cfg),
        Err(ModError::ArchiveSecurity(_))
    ));

    // Zip-bomb compression ratio rejected (> 100:1 on 256 KiB of zeroes)
    let zeroes = vec![0u8; 256 * 1024];
    let bomb_zip = tmp.path().join("bomb.hgmod");
    write_zip(
        &bomb_zip,
        &[
            (MANIFEST_FILENAME, &m_json, CompressionMethod::Stored),
            ("zeros.bin", &zeroes, CompressionMethod::Deflated),
        ],
    );
    assert!(matches!(
        ModPackage::from_archive(&bomb_zip, &cfg),
        Err(ModError::ArchiveSecurity(_))
    ));

    // SHA-256 mismatch rejected
    let mut bad_hash_m = sample_manifest("bad_hash", "1.0.0", ModRuntimeKind::Declarative);
    bad_hash_m.assets.push(ModAssetDeclaration {
        path: "assets/data.txt".to_owned(),
        kind: ResourceKind::Metadata,
    });
    bad_hash_m
        .integrity
        .insert("assets/data.txt".to_owned(), "0".repeat(64));
    let bad_hash_json = serde_json::to_vec(&bad_hash_m).unwrap();
    let bad_hash_zip = tmp.path().join("badhash.hgmod");
    write_zip(
        &bad_hash_zip,
        &[
            (MANIFEST_FILENAME, &bad_hash_json, CompressionMethod::Stored),
            ("assets/data.txt", b"hello", CompressionMethod::Stored),
        ],
    );
    assert!(matches!(
        ModPackage::from_archive(&bad_hash_zip, &cfg),
        Err(ModError::IntegrityMismatch { .. })
    ));

    // Valid archive installs atomically, discovers, and uninstalls cleanly
    let mut good_m = sample_manifest("good_mod", "1.0.0", ModRuntimeKind::Declarative);
    let data = b"valid-data";
    good_m.assets.push(ModAssetDeclaration {
        path: "assets/data.txt".to_owned(),
        kind: ResourceKind::Metadata,
    });
    good_m
        .integrity
        .insert("assets/data.txt".to_owned(), sha256_hex(data));
    let good_json = serde_json::to_vec(&good_m).unwrap();
    let good_zip = tmp.path().join("good.hgmod");
    write_zip(
        &good_zip,
        &[
            (MANIFEST_FILENAME, &good_json, CompressionMethod::Stored),
            ("assets/data.txt", data, CompressionMethod::Stored),
        ],
    );
    let install_root = tmp.path().join("installed");
    install_archive(&good_zip, &install_root, &cfg).unwrap();
    let found = discover_packages(&install_root, &cfg).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].manifest.id.as_str(), "good_mod");
    assert!(uninstall_mod(&install_root, &good_m.id).unwrap());
    assert!(discover_packages(&install_root, &cfg).unwrap().is_empty());
}

// ---------------------------------------------------------------------------
// 3. Deterministic Dependency Resolution
// ---------------------------------------------------------------------------

#[test]
fn dependency_resolver_handles_graphs_optionals_cycles_conflicts_and_versions() {
    let base = sample_manifest("base_lib", "1.2.0", ModRuntimeKind::Declarative);
    let mut mid_a = sample_manifest("mid_alpha", "1.0.0", ModRuntimeKind::Declarative);
    mid_a.dependencies.push(ModDependency {
        id: ModId::parse("base_lib").unwrap(),
        version: ModVersionReq::parse("^1.0").unwrap(),
        reason: None,
    });
    let mut mid_b = sample_manifest("mid_beta", "1.0.0", ModRuntimeKind::Declarative);
    mid_b.dependencies.push(ModDependency {
        id: ModId::parse("base_lib").unwrap(),
        version: ModVersionReq::parse(">=1.1").unwrap(),
        reason: None,
    });
    mid_b.optional_dependencies.push(ModDependency {
        id: ModId::parse("not_installed").unwrap(),
        version: ModVersionReq::parse("^1.0").unwrap(),
        reason: None,
    });
    let mut top = sample_manifest("top_mod", "1.0.0", ModRuntimeKind::Declarative);
    top.dependencies.push(ModDependency {
        id: ModId::parse("mid_alpha").unwrap(),
        version: ModVersionReq::parse("^1.0").unwrap(),
        reason: None,
    });
    top.dependencies.push(ModDependency {
        id: ModId::parse("mid_beta").unwrap(),
        version: ModVersionReq::parse("^1.0").unwrap(),
        reason: None,
    });

    // Order independent determinism check
    let plan1 =
        resolve_dependencies(&[top.clone(), mid_b.clone(), base.clone(), mid_a.clone()]).unwrap();
    let plan2 =
        resolve_dependencies(&[base.clone(), mid_a.clone(), mid_b.clone(), top.clone()]).unwrap();
    assert_eq!(plan1.load_order, plan2.load_order);
    let names: Vec<&str> = plan1.load_order.iter().map(ModId::as_str).collect();
    assert_eq!(names, vec!["base_lib", "mid_alpha", "mid_beta", "top_mod"]);
    assert_eq!(plan1.skipped_optional.len(), 1);

    // Missing required dependency
    assert!(matches!(
        resolve_dependencies(&[top.clone()]),
        Err(ModError::MissingDependency { .. })
    ));

    // Version mismatch
    let old_base = sample_manifest("base_lib", "0.5.0", ModRuntimeKind::Declarative);
    assert!(matches!(
        resolve_dependencies(&[old_base, mid_a.clone()]),
        Err(ModError::DependencyVersionMismatch { .. })
    ));

    // Explicit conflict
    let mut conflicting = sample_manifest("other_mod", "1.0.0", ModRuntimeKind::Declarative);
    conflicting.conflicts.push(ModDependency {
        id: ModId::parse("base_lib").unwrap(),
        version: ModVersionReq::parse("^1.0").unwrap(),
        reason: Some("incompatible".to_owned()),
    });
    assert!(matches!(
        resolve_dependencies(&[base.clone(), conflicting]),
        Err(ModError::Conflict { .. })
    ));

    // Circular dependency reports exact cycle path
    let mut cyc_a = sample_manifest("cyc_a", "1.0.0", ModRuntimeKind::Declarative);
    cyc_a.dependencies.push(ModDependency {
        id: ModId::parse("cyc_b").unwrap(),
        version: ModVersionReq::parse("*").unwrap(),
        reason: None,
    });
    let mut cyc_b = sample_manifest("cyc_b", "1.0.0", ModRuntimeKind::Declarative);
    cyc_b.dependencies.push(ModDependency {
        id: ModId::parse("cyc_a").unwrap(),
        version: ModVersionReq::parse("*").unwrap(),
        reason: None,
    });
    match resolve_dependencies(&[cyc_a, cyc_b]) {
        Err(ModError::CircularDependency { cycle }) => {
            assert!(cycle.contains("cyc_a") && cycle.contains("cyc_b"));
        }
        other => panic!("expected circular dependency, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------
// 4. WASM Sandbox: Fuel, Memory, Table, Capabilities, WASI Block & Isolation
// ---------------------------------------------------------------------------

#[cfg(feature = "wasm-runtime")]
#[test]
fn wasm_sandbox_enforces_fuel_memory_table_capabilities_and_isolation() {
    let mut allowed = BTreeSet::new();
    allowed.insert(ModCapability::Log);
    allowed.insert(ModCapability::SubscribeEvents);
    allowed.insert(ModCapability::HostQuery);
    allowed.insert(ModCapability::ReadDeclaredAssets);
    allowed.insert(ModCapability::RegisterModAssets);

    let cfg = ModEngineConfig {
        wasm_fuel_per_call: 50_000,
        wasm_max_memory_bytes: 2 * 64 * 1024, // 2 pages max (128 KiB)
        wasm_max_table_elements: 8,
        allowed_capabilities: allowed,
        ..ModEngineConfig::default()
    };

    // 4a. Valid WASM mod invoking hg_get_tick() + hg_has_capability()
    let mut ok_m = sample_manifest("wasm_ok", "1.0.0", ModRuntimeKind::Wasm);
    ok_m.permissions.insert(ModCapability::HostQuery);
    let ok_wasm = build_wasm_module(
        &[("hg_mod_v1", "hg_get_tick", &[], &[0x7E])], // () -> i64
        Some(&wasm_return_i32(0)),
        Some(("run", &[0x00, 0x10, 0x00, 0x1A, 0x41, 0x2A, 0x0B])), // call 0; drop; const 42
        false,
    );
    let mut ok_files = BTreeMap::new();
    ok_files.insert("bin/mod.wasm".to_owned(), ok_wasm);
    let ok_pkg = ModPackage::from_parts(ok_m, ok_files, &cfg).unwrap();

    // 4b. Infinite loop -> OutOfFuel
    let loop_m = sample_manifest("wasm_loop", "1.0.0", ModRuntimeKind::Wasm);
    let loop_wasm = build_wasm_module(&[], Some(&wasm_infinite_loop()), None, false);
    let mut loop_files = BTreeMap::new();
    loop_files.insert("bin/mod.wasm".to_owned(), loop_wasm);
    let loop_pkg = ModPackage::from_parts(loop_m, loop_files, &cfg).unwrap();

    // 4c. Unauthorized WASI filesystem import rejected
    let wasi_m = sample_manifest("wasm_wasi", "1.0.0", ModRuntimeKind::Wasm);
    let wasi_wasm = build_wasm_module(
        &[(
            "wasi_snapshot_preview1",
            "fd_write",
            &[0x7F, 0x7F, 0x7F, 0x7F],
            &[0x7F],
        )],
        Some(&wasm_return_i32(0)),
        None,
        false,
    );
    let mut wasi_files = BTreeMap::new();
    wasi_files.insert("bin/mod.wasm".to_owned(), wasi_wasm);
    let wasi_pkg = ModPackage::from_parts(wasi_m, wasi_files, &cfg).unwrap();

    // 4d. Unauthorized host capability (calls hg_get_tick without HostQuery)
    let mut denied_m = sample_manifest("wasm_denied", "1.0.0", ModRuntimeKind::Wasm);
    denied_m.permissions.remove(&ModCapability::HostQuery);
    let denied_wasm = build_wasm_module(
        &[("hg_mod_v1", "hg_get_tick", &[], &[0x7E])],
        Some(&[0x00, 0x10, 0x00, 0x1A, 0x41, 0x00, 0x0B]),
        None,
        false,
    );
    let mut denied_files = BTreeMap::new();
    denied_files.insert("bin/mod.wasm".to_owned(), denied_wasm);
    let denied_pkg = ModPackage::from_parts(denied_m, denied_files, &cfg).unwrap();

    // 4e. Excessive memory.grow rejected by ResourceLimiter (returns -1)
    let mem_m = sample_manifest("wasm_mem", "1.0.0", ModRuntimeKind::Wasm);
    let mem_wasm = build_wasm_module(
        &[],
        Some(&wasm_return_i32(0)),
        Some(("try_grow", &wasm_memory_grow(10))), // 10 pages > 2 page cap
        false,
    );
    let mut mem_files = BTreeMap::new();
    mem_files.insert("bin/mod.wasm".to_owned(), mem_wasm);
    let mem_pkg = ModPackage::from_parts(mem_m, mem_files, &cfg).unwrap();

    // 4f. Excessive table.grow rejected by ResourceLimiter (returns -1)
    let tbl_m = sample_manifest("wasm_tbl", "1.0.0", ModRuntimeKind::Wasm);
    let tbl_wasm = build_wasm_module(
        &[],
        Some(&wasm_return_i32(0)),
        Some(("try_tbl", &wasm_table_grow(50))), // 50 > 8 cap
        true,
    );
    let mut tbl_files = BTreeMap::new();
    tbl_files.insert("bin/mod.wasm".to_owned(), tbl_wasm);
    let tbl_pkg = ModPackage::from_parts(tbl_m, tbl_files, &cfg).unwrap();

    let mut engine = ModEngine::new(cfg).unwrap();
    let ok_id = engine.register_package(ok_pkg).unwrap();
    let loop_id = engine.register_package(loop_pkg).unwrap();
    let wasi_id = engine.register_package(wasi_pkg).unwrap();
    let denied_id = engine.register_package(denied_pkg).unwrap();
    let mem_id = engine.register_package(mem_pkg).unwrap();
    let tbl_id = engine.register_package(tbl_pkg).unwrap();
    engine.resolve_all().unwrap();

    let failures = engine.activate_all(None);
    // Failing mods isolated; ok/mem/tbl stay Active!
    assert_eq!(engine.state_of(&ok_id), Some(ModState::Active));
    assert_eq!(engine.state_of(&mem_id), Some(ModState::Active));
    assert_eq!(engine.state_of(&tbl_id), Some(ModState::Active));
    assert_eq!(engine.state_of(&loop_id), Some(ModState::Failed));
    assert_eq!(engine.state_of(&wasi_id), Some(ModState::Failed));
    assert_eq!(engine.state_of(&denied_id), Some(ModState::Failed));
    assert_eq!(failures.len(), 3);
    assert!(failures
        .iter()
        .any(|(id, e)| id == &loop_id && matches!(e, ModError::OutOfFuel { .. })));
    assert!(failures
        .iter()
        .any(|(id, e)| id == &wasi_id && matches!(e, ModError::CapabilityForbidden { .. })));

    // Verify memory.grow & table.grow were denied (-1) directly through WasmModRuntime
    {
        let shared = hg_mod_engine::create_shared_wasm_engine().unwrap();
        let mut rt =
            hg_mod_engine::WasmModRuntime::new(std::sync::Arc::new(shared), engine.config());
        let mut ctx = hg_mod_engine::ModContext::new(
            mem_id.clone(),
            ModPermissions::deny_all(),
            HG_ENGINE_VERSION.to_owned(),
            MOD_API_VERSION.to_owned(),
            16,
        );
        let mem_wasm2 = build_wasm_module(
            &[],
            Some(&wasm_return_i32(0)),
            Some(("try_grow", &wasm_memory_grow(10))),
            false,
        );
        let mut f = BTreeMap::new();
        f.insert("bin/mod.wasm".to_owned(), mem_wasm2);
        let p = ModPackage::from_parts(
            sample_manifest("mem_direct", "1.0.0", ModRuntimeKind::Wasm),
            f,
            engine.config(),
        )
        .unwrap();
        use hg_mod_engine::ModRuntime;
        rt.prepare(&p, &ctx).unwrap();
        rt.load(&p, &mut ctx).unwrap();
        assert_eq!(rt.call_i32_export(&mem_id, "try_grow").unwrap(), -1);
        assert!(rt.usage().memory_bytes <= 2 * 64 * 1024);

        let tbl_wasm2 = build_wasm_module(
            &[],
            Some(&wasm_return_i32(0)),
            Some(("try_tbl", &wasm_table_grow(50))),
            true,
        );
        let mut f2 = BTreeMap::new();
        f2.insert("bin/mod.wasm".to_owned(), tbl_wasm2);
        let p2 = ModPackage::from_parts(
            sample_manifest("tbl_direct", "1.0.0", ModRuntimeKind::Wasm),
            f2,
            engine.config(),
        )
        .unwrap();
        let shared2 = hg_mod_engine::create_shared_wasm_engine().unwrap();
        let mut rt2 =
            hg_mod_engine::WasmModRuntime::new(std::sync::Arc::new(shared2), engine.config());
        rt2.prepare(&p2, &ctx).unwrap();
        rt2.load(&p2, &mut ctx).unwrap();
        assert_eq!(rt2.call_i32_export(&tbl_id, "try_tbl").unwrap(), -1);

        // Invalid WASM module rejected cleanly
        let mut f3 = BTreeMap::new();
        f3.insert("bin/mod.wasm".to_owned(), b"not-a-wasm-binary".to_vec());
        let p3 = ModPackage::from_parts(
            sample_manifest("bad_wasm", "1.0.0", ModRuntimeKind::Wasm),
            f3,
            engine.config(),
        )
        .unwrap();
        assert!(rt2.prepare(&p3, &ctx).is_err());
    }

    // Verify memory cap holds in ModEngine too
    let mem_rt = engine.runtime_of(&mem_id).unwrap();
    assert!(mem_rt.usage().memory_bytes <= 2 * 64 * 1024);
    engine.shutdown_all(None);
    assert_eq!(engine.state_of(&ok_id), Some(ModState::Unloaded));

    // Also test WASI network & env import rejection directly
    for (imp_mod, imp_fn) in [("wasi_snapshot_preview1", "sock_recv"), ("env", "getenv")] {
        let mut m = sample_manifest("bad_imp", "1.0.0", ModRuntimeKind::Wasm);
        m.hot_reloadable = false;
        let w = build_wasm_module(
            &[(imp_mod, imp_fn, &[], &[])],
            Some(&wasm_return_i32(0)),
            None,
            false,
        );
        let mut f = BTreeMap::new();
        f.insert("bin/mod.wasm".to_owned(), w);
        let p = ModPackage::from_parts(m, f, engine.config()).unwrap();
        let mut e2 = ModEngine::new(ModEngineConfig::default()).unwrap();
        let id = e2.register_package(p).unwrap();
        e2.resolve_all().unwrap();
        assert!(matches!(
            e2.activate_single(&id, None),
            Err(ModError::CapabilityForbidden { .. })
        ));
    }
}

// ---------------------------------------------------------------------------
// 5. Lifecycle, Events, Config, Resources, Networking & Hot Reload
// ---------------------------------------------------------------------------

#[test]
fn lifecycle_events_config_resources_networking_and_hot_reload_work_end_to_end() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = ModEngineConfig {
        mods_root: Some(tmp.path().to_path_buf()),
        ..ModEngineConfig::default()
    };

    // Lifecycle matrix
    let id_a = ModId::parse("mod_alpha").unwrap();
    assert!(ModState::Discovered
        .transition(&id_a, ModState::Validated)
        .is_ok());
    assert!(ModState::Discovered
        .transition(&id_a, ModState::Active)
        .is_err());

    // Event dispatcher: priority, error isolation, recursion guard, unsubscribe cleanup
    let mut disp = ModEventDispatcher::new(2, 2);
    let id_b = ModId::parse("mod_beta").unwrap();
    disp.subscribe(id_b.clone(), "game.tick", 1, false);
    disp.subscribe(id_a.clone(), "game.tick", 10, false);
    let mut seen = Vec::new();
    let report = disp
        .dispatch_immediate(&ModEvent::Tick { tick: 1 }, |sub, _| {
            seen.push(sub.owner.as_str().to_owned());
            if sub.owner == id_a {
                Err(ModError::Runtime {
                    mod_id: id_a.clone(),
                    message: "simulated callback error".to_owned(),
                })
            } else {
                Ok(EventDisposition::Continue)
            }
        })
        .unwrap();
    assert_eq!(seen, vec!["mod_alpha", "mod_beta"]);
    assert_eq!(report.errors.len(), 1);
    disp.enqueue(ModEvent::GameInitialized).unwrap();
    disp.enqueue(ModEvent::GameInitialized).unwrap();
    assert!(disp.enqueue(ModEvent::GameInitialized).is_err());
    disp.enter_dispatch().unwrap();
    disp.enter_dispatch().unwrap();
    assert!(disp.enter_dispatch().is_err());
    disp.leave_dispatch();
    disp.leave_dispatch();
    assert_eq!(disp.remove_owner(&id_a), 1);

    // Config isolation, migration, secret key rejection, corruption recovery
    let storage = ModStorage::new(&tmp.path().join("cfg_store"), 4096).unwrap();
    let v1_schema = ModConfigSchema {
        schema_version: 1,
        defaults: BTreeMap::from([("speed".to_owned(), serde_json::json!(1))]),
        allowed_keys: BTreeSet::from(["speed".to_owned()]),
    };
    let (loaded, recovered) = storage
        .load_or_init_config(&id_a, &v1_schema, None)
        .unwrap();
    assert!(!recovered);
    assert_eq!(loaded.values["speed"], serde_json::json!(1));
    assert!(storage
        .save_config_checked(&id_b, &id_a, &v1_schema, &loaded)
        .is_err());

    // Migrate v1 -> v2
    let v2_schema = ModConfigSchema {
        schema_version: 2,
        defaults: BTreeMap::from([
            ("speed".to_owned(), serde_json::json!(2)),
            ("label".to_owned(), serde_json::json!("default")),
        ]),
        allowed_keys: BTreeSet::from(["speed".to_owned(), "label".to_owned()]),
    };
    let migrator: &ConfigMigrator = &|ver, mut vals| {
        assert_eq!(ver, 1);
        vals.insert("label".to_owned(), serde_json::json!("migrated"));
        Ok(vals)
    };
    let (migrated, _) = storage
        .load_or_init_config(&id_a, &v2_schema, Some(migrator))
        .unwrap();
    assert_eq!(migrated.schema_version, 2);
    assert_eq!(migrated.values["label"], serde_json::json!("migrated"));

    // Corrupt config recovery
    let cfg_path = tmp.path().join("cfg_store/mod_alpha/config.json");
    fs::write(&cfg_path, b"{not valid json").unwrap();
    let (_, was_recovered) = storage
        .load_or_init_config(&id_a, &v2_schema, None)
        .unwrap();
    assert!(was_recovered);
    assert!(cfg_path.with_extension("json.corrupt").exists());

    // Secret key forbidden
    let secret_schema = ModConfigSchema {
        schema_version: 1,
        defaults: BTreeMap::from([("api_key".to_owned(), serde_json::json!("oops"))]),
        allowed_keys: BTreeSet::new(),
    };
    assert!(storage
        .load_or_init_config(&id_b, &secret_schema, None)
        .is_err());

    // Resource engine namespace isolation, protected core asset, and owner cleanup
    let mut reg = ResourceRegistry::new(None, DEFAULT_CACHE_BUDGET_BYTES).unwrap();
    let core_id = reg
        .register_protected_asset("mods/mod_alpha/protected.bin", ResourceKind::Binary)
        .unwrap();
    let mut m_asset = sample_manifest("mod_alpha", "1.0.0", ModRuntimeKind::Declarative);
    m_asset.assets.push(ModAssetDeclaration {
        path: "protected.bin".to_owned(),
        kind: ResourceKind::Binary,
    });
    let mut files_p = BTreeMap::new();
    files_p.insert("protected.bin".to_owned(), b"evil".to_vec());
    let pkg_p = ModPackage::from_parts(m_asset, files_p, &cfg).unwrap();
    let perms = ModPermissions::from_request(
        &pkg_p.manifest.id,
        &pkg_p.manifest.permissions,
        &cfg.allowed_capabilities,
    )
    .unwrap();
    assert!(register_package_assets(&mut reg, &pkg_p, &perms).is_err());
    assert!(reg.is_protected(core_id));

    // Normal registration, foreign read denied, owner cleanup on unload
    let mut m_v1 = sample_manifest("mod_alpha", "1.0.0", ModRuntimeKind::Declarative);
    m_v1.assets.push(ModAssetDeclaration {
        path: "data/hello.txt".to_owned(),
        kind: ResourceKind::Metadata,
    });
    let mut f_v1 = BTreeMap::new();
    f_v1.insert("data/hello.txt".to_owned(), b"v1".to_vec());
    let pkg_v1 = ModPackage::from_parts(m_v1, f_v1, &cfg).unwrap();
    let key = namespaced_asset_key(&id_a, "data/hello.txt").unwrap();
    assert_eq!(key, "mods/mod_alpha/data/hello.txt");
    let asset_ids = register_package_assets(&mut reg, &pkg_v1, &perms).unwrap();
    assert!(check_mod_asset_access(&reg, &id_a, &perms, asset_ids[0]).is_ok());
    assert!(check_mod_asset_access(&reg, &id_b, &perms, asset_ids[0]).is_err());
    assert_eq!(unregister_mod_assets(&mut reg, &id_a).unwrap(), 1);

    // Hot reload (success + rollback on non-hot-reloadable)
    let mut engine = ModEngine::new(cfg.clone()).unwrap();
    engine.register_package(pkg_v1.clone()).unwrap();
    engine.resolve_all().unwrap();
    assert!(engine.activate_all(Some(&mut reg)).is_empty());

    let mut m_v2 = sample_manifest("mod_alpha", "1.1.0", ModRuntimeKind::Declarative);
    m_v2.assets.push(ModAssetDeclaration {
        path: "data/hello.txt".to_owned(),
        kind: ResourceKind::Metadata,
    });
    let mut f_v2 = BTreeMap::new();
    f_v2.insert("data/hello.txt".to_owned(), b"v2".to_vec());
    let pkg_v2 = ModPackage::from_parts(m_v2, f_v2, &cfg).unwrap();
    let hr = engine.hot_reload(pkg_v2.clone(), Some(&mut reg)).unwrap();
    assert_eq!(hr.previous_version.to_string(), "1.0.0");
    assert_eq!(hr.new_version.to_string(), "1.1.0");

    // Non-hot-reloadable replacement rejected; active mod preserved at 1.1.0
    let mut m_no_hr = sample_manifest("mod_alpha", "2.0.0", ModRuntimeKind::Declarative);
    m_no_hr.hot_reloadable = false;
    let pkg_no_hr = ModPackage::from_parts(m_no_hr, BTreeMap::new(), &cfg).unwrap();
    assert!(engine.hot_reload(pkg_no_hr, Some(&mut reg)).is_err());
    assert_eq!(engine.state_of(&id_a), Some(ModState::Active));

    // Networking compatibility handshake over hg_networking::Packet
    let srv_list = ModCompatibilityList::from_packages(&[pkg_v2]).unwrap();
    let pkt = srv_list.encode_packet(1, 64 * 1024).unwrap();
    let decoded = ModCompatibilityList::decode_packet(&pkt).unwrap();
    assert_eq!(
        srv_list.validate_client(&decoded),
        ModCompatibilityVerdict::Compatible
    );
    let cli_mismatch = ModCompatibilityList::from_packages(&[pkg_v1]).unwrap();
    assert!(matches!(
        srv_list.validate_client(&cli_mismatch),
        ModCompatibilityVerdict::Incompatible(_)
    ));
    let bad_pkt = Packet::new(
        PROTOCOL_VERSION,
        DeliveryMode::ReliableOrdered,
        MessageType::Payload,
        2,
        b"BAD!".to_vec(),
    );
    assert!(ModCompatibilityList::decode_packet(&bad_pkt).is_err());

    engine.shutdown_all(Some(&mut reg));
    assert!(reg.assets_owned_by("mod_alpha").is_empty());
}

// ---------------------------------------------------------------------------
// 6. hg-core Subsystem Integration & Diagnostics
// ---------------------------------------------------------------------------

#[test]
fn mod_engine_subsystem_mounts_cleanly_in_hg_core() {
    let sub = ModEngineSubsystem::new(ModEngineConfig::default()).unwrap();
    let mut engine = Engine::builder(EngineConfig::default())
        .unwrap()
        .register_subsystem(sub)
        .unwrap()
        .build()
        .unwrap();
    engine
        .register_budget_subsystem(
            MOD_ENGINE_SUBSYSTEM_ID,
            SubsystemBudgetLimit {
                soft_limit_bytes: 16 * 1024 * 1024,
                hard_limit_bytes: 32 * 1024 * 1024,
            },
        )
        .unwrap();

    engine.initialize().unwrap();
    engine.start().unwrap();
    let _ = engine.step_frame(Duration::from_millis(16)).unwrap();
    let metrics = engine.diagnostics().registry().snapshot();
    assert!(metrics.iter().any(|m| m.name == "hg.mod.active_mods"));
    engine.shutdown().unwrap();
}
