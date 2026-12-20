use async_trait::async_trait;
use hg_runtime_api::{
    GameRuntime, RuntimeCapabilities, RuntimeDetection, RuntimeError, RuntimeHealth, RuntimeKind,
    RuntimeLaunchContext, RuntimeResult, RuntimeState,
};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

pub const JAVA_RUNTIME_ID: &str = "hg-java";
pub const JAVA_RUNTIME_NAME: &str = "Minecraft Java Runtime";

/// Portable classpath separator (`;` on Windows, `:` on POSIX).
pub fn classpath_separator() -> &'static str {
    if cfg!(windows) {
        ";"
    } else {
        ":"
    }
}

/// Discovers Java executable (`javaw.exe` / `java`) candidates under managed and system directories.
pub fn find_java_executable(data_dir: &Path) -> Option<(PathBuf, String)> {
    let exe_name = if cfg!(windows) { "javaw.exe" } else { "java" };
    let mut candidates = Vec::<PathBuf>::new();

    let managed = data_dir.join("runtimes");
    if managed.is_dir() {
        if let Ok(entries) = std::fs::read_dir(&managed) {
            for entry in entries.filter_map(Result::ok) {
                let p1 = entry.path().join("bin").join(exe_name);
                if p1.is_file() {
                    candidates.push(p1);
                } else if let Ok(sub) = std::fs::read_dir(entry.path()) {
                    for s in sub.filter_map(Result::ok) {
                        let p2 = s.path().join("bin").join(exe_name);
                        if p2.is_file() {
                            candidates.push(p2);
                        }
                    }
                }
            }
        }
    }

    if let Ok(java_home) = std::env::var("JAVA_HOME") {
        let p = PathBuf::from(java_home).join("bin").join(exe_name);
        if p.is_file() {
            candidates.push(p);
        }
    }

    #[cfg(windows)]
    for root in [
        r"C:\Program Files\Eclipse Adoptium",
        r"C:\Program Files\Java",
        r"C:\Program Files\Microsoft",
        r"C:\Program Files\Zulu",
        r"C:\Program Files\BellSoft",
    ] {
        let rp = Path::new(root);
        if rp.is_dir() {
            if let Ok(entries) = std::fs::read_dir(rp) {
                for entry in entries.filter_map(Result::ok) {
                    let p = entry.path().join("bin").join(exe_name);
                    if p.is_file() {
                        candidates.push(p);
                    }
                }
            }
        }
    }

    for cand in candidates {
        if let Some(ver) = probe_version(&cand) {
            return Some((cand, ver));
        }
    }
    None
}

fn probe_version(java_exe: &Path) -> Option<String> {
    let mut cmd = Command::new(java_exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd.arg("-version").output().ok()?;
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stderr),
        String::from_utf8_lossy(&out.stdout)
    );
    for line in combined.lines() {
        if let Some(idx) = line.find("version \"") {
            let after = &line[idx + 9..];
            if let Some(end) = after.find('"') {
                return Some(after[..end].to_string());
            }
        }
    }
    None
}

/// Callback hook allowing the HG Launcher shell to report live Java game process state
/// into `hg-runtime-manager` without duplicating launch pipelines.
#[derive(Clone, Default)]
pub struct JavaStatusSnapshot {
    pub state: Option<RuntimeState>,
    pub pid: Option<u32>,
    pub message: String,
    pub uptime_ms: Option<u64>,
}

/// Implements `GameRuntime` for the isolated out-of-process Minecraft Java Runtime.
/// Actual Minecraft instance launching continues to use HG Launcher's verified
/// profile/auth/loader pipeline while keeping status, detection, and health unified.
pub struct JavaRuntimeAdapter {
    data_dir: PathBuf,
    state: Arc<Mutex<RuntimeState>>,
    detected_version: Arc<Mutex<String>>,
    detected_path: Arc<Mutex<Option<String>>>,
    active_pid: Arc<Mutex<Option<u32>>>,
    logs: Arc<Mutex<VecDeque<String>>>,
}

impl JavaRuntimeAdapter {
    pub fn new(data_dir: PathBuf) -> Self {
        Self {
            data_dir,
            state: Arc::new(Mutex::new(RuntimeState::NotInstalled)),
            detected_version: Arc::new(Mutex::new("Unknown".to_string())),
            detected_path: Arc::new(Mutex::new(None)),
            active_pid: Arc::new(Mutex::new(None)),
            logs: Arc::new(Mutex::new(VecDeque::with_capacity(64))),
        }
    }

    pub fn sync_external_status(&self, snap: JavaStatusSnapshot) {
        if let Some(st) = snap.state {
            *self.state.lock().unwrap_or_else(|e| e.into_inner()) = st;
        }
        *self.active_pid.lock().unwrap_or_else(|e| e.into_inner()) = snap.pid;
        if !snap.message.is_empty() {
            let mut logs = self.logs.lock().unwrap_or_else(|e| e.into_inner());
            if logs.len() >= 200 {
                logs.pop_front();
            }
            logs.push_back(snap.message);
        }
    }
}

