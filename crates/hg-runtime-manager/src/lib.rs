pub mod recovery;

pub use recovery::{ExitClassification, RestartDecision, RestartPolicy, RestartTracker};

use hg_logging::MemoryLogStore;
use hg_runtime_api::{
    GameRuntime, RuntimeError, RuntimeHealth, RuntimeLaunchContext, RuntimeResult, RuntimeSnapshot,
    RuntimeState,
};
use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use uuid::Uuid;

struct ManagedEntry {
    runtime: Arc<dyn GameRuntime>,
    state: RuntimeState,
    last_error: Option<String>,
    executable_path: Option<String>,
    detected_version: String,
    logs: MemoryLogStore,
    recovery: RestartTracker,
}

#[derive(Clone)]
struct EntryMeta {
    runtime: Arc<dyn GameRuntime>,
    state: RuntimeState,
    last_error: Option<String>,
    executable_path: Option<String>,
    detected_version: String,
}

/// Central supervisor coordinating multiple independent HG Platform runtimes.
/// Uses a synchronous `std::sync::RwLock` strictly for short in-memory metadata snapshots;
/// lock guards are **never** held across `.await` boundaries or IPC I/O.
#[derive(Clone)]
pub struct RuntimeManager {
    entries: Arc<RwLock<HashMap<String, ManagedEntry>>>,
    log_capacity: usize,
}

impl Default for RuntimeManager {
    fn default() -> Self {
        Self::new(500)
    }
}

impl RuntimeManager {
    pub fn new(log_capacity: usize) -> Self {
        Self {
            entries: Arc::new(RwLock::new(HashMap::new())),
            log_capacity: log_capacity.max(32),
        }
    }

    pub async fn register(&self, runtime: Arc<dyn GameRuntime>) {
        let id = runtime.runtime_id().to_string();
        let name = runtime.runtime_name().to_string();
        let ver = runtime.runtime_version();
        let logs = MemoryLogStore::with_capacity(self.log_capacity);
        logs.push(
            "INFO",
            &format!("Registered runtime '{name}' ({id}) v{ver}"),
        );
        let mut guard = self.entries.write().unwrap_or_else(|e| e.into_inner());
        guard.insert(
            id,
            ManagedEntry {
                runtime,
                state: RuntimeState::NotInstalled,
                last_error: None,
                executable_path: None,
                detected_version: ver,
                logs,
                recovery: RestartTracker::new(RestartPolicy::default()),
            },
        );
    }

    pub async fn list_ids(&self) -> Vec<String> {
        let guard = self.entries.read().unwrap_or_else(|e| e.into_inner());
        let mut ids: Vec<String> = guard.keys().cloned().collect();
        ids.sort();
        ids
    }

    /// Runs detection across all registered runtimes independently without holding locks during I/O.
    pub async fn discover_all(&self) -> Vec<RuntimeSnapshot> {
        let ids = self.list_ids().await;
        for id in &ids {
            let _ = self.detect_one(id).await;
        }
        self.snapshots().await
    }

    pub async fn detect_one(&self, runtime_id: &str) -> RuntimeResult<RuntimeSnapshot> {
        let runtime = self.get_runtime(runtime_id)?;
        let det = runtime.detect().await;
        let current_inner = runtime.status().await;

        let meta = {
            let mut guard = self.entries.write().unwrap_or_else(|e| e.into_inner());
            let entry = guard
                .get_mut(runtime_id)
                .ok_or_else(|| RuntimeError::NotFound(runtime_id.to_string()))?;

            match det {
                Ok(info) => {
                    entry.detected_version = info.version.clone();
                    entry.executable_path = info.executable_path.clone();
                    if matches!(
                        current_inner,
                        RuntimeState::Running | RuntimeState::Starting
                    ) {
                        entry.state = current_inner;
                    } else {
                        entry.state = if info.installed {
                            RuntimeState::Installed
                        } else {
                            RuntimeState::NotInstalled
                        };
                    }
                    entry.logs.push(
                        "INFO",
                        &format!("Detect: {} ({})", info.detail, info.version),
                    );
                    entry.last_error = None;
                }
                Err(e) => {
                    entry.state = RuntimeState::Failed;
                    entry.last_error = Some(e.to_string());
                    entry.logs.push("ERROR", &format!("Detection failed: {e}"));
                }
            }
            EntryMeta {
                runtime: entry.runtime.clone(),
                state: entry.state,
                last_error: entry.last_error.clone(),
                executable_path: entry.executable_path.clone(),
                detected_version: entry.detected_version.clone(),
            }
        };

        Ok(Self::build_snapshot(meta).await)
    }

