use serde::{Deserialize, Serialize};
use std::time::Duration;
use thiserror::Error;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use uuid::Uuid;

pub const PROTOCOL_VERSION: u32 = 1;
pub const MAX_FRAME_BYTES: usize = 1024 * 1024; // 1 MiB strict cap
pub const MAX_REQUEST_ID_LEN: usize = 64;
pub const DEFAULT_IPC_TIMEOUT: Duration = Duration::from_secs(5);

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
}

pub type IpcResult<T> = Result<T, IpcError>;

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
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IpcRequest {
    pub protocol_version: u32,
    pub request_id: String,
    pub command: IpcCommand,
}

impl IpcRequest {
    pub fn new(command: IpcCommand) -> Self {
        Self {
            protocol_version: PROTOCOL_VERSION,
            request_id: Uuid::new_v4().to_string(),
            command,
        }
    }

    pub fn validate(&self) -> IpcResult<()> {
        if self.protocol_version != PROTOCOL_VERSION {
            return Err(IpcError::VersionMismatch {
                expected: PROTOCOL_VERSION,
                actual: self.protocol_version,
            });
        }
        let id = self.request_id.trim();
        if id.is_empty() || id.len() > MAX_REQUEST_ID_LEN {
            return Err(IpcError::InvalidMessage(
                "request_id must be 1..=64 non-empty characters".to_string(),
            ));
        }
        if let IpcCommand::Hello { client_name, .. } = &self.command {
            if client_name.trim().is_empty() || client_name.len() > 128 {
                return Err(IpcError::InvalidMessage(
                    "client_name must be 1..=128 characters".to_string(),
                ));
            }
        }
        if let IpcCommand::Initialize { data_dir, .. } = &self.command {
            if data_dir.contains("..") || data_dir.contains('\0') {
                return Err(IpcError::InvalidMessage(
                    "data_dir contains forbidden path sequence".to_string(),
                ));
            }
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
/// Only alphanumeric characters, `-`, and `_` are permitted in `session_id`.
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

/// Windows Named Pipe transport helpers (strictly local-only, remote clients rejected).
#[cfg(windows)]
pub mod windows_pipe {
    use super::*;
    use tokio::net::windows::named_pipe::{
        ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions,
    };

    /// Creates a local-only Named Pipe server instance rejecting remote network clients.
    pub fn create_server(pipe_name: &str, first_instance: bool) -> IpcResult<NamedPipeServer> {
        let server = ServerOptions::new()
            .first_pipe_instance(first_instance)
            .reject_remote_clients(true)
            .max_instances(4)
            .in_buffer_size(64 * 1024)
            .out_buffer_size(64 * 1024)
            .create(pipe_name)?;
        Ok(server)
    }

    /// Connects to a local HG Named Pipe with retry until `timeout` expires.
    pub async fn connect_client(pipe_name: &str, timeout: Duration) -> IpcResult<NamedPipeClient> {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            match ClientOptions::new().open(pipe_name) {
                Ok(client) => return Ok(client),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    if tokio::time::Instant::now() >= deadline {
                        return Err(IpcError::Timeout(timeout));
                    }
                    tokio::time::sleep(Duration::from_millis(40)).await;
                }
                Err(e) if e.raw_os_error() == Some(231) => {
                    // ERROR_PIPE_BUSY
                    if tokio::time::Instant::now() >= deadline {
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
    }

    #[tokio::test]
    async fn framing_rejects_oversized_and_truncated_messages() {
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
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn windows_named_pipe_handshake_heartbeat_and_shutdown() {
        let pipe = build_pipe_name(&format!("test-{}", Uuid::new_v4().simple())).expect("pipe");
        let mut server = windows_pipe::create_server(&pipe, true).expect("server");

        let srv_task = tokio::spawn(async move {
            server.connect().await.expect("accept");
            for _ in 0..3 {
                let req: IpcRequest = read_frame(&mut server).await.expect("read req");
                req.validate().expect("valid req");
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
                write_frame(&mut server, &resp).await.expect("write resp");
            }
        });

        let mut client = windows_pipe::connect_client(&pipe, Duration::from_secs(3))
            .await
            .expect("connect");

        let hello = send_request(
            &mut client,
            &IpcRequest::new(IpcCommand::Hello {
                client_name: "HG Launcher".into(),
                client_version: "1.1.0".into(),
            }),
            Duration::from_secs(2),
        )
        .await
        .expect("hello");
        assert!(hello.ok);

        let hb = send_request(
            &mut client,
            &IpcRequest::new(IpcCommand::Heartbeat { seq: 7 }),
            Duration::from_secs(2),
        )
        .await
        .expect("hb");
        assert_eq!(hb.payload.expect("payload")["seq"], 7);

        let sd = send_request(
            &mut client,
            &IpcRequest::new(IpcCommand::Shutdown),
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
}
