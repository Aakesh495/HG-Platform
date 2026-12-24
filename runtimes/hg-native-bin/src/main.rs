pub mod host;
mod subsystems;

use hg_core::{
    BudgetConfig, Engine, EngineConfig, EngineState, SubsystemBudgetLimit, WorkerPoolConfig,
};
use hg_ipc::{
    read_frame_timeout, sanitize_log_field, validate_confined_dir, write_frame_timeout, IpcCommand,
    IpcRequest, IpcResponse, SessionValidator, DEFAULT_IPC_TIMEOUT, DEFAULT_SERVER_READ_TIMEOUT,
    DEFAULT_SESSION_TTL, PROTOCOL_VERSION, SESSION_TOKEN_ENV_VAR,
};
use hg_logging::append_named_log_file;
use hg_performance::{Counter, Gauge, Registry, SlowRecord, SlowRing, TimingRecorder};
use hg_platform_core::PlatformPaths;
use serde_json::json;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;
use subsystems::{ChunkStoreSubsystem, SimdComputeSubsystem, CHUNK_STORE_ID};

const RUNTIME_NAME: &str = "HG Native Runtime";
const RUNTIME_VERSION: &str = env!("CARGO_PKG_VERSION");

struct RuntimeMetrics {
    registry: Registry,
    ipc_requests: Counter,
    heartbeats: Counter,
    errors: Counter,
    last_ipc_ms: Gauge,
    timings: TimingRecorder,
    slow_ring: SlowRing,
}

impl RuntimeMetrics {
    fn new() -> Self {
        let registry = Registry::new();
        let ipc_requests = registry.counter("hg.native.ipc.requests", &[]);
        let heartbeats = registry.counter("hg.native.ipc.heartbeats", &[]);
        let errors = registry.counter("hg.native.ipc.errors", &[]);
        let last_ipc_ms = registry.gauge_with_unit("hg.native.ipc.last_ms", &[], "ms");
        Self {
            registry,
            ipc_requests,
            heartbeats,
            errors,
            last_ipc_ms,
            timings: TimingRecorder::default(),
            slow_ring: SlowRing::new(10.0),
        }
    }

    fn record_ipc(&mut self, label: &str, elapsed_ms: f32, t_secs: f64) {
        self.ipc_requests.add(1);
        let safe_ms = elapsed_ms.max(0.001);
        self.last_ipc_ms.set(f64::from(safe_ms));
        self.timings.record(safe_ms);
        self.slow_ring.offer(SlowRecord {
            label: label.to_string(),
            t_secs,
            counter: self.ipc_requests.get(),
            wall_ms: safe_ms,
            cpu_ms: None,
            top: Vec::new(),
        });
    }
}

struct RuntimeServerState {
    engine: Engine,
    profile_id: Option<String>,
    base_data_dir: PathBuf,
    data_dir: Option<PathBuf>,
    last_heartbeat_seq: u64,
    last_store_error: Option<String>,
    session_validator: SessionValidator,
    metrics: RuntimeMetrics,
    host: Option<host::HostOrchestrator>,
}