    pub async fn launch(
        &self,
        runtime_id: &str,
        data_dir: &str,
        profile_id: Option<String>,
    ) -> RuntimeResult<u32> {
        let runtime = {
            let mut guard = self.entries.write().unwrap_or_else(|e| e.into_inner());
            let entry = guard
                .get_mut(runtime_id)
                .ok_or_else(|| RuntimeError::NotFound(runtime_id.to_string()))?;
            if entry.state == RuntimeState::Running {
                return Err(RuntimeError::LaunchFailed(format!(
                    "Runtime '{runtime_id}' is already running"
                )));
            }
            entry.state.transition_to(RuntimeState::Starting)?;
            entry.last_error = None;
            entry.logs.push("INFO", "Launching runtime process...");
            entry.runtime.clone()
        };

        let ctx = RuntimeLaunchContext {
            data_dir: data_dir.to_string(),
            profile_id,
            session_id: Uuid::new_v4().simple().to_string(),
        };

        let launch_res = runtime.launch(&ctx).await;
        let drained = runtime.drain_logs().await;
        let mut guard = self.entries.write().unwrap_or_else(|e| e.into_inner());
        match launch_res {
            Ok(pid) => {
                if let Some(entry) = guard.get_mut(runtime_id) {
                    let _ = entry.state.transition_to(RuntimeState::Running);
                    for line in drained {
                        entry.logs.push("INFO", &line);
                    }
                    entry
                        .logs
                        .push("INFO", &format!("Runtime started (PID {pid})"));
                    entry.recovery.mark_started(std::time::Instant::now());
                }
                Ok(pid)
            }
            Err(e) => {
                if let Some(entry) = guard.get_mut(runtime_id) {
                    entry.state = RuntimeState::Failed;
                    entry.last_error = Some(e.to_string());
                    for line in drained {
                        entry.logs.push("INFO", &line);
                    }
                    entry.logs.push("ERROR", &format!("Launch failed: {e}"));
                }
                Err(e)
            }
        }
    }

    pub async fn stop(&self, runtime_id: &str) -> RuntimeResult<()> {
        let runtime = {
            let mut guard = self.entries.write().unwrap_or_else(|e| e.into_inner());
            let entry = guard
                .get_mut(runtime_id)
                .ok_or_else(|| RuntimeError::NotFound(runtime_id.to_string()))?;
            let _ = entry.state.transition_to(RuntimeState::Stopping);
            entry.recovery.mark_user_shutdown();
            entry.logs.push("INFO", "Stopping runtime...");
            entry.runtime.clone()
        };

        let stop_res = runtime.shutdown().await;
        let drained = runtime.drain_logs().await;
        let mut guard = self.entries.write().unwrap_or_else(|e| e.into_inner());
        match stop_res {
            Ok(()) => {
                if let Some(entry) = guard.get_mut(runtime_id) {
                    let _ = entry.state.transition_to(RuntimeState::Stopped);
                    for line in drained {
                        entry.logs.push("INFO", &line);
                    }
                    entry.logs.push("INFO", "Runtime stopped cleanly.");
                }
                Ok(())
            }
            Err(e) => {
                if let Some(entry) = guard.get_mut(runtime_id) {
                    entry.state = RuntimeState::Failed;
                    entry.last_error = Some(e.to_string());
                    for line in drained {
                        entry.logs.push("INFO", &line);
                    }
                    entry.logs.push("ERROR", &format!("Shutdown failed: {e}"));
                }
                Err(e)
            }
        }
    }

