use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};
use subtle::ConstantTimeEq;
use thiserror::Error;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use uuid::Uuid;

pub const PROTOCOL_VERSION: u32 = 1;
pub const MAX_FRAME_BYTES: usize = 1024 * 1024; // 1 MiB strict cap
pub const MAX_REQUEST_ID_LEN: usize = 64;
pub const MAX_CLIENT_NAME_LEN: usize = 128;
pub const MAX_CLIENT_VERSION_LEN: usize = 64;
pub const MAX_PROFILE_ID_LEN: usize = 128;
pub const MAX_SESSION_TOKEN_LEN: usize = 128;
pub const MAX_ERROR_CODE_LEN: usize = 64;
pub const MAX_ERROR_MSG_LEN: usize = 1024;
pub const SESSION_TOKEN_ENV_VAR: &str = "HG_NATIVE_SESSION_TOKEN";
pub const DEFAULT_IPC_TIMEOUT: Duration = Duration::from_secs(5);
pub const DEFAULT_SERVER_READ_TIMEOUT: Duration = Duration::from_secs(10);
pub const DEFAULT_HEARTBEAT_TIMEOUT: Duration = Duration::from_secs(15);
pub const DEFAULT_SESSION_TTL: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug, Error)]
pub enum IpcError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Frame exceeds maximum allowed size ({0} > {MAX_FRAME_BYTES} bytes)")]
    FrameTooLarge(usize),
    #[error("Invalid message: {0}")]
    InvalidMessage(String),
    #[error("Protocol version mismatch (expected {expected}, got {actual})")]
    VersionMismatch { expected: u32, actual: u32 },
    #[error("Request timed out after {0:?}")]
    Timeout(Duration),
    #[error("Unexpected end of stream")]
    Disconnected,
    #[error("Remote error [{code}]: {message}")]
    Remote { code: String, message: String },
    #[error("Invalid pipe name: {0}")]
    InvalidPipeName(String),
    #[error("Authentication failed [{code}]: {message}")]
    Unauthorized {
        code: &'static str,
        message: &'static str,
    },
    #[error("Security descriptor error: {0}")]
    SecurityDescriptor(String),
    #[error("Confined path rejected: {0}")]
    PathViolation(String),
}

pub type IpcResult<T> = Result<T, IpcError>;