impl RuntimeServerState {
    fn new(base_data_dir: PathBuf, pre_shared_token: Option<String>) -> Self {
        let mut session_validator = SessionValidator::new(DEFAULT_SESSION_TTL);
        if let Some(tok) = pre_shared_token {
            // Invalid env token fails closed rather than silently disabling auth.
            let _ = session_validator.establish(&tok);
        }
        let mut budgets = HashMap::new();
        budgets.insert(
            CHUNK_STORE_ID.as_str().to_owned(),
            SubsystemBudgetLimit {
                soft_limit_bytes: 32 * 1024 * 1024,
                hard_limit_bytes: 128 * 1024 * 1024,
            },
        );
        for id in [
            hg_resource::RESOURCE_ENGINE_SUBSYSTEM_ID,
            hg_audio::AUDIO_ENGINE_SUBSYSTEM_ID,
            hg_networking::NETWORKING_ENGINE_SUBSYSTEM_ID,
            hg_mod_engine::MOD_ENGINE_SUBSYSTEM_ID,
            hg_scripting_engine::SCRIPTING_ENGINE_SUBSYSTEM_ID,
            hg_gameplay_engine::GAMEPLAY_ENGINE_SUBSYSTEM_ID,
            hg_physics::PHYSICS_ENGINE_SUBSYSTEM_ID,
            hg_world::WORLD_ENGINE_SUBSYSTEM_ID,
            hg_entity::ENTITY_ENGINE_SUBSYSTEM_ID,
        ] {
            budgets.insert(
                id.as_str().to_owned(),
                SubsystemBudgetLimit {
                    soft_limit_bytes: 16 * 1024 * 1024,
                    hard_limit_bytes: 32 * 1024 * 1024,
                },
            );
        }
        let resource_reg =
            hg_resource::ResourceRegistry::new(None, hg_resource::DEFAULT_CACHE_BUDGET_BYTES)
                .expect("valid default resource registry");
        let resource_sub = hg_resource::ResourceEngineSubsystem::new(resource_reg, None);
        let (audio_sub, _audio_queue) =
            hg_audio::AudioEngineSubsystem::headless(hg_audio::AudioConfig::default())
                .expect("valid default audio subsystem");
        let world = hg_world::WorldEngine::new("hg-native-world");
        let mut physics_sub =
            hg_physics::PhysicsEngineSubsystem::new(hg_physics::PhysicsWorld::new());
        physics_sub.set_world_hook(Box::new(world.physics_hook(physics_sub.world().world_id())));
        let mut entity_sub = hg_entity::EntityEngineSubsystem::new(
            hg_entity::EntityWorld::new(),
            hg_entity::EntityScheduler::new(),
        );
        entity_sub.set_world_hook(Box::new(world.entity_hook(entity_sub.world().world_id())));
        let world_sub = hg_world::WorldEngineSubsystem::new(world);
        let graphics_sub = hg_graphics::GraphicsEngineSubsystem::headless();
        let networking_sub =
            hg_networking::NetworkingEngineSubsystem::new(hg_networking::NetworkConfig::default())
                .expect("valid default networking subsystem");
        // Mounted with fail-closed defaults (`allow_unsigned_local: false`, `mods_root: None`).
        // Host-level ResourceRegistry ownership wiring is coordinated via ModEngine APIs because
        // hg-core::Subsystem callbacks do not hold simultaneous &mut borrows to sibling subsystems.
        let mod_sub =
            hg_mod_engine::ModEngineSubsystem::new(hg_mod_engine::ModEngineConfig::default())
                .expect("valid default mod engine subsystem");
        // Shares the single fuel-metered `wasmi::Engine` owned by ModEngineSubsystem.
        let script_sub =
            hg_scripting_engine::ScriptingEngineSubsystem::with_shared_mod_wasm_engine(
                hg_scripting_engine::ScriptingEngineConfig::default(),
                mod_sub.mod_engine(),
            )
            .expect("valid default scripting engine subsystem");
        let gameplay_sub = hg_gameplay_engine::GameplayEngineSubsystem::new(
            hg_gameplay_engine::GameplayEngineConfig::default(),
        )
        .expect("valid default gameplay engine subsystem");

        let engine = Engine::builder(EngineConfig {
            name: "hg-native-runtime".to_owned(),
            ..EngineConfig::default()
        })
        .and_then(|b| {
            b.with_worker_pool_config(WorkerPoolConfig {
                worker_count: Some(2),
                queue_capacity: 64,
                thread_name_prefix: "hg-native-worker".to_owned(),
                ..WorkerPoolConfig::default()
            })
            .with_budget_config(BudgetConfig {
                global_hard_limit_bytes: 256 * 1024 * 1024,
                global_soft_ratio: 0.85,
                subsystems: budgets,
            })
            .register_subsystem(ChunkStoreSubsystem::new())
        })
        .and_then(|b| b.register_subsystem(SimdComputeSubsystem::new()))
        .and_then(|b| b.register_subsystem(resource_sub))
        .and_then(|b| b.register_subsystem(physics_sub))
        .and_then(|b| b.register_subsystem(world_sub))
        .and_then(|b| b.register_subsystem(entity_sub))
        .and_then(|b| b.register_subsystem(audio_sub))
        .and_then(|b| b.register_subsystem(networking_sub))
        .and_then(|b| b.register_subsystem(mod_sub))
        .and_then(|b| b.register_subsystem(script_sub))
        .and_then(|b| b.register_subsystem(gameplay_sub))
        .and_then(|b| b.register_subsystem(graphics_sub))
        .and_then(|b| b.build())
        .expect("valid default hg-core engine configuration");
        Self {
            engine,
            profile_id: None,
            data_dir: Some(base_data_dir.clone()),
            base_data_dir,
            last_heartbeat_seq: 0,
            last_store_error: None,
            session_validator,
            metrics: RuntimeMetrics::new(),
            host: None,
        }
    }