    pub async fn health(&self, runtime_id: &str) -> RuntimeResult<RuntimeHealth> {
        let runtime = self.get_runtime(runtime_id)?;
        let health = runtime.health().await;
        let drained = runtime.drain_logs().await;
        let st = runtime.status().await;

        let mut guard = self.entries.write().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = guard.get_mut(runtime_id) {
            for line in drained {
                entry.logs.push("INFO", &line);
            }
            if st == RuntimeState::Failed && entry.state != RuntimeState::Failed {
                entry.state = RuntimeState::Failed;
                if let Ok(ref h) = health {
                    entry.last_error = Some(h.status_message.clone());
                }
                entry.logs.push("ERROR", "Runtime entered Failed state.");
            } else if st == RuntimeState::Stopped && entry.state == RuntimeState::Running {
                entry.state = RuntimeState::Stopped;
            }
        }
        health
    }

    pub async fn snapshots(&self) -> Vec<RuntimeSnapshot> {
        let metas: Vec<EntryMeta> = {
            let guard = self.entries.read().unwrap_or_else(|e| e.into_inner());
            guard
                .values()
                .map(|entry| EntryMeta {
                    runtime: entry.runtime.clone(),
                    state: entry.state,
                    last_error: entry.last_error.clone(),
                    executable_path: entry.executable_path.clone(),
                    detected_version: entry.detected_version.clone(),
                })
                .collect()
        };

        let mut out = Vec::with_capacity(metas.len());
        for meta in metas {
            out.push(Self::build_snapshot(meta).await);
        }
        out.sort_by(|a, b| a.runtime_id.cmp(&b.runtime_id));
        out
    }

    pub async fn logs_for(&self, runtime_id: &str) -> Vec<hg_logging::LogEntry> {
        let guard = self.entries.read().unwrap_or_else(|e| e.into_inner());
        guard
            .get(runtime_id)
            .map(|e| e.logs.list())
            .unwrap_or_default()
    }

    /// Evaluates the bounded restart policy when a managed runtime exits unexpectedly.
    pub async fn classify_exit(
        &self,
        runtime_id: &str,
        classification: ExitClassification,
    ) -> RuntimeResult<RestartDecision> {
        let mut guard = self.entries.write().unwrap_or_else(|e| e.into_inner());
        let entry = guard
            .get_mut(runtime_id)
            .ok_or_else(|| RuntimeError::NotFound(runtime_id.to_string()))?;
        let decision = entry
            .recovery
            .on_exit(classification, std::time::Instant::now());
        match decision {
            RestartDecision::RestartAfter { attempt, delay } => {
                entry.logs.push(
                    "WARN",
                    &format!(
                        "Runtime exit ({classification:?}) eligible for restart attempt #{attempt} after {delay:?}"
                    ),
                );
            }
            RestartDecision::DoNotRestart { reason } => {
                entry.logs.push(
                    "INFO",
                    &format!("Runtime exit ({classification:?}) will not auto-restart: {reason}"),
                );
            }
        }
        Ok(decision)
    }

    fn get_runtime(&self, runtime_id: &str) -> RuntimeResult<Arc<dyn GameRuntime>> {
        let guard = self.entries.read().unwrap_or_else(|e| e.into_inner());
        guard
            .get(runtime_id)
            .map(|e| e.runtime.clone())
            .ok_or_else(|| RuntimeError::NotFound(runtime_id.to_string()))
    }

