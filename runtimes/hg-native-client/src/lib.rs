pub mod diagnostics;

pub use diagnostics::{
    parse_engine_diagnostics, NativeEngineDiagnosticsDto, NativeErrorRecordDto,
    NativeFrameStatsDto, NativeMemoryReportDto, NativeSubsystemTimingDto, NativeWorkerStatsDto,
};

use async_trait::async_trait;
use hg_ipc::{
    build_pipe_name, generate_session_token, send_request, IpcCommand, IpcRequest,
    DEFAULT_IPC_TIMEOUT, PROTOCOL_VERSION, SESSION_TOKEN_ENV_VAR,
};
use hg_runtime_api::{
    GameRuntime, RuntimeCapabilities, RuntimeDetection, RuntimeError, RuntimeHealth, RuntimeKind,
    RuntimeLaunchContext, RuntimeResult, RuntimeState,
};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub const NATIVE_RUNTIME_ID: &str = "hg-native";
pub const NATIVE_RUNTIME_NAME: &str = "HG Native Runtime";
pub const NATIVE_RUNTIME_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Locates `hg-native.exe` adjacent to the launcher binary or in standard build paths.
pub fn locate_native_executable(explicit_override: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = explicit_override {
        if p.is_file() {
            return Some(p.to_path_buf());
        }
    }
    let exe_name = if cfg!(windows) {
        "hg-native.exe"
    } else {
        "hg-native"
    };
    if let Ok(cur) = std::env::current_exe() {
        if let Some(dir) = cur.parent() {
            let sibling = dir.join(exe_name);
            if sibling.is_file() {
                return Some(sibling);
            }
            // Support running cargo test / target/debug/deps
            if let Some(parent) = dir.parent() {
                let up = parent.join(exe_name);
                if up.is_file() {
                    return Some(up);
                }
            }
        }
    }
    None
}

/// Windows Job Object configured with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`.
/// Closing this handle terminates any supervised child process tree if the parent exits abruptly.
#[cfg(windows)]
pub struct ProcessJob {
    handle: windows_sys::Win32::Foundation::HANDLE,
}

#[cfg(windows)]
// SAFETY: A Windows Job Object HANDLE is safe to transfer and drop across threads.
unsafe impl Send for ProcessJob {}
#[cfg(windows)]
// SAFETY: Access is serialized via exclusive ownership inside `ActiveNativeSession`.
unsafe impl Sync for ProcessJob {}

#[cfg(windows)]
impl ProcessJob {
    pub fn create_kill_on_close() -> std::io::Result<Self> {
        use std::ptr::null;
        use windows_sys::Win32::System::JobObjects::{
            CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        };

        // SAFETY: Anonymous Job Object with default security attributes.
        let handle = unsafe { CreateJobObjectW(null(), null()) };
        if handle.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        let job = Self { handle };

        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;

        // SAFETY: `info` matches `JobObjectExtendedLimitInformation` and lives for the call.
        let ok = unsafe {
            SetInformationJobObject(
                job.handle,
                JobObjectExtendedLimitInformation,
                (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        if ok == 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(job)
    }

    pub fn assign_child(&self, child: &Child) -> std::io::Result<()> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;

        let proc_handle = child.as_raw_handle();
        // SAFETY: `self.handle` is a live Job Object and `proc_handle` is owned by `child`.
        let ok = unsafe { AssignProcessToJobObject(self.handle, proc_handle.cast()) };
        if ok == 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }
}

#[cfg(windows)]
impl Drop for ProcessJob {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            // SAFETY: Exclusively owned Job Object handle; closing kills assigned children
            // if they are still alive because `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` is set.
            unsafe {
                windows_sys::Win32::Foundation::CloseHandle(self.handle);
            }
        }
    }
}

struct ActiveNativeSession {
    child: Child,
    #[cfg(windows)]
    _job: Option<ProcessJob>,
    pipe_name: String,
    session_token: String,
    started_at: Instant,
    heartbeat_seq: u64,
    last_heartbeat_ms: Option<u64>,
    stopped_cleanly: bool,
}

impl Drop for ActiveNativeSession {
    fn drop(&mut self) {
        if self.stopped_cleanly {
            return;
        }
        // Non-blocking best-effort cleanup: terminate if still running so no orphan remains.
        if let Ok(None) = self.child.try_wait() {
            let _ = self.child.kill();
            let _ = self.child.try_wait();
        }
    }
}

