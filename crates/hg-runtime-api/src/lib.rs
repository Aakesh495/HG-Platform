use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const RUNTIME_API_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeKind {
    Java,
    Native,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RuntimeState {
    NotInstalled,
    Installed,
    Preparing,
    Starting,
    Running,
    Stopping,
    Stopped,
    Failed,
}

impl RuntimeState {
    pub fn label(&self) -> &'static str {
        match self {
            Self::NotInstalled => "Not Installed",
            Self::Installed => "Installed",
            Self::Preparing => "Preparing",
            Self::Starting => "Starting",
            Self::Running => "Running",
            Self::Stopping => "Stopping",
            Self::Stopped => "Stopped",
            Self::Failed => "Failed",
        }
    }

    /// Validates legal lifecycle state transitions to prevent invalid runtime states.
    pub fn can_transition_to(&self, next: Self) -> bool {
        if *self == next {
            return true;
        }
        use RuntimeState::*;
        matches!(
            (*self, next),
            (NotInstalled, Preparing | Installed | Failed)
                | (Installed, Preparing | Starting | NotInstalled | Failed)
                | (Preparing, Installed | Starting | Stopped | Failed)
                | (Starting, Running | Stopping | Stopped | Failed)
                | (Running, Stopping | Stopped | Failed)
                | (Stopping, Stopped | Failed)
                | (
                    Stopped,
                    Installed | Preparing | Starting | NotInstalled | Failed
                )
                | (
                    Failed,
                    Installed | Preparing | Starting | Stopped | NotInstalled
                )
        )
    }

    pub fn transition_to(&mut self, next: Self) -> RuntimeResult<()> {
        if !self.can_transition_to(next) {
            return Err(RuntimeError::InvalidTransition {
                from: *self,
                to: next,
            });
        }
        *self = next;
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeCapabilities {
    pub supports_ipc: bool,
    pub supports_mods: bool,
    pub supports_hot_health: bool,
    pub supports_graceful_stop: bool,
    pub out_of_process: bool,
}

impl Default for RuntimeCapabilities {
    fn default() -> Self {
        Self {
            supports_ipc: false,
            supports_mods: false,
            supports_hot_health: false,
            supports_graceful_stop: false,
            out_of_process: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeHealth {
    pub healthy: bool,
    pub status_message: String,
    pub pid: Option<u32>,
    pub uptime_ms: Option<u64>,
    pub last_heartbeat_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeLaunchContext {
    pub data_dir: String,
    pub profile_id: Option<String>,
    pub session_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeDetection {
    pub installed: bool,
    pub version: String,
    pub executable_path: Option<String>,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeSnapshot {
    pub runtime_id: String,
    pub runtime_name: String,
    pub runtime_version: String,
    pub kind: RuntimeKind,
    pub state: RuntimeState,
    pub capabilities: RuntimeCapabilities,
    pub health: RuntimeHealth,
    pub last_error: Option<String>,
    pub executable_path: Option<String>,
}

#[derive(Debug, Error)]
pub enum RuntimeError {
    #[error("Runtime '{0}' is not registered")]
    NotFound(String),
    #[error("Runtime '{0}' is not installed")]
    NotInstalled(String),
    #[error("Invalid runtime state transition: {from:?} -> {to:?}")]
    InvalidTransition {
        from: RuntimeState,
        to: RuntimeState,
    },
    #[error("Runtime launch failed: {0}")]
    LaunchFailed(String),
    #[error("Runtime shutdown failed: {0}")]
    ShutdownFailed(String),
    #[error("Runtime IPC error: {0}")]
    Ipc(String),
    #[error("Runtime health check failed: {0}")]
    HealthFailed(String),
    #[error("Runtime preparation failed: {0}")]
    PrepareFailed(String),
    #[error("Runtime I/O error: {0}")]
    Io(#[from] std::io::Error),
}

pub type RuntimeResult<T> = Result<T, RuntimeError>;

#[async_trait]
pub trait GameRuntime: Send + Sync {
    fn runtime_id(&self) -> &str;
    fn runtime_name(&self) -> &str;
    fn runtime_version(&self) -> String;
    fn kind(&self) -> RuntimeKind;
    fn capabilities(&self) -> RuntimeCapabilities;

    async fn detect(&self) -> RuntimeResult<RuntimeDetection>;
    async fn prepare(&self) -> RuntimeResult<()>;
    async fn launch(&self, ctx: &RuntimeLaunchContext) -> RuntimeResult<u32>;
    async fn shutdown(&self) -> RuntimeResult<()>;
    async fn status(&self) -> RuntimeState;
    async fn health(&self) -> RuntimeResult<RuntimeHealth>;
    async fn drain_logs(&self) -> Vec<String> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_runtime_state_transitions() {
        let mut st = RuntimeState::NotInstalled;
        assert!(st.transition_to(RuntimeState::Running).is_err());
        assert!(st.transition_to(RuntimeState::Preparing).is_ok());
        assert!(st.transition_to(RuntimeState::Installed).is_ok());
        assert!(st.transition_to(RuntimeState::Starting).is_ok());
        assert!(st.transition_to(RuntimeState::Running).is_ok());
        assert!(st.transition_to(RuntimeState::Stopping).is_ok());
        assert!(st.transition_to(RuntimeState::Stopped).is_ok());
    }

    #[test]
    fn rejects_invalid_transition_from_installed_to_stopping() {
        let mut st = RuntimeState::Installed;
        let err = st.transition_to(RuntimeState::Stopping).unwrap_err();
        assert!(matches!(err, RuntimeError::InvalidTransition { .. }));
    }
}