    async fn build_snapshot(meta: EntryMeta) -> RuntimeSnapshot {
        let health = meta
            .runtime
            .health()
            .await
            .unwrap_or_else(|e| RuntimeHealth {
                healthy: false,
                status_message: e.to_string(),
                pid: None,
                uptime_ms: None,
                last_heartbeat_ms: None,
            });
        let live_state = meta.runtime.status().await;
        let state = if matches!(live_state, RuntimeState::Failed | RuntimeState::Running) {
            live_state
        } else {
            meta.state
        };
        RuntimeSnapshot {
            runtime_id: meta.runtime.runtime_id().to_string(),
            runtime_name: meta.runtime.runtime_name().to_string(),
            runtime_version: meta.detected_version,
            kind: meta.runtime.kind(),
            state,
            capabilities: meta.runtime.capabilities(),
            health,
            last_error: meta.last_error,
            executable_path: meta.executable_path,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use hg_runtime_api::{RuntimeCapabilities, RuntimeDetection, RuntimeKind};
    use tokio::sync::Mutex;

    struct FakeRuntime {
        id: &'static str,
        fail_launch: bool,
        state: Mutex<RuntimeState>,
    }

    #[async_trait]
    impl GameRuntime for FakeRuntime {
        fn runtime_id(&self) -> &str {
            self.id
        }
        fn runtime_name(&self) -> &str {
            self.id
        }
        fn runtime_version(&self) -> String {
            "1.0.0".into()
        }
        fn kind(&self) -> RuntimeKind {
            RuntimeKind::Native
        }
        fn capabilities(&self) -> RuntimeCapabilities {
            RuntimeCapabilities::default()
        }
        async fn detect(&self) -> RuntimeResult<RuntimeDetection> {
            Ok(RuntimeDetection {
                installed: true,
                version: "1.0.0".into(),
                executable_path: Some("fake.exe".into()),
                detail: "ok".into(),
            })
        }
        async fn prepare(&self) -> RuntimeResult<()> {
            Ok(())
        }
        async fn launch(&self, _ctx: &RuntimeLaunchContext) -> RuntimeResult<u32> {
            if self.fail_launch {
                *self.state.lock().await = RuntimeState::Failed;
                return Err(RuntimeError::LaunchFailed("simulated crash".into()));
            }
            *self.state.lock().await = RuntimeState::Running;
            Ok(4242)
        }
        async fn shutdown(&self) -> RuntimeResult<()> {
            *self.state.lock().await = RuntimeState::Stopped;
            Ok(())
        }
        async fn status(&self) -> RuntimeState {
            *self.state.lock().await
        }
        async fn health(&self) -> RuntimeResult<RuntimeHealth> {
            let s = *self.state.lock().await;
            Ok(RuntimeHealth {
                healthy: s != RuntimeState::Failed,
                status_message: s.label().into(),
                pid: (s == RuntimeState::Running).then_some(4242),
                uptime_ms: None,
                last_heartbeat_ms: None,
            })
        }
    }

    #[tokio::test]
    async fn manages_multiple_runtimes_and_isolates_failures() {
        let mgr = RuntimeManager::new(100);
        mgr.register(Arc::new(FakeRuntime {
            id: "good",
            fail_launch: false,
            state: Mutex::new(RuntimeState::Installed),
        }))
        .await;
        mgr.register(Arc::new(FakeRuntime {
            id: "bad",
            fail_launch: true,
            state: Mutex::new(RuntimeState::Installed),
        }))
        .await;

        let snaps = mgr.discover_all().await;
        assert_eq!(snaps.len(), 2);

        let pid = mgr.launch("good", "data", None).await.expect("good launch");
        assert_eq!(pid, 4242);

        let err = mgr.launch("bad", "data", None).await;
        assert!(err.is_err());

        let h_good = mgr.health("good").await.expect("good health");
        assert!(h_good.healthy);
        assert_eq!(h_good.pid, Some(4242));

        mgr.stop("good").await.expect("good stop");
        let after = mgr.snapshots().await;
        assert_eq!(
            after.iter().find(|s| s.runtime_id == "good").unwrap().state,
            RuntimeState::Stopped
        );
        assert_eq!(
            after.iter().find(|s| s.runtime_id == "bad").unwrap().state,
            RuntimeState::Failed
        );
    }
}