/// Generates a 256-bit cryptographically secure random session token (64 hex characters)
/// backed by the operating system CSPRNG (`OsRng`).
pub fn generate_session_token() -> String {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    let mut out = String::with_capacity(64);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Constant-time string comparison using `subtle::ConstantTimeEq`.
/// Checks length equality in constant-time-safe fashion via byte-slice `ct_eq`.
pub fn constant_time_eq(a: &str, b: &str) -> bool {
    a.as_bytes().ct_eq(b.as_bytes()).into()
}

/// Validates session token syntax (printable ASCII, no whitespace, 32..=128 chars).
pub fn is_valid_token_format(token: &str) -> bool {
    let len = token.len();
    (32..=MAX_SESSION_TOKEN_LEN).contains(&len)
        && token
            .bytes()
            .all(|b| b.is_ascii_graphic() && !b.is_ascii_whitespace())
}

/// Strips ASCII control characters (including `\r`, `\n`) so untrusted peer strings
/// cannot inject forged lines into structured logs.
pub fn sanitize_log_field(input: &str, max_len: usize) -> String {
    input
        .chars()
        .filter(|c| !c.is_control())
        .take(max_len)
        .collect()
}

/// Tracks the authenticated IPC session token, TTL expiration, and revocation state.
pub struct SessionValidator {
    expected_token: Option<String>,
    established_at: Option<Instant>,
    ttl: Duration,
    revoked: bool,
}

impl SessionValidator {
    pub fn new(ttl: Duration) -> Self {
        Self {
            expected_token: None,
            established_at: None,
            ttl,
            revoked: false,
        }
    }

    pub fn is_established(&self) -> bool {
        self.expected_token.is_some()
    }

    pub fn establish(&mut self, token: &str) -> IpcResult<()> {
        if !is_valid_token_format(token) {
            return Err(IpcError::Unauthorized {
                code: "MALFORMED_TOKEN",
                message: "Session token format is invalid",
            });
        }
        self.expected_token = Some(token.to_string());
        self.established_at = Some(Instant::now());
        self.revoked = false;
        Ok(())
    }

    pub fn verify(&self, provided: Option<&str>) -> IpcResult<()> {
        if self.revoked {
            return Err(IpcError::Unauthorized {
                code: "SESSION_REVOKED",
                message: "Session has been invalidated",
            });
        }
        let (Some(expected), Some(started)) = (&self.expected_token, self.established_at) else {
            return Err(IpcError::Unauthorized {
                code: "NOT_AUTHENTICATED",
                message: "Session has not been established",
            });
        };
        if started.elapsed() > self.ttl {
            return Err(IpcError::Unauthorized {
                code: "SESSION_EXPIRED",
                message: "Session token has expired",
            });
        }
        let Some(candidate) = provided else {
            return Err(IpcError::Unauthorized {
                code: "MISSING_TOKEN",
                message: "Missing required session token",
            });
        };
        if !is_valid_token_format(candidate) {
            return Err(IpcError::Unauthorized {
                code: "MALFORMED_TOKEN",
                message: "Malformed session token",
            });
        }
        if !constant_time_eq(expected, candidate) {
            return Err(IpcError::Unauthorized {
                code: "INVALID_TOKEN",
                message: "Invalid session token",
            });
        }
        Ok(())
    }

    pub fn invalidate(&mut self) {
        self.expected_token = None;
        self.established_at = None;
        self.revoked = true;
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum IpcCommand {
    Hello {
        client_name: String,
        client_version: String,
    },
    Initialize {
        data_dir: String,
        profile_id: Option<String>,
        session_token: Option<String>,
    },
    GetRuntimeInfo,
    GetStatus,
    Heartbeat {
        seq: u64,
    },
    Start {
        profile_id: Option<String>,
    },
    Stop,
    Shutdown,
    Error {
        code: String,
        message: String,
    },
    /// Creates and initializes a playable native game session inside the Host Orchestrator.
    CreateGameSession {
        scene_id: String,
    },
    /// Submits a validated fixed-point movement/jump input command (`*_milli` scaled by 1000).
    SubmitInput {
        player_id: u64,
        sequence: u64,
        move_x_milli: i32,
        move_z_milli: i32,
        jump: bool,
        sprint: bool,
        yaw_milli_rad: i32,
        pitch_milli_rad: i32,
    },
    /// Requests an interaction with the nearest valid interactable entity in range.
    TriggerInteract {
        player_id: u64,
    },
    /// Advances the active session by `steps` fixed simulation ticks (bounded 1..=60).
    StepSession {
        steps: u32,
    },
    /// Atomically saves the active game session to a validated slot name.
    SaveSession {
        slot: String,
    },
    /// Loads and verifies a saved game session slot into the active session.
    LoadSession {
        slot: String,
    },
    /// Returns the live authoritative session snapshot (entities, player pos, beacon, inventory, frame stats).
    GetSessionSnapshot,
    /// Stops and cleans up the active game session without terminating the runtime process.
    StopGameSession,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IpcRequest {
    pub protocol_version: u32,
    pub request_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_token: Option<String>,
    pub command: IpcCommand,
}

impl IpcRequest {
    pub fn new(command: IpcCommand) -> Self {
        Self {
            protocol_version: PROTOCOL_VERSION,
            request_id: Uuid::new_v4().to_string(),
            session_token: None,
            command,
        }
    }

    pub fn with_token(command: IpcCommand, token: impl Into<String>) -> Self {
        Self {
            protocol_version: PROTOCOL_VERSION,
            request_id: Uuid::new_v4().to_string(),
            session_token: Some(token.into()),
            command,
        }
    }

    /// Returns the effective token carried by either the top-level envelope or `Initialize`.
    pub fn effective_token(&self) -> Option<&str> {
        if let Some(t) = self.session_token.as_deref() {
            return Some(t);
        }
        if let IpcCommand::Initialize {
            session_token: Some(t),
            ..
        } = &self.command
        {
            return Some(t.as_str());
        }
        None
    }

    pub fn validate(&self) -> IpcResult<()> {
        if self.protocol_version != PROTOCOL_VERSION {
            return Err(IpcError::VersionMismatch {
                expected: PROTOCOL_VERSION,
                actual: self.protocol_version,
            });
        }
        let id = self.request_id.trim();
        if id.is_empty() || id.len() > MAX_REQUEST_ID_LEN || id != self.request_id {
            return Err(IpcError::InvalidMessage(
                "request_id must be 1..=64 trimmed non-empty characters".to_string(),
            ));
        }
        if let Some(tok) = &self.session_token {
            if !is_valid_token_format(tok) {
                return Err(IpcError::InvalidMessage(
                    "session_token format is invalid".to_string(),
                ));
            }
        }
        match &self.command {
            IpcCommand::Hello {
                client_name,
                client_version,
            } => {
                if client_name.trim().is_empty() || client_name.len() > MAX_CLIENT_NAME_LEN {
                    return Err(IpcError::InvalidMessage(
                        "client_name must be 1..=128 characters".to_string(),
                    ));
                }
                if client_version.trim().is_empty() || client_version.len() > MAX_CLIENT_VERSION_LEN
                {
                    return Err(IpcError::InvalidMessage(
                        "client_version must be 1..=64 characters".to_string(),
                    ));
                }
            }
            IpcCommand::Initialize {
                data_dir,
                profile_id,
                session_token,
            } => {
                validate_confined_dir(data_dir, None)
                    .map_err(|e| IpcError::InvalidMessage(e.to_string()))?;
                if let Some(pid) = profile_id {
                    if pid.len() > MAX_PROFILE_ID_LEN {
                        return Err(IpcError::InvalidMessage(
                            "profile_id exceeds maximum length".to_string(),
                        ));
                    }
                }
                if let Some(tok) = session_token {
                    if !is_valid_token_format(tok) {
                        return Err(IpcError::InvalidMessage(
                            "session_token format is invalid".to_string(),
                        ));
                    }
                }
            }
            IpcCommand::Start {
                profile_id: Some(pid),
            } if pid.len() > MAX_PROFILE_ID_LEN => {
                return Err(IpcError::InvalidMessage(
                    "profile_id exceeds maximum length".to_string(),
                ));
            }
            IpcCommand::Error { code, message }
                if code.len() > MAX_ERROR_CODE_LEN || message.len() > MAX_ERROR_MSG_LEN =>
            {
                return Err(IpcError::InvalidMessage(
                    "error code/message exceeds maximum length".to_string(),
                ));
            }
            IpcCommand::CreateGameSession { scene_id }
                if scene_id.is_empty()
                    || scene_id.len() > 64
                    || !scene_id.bytes().all(|b| {
                        b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-'
                    }) =>
            {
                return Err(IpcError::InvalidMessage(
                    "scene_id must be 1..=64 lowercase [a-z0-9_-] characters".to_string(),
                ));
            }
            IpcCommand::SubmitInput {
                move_x_milli,
                move_z_milli,
                ..
            } if !(-1000..=1000).contains(move_x_milli)
                || !(-1000..=1000).contains(move_z_milli) =>
            {
                return Err(IpcError::InvalidMessage(
                    "movement milli axes must be within -1000..=1000".to_string(),
                ));
            }
            IpcCommand::SubmitInput {
                pitch_milli_rad, ..
            } if !(-1571..=1571).contains(pitch_milli_rad) => {
                return Err(IpcError::InvalidMessage(
                    "pitch_milli_rad must be within -1571..=1571".to_string(),
                ));
            }
            IpcCommand::StepSession { steps } if !(1..=60).contains(steps) => {
                return Err(IpcError::InvalidMessage(
                    "steps must be within 1..=60".to_string(),
                ));
            }
            IpcCommand::SaveSession { slot } | IpcCommand::LoadSession { slot }
                if slot.is_empty()
                    || slot.len() > 64
                    || !slot
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') =>
            {
                return Err(IpcError::InvalidMessage(
                    "slot must be 1..=64 [a-zA-Z0-9_-] characters".to_string(),
                ));
            }
            _ => {}
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IpcResponse {
    pub protocol_version: u32,
    pub request_id: String,
    pub ok: bool,
    pub payload: Option<serde_json::Value>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
}

impl IpcResponse {
    pub fn ok(request_id: impl Into<String>, payload: serde_json::Value) -> Self {
        Self {
            protocol_version: PROTOCOL_VERSION,
            request_id: request_id.into(),
            ok: true,
            payload: Some(payload),
            error_code: None,
            error_message: None,
        }
    }

    pub fn err(
        request_id: impl Into<String>,
        code: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            protocol_version: PROTOCOL_VERSION,
            request_id: request_id.into(),
            ok: false,
            payload: None,
            error_code: Some(code.into()),
            error_message: Some(message.into()),
        }
    }

    pub fn validate(&self, expected_request_id: Option<&str>) -> IpcResult<()> {
        if self.protocol_version != PROTOCOL_VERSION {
            return Err(IpcError::VersionMismatch {
                expected: PROTOCOL_VERSION,
                actual: self.protocol_version,
            });
        }
        if let Some(exp) = expected_request_id {
            if self.request_id != exp {
                return Err(IpcError::InvalidMessage(format!(
                    "Mismatched request_id (expected {exp}, got {})",
                    self.request_id
                )));
            }
        }
        Ok(())
    }
}

/// Validates and constructs a safe local Windows Named Pipe path.
/// Only ASCII alphanumeric characters, `-`, and `_` are permitted in `session_id`.
pub fn build_pipe_name(session_id: &str) -> IpcResult<String> {
    let clean = session_id.trim();
    if clean.is_empty()
        || clean.len() > 64
        || !clean
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(IpcError::InvalidPipeName(session_id.to_string()));
    }
    Ok(format!(r"\\.\pipe\hg-native-{clean}"))
}

/// Rejects traversal, null bytes, UNC paths, alternate data streams, and (when `allowed_root`
/// is supplied) symlink/reparse-point or path escapes outside the canonicalized root.
pub fn validate_confined_dir(raw_dir: &str, allowed_root: Option<&Path>) -> IpcResult<PathBuf> {
    if raw_dir.trim().is_empty() {
        return Err(IpcError::PathViolation("data_dir is empty".into()));
    }
    if raw_dir.contains('\0') {
        return Err(IpcError::PathViolation(
            "data_dir contains null byte".into(),
        ));
    }
    // Reject UNC network paths and extended device prefixes.
    if raw_dir.starts_with(r"\\") || raw_dir.starts_with("//") {
        return Err(IpcError::PathViolation(
            "UNC or device paths are not permitted".into(),
        ));
    }
    // Reject alternate data streams (any colon other than a leading Windows drive specifier `X:`).
    for (idx, ch) in raw_dir.char_indices() {
        if ch == ':' {
            let is_drive = idx == 1 && raw_dir.as_bytes()[0].is_ascii_alphabetic();
            if !is_drive {
                return Err(IpcError::PathViolation(
                    "data_dir contains forbidden ':' sequence".into(),
                ));
            }
        }
    }

    let path = Path::new(raw_dir);
    for comp in path.components() {
        if matches!(comp, Component::ParentDir) {
            return Err(IpcError::PathViolation(
                "data_dir contains '..' traversal component".into(),
            ));
        }
    }

    let Some(root) = allowed_root else {
        return Ok(path.to_path_buf());
    };

    let canon_root = std::fs::canonicalize(root).map_err(|e| {
        IpcError::PathViolation(format!("Failed to canonicalize allowed root: {e}"))
    })?;

    // Check existing ancestors for symlink/reparse-point redirection outside `canon_root`.
    let mut probe = if path.is_absolute() {
        path.to_path_buf()
    } else {
        canon_root.join(path)
    };
    let mut tail = Vec::<std::ffi::OsString>::new();
    while !probe.exists() {
        if let Some(name) = probe.file_name() {
            tail.push(name.to_os_string());
        }
        if !probe.pop() {
            return Err(IpcError::PathViolation(
                "data_dir has no existing ancestor".into(),
            ));
        }
    }

    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if let Ok(meta) = std::fs::symlink_metadata(&probe) {
            if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                // Verify where the reparse point resolves; reject if it escapes root.
                let resolved = std::fs::canonicalize(&probe).map_err(|e| {
                    IpcError::PathViolation(format!("Failed to resolve reparse point: {e}"))
                })?;
                if !resolved.starts_with(&canon_root) {
                    return Err(IpcError::PathViolation(
                        "reparse point escapes allowed root".into(),
                    ));
                }
            }
        }
    }

    let mut canon_target = std::fs::canonicalize(&probe)
        .map_err(|e| IpcError::PathViolation(format!("Failed to canonicalize data_dir: {e}")))?;
    for seg in tail.into_iter().rev() {
        canon_target.push(seg);
    }

    if !canon_target.starts_with(&canon_root) {
        return Err(IpcError::PathViolation(
            "data_dir escapes allowed platform root".into(),
        ));
    }

    Ok(canon_target)
}

/// Writes a 4-byte little-endian length-prefixed JSON frame.
pub async fn write_frame<W, T>(writer: &mut W, msg: &T) -> IpcResult<()>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    let bytes = serde_json::to_vec(msg)?;
    if bytes.len() > MAX_FRAME_BYTES {
        return Err(IpcError::FrameTooLarge(bytes.len()));
    }
    let len = bytes.len() as u32;
    writer.write_all(&len.to_le_bytes()).await?;
    writer.write_all(&bytes).await?;
    writer.flush().await?;
    Ok(())
}

/// Writes a frame bounded by `timeout`.
pub async fn write_frame_timeout<W, T>(writer: &mut W, msg: &T, timeout: Duration) -> IpcResult<()>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    tokio::time::timeout(timeout, write_frame(writer, msg))
        .await
        .map_err(|_| IpcError::Timeout(timeout))?
}

/// Reads a 4-byte little-endian length-prefixed JSON frame with strict size limit.
pub async fn read_frame<R, T>(reader: &mut R) -> IpcResult<T>
where
    R: AsyncRead + Unpin,
    T: for<'de> Deserialize<'de>,
{
    let mut len_buf = [0u8; 4];
    match reader.read_exact(&mut len_buf).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
            return Err(IpcError::Disconnected);
        }
        Err(e) => return Err(IpcError::Io(e)),
    }
    let len = u32::from_le_bytes(len_buf) as usize;
    if len == 0 {
        return Err(IpcError::InvalidMessage("Empty frame received".to_string()));
    }
    if len > MAX_FRAME_BYTES {
        return Err(IpcError::FrameTooLarge(len));
    }
    let mut buf = vec![0u8; len];
    match reader.read_exact(&mut buf).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
            return Err(IpcError::Disconnected);
        }
        Err(e) => return Err(IpcError::Io(e)),
    }
    Ok(serde_json::from_slice(&buf)?)
}