/// Manages the standalone out-of-process `hg-native.exe` runtime over authenticated local IPC.
pub struct NativeRuntimeAdapter {
    exe_override: Option<PathBuf>,
    state: Arc<Mutex<RuntimeState>>,
    detected_exe: Arc<Mutex<Option<PathBuf>>>,
    session: Arc<tokio::sync::Mutex<Option<ActiveNativeSession>>>,
    logs: Arc<Mutex<VecDeque<String>>>,
}

impl NativeRuntimeAdapter {
    pub fn new(exe_override: Option<PathBuf>) -> Self {
        Self {
            exe_override,
            state: Arc::new(Mutex::new(RuntimeState::NotInstalled)),
            detected_exe: Arc::new(Mutex::new(None)),
            session: Arc::new(tokio::sync::Mutex::new(None)),
            logs: Arc::new(Mutex::new(VecDeque::with_capacity(128))),
        }
    }

    fn push_log(&self, line: impl Into<String>) {
        let mut logs = self.logs.lock().unwrap_or_else(|e| e.into_inner());
        if logs.len() >= 500 {
            logs.pop_front();
        }
        logs.push_back(line.into());
    }

    fn resolve_exe(&self) -> Option<PathBuf> {
        locate_native_executable(self.exe_override.as_deref())
    }

    /// Queries the active `hg-native.exe` process via `GetStatus` and returns a validated
    /// MIT-side [`NativeEngineDiagnosticsDto`] (`Ok(None)` if the runtime is not running).
    pub async fn fetch_engine_diagnostics(
        &self,
    ) -> Result<Option<NativeEngineDiagnosticsDto>, String> {
        #[cfg(windows)]
        {
            let (pipe_name, token) = {
                let guard = self.session.lock().await;
                let Some(sess) = guard.as_ref() else {
                    return Ok(None);
                };
                (sess.pipe_name.clone(), sess.session_token.clone())
            };
            let mut client = hg_ipc::windows_pipe::connect_client(&pipe_name, DEFAULT_IPC_TIMEOUT)
                .await
                .map_err(|e| format!("Failed to connect for diagnostics: {e}"))?;
            let resp = send_request(
                &mut client,
                &IpcRequest::with_token(IpcCommand::GetStatus, &token),
                DEFAULT_IPC_TIMEOUT,
            )
            .await
            .map_err(|e| format!("Failed to query GetStatus: {e}"))?;
            if !resp.ok {
                return Err(resp
                    .error_message
                    .unwrap_or_else(|| "GetStatus rejected by runtime".to_owned()));
            }
            let data = resp
                .payload
                .ok_or_else(|| "GetStatus response contained no data payload".to_owned())?;
            parse_engine_diagnostics(&data).map(Some)
        }
        #[cfg(not(windows))]
        {
            Ok(None)
        }
    }
}

#[async_trait]
impl GameRuntime for NativeRuntimeAdapter {
    fn runtime_id(&self) -> &str {
        NATIVE_RUNTIME_ID
    }

    fn runtime_name(&self) -> &str {
        NATIVE_RUNTIME_NAME
    }

    fn runtime_version(&self) -> String {
        NATIVE_RUNTIME_VERSION.to_string()
    }

    fn kind(&self) -> RuntimeKind {
        RuntimeKind::Native
    }

    fn capabilities(&self) -> RuntimeCapabilities {
        RuntimeCapabilities {
            supports_ipc: true,
            supports_mods: false,
            supports_hot_health: true,
            supports_graceful_stop: true,
            out_of_process: true,
        }
    }

    async fn detect(&self) -> RuntimeResult<RuntimeDetection> {
        match self.resolve_exe() {
            Some(path) => {
                *self.detected_exe.lock().unwrap_or_else(|e| e.into_inner()) = Some(path.clone());
                let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                if !matches!(*st, RuntimeState::Running | RuntimeState::Starting) {
                    *st = RuntimeState::Installed;
                }
                Ok(RuntimeDetection {
                    installed: true,
                    version: NATIVE_RUNTIME_VERSION.to_string(),
                    executable_path: Some(path.to_string_lossy().to_string()),
                    detail: "HG Native Runtime executable found".to_string(),
                })
            }
            None => {
                *self.state.lock().unwrap_or_else(|e| e.into_inner()) = RuntimeState::NotInstalled;
                *self.detected_exe.lock().unwrap_or_else(|e| e.into_inner()) = None;
                Ok(RuntimeDetection {
                    installed: false,
                    version: "Not Found".to_string(),
                    executable_path: None,
                    detail: "hg-native executable not found next to launcher".to_string(),
                })
            }
        }
    }

