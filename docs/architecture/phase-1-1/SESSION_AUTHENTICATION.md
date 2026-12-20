# HG Platform — Session Authentication Specification (Phase 1.1)

## 1. Token Generation

- Source: `rand::rngs::OsRng` (Windows `BCryptGenRandom` / OS CSPRNG).
- Entropy: 256 bits (32 random bytes), encoded as 64 lowercase hexadecimal ASCII characters.
- Function: `hg_ipc::generate_session_token()`.
- Transmission to child: environment variable `HG_NATIVE_SESSION_TOKEN` (never CLI args, never written to logs).
- Server clears `HG_NATIVE_SESSION_TOKEN` from its process environment immediately on startup via `std::env::remove_var`.

## 2. Verification & Lifecycle (`SessionValidator`)

- Constant-time comparison: `subtle::ConstantTimeEq` (`hg_ipc::constant_time_eq`).
- Format check: `32..=128` printable non-whitespace ASCII bytes (`is_valid_token_format`).
- TTL expiration: `DEFAULT_SESSION_TTL = 24 hours` (`SESSION_EXPIRED`).
- States & error codes:
  - `NOT_AUTHENTICATED` — session not yet established.
  - `MISSING_TOKEN` — request lacks `session_token`.
  - `MALFORMED_TOKEN` — token violates syntax/length bounds.
  - `INVALID_TOKEN` — constant-time mismatch.
  - `SESSION_EXPIRED` — elapsed uptime exceeds TTL.
  - `SESSION_REVOKED` — session invalidated on `SHUTDOWN` or exit.
- Secret redaction: `hg_security::redact_secrets` now also scrubs `session_token`, `access_token`, `accessToken`, `api_key`, and `apiKey` key-value pairs in logs.