    fn is_initialized(&self) -> bool {
        matches!(
            self.engine.state(),
            EngineState::Initialized
                | EngineState::Starting
                | EngineState::Running
                | EngineState::Paused
        )
    }

    fn is_running(&self) -> bool {
        self.engine.state() == EngineState::Running
    }

    fn legacy_state_label(&self) -> &'static str {
        match self.engine.state() {
            EngineState::Running => "Running",
            EngineState::Paused => "Paused",
            EngineState::Initialized | EngineState::Starting => "Installed",
            EngineState::Failed => "Failed",
            EngineState::Stopped | EngineState::ShuttingDown => "Stopped",
            EngineState::Created | EngineState::Initializing => "Starting",
        }
    }

    fn simd_active_isa(&self) -> &str {
        self.engine
            .subsystems()
            .get::<SimdComputeSubsystem>()
            .map(|s| s.report().active_isa.as_str())
            .unwrap_or("scalar")
    }

    fn simd_lanes(&self) -> usize {
        self.engine
            .subsystems()
            .get::<SimdComputeSubsystem>()
            .map(|s| s.report().f32_lanes)
            .unwrap_or(1)
    }

    fn simd_json(&self) -> serde_json::Value {
        self.engine
            .subsystems()
            .get::<SimdComputeSubsystem>()
            .map(|s| s.capabilities_json())
            .unwrap_or_else(|| json!({ "activeIsa": "scalar" }))
    }

    fn store_stats_json(&self) -> serde_json::Value {
        self.engine
            .subsystems()
            .get::<ChunkStoreSubsystem>()
            .map(|s| s.stats_json())
            .unwrap_or_else(|| {
                json!({
                    "ready": false,
                    "records": 0,
                    "liveBytes": 0,
                    "fileBytes": 0,
                    "lastError": self.last_store_error,
                })
            })
    }
}

fn parse_args() -> (Option<String>, PathBuf) {
    let mut pipe = None;
    let mut data_dir = PlatformPaths::resolve_default().root_dir;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--pipe" => {
                pipe = args.next();
            }
            "--data-dir" => {
                if let Some(d) = args.next() {
                    data_dir = PathBuf::from(d);
                }
            }
            "--version" => {
                let simd = hg_simd::detect_capabilities_report();
                println!(
                    "{RUNTIME_NAME} v{RUNTIME_VERSION} (IPC protocol v{PROTOCOL_VERSION}, SIMD: {})",
                    simd.active_isa.as_str()
                );
                std::process::exit(0);
            }
            _ => {}
        }
    }
    (pipe, data_dir)
}

