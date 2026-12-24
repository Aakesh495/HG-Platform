//! Bounded asynchronous resource loading reusing `hg_core::WorkerPool`.

use std::collections::HashMap;
use std::sync::{mpsc, Arc};

use hg_core::{CancelToken, TaskPriority, WorkerPool};

use crate::error::{ResourceError, ResourceResult};
use crate::identity::{AssetId, ResourceKind};
use crate::pipeline::{DecodedPayload, ResourceImporter};
use crate::security::ConfinedAssetRoot;

/// Result produced by a completed background resource load task.
pub struct CompletedAssetLoad {
    /// Target asset ID.
    pub asset_id: AssetId,
    /// Decoded payload or structured error.
    pub result: ResourceResult<DecodedPayload>,
}

/// Request parameters submitted to [`AsyncResourceRuntime`].
pub struct LoadRequest {
    /// Target asset identifier.
    pub asset_id: AssetId,
    /// Normalized logical path under the confined root.
    pub logical_path: String,
    /// Resource category.
    pub kind: ResourceKind,
    /// Importer used for decoding off the main thread.
    pub importer: Arc<dyn ResourceImporter>,
    /// Queue scheduling priority (delegated to `hg_core::WorkerPool`).
    pub priority: TaskPriority,
}

/// Bounded asynchronous asset loader backed strictly by `hg_core::WorkerPool`
/// (zero extra thread pools created).
///
/// Deduplicates simultaneous requests for the same [`AssetId`], tracks cooperative
/// cancellation tokens, and bounds in-flight memory pressure.
pub struct AsyncResourceRuntime {
    root: ConfinedAssetRoot,
    max_in_flight: usize,
    in_flight: HashMap<AssetId, CancelToken>,
    tx: mpsc::Sender<CompletedAssetLoad>,
    rx: mpsc::Receiver<CompletedAssetLoad>,
}

impl AsyncResourceRuntime {
    /// Creates a new bounded async loader for `root`.
    pub fn new(root: ConfinedAssetRoot, max_in_flight: usize) -> ResourceResult<Self> {
        if max_in_flight == 0 {
            return Err(ResourceError::InvalidConfig(
                "max_in_flight must be > 0".to_owned(),
            ));
        }
        let (tx, rx) = mpsc::channel();
        Ok(Self {
            root,
            max_in_flight,
            in_flight: HashMap::new(),
            tx,
            rx,
        })
    }

    /// Submits a load request onto `pool`.
    ///
    /// Returns `Ok(false)` when an identical request is already in flight (deduplicated)
    /// and `Ok(true)` when newly enqueued.
    pub fn submit(&mut self, pool: &WorkerPool, req: LoadRequest) -> ResourceResult<bool> {
        if self.in_flight.contains_key(&req.asset_id) {
            return Ok(false); // deduplicated simultaneous request
        }
        if self.in_flight.len() >= self.max_in_flight {
            return Err(ResourceError::QueueFull(self.max_in_flight));
        }
        let token = CancelToken::new();
        let task_token = token.clone();
        let root = self.root.clone();
        let tx = self.tx.clone();
        let asset_id = req.asset_id;
        let path = req.logical_path;
        let importer = req.importer;

        let submit_res = pool.try_submit_with_priority(req.priority, move |ct| {
            let result = if task_token.is_cancelled() || ct.is_cancelled() {
                Err(ResourceError::Cancelled(asset_id))
            } else {
                root.read_bounded(&path).and_then(|bytes| {
                    if task_token.is_cancelled() || ct.is_cancelled() {
                        Err(ResourceError::Cancelled(asset_id))
                    } else {
                        importer.import(asset_id, &bytes)
                    }
                })
            };
            let _ = tx.send(CompletedAssetLoad { asset_id, result });
        });

        match submit_res {
            Ok(_handle) => {
                self.in_flight.insert(asset_id, token);
                Ok(true)
            }
            Err(_) => Err(ResourceError::QueueFull(self.max_in_flight)),
        }
    }

    /// Requests cooperative cancellation for an in-flight load.
    pub fn cancel(&mut self, asset_id: AssetId) -> bool {
        if let Some(tok) = self.in_flight.get(&asset_id) {
            tok.cancel();
            true
        } else {
            false
        }
    }

    /// Cancels all pending/in-flight loads (useful during shutdown).
    pub fn cancel_all(&mut self) {
        for tok in self.in_flight.values() {
            tok.cancel();
        }
    }

    /// Drains all completed background loads without blocking.
    pub fn drain_completed(&mut self) -> Vec<CompletedAssetLoad> {
        let mut out = Vec::new();
        while let Ok(item) = self.rx.try_recv() {
            self.in_flight.remove(&item.asset_id);
            out.push(item);
        }
        out
    }

    /// Number of loads currently pending or executing.
    pub fn pending_count(&self) -> usize {
        self.in_flight.len()
    }
}
