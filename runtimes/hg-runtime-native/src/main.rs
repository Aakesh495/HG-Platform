use hg_chunk_store::sector::{SectorOptions, SectorStore};
use hg_chunk_store::vfs::{RealVfs, SyncMode};
use hg_chunk_store::{Key, RecordStore};
use hg_ipc::{read_frame, write_frame, IpcCommand, IpcRequest, IpcResponse, PROTOCOL_VERSION};
use hg_logging::append_named_log_file;
use hg_performance::{Counter, Gauge, Registry, SlowRecord, SlowRing, TimingRecorder};
use hg_platform_core::PlatformPaths;
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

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
    initialized: bool,
    running: bool,
    profile_id: Option<String>,
    data_dir: Option<PathBuf>,
    last_heartbeat_seq: u64,
    simd: hg_simd::SimdCapabilitiesReport,
    chunk_store: Option<SectorStore>,
    metrics: RuntimeMetrics,
}

impl RuntimeServerState {
    fn new(data_dir: PathBuf) -> Self {
        Self {
            initialized: false,
            running: false,
            profile_id: None,
            data_dir: Some(data_dir),
            last_heartbeat_seq: 0,
            simd: hg_simd::detect_capabilities_report(),
            chunk_store: None,
            metrics: RuntimeMetrics::new(),
        }
    }

    fn simd_json(&self) -> serde_json::Value {
        let supported: Vec<&str> = self.simd.supported.iter().map(|i| i.as_str()).collect();
        json!({
            "activeIsa": self.simd.active_isa.as_str(),
            "hardwareIsa": self.simd.hardware_isa.as_str(),
            "f32Lanes": self.simd.f32_lanes,
            "supported": supported,
        })
    }

    fn store_stats_json(&self) -> serde_json::Value {
        match self.chunk_store.as_ref().and_then(|s| s.stats().ok()) {
            Some(st) => json!({
                "ready": true,
                "records": st.records,
                "liveBytes": st.live_bytes,
                "fileBytes": st.file_bytes,
            }),
            None => json!({
                "ready": false,
                "records": 0,
                "liveBytes": 0,
                "fileBytes": 0,
            }),
        }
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
    let log = |lvl: &str, msg: &str| {
        append_named_log_file(&data_dir, "hg-native.log", lvl, msg);
    };

    let mut state = RuntimeServerState::new(data_dir.clone());
    log(
        "INFO",
        &format!(
            "{RUNTIME_NAME} v{RUNTIME_VERSION} starting (IPC v{PROTOCOL_VERSION}, SIMD={} {}L)",
            state.simd.active_isa.as_str(),
            state.simd.f32_lanes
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

    if let Some(store) = state.chunk_store.take() {
        let _ = store.sync();
    }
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
        let req: IpcRequest = match read_frame(&mut stream).await {
            Ok(r) => r,
            Err(hg_ipc::IpcError::Disconnected) => return false,
            Err(e) => {
                state.metrics.errors.add(1);
                log("WARN", &format!("Malformed or invalid IPC frame: {e}"));
                let _ = write_frame(
                    &mut stream,
                    &IpcResponse::err("invalid", "INVALID_FRAME", e.to_string()),
                )
                .await;
                return false;
            }
        };

        let req_started = Instant::now();
        if let Err(e) = req.validate() {
            state.metrics.errors.add(1);
            log("WARN", &format!("Rejected invalid IPC request: {e}"));
            let _ = write_frame(
                &mut stream,
                &IpcResponse::err(req.request_id, "VALIDATION_ERROR", e.to_string()),
            )
            .await;
            continue;
        }

        let (label, resp, exit_after) = match req.command {
            IpcCommand::Hello {
                client_name,
                client_version,
            } => {
                log(
                    "INFO",
                    &format!("HELLO from {client_name} v{client_version}"),
                );
                (
                    "hello",
                    IpcResponse::ok(
                        req.request_id,
                        json!({
                            "runtimeId": "hg-native",
                            "runtimeName": RUNTIME_NAME,
                            "runtimeVersion": RUNTIME_VERSION,
                            "protocolVersion": PROTOCOL_VERSION,
                            "mode": "phase-1-foundation",
                            "simd": state.simd_json(),
                        }),
                    ),
                    false,
                )
            }
            IpcCommand::Initialize {
                data_dir,
                profile_id,
                ..
            } => {
                let paths = PlatformPaths::from_root(PathBuf::from(&data_dir));
                if let Err(e) = paths.ensure_native_dirs() {
                    state.metrics.errors.add(1);
                    (
                        "initialize",
                        IpcResponse::err(req.request_id, "INIT_FAILED", e.to_string()),
                        false,
                    )
                } else {
                    let store_dir = paths.native_worlds_dir.join("hg-store-probe");
                    let store_res = SectorStore::open(
                        Arc::new(RealVfs::new(SyncMode::Fsync)),
                        &store_dir,
                        SectorOptions::default(),
                    );
                    match store_res {
                        Ok(store) => {
                            // Verify read/write durability of the integrated sector store on init
                            let probe_key = Key::chunk(0, 0);
                            if store.read(probe_key).ok().flatten().is_none() {
                                let _ = store.write(&[(probe_key, Some(b"HG_STORE_V1"))]);
                                let _ = store.sync();
                            }
                            state.chunk_store = Some(store);
                            state.initialized = true;
                            state.data_dir = Some(PathBuf::from(data_dir));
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
                            log("ERROR", &format!("Chunk store init failed: {e}"));
                            (
                                "initialize",
                                IpcResponse::err(req.request_id, "STORE_INIT_FAILED", e.to_string()),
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
                        "initialized": state.initialized,
                        "running": state.running,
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
                        "state": if state.running { "Running" } else if state.initialized { "Installed" } else { "Starting" },
                        "healthy": true,
                        "uptimeMs": started.elapsed().as_millis() as u64,
                        "lastHeartbeatSeq": state.last_heartbeat_seq,
                        "simdIsa": state.simd.active_isa.as_str(),
                        "chunkStore": state.store_stats_json(),
                        "telemetry": {
                            "counters": state.metrics.registry.snapshot(),
                            "timings": state.metrics.timings.snapshot(),
                            "slowEvents": state.metrics.slow_ring.len(),
                        },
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
                            "healthy": true,
                            "uptimeMs": started.elapsed().as_millis() as u64,
                            "timestamp": chrono::Utc::now().to_rfc3339(),
                            "ipcRequests": state.metrics.ipc_requests.get(),
                        }),
                    ),
                    false,
                )
            }
            IpcCommand::Start { profile_id } => {
                if !state.initialized {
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
                    state.running = true;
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
            IpcCommand::Stop => {
                state.running = false;
                if let Some(store) = &state.chunk_store {
                    let _ = store.sync();
                }
                log("INFO", "Runtime stopped");
                (
                    "stop",
                    IpcResponse::ok(req.request_id, json!({ "running": false })),
                    false,
                )
            }
            IpcCommand::Shutdown => {
                state.running = false;
                if let Some(store) = state.chunk_store.take() {
                    let _ = store.sync();
                }
                log("INFO", "Graceful SHUTDOWN requested");
                (
                    "shutdown",
                    IpcResponse::ok(req.request_id, json!({ "shutdown": true })),
                    true,
                )
            }
            IpcCommand::Error { code, message } => {
                state.metrics.errors.add(1);
                log("ERROR", &format!("Peer reported error [{code}]: {message}"));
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

        if write_frame(&mut stream, &resp).await.is_err() {
            return false;
        }
        if exit_after {
            return true;
        }
    }
}