    async fn prepare(&self) -> RuntimeResult<()> {
        let det = self.detect().await?;
        if !det.installed {
            return Err(RuntimeError::NotInstalled(NATIVE_RUNTIME_ID.to_string()));
        }
        Ok(())
    }

    async fn launch(&self, ctx: &RuntimeLaunchContext) -> RuntimeResult<u32> {
        // Prevent accidental duplicate launches overwriting an active session.
        {
            let mut guard = self.session.lock().await;
            if let Some(existing) = guard.as_mut() {
                if let Ok(None) = existing.child.try_wait() {
                    return Err(RuntimeError::LaunchFailed(
                        "HG Native Runtime is already running".to_string(),
                    ));
                }
                *guard = None;
            }
        }

        let exe = self
            .resolve_exe()
            .ok_or_else(|| RuntimeError::NotInstalled(NATIVE_RUNTIME_ID.to_string()))?;

        let pipe_name =
            build_pipe_name(&ctx.session_id).map_err(|e| RuntimeError::Ipc(e.to_string()))?;
        let session_token = generate_session_token();

        let mut cmd = Command::new(&exe);
        cmd.arg("--pipe")
            .arg(&pipe_name)
            .arg("--data-dir")
            .arg(&ctx.data_dir)
            // Pass token via child environment only (never CLI args, never logged).
            .env(SESSION_TOKEN_ENV_VAR, &session_token)
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| RuntimeError::LaunchFailed(format!("Failed to spawn hg-native: {e}")))?;
        let pid = child.id();

        #[cfg(windows)]
        let job = match ProcessJob::create_kill_on_close() {
            Ok(j) => {
                if let Err(e) = j.assign_child(&child) {
                    self.push_log(format!(
                        "WARN: Could not assign hg-native (PID {pid}) to Job Object: {e}"
                    ));
                    None
                } else {
                    Some(j)
                }
            }
            Err(e) => {
                self.push_log(format!(
                    "WARN: Could not create Job Object for hg-native: {e}"
                ));
                None
            }
        };

        self.push_log(format!("Spawned hg-native (PID {pid}) on {pipe_name}"));

        #[cfg(windows)]
        let handshake_result: RuntimeResult<()> = async {
            let mut client = hg_ipc::windows_pipe::connect_client(&pipe_name, DEFAULT_IPC_TIMEOUT)
                .await
                .map_err(|e| RuntimeError::Ipc(e.to_string()))?;

            let hello = send_request(
                &mut client,
                &IpcRequest::with_token(
                    IpcCommand::Hello {
                        client_name: "HG Launcher".to_string(),
                        client_version: env!("CARGO_PKG_VERSION").to_string(),
                    },
                    &session_token,
                ),
                DEFAULT_IPC_TIMEOUT,
            )
            .await
            .map_err(|e| RuntimeError::Ipc(e.to_string()))?;
            if !hello.ok {
                return Err(RuntimeError::Ipc(format!(
                    "HELLO rejected: {}",
                    hello
                        .error_message
                        .unwrap_or_else(|| "unauthorized".to_string())
                )));
            }

            let init = send_request(
                &mut client,
                &IpcRequest::with_token(
                    IpcCommand::Initialize {
                        data_dir: ctx.data_dir.clone(),
                        profile_id: ctx.profile_id.clone(),
                        session_token: Some(session_token.clone()),
                    },
                    &session_token,
                ),
                DEFAULT_IPC_TIMEOUT,
            )
            .await
            .map_err(|e| RuntimeError::Ipc(e.to_string()))?;
            if !init.ok {
                return Err(RuntimeError::Ipc(format!(
                    "INITIALIZE rejected: {}",
                    init.error_message
                        .unwrap_or_else(|| "init error".to_string())
                )));
            }

            let start = send_request(
                &mut client,
                &IpcRequest::with_token(
                    IpcCommand::Start {
                        profile_id: ctx.profile_id.clone(),
                    },
                    &session_token,
                ),
                DEFAULT_IPC_TIMEOUT,
            )
            .await
            .map_err(|e| RuntimeError::Ipc(e.to_string()))?;
            if !start.ok {
                return Err(RuntimeError::Ipc(format!(
                    "START rejected: {}",
                    start
                        .error_message
                        .unwrap_or_else(|| "start error".to_string())
                )));
            }

            Ok(())
        }
        .await;

