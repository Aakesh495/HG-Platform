# HG Networking Engine — Synchronization and Engine Integration

## Synchronization Primitives (`sync.rs`)

- **`NetworkTick`**: Fixed-rate tick accumulator (`1..=240 Hz`) capped at 8 catch-up ticks to avoid spiral-of-death spikes.
- **`EntityIdMap`**: World-scoped bidirectional map between `NetEntityId(u64)` and `hg_entity::EntityId`. Rejects handles from foreign `EntityWorldId`s.
- **`TransformSnapshot`**: Serializable `[f64; 3]` position + `[f64; 4]` quaternion bridging `hg_physics::PhysicsTransform`. Validates finiteness on decode and performs shortest-hemisphere normalized lerp (`nlerp`) for smooth interpolation.
- **`ChunkSyncRef` / `AssetSyncRef`**: Compact references wrapping `hg_world::ChunkCoord` and 128-bit content-hashed `hg_resource::AssetId` (zero filesystem path leakage).
- **`DeltaCodec` / `SnapshotDeltaCodec`**: Extensible delta encoder/decoder validating `net_id` and `base_tick` matches and finiteness.
- **`SnapshotBuffer`**: Bounded interpolation ring (`2..=128`) rejecting out-of-order/duplicate ticks.
- **`AuthorityRole` / `PredictionHook` / `ReconciliationHook`**: Explicit extension points supporting authoritative-server designs that tolerate approximate cross-CPU IEEE-754 floating-point differences.

## Engine Integration

| HG Component | Integration |
|---|---|
| `hg-core` | `NetworkingEngineSubsystem` implements `Subsystem`, mounts in `runtimes/hg-native-bin/src/main.rs`, reserves logical memory budget (`8 MiB` ceiling) in `MemoryBudgetManager` |
| `hg-performance` | Registers `hg.network.active_connections`, `connection_failures`, `bytes_sent`, `bytes_received`, `packets_sent`, `packets_received`, `avg_rtt_ms`, `queue_depth`, `timeout_count`, `estimated_bandwidth_bps` |
| `hg-entity` | `EntityIdMap` binds `NetEntityId ↔ EntityId` with world-scope enforcement |
| `hg-world` | `ChunkSyncRef` references `ChunkCoord` |
| `hg-physics` | `TransformSnapshot` converts to/from `PhysicsTransform` with finite checks |
| `hg-resource` | `AssetSyncRef` references `AssetId` |
| `hg-audio` | Kept decoupled for future voice/network-audio streams |
| `hg-native-client` / `hg-launcher` | Zero dependencies on `hg-networking` (strict MIT/LGPL boundary) |
