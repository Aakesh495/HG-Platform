# HG Networking Engine — Architecture

## Overview

`engines/hg-networking` (`LGPL-3.0-or-later`, `#![forbid(unsafe_code)]`, `#![warn(missing_docs)]`) is the reusable networking engine for the HG Platform native runtime.

> **Naming Separation:** `crates/hg-network` (`MIT`) handles launcher HTTP/HTTPS downloads and manifest fetching. `engines/hg-networking` (`LGPL-3.0-or-later`) handles game/engine networking. Zero MIT crates depend on `engines/hg-networking`.

## Lifecycle

```text
Uninitialized → Initializing → Running → Draining → Stopped
                                              ↑
                  (restart allowed: Stopped → Initializing)
```

- Implemented in `lifecycle.rs` (`NetworkState`, `NetworkLifecycle`).
- Every state transition is explicitly validated; invalid transitions return `NetworkError::InvalidTransition`.
- `shutdown()` transitions `Running → Draining → Stopped`, signals cooperative shutdown via `watch::Sender<bool>`, joins supervised tasks in a bounded timeout, clears the connection registry, and aborts any stalled tasks if the drain deadline expires.

## Module Layout

| Module | Responsibility |
|---|---|
| `config.rs` | `NetworkConfig` with strict numeric and duration bounds |
| `error.rs` | `NetworkError` and `NetworkResult` |
| `lifecycle.rs` | Explicit `NetworkState` machine |
| `protocol.rs` | Versioned big-endian `HGNT` binary framing (`24`-byte header) |
| `delivery.rs` | `DeliveryMode`, `DuplicateWindow`, `AckTracker` (32-bit ack bits + EWMA RTT), `RetryPolicy` |
| `connection.rs` | `ConnectionRegistry`, `ReconnectPolicy`, `Authenticator`, `HmacAuthenticator` |
| `transport.rs` | `MemoryLoopbackTransport` (fault injection), `TcpTransportListener`/`connect_tcp`, `UdpEndpoint`, feature-gated `quic` (`quinn` + `rustls`/`ring`) |
| `sync.rs` | `NetworkTick`, `EntityIdMap`, `TransformSnapshot`, `ChunkSyncRef`, `AssetSyncRef`, `DeltaCodec`, `SnapshotBuffer`, `PredictionHook`, `ReconciliationHook` |
| `diagnostics.rs` | Secret-redacted `NetworkDiagnosticsSnapshot` |
| `runtime.rs` | Bounded `tokio::sync::mpsc` queues, `JoinSet` supervision capped by `max_connections + 4`, zero locks across `.await` |
| `integration.rs` | `NetworkingEngineSubsystem` (`hg_core::Subsystem`, `MemoryBudgetManager`, `hg.network.*` gauges) |