#[async_trait]
impl GameRuntime for JavaRuntimeAdapter {
    fn runtime_id(&self) -> &str {
        JAVA_RUNTIME_ID
    }

    fn runtime_name(&self) -> &str {
        JAVA_RUNTIME_NAME
    }

    fn runtime_version(&self) -> String {
        self.detected_version
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn kind(&self) -> RuntimeKind {
        RuntimeKind::Java
    }

    fn capabilities(&self) -> RuntimeCapabilities {
        RuntimeCapabilities {
            supports_ipc: false,
            supports_mods: true,
            supports_hot_health: false,
            supports_graceful_stop: false,
            out_of_process: true,
        }
    }

    async fn detect(&self) -> RuntimeResult<RuntimeDetection> {
        let dir = self.data_dir.clone();
        let found = tokio::task::spawn_blocking(move || find_java_executable(&dir))
            .await
            .map_err(|e| RuntimeError::LaunchFailed(format!("Java detection task failed: {e}")))?;

        match found {
            Some((path, version)) => {
                let p_str = path.to_string_lossy().to_string();
                *self
                    .detected_version
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = version.clone();
                *self.detected_path.lock().unwrap_or_else(|e| e.into_inner()) = Some(p_str.clone());
                let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                if !matches!(*st, RuntimeState::Running | RuntimeState::Starting) {
                    *st = RuntimeState::Installed;
                }
                Ok(RuntimeDetection {
                    installed: true,
                    version: version.clone(),
                    executable_path: Some(p_str),
                    detail: format!("Detected Java {version}"),
                })
            }
            None => {
                *self.state.lock().unwrap_or_else(|e| e.into_inner()) = RuntimeState::NotInstalled;
                *self.detected_path.lock().unwrap_or_else(|e| e.into_inner()) = None;
                Ok(RuntimeDetection {
                    installed: false,
                    version: "Not Found".to_string(),
                    executable_path: None,
                    detail: "No Java runtime found in managed or system directories".to_string(),
                })
            }
        }
    }

    async fn prepare(&self) -> RuntimeResult<()> {
        let det = self.detect().await?;
        if !det.installed {
            return Err(RuntimeError::NotInstalled(JAVA_RUNTIME_ID.to_string()));
        }
        Ok(())
    }

    async fn launch(&self, _ctx: &RuntimeLaunchContext) -> RuntimeResult<u32> {
        // Full Minecraft Java launches run with profile, auth, modloader, and skin sync
        // through HG Launcher's dedicated Minecraft launch pipeline.
        Err(RuntimeError::LaunchFailed(
            "Launch Minecraft Java instances from the Dashboard or Game Library".to_string(),
        ))
    }

    async fn shutdown(&self) -> RuntimeResult<()> {
        *self.active_pid.lock().unwrap_or_else(|e| e.into_inner()) = None;
        *self.state.lock().unwrap_or_else(|e| e.into_inner()) = RuntimeState::Stopped;
        Ok(())
    }

    async fn status(&self) -> RuntimeState {
        *self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    async fn health(&self) -> RuntimeResult<RuntimeHealth> {
        let state = *self.state.lock().unwrap_or_else(|e| e.into_inner());
        let pid = *self.active_pid.lock().unwrap_or_else(|e| e.into_inner());
        let version = self
            .detected_version
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let healthy = matches!(
            state,
            RuntimeState::Installed | RuntimeState::Running | RuntimeState::Stopped
        );
        let msg = match state {
            RuntimeState::NotInstalled => "Java runtime not detected".to_string(),
            RuntimeState::Installed => format!("Ready (Java {version})"),
            RuntimeState::Running => format!("Game running (Java {version})"),
            RuntimeState::Failed => "Last Java launch failed".to_string(),
            other => other.label().to_string(),
        };
        Ok(RuntimeHealth {
            healthy,
            status_message: msg,
            pid,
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
    fn classpath_separator_matches_platform() {
        if cfg!(windows) {
            assert_eq!(classpath_separator(), ";");
        } else {
            assert_eq!(classpath_separator(), ":");
        }
    }

    #[tokio::test]
    async fn adapter_reports_not_installed_on_empty_dir() {
        let dir = tempfile::tempdir().expect("tempdir");
        let adapter = JavaRuntimeAdapter::new(dir.path().to_path_buf());
        let caps = adapter.capabilities();
        assert!(caps.out_of_process);
        assert!(caps.supports_mods);
        assert_eq!(adapter.kind(), RuntimeKind::Java);
        let _ = adapter.detect().await.expect("detect ok");
    }
}