/// Reads a frame bounded by `timeout`, protecting servers from stalled partial frames.
pub async fn read_frame_timeout<R, T>(reader: &mut R, timeout: Duration) -> IpcResult<T>
where
    R: AsyncRead + Unpin,
    T: for<'de> Deserialize<'de>,
{
    tokio::time::timeout(timeout, read_frame(reader))
        .await
        .map_err(|_| IpcError::Timeout(timeout))?
}

/// Sends a request and awaits a validated response within `timeout`.
pub async fn send_request<S>(
    stream: &mut S,
    req: &IpcRequest,
    timeout: Duration,
) -> IpcResult<IpcResponse>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    req.validate()?;
    tokio::time::timeout(timeout, async {
        write_frame(stream, req).await?;
        let resp: IpcResponse = read_frame(stream).await?;
        resp.validate(Some(&req.request_id))?;
        Ok(resp)
    })
    .await
    .map_err(|_| IpcError::Timeout(timeout))?
}

/// Windows Named Pipe transport with explicit protected user-SID DACL (`SECURITY_ATTRIBUTES`)
/// and `PIPE_REJECT_REMOTE_CLIENTS`.
#[cfg(windows)]
pub mod windows_pipe {
    use super::*;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::{null, null_mut};
    use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient, NamedPipeServer};
    use windows_sys::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
        SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::{
        GetTokenInformation, TokenUser, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY,
        TOKEN_USER,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX,
    };
    use windows_sys::Win32::System::Pipes::{
        CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    struct OwnedHandle(HANDLE);
    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
                // SAFETY: `self.0` is an exclusively owned valid Win32 handle.
                unsafe {
                    CloseHandle(self.0);
                }
            }
        }
    }

    struct LocalAllocGuard(*mut std::ffi::c_void);
    impl Drop for LocalAllocGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` was allocated by a Win32 API documented to require `LocalFree`.
                unsafe {
                    LocalFree(self.0);
                }
            }
        }
    }

    fn to_wide_null(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    /// Queries the current Windows process owner SID string (e.g. `S-1-5-21-...`).
    pub fn current_user_sid_string() -> IpcResult<String> {
        let mut raw_token: HANDLE = null_mut();
        // SAFETY: `GetCurrentProcess()` returns a pseudo-handle; `raw_token` is initialized on success.
        let ok = unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw_token) };
        if ok == 0 {
            return Err(IpcError::SecurityDescriptor(format!(
                "OpenProcessToken failed: {}",
                std::io::Error::last_os_error()
            )));
        }
        let token = OwnedHandle(raw_token);

        let mut needed: u32 = 0;
        // SAFETY: First call queries required buffer size; `needed` receives byte length.
        unsafe {
            GetTokenInformation(token.0, TokenUser, null_mut(), 0, &mut needed);
        }
        if needed == 0 {
            return Err(IpcError::SecurityDescriptor(format!(
                "GetTokenInformation sizing failed: {}",
                std::io::Error::last_os_error()
            )));
        }

        let mut buf = vec![0u64; (needed as usize).div_ceil(8)];
        // SAFETY: `buf` is 8-byte aligned and at least `needed` bytes long.
        let ok = unsafe {
            GetTokenInformation(
                token.0,
                TokenUser,
                buf.as_mut_ptr().cast(),
                needed,
                &mut needed,
            )
        };
        if ok == 0 {
            return Err(IpcError::SecurityDescriptor(format!(
                "GetTokenInformation failed: {}",
                std::io::Error::last_os_error()
            )));
        }

        // SAFETY: On success `buf` begins with a valid `TOKEN_USER` pointing into `buf`.
        let user_sid = unsafe { (*(buf.as_ptr().cast::<TOKEN_USER>())).User.Sid };
        let mut sid_str_ptr: *mut u16 = null_mut();
        // SAFETY: `user_sid` is valid for the lifetime of `buf`; `sid_str_ptr` is freed via `LocalAllocGuard`.
        let ok = unsafe { ConvertSidToStringSidW(user_sid, &mut sid_str_ptr) };
        if ok == 0 || sid_str_ptr.is_null() {
            return Err(IpcError::SecurityDescriptor(format!(
                "ConvertSidToStringSidW failed: {}",
                std::io::Error::last_os_error()
            )));
        }
        let _guard = LocalAllocGuard(sid_str_ptr.cast());

        let mut len = 0usize;
        // SAFETY: `ConvertSidToStringSidW` returns a NUL-terminated UTF-16 string.
        unsafe {
            while *sid_str_ptr.add(len) != 0 {
                len += 1;
            }
            let slice = std::slice::from_raw_parts(sid_str_ptr, len);
            Ok(String::from_utf16_lossy(slice))
        }
    }

    /// Builds a protected SDDL string granting full pipe access strictly to the given user SID
    /// and `LocalSystem` (`SY`), with no `Everyone`, `Authenticated Users`, or anonymous grants.
    pub fn build_protected_pipe_sddl(user_sid: &str) -> String {
        format!("D:P(A;;GA;;;{user_sid})(A;;GA;;;SY)")
    }

    /// Creates a local-only Named Pipe server restricted via a protected Windows DACL to the
    /// current user SID and `SYSTEM`, rejecting remote network clients.
    pub fn create_server(pipe_name: &str, first_instance: bool) -> IpcResult<NamedPipeServer> {
        let sid = current_user_sid_string()?;
        let sddl = build_protected_pipe_sddl(&sid);
        let sddl_w = to_wide_null(&sddl);
        let mut sd: PSECURITY_DESCRIPTOR = null_mut();

        // SAFETY: `sddl_w` is NUL-terminated UTF-16; `sd` is released via `LocalAllocGuard`
        // after `CreateNamedPipeW` copies the descriptor into kernel object state.
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl_w.as_ptr(),
                SDDL_REVISION_1,
                &mut sd,
                null_mut(),
            )
        };
        if ok == 0 || sd.is_null() {
            return Err(IpcError::SecurityDescriptor(format!(
                "ConvertStringSecurityDescriptorToSecurityDescriptorW failed: {}",
                std::io::Error::last_os_error()
            )));
        }
        let _sd_guard = LocalAllocGuard(sd);

        let sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd,
            bInheritHandle: 0,
        };

        let pipe_w = to_wide_null(pipe_name);
        let mut open_mode = PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED;
        if first_instance {
            open_mode |= FILE_FLAG_FIRST_PIPE_INSTANCE;
        }
        let pipe_mode =
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS;

        // SAFETY: `pipe_w` is NUL-terminated UTF-16 and `sa` points to live memory for the call.
        let handle = unsafe {
            CreateNamedPipeW(
                pipe_w.as_ptr(),
                open_mode,
                pipe_mode,
                4,
                64 * 1024,
                64 * 1024,
                0,
                &sa as *const SECURITY_ATTRIBUTES,
            )
        };
        if handle == INVALID_HANDLE_VALUE || handle.is_null() {
            return Err(IpcError::Io(std::io::Error::last_os_error()));
        }

        // SAFETY: `handle` is a newly created overlapped Named Pipe server handle owned exclusively
        // by this call; `NamedPipeServer::from_raw_handle` takes ownership and closes it on drop.
        let server = unsafe { NamedPipeServer::from_raw_handle(handle.cast()) }?;
        let _ = null::<u8>();
        Ok(server)
    }

    /// Connects to a local HG Named Pipe with retry until `timeout` expires.
    pub async fn connect_client(pipe_name: &str, timeout: Duration) -> IpcResult<NamedPipeClient> {
        let deadline = tokio::time::Instant::now().checked_add(timeout);
        loop {
            match ClientOptions::new().open(pipe_name) {
                Ok(client) => return Ok(client),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    if deadline.is_some_and(|d| tokio::time::Instant::now() >= d) {
                        return Err(IpcError::Timeout(timeout));
                    }
                    tokio::time::sleep(Duration::from_millis(40)).await;
                }
                Err(e) if e.raw_os_error() == Some(231) => {
                    // ERROR_PIPE_BUSY
                    if deadline.is_some_and(|d| tokio::time::Instant::now() >= d) {
                        return Err(IpcError::Timeout(timeout));
                    }
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
                Err(e) => return Err(IpcError::Io(e)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_pipe_names_against_traversal() {
        assert!(build_pipe_name("session-01_ok").is_ok());
        assert!(build_pipe_name("../bad").is_err());
        assert!(build_pipe_name("a\\b").is_err());
        assert!(build_pipe_name("").is_err());
    }

    #[test]
    fn session_token_generation_auth_and_expiry() {
        let tok = generate_session_token();
        assert_eq!(tok.len(), 64);
        assert!(is_valid_token_format(&tok));
        assert_ne!(tok, generate_session_token());
        assert!(constant_time_eq(&tok, &tok));
        assert!(!constant_time_eq(&tok, "wrong-token"));

        let mut v = SessionValidator::new(Duration::from_millis(30));
        assert!(matches!(
            v.verify(Some(&tok)),
            Err(IpcError::Unauthorized {
                code: "NOT_AUTHENTICATED",
                ..
            })
        ));
        v.establish(&tok).expect("establish");
        assert!(matches!(
            v.verify(None),
            Err(IpcError::Unauthorized {
                code: "MISSING_TOKEN",
                ..
            })
        ));
        assert!(matches!(
            v.verify(Some("a".repeat(64).as_str())),
            Err(IpcError::Unauthorized {
                code: "INVALID_TOKEN",
                ..
            })
        ));
        assert!(v.verify(Some(&tok)).is_ok());

        std::thread::sleep(Duration::from_millis(45));
        assert!(matches!(
            v.verify(Some(&tok)),
            Err(IpcError::Unauthorized {
                code: "SESSION_EXPIRED",
                ..
            })
        ));

        v.establish(&tok).expect("re-establish");
        v.invalidate();
        assert!(matches!(
            v.verify(Some(&tok)),
            Err(IpcError::Unauthorized {
                code: "SESSION_REVOKED",
                ..
            })
        ));
    }

    #[test]
    fn rejects_version_mismatch_and_bad_paths() {
        let mut req = IpcRequest::new(IpcCommand::GetStatus);
        req.protocol_version = 999;
        assert!(matches!(
            req.validate(),
            Err(IpcError::VersionMismatch { .. })
        ));

        let bad_init = IpcRequest::new(IpcCommand::Initialize {
            data_dir: "../secret".into(),
            profile_id: None,
            session_token: None,
        });
        assert!(matches!(
            bad_init.validate(),
            Err(IpcError::InvalidMessage(_))
        ));

        assert!(validate_confined_dir(r"\\evil\share\dir", None).is_err());
        assert!(validate_confined_dir(r"C:\ok:stream", None).is_err());
        assert!(validate_confined_dir("a\0b", None).is_err());
        assert!(validate_confined_dir("   ", None).is_err());
    }

    #[test]
    fn confined_dir_blocks_escape_outside_root() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let outside = tempfile::tempdir().expect("outside");
        let inside = tmp.path().join("native");
        std::fs::create_dir_all(&inside).expect("mkdir");

        assert!(validate_confined_dir(&inside.to_string_lossy(), Some(tmp.path())).is_ok());
        assert!(
            validate_confined_dir(&outside.path().to_string_lossy(), Some(tmp.path())).is_err()
        );
    }

    #[tokio::test]
    async fn framing_rejects_oversized_truncated_and_stalled_frames() {
        let (mut a, mut b) = tokio::io::duplex(1024);
        let huge_len = (MAX_FRAME_BYTES as u32) + 1;
        a.write_all(&huge_len.to_le_bytes()).await.expect("write");
        let res: IpcResult<IpcRequest> = read_frame(&mut b).await;
        assert!(matches!(res, Err(IpcError::FrameTooLarge(_))));

        let (mut a2, mut b2) = tokio::io::duplex(1024);
        a2.write_all(&10u32.to_le_bytes()).await.expect("write");
        drop(a2);
        let res2: IpcResult<IpcRequest> = read_frame(&mut b2).await;
        assert!(matches!(res2, Err(IpcError::Disconnected)));

        // Partial frame must time out instead of blocking server forever.
        let (mut a3, mut b3) = tokio::io::duplex(1024);
        a3.write_all(&100u32.to_le_bytes()).await.expect("write");
        a3.write_all(b"{\"partial\":").await.expect("partial");
        let res3: IpcResult<IpcRequest> =
            read_frame_timeout(&mut b3, Duration::from_millis(60)).await;
        assert!(matches!(res3, Err(IpcError::Timeout(_))));
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn windows_named_pipe_dacl_handshake_heartbeat_and_shutdown() {
        let sid = windows_pipe::current_user_sid_string().expect("current SID");
        assert!(sid.starts_with("S-1-"));
        let sddl = windows_pipe::build_protected_pipe_sddl(&sid);
        assert!(sddl.starts_with("D:P("));
        assert!(!sddl.contains("WD")); // No Everyone grant
        assert!(!sddl.contains("AU")); // No Authenticated Users grant

        let pipe = build_pipe_name(&format!("test-{}", Uuid::new_v4().simple())).expect("pipe");
        let mut server = windows_pipe::create_server(&pipe, true).expect("server");
        let tok = generate_session_token();
        let srv_tok = tok.clone();

        let srv_task = tokio::spawn(async move {
            server.connect().await.expect("accept");
            let mut validator = SessionValidator::new(DEFAULT_SESSION_TTL);
            validator.establish(&srv_tok).expect("establish");
            for _ in 0..3 {
                let req: IpcRequest = read_frame_timeout(&mut server, Duration::from_secs(2))
                    .await
                    .expect("read req");
                req.validate().expect("valid req");
                validator
                    .verify(req.effective_token())
                    .expect("authenticated");
                let resp = match req.command {
                    IpcCommand::Hello { .. } => {
                        IpcResponse::ok(req.request_id, serde_json::json!({ "runtime": "test" }))
                    }
                    IpcCommand::Heartbeat { seq } => {
                        IpcResponse::ok(req.request_id, serde_json::json!({ "seq": seq }))
                    }
                    IpcCommand::Shutdown => {
                        IpcResponse::ok(req.request_id, serde_json::json!({ "bye": true }))
                    }
                    _ => IpcResponse::err(req.request_id, "UNSUPPORTED", "not handled"),
                };
                write_frame_timeout(&mut server, &resp, Duration::from_secs(2))
                    .await
                    .expect("write resp");
            }
        });

        let mut client = windows_pipe::connect_client(&pipe, Duration::from_secs(3))
            .await
            .expect("connect");

        let hello = send_request(
            &mut client,
            &IpcRequest::with_token(
                IpcCommand::Hello {
                    client_name: "HG Launcher".into(),
                    client_version: "1.1.0".into(),
                },
                &tok,
            ),
            Duration::from_secs(2),
        )
        .await
        .expect("hello");
        assert!(hello.ok);

        let hb = send_request(
            &mut client,
            &IpcRequest::with_token(IpcCommand::Heartbeat { seq: 7 }, &tok),
            Duration::from_secs(2),
        )
        .await
        .expect("hb");
        assert_eq!(hb.payload.expect("payload")["seq"], 7);

        let sd = send_request(
            &mut client,
            &IpcRequest::with_token(IpcCommand::Shutdown, &tok),
            Duration::from_secs(2),
        )
        .await
        .expect("shutdown");
        assert!(sd.ok);

        srv_task.await.expect("srv done");
    }

    #[tokio::test]
    async fn send_request_times_out_when_peer_silent() {
        let (_a, mut b) = tokio::io::duplex(1024);
        let res = send_request(
            &mut b,
            &IpcRequest::new(IpcCommand::GetStatus),
            Duration::from_millis(80),
        )
        .await;
        assert!(matches!(res, Err(IpcError::Timeout(_))));
    }

    #[test]
    fn sanitize_log_field_strips_newlines() {
        let dirty = "HG\r\n[ERROR] forged";
        assert_eq!(sanitize_log_field(dirty, 64), "HG[ERROR] forged");
    }
}
