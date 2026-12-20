use hg_ipc::{read_frame, write_frame, IpcCommand, IpcRequest, IpcResponse, PROTOCOL_VERSION};
use hg_logging::append_named_log_file;
use hg_platform_core::PlatformPaths;
use serde_json::json;
use std::path::PathBuf;
use std::time::Instant;

const RUNTIME_NAME: &str = "HG Native Runtime";
const RUNTIME_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Default)]
struct RuntimeServerState {
    initialized: bool,
    running: bool,
    profile_id: Option<String>,
    data_dir: Option<PathBuf>,
    last_heartbeat_seq: u64,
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
                println!("{RUNTIME_NAME} v{RUNTIME_VERSION} (IPC protocol v{PROTOCOL_VERSION})");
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

    log(
        "INFO",
        &format!("{RUNTIME_NAME} v{RUNTIME_VERSION} starting (IPC v{PROTOCOL_VERSION})"),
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

        let mut state = RuntimeServerState {
            data_dir: Some(data_dir.clone()),
            ..Default::default()
        };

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
        let _ = (pipe_name, started);
        log("ERROR", "Named pipe server is only supported on Windows");
        std::process::exit(5);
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
                log("WARN", &format!("Malformed or invalid IPC frame: {e}"));
                let _ = write_frame(
                    &mut stream,
                    &IpcResponse::err("invalid", "INVALID_FRAME", e.to_string()),
                )
                .await;
                return false;
            }
        };

        if let Err(e) = req.validate() {
            log("WARN", &format!("Rejected invalid IPC request: {e}"));
            let _ = write_frame(
                &mut stream,
                &IpcResponse::err(req.request_id, "VALIDATION_ERROR", e.to_string()),
            )
            .await;
            continue;
        }

        let (resp, exit_after) = match req.command {
            IpcCommand::Hello {
                client_name,
                client_version,
            } => {
                log(
                    "INFO",
                    &format!("HELLO from {client_name} v{client_version}"),
                );
                (
                    IpcResponse::ok(
                        req.request_id,
                        json!({
                            "runtimeId": "hg-native",
                            "runtimeName": RUNTIME_NAME,
                            "runtimeVersion": RUNTIME_VERSION,
                            "protocolVersion": PROTOCOL_VERSION,
                            "mode": "phase-1-foundation",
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
                    (
                        IpcResponse::err(req.request_id, "INIT_FAILED", e.to_string()),
                        false,
                    )
                } else {
                    state.initialized = true;
                    state.data_dir = Some(PathBuf::from(data_dir));
                    state.profile_id = profile_id;
                    log("INFO", "Runtime initialized");
                    (
                        IpcResponse::ok(
                            req.request_id,
                            json!({ "initialized": true, "nativeDir": paths.native_dir }),
                        ),
                        false,
                    )
                }
            }
            IpcCommand::GetRuntimeInfo => (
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
                    }),
                ),
                false,
            ),
            IpcCommand::GetStatus => (
                IpcResponse::ok(
                    req.request_id,
                    json!({
                        "state": if state.running { "Running" } else if state.initialized { "Installed" } else { "Starting" },
                        "healthy": true,
                        "uptimeMs": started.elapsed().as_millis() as u64,
                        "lastHeartbeatSeq": state.last_heartbeat_seq,
                    }),
                ),
                false,
            ),
            IpcCommand::Heartbeat { seq } => {
                state.last_heartbeat_seq = seq;
                (
                    IpcResponse::ok(
                        req.request_id,
                        json!({
                            "seq": seq,
                            "healthy": true,
                            "uptimeMs": started.elapsed().as_millis() as u64,
                            "timestamp": chrono::Utc::now().to_rfc3339(),
                        }),
                    ),
                    false,
                )
            }
            IpcCommand::Start { profile_id } => {
                if !state.initialized {
                    (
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
                        IpcResponse::ok(req.request_id, json!({ "running": true })),
                        false,
                    )
                }
            }
            IpcCommand::Stop => {
                state.running = false;
                log("INFO", "Runtime stopped");
                (
                    IpcResponse::ok(req.request_id, json!({ "running": false })),
                    false,
                )
            }
            IpcCommand::Shutdown => {
                state.running = false;
                log("INFO", "Graceful SHUTDOWN requested");
                (
                    IpcResponse::ok(req.request_id, json!({ "shutdown": true })),
                    true,
                )
            }
            IpcCommand::Error { code, message } => {
                log("ERROR", &format!("Peer reported error [{code}]: {message}"));
                (
                    IpcResponse::ok(req.request_id, json!({ "acknowledged": true })),
                    false,
                )
            }
        };

        if write_frame(&mut stream, &resp).await.is_err() {
            return false;
        }
        if exit_after {
            return true;
        }
    }
}