#[tokio::main]
async fn main() {
    let started = Instant::now();
    let (pipe_opt, data_dir) = parse_args();
    let pre_shared_token = std::env::var(SESSION_TOKEN_ENV_VAR)
        .ok()
        .filter(|s| !s.trim().is_empty());
    // Clear inherited token from process environment once read.
    std::env::remove_var(SESSION_TOKEN_ENV_VAR);

    let log = |lvl: &str, msg: &str| {
        append_named_log_file(&data_dir, "hg-native.log", lvl, msg);
    };

    let mut state = RuntimeServerState::new(data_dir.clone(), pre_shared_token.clone());
    if pre_shared_token.is_some() && !state.session_validator.is_established() {
        log(
            "ERROR",
            "Malformed session token supplied via environment; refusing to start.",
        );
        std::process::exit(6);
    }

    log(
        "INFO",
        &format!(
            "{RUNTIME_NAME} v{RUNTIME_VERSION} starting (IPC v{PROTOCOL_VERSION}, SIMD={} {}L, preAuth={})",
            state.simd_active_isa(),
            state.simd_lanes(),
            state.session_validator.is_established()
        ),
    );

    let Some(pipe_name) = pipe_opt else {
        log("ERROR", "Missing required --pipe argument; exiting.");
        std::process::exit(2);
    };

    #[cfg(windows)]
    {
        if !pipe_name.starts_with(r"\\.\pipe\hg-native-") {
            log("ERROR", "Rejected invalid pipe prefix");
            std::process::exit(3);
        }

        let mut server = match hg_ipc::windows_pipe::create_server(&pipe_name, true) {
            Ok(s) => s,
            Err(e) => {
                log("ERROR", &format!("Failed to create pipe server: {e}"));
                std::process::exit(4);
            }
        };

        log("INFO", &format!("Listening on local pipe {pipe_name}"));

        loop {
            if let Err(e) = server.connect().await {
                log("ERROR", &format!("Pipe accept failed: {e}"));
                break;
            }

            let connected = server;
            server = match hg_ipc::windows_pipe::create_server(&pipe_name, false) {
                Ok(next) => next,
                Err(e) => {
                    log(
                        "ERROR",
                        &format!("Failed to create next pipe instance: {e}"),
                    );
                    break;
                }
            };

            let should_exit = handle_connection(connected, &mut state, started, &log).await;
            if should_exit {
                break;
            }
        }
    }

    #[cfg(not(windows))]
    {
        let _ = (pipe_name, started, &mut state);
        log("ERROR", "Named pipe server is only supported on Windows");
        std::process::exit(5);
    }

    if let Err(e) = state.engine.shutdown() {
        log("ERROR", &format!("HG Core Engine shutdown failed: {e}"));
    }
    state.session_validator.invalidate();
    log("INFO", &format!("{RUNTIME_NAME} shut down cleanly."));
}