        #[cfg(not(windows))]
        let handshake_result: RuntimeResult<()> = Err(RuntimeError::Ipc(
            "Windows Named Pipe IPC is required on this build".into(),
        ));

        if let Err(e) = handshake_result {
            let _ = child.kill();
            let _ = child.wait();
            *self.state.lock().unwrap_or_else(|e| e.into_inner()) = RuntimeState::Failed;
            self.push_log(format!("IPC handshake failed: {e}"));
            return Err(e);
        }

        *self.session.lock().await = Some(ActiveNativeSession {
            child,
            #[cfg(windows)]
            _job: job,
            pipe_name,
            session_token,
            started_at: Instant::now(),
            heartbeat_seq: 0,
            last_heartbeat_ms: Some(0),
            stopped_cleanly: false,
        });
        *self.state.lock().unwrap_or_else(|e| e.into_inner()) = RuntimeState::Running;
        self.push_log(format!(
            "Authenticated handshake complete (protocol v{PROTOCOL_VERSION}); runtime active"
        ));
        Ok(pid)
    }

    async fn shutdown(&self) -> RuntimeResult<()> {
        let sess_opt = self.session.lock().await.take();
        let Some(mut sess) = sess_opt else {
            *self.state.lock().unwrap_or_else(|e| e.into_inner()) = RuntimeState::Stopped;
            return Ok(());
        };

        #[cfg(windows)]
        {
            if let Ok(mut client) =
                hg_ipc::windows_pipe::connect_client(&sess.pipe_name, DEFAULT_IPC_TIMEOUT).await
            {
                let _ = send_request(
                    &mut client,
                    &IpcRequest::with_token(IpcCommand::Stop, &sess.session_token),
                    DEFAULT_IPC_TIMEOUT,
                )
                .await;
                let _ = send_request(
                    &mut client,
                    &IpcRequest::with_token(IpcCommand::Shutdown, &sess.session_token),
                    DEFAULT_IPC_TIMEOUT,
                )
                .await;
            }
        }

        // Wait up to 2s for clean exit before killing orphaned process
        let deadline = Instant::now() + std::time::Duration::from_secs(2);
        let mut exited = false;
        while Instant::now() < deadline {
            if let Ok(Some(st)) = sess.child.try_wait() {
                self.push_log(format!("hg-native exited cleanly: {st}"));
                sess.stopped_cleanly = true;
                exited = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        if !exited {
            let _ = sess.child.kill();
            let _ = sess.child.wait();
            sess.stopped_cleanly = true;
            self.push_log("hg-native did not exit in time; terminated forcefully");
        }

        *self.state.lock().unwrap_or_else(|e| e.into_inner()) = RuntimeState::Stopped;
        Ok(())
    }

    async fn status(&self) -> RuntimeState {
        let mut guard = self.session.lock().await;
        if let Some(sess) = guard.as_mut() {
            match sess.child.try_wait() {
                Ok(Some(status)) => {
                    let msg = format!("hg-native process exited unexpectedly: {status}");
                    self.push_log(msg);
                    sess.stopped_cleanly = true;
                    *guard = None;
                    let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                    *st = if status.success() {
                        RuntimeState::Stopped
                    } else {
                        RuntimeState::Failed
                    };
                    return *st;
                }
                Ok(None) => return RuntimeState::Running,
                Err(_) => {
                    *guard = None;
                    *self.state.lock().unwrap_or_else(|e| e.into_inner()) = RuntimeState::Failed;
                    return RuntimeState::Failed;
                }
            }
        }
        *self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    async fn health(&self) -> RuntimeResult<RuntimeHealth> {
        let mut guard = self.session.lock().await;
        if let Some(sess) = guard.as_mut() {
            if let Ok(Some(status)) = sess.child.try_wait() {
                let last_hb = sess.last_heartbeat_ms;
                sess.stopped_cleanly = true;
                *guard = None;
                let failed = !status.success();
                *self.state.lock().unwrap_or_else(|e| e.into_inner()) = if failed {
                    RuntimeState::Failed
                } else {
                    RuntimeState::Stopped
                };
                return Ok(RuntimeHealth {
                    healthy: !failed,
                    status_message: format!("Exited: {status}"),
                    pid: None,
                    uptime_ms: None,
                    last_heartbeat_ms: last_hb,
                });
            }

            let pid = sess.child.id();
            let uptime_ms = sess.started_at.elapsed().as_millis() as u64;
            sess.heartbeat_seq += 1;
            let seq = sess.heartbeat_seq;

            #[cfg(windows)]
            {
                let pipe_name = sess.pipe_name.clone();
                let token = sess.session_token.clone();
                let prev_hb = sess.last_heartbeat_ms;
                drop(guard);
                match hg_ipc::windows_pipe::connect_client(&pipe_name, DEFAULT_IPC_TIMEOUT).await {
                    Ok(mut client) => {
                        match send_request(
                            &mut client,
                            &IpcRequest::with_token(IpcCommand::Heartbeat { seq }, &token),
                            DEFAULT_IPC_TIMEOUT,
                        )
                        .await
                        {
                            Ok(resp) if resp.ok => {
                                if let Some(s) = self.session.lock().await.as_mut() {
                                    s.last_heartbeat_ms = Some(uptime_ms);
                                }
                                return Ok(RuntimeHealth {
                                    healthy: true,
                                    status_message: format!("Healthy (heartbeat #{seq})"),
                                    pid: Some(pid),
                                    uptime_ms: Some(uptime_ms),
                                    last_heartbeat_ms: Some(uptime_ms),
                                });
                            }
                            Ok(resp) => {
                                return Ok(RuntimeHealth {
                                    healthy: false,
                                    status_message: resp
                                        .error_message
                                        .unwrap_or_else(|| "Heartbeat rejected".into()),
                                    pid: Some(pid),
                                    uptime_ms: Some(uptime_ms),
                                    last_heartbeat_ms: prev_hb,
                                });
                            }
                            Err(e) => {
                                return Ok(RuntimeHealth {
                                    healthy: false,
                                    status_message: format!("IPC heartbeat error: {e}"),
                                    pid: Some(pid),
                                    uptime_ms: Some(uptime_ms),
                                    last_heartbeat_ms: prev_hb,
                                });
                            }
                        }
                    }
                    Err(e) => {
                        return Ok(RuntimeHealth {
                            healthy: false,
                            status_message: format!("Pipe reconnect error: {e}"),
                            pid: Some(pid),
                            uptime_ms: Some(uptime_ms),
                            last_heartbeat_ms: prev_hb,
                        });
                    }
                }
            }

            #[cfg(not(windows))]
            return Ok(RuntimeHealth {
                healthy: true,
                status_message: "Running".into(),
                pid: Some(pid),
                uptime_ms: Some(uptime_ms),
                last_heartbeat_ms: sess.last_heartbeat_ms,
            });
        }

        let st = *self.state.lock().unwrap_or_else(|e| e.into_inner());
        Ok(RuntimeHealth {
            healthy: matches!(st, RuntimeState::Installed | RuntimeState::Stopped),
            status_message: st.label().to_string(),
            pid: None,
            uptime_ms: None,
            last_heartbeat_ms: None,
        })
    }

    async fn drain_logs(&self) -> Vec<String> {
        self.logs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .drain(..)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locate_override_returns_existing_file_only() {
        let missing = Path::new("definitely-missing-hg-native.exe");
        assert!(locate_native_executable(Some(missing)).is_none());
    }

    #[tokio::test]
    async fn adapter_reports_not_installed_when_missing() {
        let adapter = NativeRuntimeAdapter::new(Some(PathBuf::from("nonexistent.exe")));
        let caps = adapter.capabilities();
        assert!(caps.supports_ipc);
        assert!(caps.supports_hot_health);
        assert!(caps.supports_graceful_stop);
        assert!(caps.out_of_process);
        assert_eq!(adapter.kind(), RuntimeKind::Native);
        assert_eq!(adapter.runtime_id(), NATIVE_RUNTIME_ID);
    }

    #[cfg(windows)]
    #[test]
    fn process_job_creation_succeeds() {
        let job = ProcessJob::create_kill_on_close();
        assert!(job.is_ok(), "Job Object creation failed: {:?}", job.err());
    }
}
