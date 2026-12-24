# HG Networking Engine — Testing and Validation

## Automated Test Coverage (`engines/hg-networking/tests/networking_tests.rs`)

| Test | Covers |
|---|---|
| `config_validation_and_lifecycle_transitions` | Invalid version/packet/conn/tick/window rejection; valid/invalid `NetworkState` transitions and restart from `Stopped` |
| `protocol_roundtrip_version_malformed_and_oversized_rejection` | `HGNT` encode/decode roundtrip, version mismatch, corrupt magic, unknown delivery/message tags, trailing bytes, truncated header, pre-allocation `u32::MAX` `payload_len` rejection, control-char log sanitization |
| `duplicate_window_ack_tracker_retry_and_hmac_auth` | Sliding duplicate window, `u32::MAX` wraparound, 32-bit ACK bitfield, EWMA RTT, expiration loss ratio, bounded exponential retry backoff, HMAC-SHA256 challenge-response + redacted `Debug` |
| `connection_registry_limits_and_timeout_sweep` | Hard `max_connections` cap, handshake vs idle timeout sweeps, clean removal |
| `fault_injecting_loopback_simulates_loss_dup_and_reorder` | Seeded loss/duplication/reordering verified against `DuplicateWindow` |
| `tcp_and_udp_loopback_roundtrip_and_disconnect` | Live `tokio` TCP loopback request/reply + unexpected disconnect (`Disconnected`), UDP datagram roundtrip |
| `sync_entity_map_deltas_interpolation_and_refs` | Cross-world `EntityId` rejection, `TransformSnapshot` finite checks & shortest-path interpolation, `SnapshotDeltaCodec`, `SnapshotBuffer`, `ChunkSyncRef`, `AssetSyncRef`, `NetworkTick` |
| `runtime_bounded_queues_and_graceful_shutdown` | Bounded outbound `QueueFull` backpressure, inbound polling, supervised `JoinSet` task teardown on `Draining → Stopped` |
| `networking_subsystem_mounts_in_hg_core_engine` | `NetworkingEngineSubsystem` lifecycle, `MemoryBudgetManager` registration, `hg.network.*` gauge export |
| `quic_tls_builders_enforce_strict_config_without_bundled_keys` (`--features quinn-quic`) | Idempotent `ring` provider install, strict client `RootCertStore` builder, fail-closed empty server cert rejection |

## Final Workspace Validation Results (Local, Windows 11 GNU)

| Check | Result |
|---|---|
| `cargo fmt --all -- --check` | **PASS** (`FMT_RC=0`) |
| `cargo check --workspace --all-targets` | **PASS** (`CHECK_RC=0`) |
| `cargo clippy --workspace --all-targets -- -D warnings` | **PASS** (`CLIPPY_RC=0`) |
| `cargo clippy -p hg-networking --all-targets --features quinn-quic -- -D warnings` | **PASS** (`QUIC_CLIPPY_RC=0`) |
| `cargo doc -p hg-networking --no-deps` | **PASS** (`DOC_RC=0`) |
| `cargo test --workspace --no-fail-fast` | **PASS** — **235 passed; 0 failed; 10 ignored** across **58 suites** (`TEST_RC=0`) |
| `cargo test -p hg-networking --features quinn-quic` | **PASS** — **10 passed; 0 failed; 0 ignored** |
| `cargo build --workspace --release` | **PASS** (`RELEASE_RC=0`) |
| MIT/LGPL boundary (`cargo tree -e normal`) | **PASS** — `LAUNCHER_LGPL_MATCHES=0`, `CLIENT_LGPL_MATCHES=0` |

## Local vs CI Status

- **Local validation:** Complete and passing on branch `phase-9/hg-networking-engine` (uncommitted working tree).
- **CI status:** **NOT RUN** yet for these changes (triggers automatically on push to `phase-9/hg-networking-engine`, matching `"phase-**"` in `.github/workflows/ci.yml`).
- **`cargo-deny` / `cargo-audit`:** Not installed locally; CI runs these checks on GitHub Actions runners upon push.