#[cfg(windows)]
async fn handle_connection(
    mut stream: tokio::net::windows::named_pipe::NamedPipeServer,
    state: &mut RuntimeServerState,
    started: Instant,
    log: &dyn Fn(&str, &str),
) -> bool {
    loop {
        let req: IpcRequest =
            match read_frame_timeout(&mut stream, DEFAULT_SERVER_READ_TIMEOUT).await {
                Ok(r) => r,
                Err(hg_ipc::IpcError::Disconnected) => return false,
                Err(hg_ipc::IpcError::Timeout(dur)) => {
                    state.metrics.errors.add(1);
                    log(
                        "WARN",
                        &format!("IPC frame read timed out after {dur:?}; closing peer"),
                    );
                    let _ = write_frame_timeout(
                        &mut stream,
                        &IpcResponse::err("timeout", "READ_TIMEOUT", "Frame read timed out"),
                        DEFAULT_IPC_TIMEOUT,
                    )
                    .await;
                    return false;
                }
                Err(e) => {
                    state.metrics.errors.add(1);
                    log("WARN", &format!("Malformed or invalid IPC frame: {e}"));
                    let _ = write_frame_timeout(
                        &mut stream,
                        &IpcResponse::err("invalid", "INVALID_FRAME", e.to_string()),
                        DEFAULT_IPC_TIMEOUT,
                    )
                    .await;
                    return false;
                }
            };

        let req_started = Instant::now();
        if let Err(e) = req.validate() {
            state.metrics.errors.add(1);
            log("WARN", &format!("Rejected invalid IPC request: {e}"));
            let _ = write_frame_timeout(
                &mut stream,
                &IpcResponse::err(req.request_id, "VALIDATION_ERROR", e.to_string()),
                DEFAULT_IPC_TIMEOUT,
            )
            .await;
            continue;
        }

        // Enforce session token authentication:
        // - If established (via HG_NATIVE_SESSION_TOKEN env or prior INITIALIZE), every command must match.
        // - If not yet established, only INITIALIZE carrying a valid token may establish the session.
        let provided_token = req.effective_token();
        if state.session_validator.is_established() {
            if let Err(auth_err) = state.session_validator.verify(provided_token) {
                state.metrics.errors.add(1);
                let code = match &auth_err {
                    hg_ipc::IpcError::Unauthorized { code, .. } => *code,
                    _ => "UNAUTHORIZED",
                };
                log(
                    "WARN",
                    &format!("Rejected unauthorized IPC request: {code}"),
                );
                let _ = write_frame_timeout(
                    &mut stream,
                    &IpcResponse::err(req.request_id, code, auth_err.to_string()),
                    DEFAULT_IPC_TIMEOUT,
                )
                .await;
                continue;
            }
        } else if !matches!(req.command, IpcCommand::Initialize { .. }) {
            state.metrics.errors.add(1);
            log(
                "WARN",
                "Rejected unauthenticated command before session token establishment",
            );
            let _ = write_frame_timeout(
                &mut stream,
                &IpcResponse::err(
                    req.request_id,
                    "NOT_AUTHENTICATED",
                    "Establish a session token via HG_NATIVE_SESSION_TOKEN or INITIALIZE first",
                ),
                DEFAULT_IPC_TIMEOUT,
            )
            .await;
            continue;
        }

        let (label, resp, exit_after) = match req.command {
            IpcCommand::Hello {
                client_name,
                client_version,
            } => {
                let safe_name = sanitize_log_field(&client_name, 128);
                let safe_ver = sanitize_log_field(&client_version, 64);
                log("INFO", &format!("HELLO from {safe_name} v{safe_ver}"));
                (
                    "hello",
                    IpcResponse::ok(
                        req.request_id,
                        json!({
                            "runtimeId": "hg-native",
                            "runtimeName": RUNTIME_NAME,
                            "runtimeVersion": RUNTIME_VERSION,
                            "protocolVersion": PROTOCOL_VERSION,
                            "mode": "phase-1.1-hardened",
                            "simd": state.simd_json(),
                        }),
                    ),
                    false,
                )
            }
            IpcCommand::Initialize {
                data_dir,
                profile_id,
                session_token,
            } => {
                if !state.session_validator.is_established() {
                    let tok = session_token.or_else(|| req.session_token.clone());
                    match tok.as_deref() {
                        Some(t) => {
                            if let Err(e) = state.session_validator.establish(t) {
                                state.metrics.errors.add(1);
                                let _ = write_frame_timeout(
                                    &mut stream,
                                    &IpcResponse::err(
                                        req.request_id,
                                        "MALFORMED_TOKEN",
                                        e.to_string(),
                                    ),
                                    DEFAULT_IPC_TIMEOUT,
                                )
                                .await;
                                continue;
                            }
                        }
                        None => {
                            state.metrics.errors.add(1);
                            let _ = write_frame_timeout(
                                &mut stream,
                                &IpcResponse::err(
                                    req.request_id,
                                    "MISSING_TOKEN",
                                    "INITIALIZE requires a valid session_token",
                                ),
                                DEFAULT_IPC_TIMEOUT,
                            )
                            .await;
                            continue;
                        }
                    }
                }

                // Confine requested data_dir to the runtime's canonicalized base_data_dir.
                let confined = match validate_confined_dir(&data_dir, Some(&state.base_data_dir)) {
                    Ok(p) => p,
                    Err(e) => {
                        state.metrics.errors.add(1);
                        log("WARN", &format!("Rejected unconfined data_dir: {e}"));
                        let _ = write_frame_timeout(
                            &mut stream,
                            &IpcResponse::err(req.request_id, "PATH_VIOLATION", e.to_string()),
                            DEFAULT_IPC_TIMEOUT,
                        )
                        .await;
                        continue;
                    }
                };
                let paths = PlatformPaths::from_root(confined.clone());
                if let Err(e) = paths.ensure_native_dirs() {
                    state.metrics.errors.add(1);
                    state.last_store_error = Some(e.to_string());
                    (
                        "initialize",
                        IpcResponse::err(req.request_id, "INIT_FAILED", e.to_string()),
                        false,
                    )
                } else {
                    let store_dir = paths.native_worlds_dir.join("hg-store-probe");
                    let memory = Arc::clone(state.engine.memory());
                    let open_res = state
                        .engine
                        .subsystems_mut()
                        .get_mut::<ChunkStoreSubsystem>()
                        .ok_or_else(|| hg_core::EngineError::Failed {
                            message: "ChunkStoreSubsystem not registered".to_owned(),
                        })
                        .and_then(|sub| sub.open_and_probe(&store_dir, &memory));
                    match open_res {
                        Ok(()) => {
                            state.last_store_error = None;
                            if state.engine.state() == EngineState::Created {
                                if let Err(e) = state.engine.initialize() {
                                    state.metrics.errors.add(1);
                                    let msg = format!("HG Core Engine init failed: {e}");
                                    state.last_store_error = Some(msg.clone());
                                    log("ERROR", &msg);
                                    let _ = write_frame_timeout(
                                        &mut stream,
                                        &IpcResponse::err(
                                            req.request_id,
                                            "ENGINE_INIT_FAILED",
                                            msg,
                                        ),
                                        DEFAULT_IPC_TIMEOUT,
                                    )
                                    .await;
                                    continue;
                                }
                            }
                            state.data_dir = Some(confined);
                            state.profile_id = profile_id;
                            log("INFO", "Runtime and chunk sector store initialized");
                            (
                                "initialize",
                                IpcResponse::ok(
                                    req.request_id,
                                    json!({
                                        "initialized": true,
                                        "nativeDir": paths.native_dir,
                                        "chunkStore": state.store_stats_json(),
                                    }),
                                ),
                                false,
                            )
                        }
                        Err(e) => {
                            state.metrics.errors.add(1);
                            let msg = e.to_string();
                            state.last_store_error = Some(msg.clone());
                            if let Some(sub) = state
                                .engine
                                .subsystems_mut()
                                .get_mut::<ChunkStoreSubsystem>()
                            {
                                sub.set_last_error(Some(msg.clone()));
                            }
                            log("ERROR", &format!("Chunk store init failed: {msg}"));
                            (
                                "initialize",
                                IpcResponse::err(req.request_id, "STORE_INIT_FAILED", msg),
                                false,
                            )
                        }
                    }
                }
            }
            IpcCommand::GetRuntimeInfo => (
                "get_runtime_info",
                IpcResponse::ok(
                    req.request_id,
                    json!({
                        "runtimeId": "hg-native",
                        "runtimeName": RUNTIME_NAME,
                        "runtimeVersion": RUNTIME_VERSION,
                        "protocolVersion": PROTOCOL_VERSION,
                        "pid": std::process::id(),
                        "initialized": state.is_initialized(),
                        "running": state.is_running(),
                        "simd": state.simd_json(),
                        "chunkStore": state.store_stats_json(),
                    }),
                ),
                false,
            ),
            IpcCommand::GetStatus => (
                "get_status",
                IpcResponse::ok(
                    req.request_id,
                    json!({
                        "state": state.legacy_state_label(),
                        "healthy": state.last_store_error.is_none()
                            && state.engine.state() != EngineState::Failed,
                        "uptimeMs": started.elapsed().as_millis() as u64,
                        "lastHeartbeatSeq": state.last_heartbeat_seq,
                        "simdIsa": state.simd_active_isa(),
                        "chunkStore": state.store_stats_json(),
                        "telemetry": {
                            "counters": state.metrics.registry.snapshot(),
                            "timings": state.metrics.timings.snapshot(),
                            "slowEvents": state.metrics.slow_ring.len(),
                        },
                        "engine": state.engine.diagnostics_snapshot(),
                    }),
                ),
                false,
            ),
            IpcCommand::Heartbeat { seq } => {
                state.last_heartbeat_seq = seq;
                state.metrics.heartbeats.add(1);
                (
                    "heartbeat",
                    IpcResponse::ok(
                        req.request_id,
                        json!({
                            "seq": seq,
                            "healthy": state.last_store_error.is_none(),
                            "uptimeMs": started.elapsed().as_millis() as u64,
                            "timestamp": hg_logging::utc_rfc3339_now(),
                            "ipcRequests": state.metrics.ipc_requests.get(),
                        }),
                    ),
                    false,
                )
            }
            IpcCommand::Start { profile_id } => {
                if !state.is_initialized() {
                    state.metrics.errors.add(1);
                    (
                        "start",
                        IpcResponse::err(
                            req.request_id,
                            "NOT_INITIALIZED",
                            "Call INITIALIZE before START",
                        ),
                        false,
                    )
                } else {
                    let start_res = match state.engine.state() {
                        EngineState::Initialized => state.engine.start(),
                        EngineState::Paused => state.engine.resume(),
                        EngineState::Running => Ok(()),
                        other => Err(hg_core::EngineError::InvalidTransition {
                            from: other,
                            to: EngineState::Running,
                        }),
                    };
                    if let Err(e) = start_res {
                        state.metrics.errors.add(1);
                        let msg = format!("HG Core Engine start failed: {e}");
                        log("ERROR", &msg);
                        (
                            "start",
                            IpcResponse::err(req.request_id, "ENGINE_START_FAILED", msg),
                            false,
                        )
                    } else {
                        if profile_id.is_some() {
                            state.profile_id = profile_id;
                        }
                        log("INFO", "Runtime entered active state");
                        (
                            "start",
                            IpcResponse::ok(req.request_id, json!({ "running": true })),
                            false,
                        )
                    }
                }
            }
            IpcCommand::Stop => {
                if state.engine.state() == EngineState::Running {
                    if let Err(e) = state.engine.pause() {
                        state.metrics.errors.add(1);
                        log("ERROR", &format!("HG Core Engine pause failed: {e}"));
                    }
                }
                if let Some(sub) = state
                    .engine
                    .subsystems_mut()
                    .get_mut::<ChunkStoreSubsystem>()
                {
                    if let Err(e) = sub.sync() {
                        let msg = format!("Chunk store sync failed on STOP: {e}");
                        state.last_store_error = Some(msg.clone());
                        state.metrics.errors.add(1);
                        log("ERROR", &msg);
                    }
                }
                log("INFO", "Runtime stopped");
                (
                    "stop",
                    IpcResponse::ok(req.request_id, json!({ "running": false })),
                    false,
                )
            }
            IpcCommand::Shutdown => {
                if let Some(mut orch) = state.host.take() {
                    orch.shutdown();
                }
                if let Err(e) = state.engine.shutdown() {
                    state.metrics.errors.add(1);
                    log("ERROR", &format!("HG Core Engine shutdown failed: {e}"));
                }
                state.session_validator.invalidate();
                log("INFO", "Graceful SHUTDOWN requested");
                (
                    "shutdown",
                    IpcResponse::ok(req.request_id, json!({ "shutdown": true })),
                    true,
                )
            }
            IpcCommand::CreateGameSession { scene_id } => {
                let save_dir = state
                    .data_dir
                    .as_ref()
                    .unwrap_or(&state.base_data_dir)
                    .join("sessions")
                    .join(&scene_id);
                if let Some(mut prev) = state.host.take() {
                    prev.shutdown();
                }
                match host::HostOrchestrator::new(Some(save_dir)).and_then(|mut orch| {
                    let snap = orch.initialize_scene(&scene_id)?;
                    orch.start()?;
                    Ok((orch, snap))
                }) {
                    Ok((orch, _)) => {
                        let snap = orch.snapshot();
                        state.host = Some(orch);
                        log(
                            "INFO",
                            &format!("Game session started for scene '{scene_id}'"),
                        );
                        (
                            "create_game_session",
                            IpcResponse::ok(req.request_id, json!({ "session": snap })),
                            false,
                        )
                    }
                    Err(e) => {
                        state.metrics.errors.add(1);
                        log("ERROR", &format!("CreateGameSession failed: {e}"));
                        (
                            "create_game_session",
                            IpcResponse::err(req.request_id, "SESSION_INIT_FAILED", e),
                            false,
                        )
                    }
                }
            }
            IpcCommand::SubmitInput {
                player_id,
                sequence,
                move_x_milli,
                move_z_milli,
                jump,
                sprint,
                yaw_milli_rad,
                pitch_milli_rad,
            } => match state.host.as_mut() {
                None => {
                    state.metrics.errors.add(1);
                    (
                        "submit_input",
                        IpcResponse::err(req.request_id, "NO_SESSION", "No active game session"),
                        false,
                    )
                }
                Some(orch) => {
                    let cmd = host::HostOrchestrator::command_from_milli(
                        player_id,
                        sequence,
                        move_x_milli,
                        move_z_milli,
                        jump,
                        sprint,
                        yaw_milli_rad,
                        pitch_milli_rad,
                    );
                    match orch.submit_player_input(&cmd) {
                        Ok(()) => (
                            "submit_input",
                            IpcResponse::ok(req.request_id, json!({ "accepted": true })),
                            false,
                        ),
                        Err(e) => {
                            state.metrics.errors.add(1);
                            (
                                "submit_input",
                                IpcResponse::err(req.request_id, "INPUT_REJECTED", e),
                                false,
                            )
                        }
                    }
                }
            },
            IpcCommand::TriggerInteract { player_id } => match state.host.as_mut() {
                None => {
                    state.metrics.errors.add(1);
                    (
                        "trigger_interact",
                        IpcResponse::err(req.request_id, "NO_SESSION", "No active game session"),
                        false,
                    )
                }
                Some(orch) => {
                    match orch.trigger_interact(hg_gameplay_engine::PlayerId(player_id)) {
                        Ok(outcome) => (
                            "trigger_interact",
                            IpcResponse::ok(
                                req.request_id,
                                json!({ "outcome": outcome, "session": orch.snapshot() }),
                            ),
                            false,
                        ),
                        Err(e) => {
                            state.metrics.errors.add(1);
                            (
                                "trigger_interact",
                                IpcResponse::err(req.request_id, "INTERACT_REJECTED", e),
                                false,
                            )
                        }
                    }
                }
            },
            IpcCommand::StepSession { steps } => match state.host.as_mut() {
                None => {
                    state.metrics.errors.add(1);
                    (
                        "step_session",
                        IpcResponse::err(req.request_id, "NO_SESSION", "No active game session"),
                        false,
                    )
                }
                Some(orch) => match orch.step_simulation(steps) {
                    Ok(snap) => (
                        "step_session",
                        IpcResponse::ok(req.request_id, json!({ "session": snap })),
                        false,
                    ),
                    Err(e) => {
                        state.metrics.errors.add(1);
                        (
                            "step_session",
                            IpcResponse::err(req.request_id, "STEP_FAILED", e),
                            false,
                        )
                    }
                },
            },
            IpcCommand::SaveSession { slot } => match state.host.as_mut() {
                None => {
                    state.metrics.errors.add(1);
                    (
                        "save_session",
                        IpcResponse::err(req.request_id, "NO_SESSION", "No active game session"),
                        false,
                    )
                }
                Some(orch) => match orch.save_session(&slot) {
                    Ok(()) => (
                        "save_session",
                        IpcResponse::ok(req.request_id, json!({ "saved": true, "slot": slot })),
                        false,
                    ),
                    Err(e) => {
                        state.metrics.errors.add(1);
                        (
                            "save_session",
                            IpcResponse::err(req.request_id, "SAVE_FAILED", e),
                            false,
                        )
                    }
                },
            },
            IpcCommand::LoadSession { slot } => match state.host.as_mut() {
                None => {
                    state.metrics.errors.add(1);
                    (
                        "load_session",
                        IpcResponse::err(req.request_id, "NO_SESSION", "No active game session"),
                        false,
                    )
                }
                Some(orch) => match orch.load_session(&slot) {
                    Ok(recovered) => (
                        "load_session",
                        IpcResponse::ok(
                            req.request_id,
                            json!({
                                "loaded": true,
                                "recoveredFromCorruption": recovered,
                                "session": orch.snapshot(),
                            }),
                        ),
                        false,
                    ),
                    Err(e) => {
                        state.metrics.errors.add(1);
                        (
                            "load_session",
                            IpcResponse::err(req.request_id, "LOAD_FAILED", e),
                            false,
                        )
                    }
                },
            },
            IpcCommand::GetSessionSnapshot => {
                let diag = state.host.as_ref().map(|h| h.diagnostics_json());
                (
                    "get_session_snapshot",
                    IpcResponse::ok(
                        req.request_id,
                        json!({ "active": diag.is_some(), "diagnostics": diag }),
                    ),
                    false,
                )
            }
            IpcCommand::StopGameSession => {
                if let Some(mut orch) = state.host.take() {
                    orch.shutdown();
                }
                (
                    "stop_game_session",
                    IpcResponse::ok(req.request_id, json!({ "stopped": true })),
                    false,
                )
            }
            IpcCommand::Error { code, message } => {
                state.metrics.errors.add(1);
                let safe_code = sanitize_log_field(&code, 64);
                let safe_msg = sanitize_log_field(&message, 512);
                log(
                    "ERROR",
                    &format!("Peer reported error [{safe_code}]: {safe_msg}"),
                );
                (
                    "error",
                    IpcResponse::ok(req.request_id, json!({ "acknowledged": true })),
                    false,
                )
            }
        };

        let elapsed_ms = req_started.elapsed().as_secs_f32() * 1000.0;
        state
            .metrics
            .record_ipc(label, elapsed_ms, started.elapsed().as_secs_f64());

        if write_frame_timeout(&mut stream, &resp, DEFAULT_IPC_TIMEOUT)
            .await
            .is_err()
        {
            return false;
        }
        if exit_after {
            return true;
        }
    }
}
