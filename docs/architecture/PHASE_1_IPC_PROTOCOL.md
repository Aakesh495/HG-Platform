# HG Platform — Phase 1 IPC Protocol (`hg-ipc`)

## Transport Decision

- **Primary Transport (Windows):** **Windows Named Pipes** (`\\.\pipe\hg-native-<session_id>`).
- **Rationale:** Strictly local kernel IPC with `reject_remote_clients(true)` and `first_pipe_instance(true)`—zero open TCP ports, no firewall prompts, and strong session isolation.
- **Framing:** 4-byte little-endian unsigned length prefix followed by UTF-8 JSON payload.

## Safety & Validation Rules

| Constant / Guard | Value / Rule |
|---|---|
| `PROTOCOL_VERSION` | `1` (mismatches return `IpcError::VersionMismatch`) |
| `MAX_FRAME_BYTES` | `1 MiB` (`1_048_576` bytes; larger frames rejected before allocation) |
| `MAX_REQUEST_ID_LEN` | `1..=64` non-empty characters |
| `DEFAULT_IPC_TIMEOUT` | `5 seconds` (configurable `250..=60_000 ms` in `platform-config.json`) |
| Pipe session ID | ASCII alphanumeric, `-`, and `_` only (rejects traversal/separators) |
| `Initialize.data_dir` | Rejects `..` and NUL (`\0`) sequences |
| Empty frames | Rejected with `IpcError::InvalidMessage` |

## Commands (`IpcCommand`)

| Command | Payload Fields | Purpose |
|---|---|---|
| `HELLO` | `client_name`, `client_version` | Handshake returning runtime ID, version, protocol version |
| `INITIALIZE` | `data_dir`, `profile_id?`, `session_token?` | Ensures `<data_dir>/native/` directories and sets session context |
| `GET_RUNTIME_INFO` | *(none)* | Returns runtime ID, name, version, PID, init/running flags |
| `GET_STATUS` | *(none)* | Returns runtime state, health flag, uptime, last heartbeat sequence |
| `HEARTBEAT` | `seq` | Liveness check echoing `seq`, uptime, and RFC3339 timestamp |
| `START` | `profile_id?` | Transitions initialized runtime into active state (`NOT_INITIALIZED` error if called early) |
| `STOP` | *(none)* | Stops active state without terminating IPC server |
| `SHUTDOWN` | *(none)* | Gracefully shuts down the `hg-native.exe` process |
| `ERROR` | `code`, `message` | Structured error notification |

## Request & Response Envelopes

```json
// Request
{
  "protocol_version": 1,
  "request_id": "<uuid>",
  "command": { "type": "HEARTBEAT", "seq": 1 }
}

// Response
{
  "protocol_version": 1,
  "request_id": "<uuid>",
  "ok": true,
  "payload": { "seq": 1, "healthy": true, "uptimeMs": 124 },
  "error_code": null,
  "error_message": null
}
```
