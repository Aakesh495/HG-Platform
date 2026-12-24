# Security Model and Threat Assessment

## Mitigated Threats

| Threat | Implemented Control |
|---|---|
| Malformed/spoofed manifests | Strict `#[serde(deny_unknown_fields)]`, `256 KiB` cap, SemVer & ID validation, reserved `hg*`/`engine*`/`core*` prefix ban |
| Path traversal / zip-slip | Dual check: `zip::ZipFile::enclosed_name()` + `validate_relative_package_path` + `fs::canonicalize` confinement |
| Symlink / Windows reparse escape | `fs::symlink_metadata` + Windows `FILE_ATTRIBUTE_REPARSE_POINT` (`0x0400`) rejection on every segment and root |
| Windows reserved names & collisions | Rejects `CON`/`PRN`/`AUX`/`NUL`/`COM1..9`/`LPT1..9`, ADS `:`, trailing dots/spaces, duplicate/case-colliding entries |
| Zip-bomb / resource exhaustion | Checked arithmetic, max compressed (`32 MiB`), max entry (`16 MiB`), max total (`64 MiB`), max entries (`512`), ratio cap (`100:1` > `64 KiB`), `Read::take(limit+1)` |
| Package tampering | Per-file SHA-256 verification before install/load |
| Runaway WASM execution | `wasmi` `consume_fuel(true)` with per-call fuel budget -> `OutOfFuel` trap |
| WASM memory/table exhaustion | `StoreLimitsBuilder` `ResourceLimiter` denies excess growth (`-1`) |
| Unauthorized FS / net / env / OS access | Zero WASI imports; strict `hg_mod_v1` import allowlist; deny-by-default capability checks |
| Credential exposure | Zero secrets in `ModContext`; forbidden secret-like keys rejected in mod config |
| Log flooding / injection | `sanitize_mod_log` strips control chars, `512 B` cap, per-mod `log_budget` |
| Cross-mod interference | Isolated `wasmi::Store`, separate storage dirs, `mods/<mod_id>/` asset namespaces, owner-scoped cleanup |
| Corrupted config / failed install | Atomic temp+rename writes, staged dir swap + backup rollback, `.json.corrupt` recovery |

## Residual Risks (Explicitly Documented)

1. **Unsigned packages:** Local development mods lack Ed25519 signature verification inside `hg-mod-engine` (SHA-256 detects corruption/mismatch against manifest, not malicious author signing).
2. **Cooperative fuel vs. wall-clock preemption:** `wasmi` lacks Wasmtime-style epoch interruption; all host imports remain bounded and non-blocking.
3. **Side channels:** Shared-process execution does not defend against Spectre/timing side channels.
4. **LAN-only unencrypted networking:** `hg-networking` plain TCP/UDP helpers are unencrypted; WAN multiplayer requires `--features quinn-quic` TLS 1.3.
5. **Logical memory accounting:** `hg-core::MemoryBudgetManager` tracks reported estimates, not OS RSS via `#[global_allocator]`.
