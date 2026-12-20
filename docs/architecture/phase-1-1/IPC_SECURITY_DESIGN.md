# HG Platform — Windows IPC Security Design (Phase 1.1)

## 1. Threat Model & Mitigations

| Threat | Phase 1 Status | Phase 1.1 Mitigation |
|---|---|---|
| Remote SMB/network clients connecting to pipe | Blocked (`reject_remote_clients(true)`) | Retained (`PIPE_REJECT_REMOTE_CLIENTS` passed directly to `CreateNamedPipeW`) |
| Other local Windows users opening pipe | Vulnerable (default DACL) | Protected SDDL `D:P(A;;GA;;;{user_sid})(A;;GA;;;SY)` applied via `SECURITY_ATTRIBUTES` — no `Everyone` (`WD`) or `Authenticated Users` (`AU`) grant |
| Rogue local process issuing IPC commands | Vulnerable (`session_token` ignored) | 256-bit OS CSPRNG token (`OsRng`) passed via child env (`HG_NATIVE_SESSION_TOKEN`), cleared immediately after read, verified in constant time (`subtle::ConstantTimeEq`) |
| Stalled partial-frame DoS | Vulnerable (unbounded `read_frame`) | `read_frame_timeout` (`10s`) and `write_frame_timeout` (`5s`) enforce cancellation-safe deadlines |
| Directory escape / symlink redirection | Partial string check (`contains("..")`) | `validate_confined_dir()` rejects UNC/device prefixes, ADS `:`, `..`, `\0`, reparse points escaping root, and verifies canonicalized prefix |
| Log injection via peer fields | Unsanitized `client_name`/`code`/`message` | `sanitize_log_field()` strips ASCII control characters (including `\r`, `\n`) |

## 2. Resource Cleanup & Ownership

- `OwnedHandle` RAII guard closes Windows token handles via `CloseHandle`.
- `LocalAllocGuard` RAII guard frees `ConvertSidToStringSidW` and `ConvertStringSecurityDescriptorToSecurityDescriptorW` buffers via `LocalFree`.
- `CreateNamedPipeW` handle ownership transfers directly into `tokio::net::windows::named_pipe::NamedPipeServer::from_raw_handle`.

## 3. Compatibility Note

`hg-native.exe` continues speaking **IPC Protocol v1** (`PROTOCOL_VERSION = 1`).
- Clients started by `hg-native-client` always receive `HG_NATIVE_SESSION_TOKEN` in their environment and include `session_token` on every request envelope.
- Direct legacy callers that do not set `HG_NATIVE_SESSION_TOKEN` must establish a valid token (`32..=128` printable ASCII chars) on `INITIALIZE`; unauthenticated commands prior to token establishment are rejected with `NOT_AUTHENTICATED`.
