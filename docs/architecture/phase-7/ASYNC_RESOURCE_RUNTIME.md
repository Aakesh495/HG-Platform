# Asynchronous Resource Runtime

Source: [`engines/hg-resource/src/runtime.rs`](../../../engines/hg-resource/src/runtime.rs)

## Reuse of `hg_core::WorkerPool`

`AsyncResourceRuntime` does **not** spawn its own threads or scheduler. All background I/O and decoding tasks submit directly onto an existing `hg_core::WorkerPool` via `try_submit_with_priority(req.priority, ...)`.

## Bounded Queue, Deduplication & Cancellation

- **`max_in_flight` cap:** Rejects submissions exceeding capacity with `ResourceError::QueueFull`.
- **In-flight deduplication:** Submitting a request for an `AssetId` already present in `in_flight` returns `Ok(false)` without enqueuing duplicate I/O or decoding.
- **Cooperative cancellation:** Each task checks both its runtime `CancelToken` and the worker pool's `CancelToken` before disk read and before decode, returning `Err(ResourceError::Cancelled(asset_id))`.
- **Non-blocking completion drain:** `drain_completed()` returns finished `CompletedAssetLoad` items via `try_recv()` for safe main-thread commit into `ResourceRegistry::commit_decoded`.
- **Shutdown:** `ResourceEngineSubsystem::shutdown` calls `cancel_all()` and drains completed tasks cleanly.
