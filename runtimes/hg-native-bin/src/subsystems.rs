//! Managed `hg-core::Subsystem` implementations for `hg-native-bin`.

use std::any::Any;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hg_chunk_store::sector::{SectorOptions, SectorStore};
use hg_chunk_store::vfs::{RealVfs, SyncMode};
use hg_chunk_store::{Key, RecordStore};
use hg_core::{
    EngineError, EngineResult, MemoryBudgetManager, Subsystem, SubsystemContext,
    SubsystemDescriptor, SubsystemId,
};
use hg_simd::unpack::{unpack_u4_to_u16, unpack_u4_to_u16_with_isa};
use hg_simd::{Isa, SimdCapabilitiesReport};
use serde_json::json;

/// Stable ID for the managed crash-safe chunk store subsystem.
pub const CHUNK_STORE_ID: SubsystemId = SubsystemId::new("hg_chunk_store");
/// Stable ID for the managed SIMD compute subsystem.
pub const SIMD_COMPUTE_ID: SubsystemId = SubsystemId::new("hg_simd_compute");
const SIMD_DEPS: &[SubsystemId] = &[CHUNK_STORE_ID];

/// Manages `hg-chunk-store`'s `SectorStore` with explicit memory accounting and reverse-order sync.
pub struct ChunkStoreSubsystem {
    store: Option<SectorStore>,
    store_dir: Option<PathBuf>,
    last_error: Option<String>,
    reserved_bytes: u64,
}

impl ChunkStoreSubsystem {
    pub fn new() -> Self {
        Self {
            store: None,
            store_dir: None,
            last_error: None,
            reserved_bytes: 0,
        }
    }

    /// Opens the crash-safe sector store, executes the `HG_STORE_V1` probe, and reserves tracked bytes.
    pub fn open_and_probe(
        &mut self,
        store_dir: &Path,
        memory: &MemoryBudgetManager,
    ) -> EngineResult<()> {
        let store = SectorStore::open(
            Arc::new(RealVfs::new(SyncMode::Fsync)),
            store_dir,
            SectorOptions::default(),
        )
        .map_err(|e| {
            let msg = e.to_string();
            self.last_error = Some(msg.clone());
            EngineError::Failed { message: msg }
        })?;

        let probe_key = Key::chunk(0, 0);
        let probe_res = match store.read(probe_key) {
            Ok(Some(_)) => Ok(()),
            Ok(None) => store
                .write(&[(probe_key, Some(b"HG_STORE_V1"))])
                .and_then(|_| store.sync()),
            Err(e) => Err(e),
        };
        if let Err(e) = probe_res {
            let msg = format!("Chunk store probe failed: {e}");
            self.last_error = Some(msg.clone());
            return Err(EngineError::Failed { message: msg });
        }

        let live_bytes = store.stats().map(|s| s.live_bytes).unwrap_or(0);
        if self.reserved_bytes > 0 {
            memory.release_raw(CHUNK_STORE_ID, self.reserved_bytes);
            self.reserved_bytes = 0;
        }
        if live_bytes > 0 {
            let _ = memory.try_reserve_raw(CHUNK_STORE_ID, live_bytes);
            self.reserved_bytes = live_bytes;
        }

        self.last_error = None;
        self.store_dir = Some(store_dir.to_path_buf());
        self.store = Some(store);
        Ok(())
    }

    pub fn sync(&mut self) -> EngineResult<()> {
        if let Some(ref store) = self.store {
            store.sync().map_err(|e| {
                let msg = e.to_string();
                self.last_error = Some(msg.clone());
                EngineError::Failed { message: msg }
            })?;
        }
        Ok(())
    }

    pub fn set_last_error(&mut self, msg: Option<String>) {
        self.last_error = msg;
    }

    pub fn stats_json(&self) -> serde_json::Value {
        match self.store.as_ref().map(|s| s.stats()) {
            Some(Ok(st)) => json!({
                "ready": true,
                "records": st.records,
                "liveBytes": st.live_bytes,
                "fileBytes": st.file_bytes,
                "lastError": self.last_error,
            }),
            Some(Err(e)) => json!({
                "ready": false,
                "records": 0,
                "liveBytes": 0,
                "fileBytes": 0,
                "lastError": e.to_string(),
            }),
            None => json!({
                "ready": false,
                "records": 0,
                "liveBytes": 0,
                "fileBytes": 0,
                "lastError": self.last_error,
            }),
        }
    }

    pub fn close_and_sync(&mut self, memory: Option<&MemoryBudgetManager>) -> EngineResult<()> {
        let mut sync_err = None;
        if let Some(store) = self.store.take() {
            if let Err(e) = store.sync() {
                let msg = e.to_string();
                self.last_error = Some(msg.clone());
                sync_err = Some(msg);
            }
        }
        if self.reserved_bytes > 0 {
            if let Some(mem) = memory {
                mem.release_raw(CHUNK_STORE_ID, self.reserved_bytes);
            }
            self.reserved_bytes = 0;
        }
        if let Some(message) = sync_err {
            Err(EngineError::Failed { message })
        } else {
            Ok(())
        }
    }
}

impl Default for ChunkStoreSubsystem {
    fn default() -> Self {
        Self::new()
    }
}

impl Subsystem for ChunkStoreSubsystem {
    fn descriptor(&self) -> SubsystemDescriptor {
        SubsystemDescriptor {
            id: CHUNK_STORE_ID,
            dependencies: &[],
            update_priority: 0,
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn shutdown(&mut self, ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
        self.close_and_sync(ctx.memory)
    }
}

/// Manages portable `hg-simd` capabilities and bit-exact scalar-verified batch unpacking.
pub struct SimdComputeSubsystem {
    report: SimdCapabilitiesReport,
    verified_ok: Option<bool>,
}

impl SimdComputeSubsystem {
    pub fn new() -> Self {
        Self {
            report: hg_simd::detect_capabilities_report(),
            verified_ok: None,
        }
    }

    pub fn report(&self) -> &SimdCapabilitiesReport {
        &self.report
    }

    pub fn capabilities_json(&self) -> serde_json::Value {
        let supported: Vec<&str> = self.report.supported.iter().map(|i| i.as_str()).collect();
        json!({
            "activeIsa": self.report.active_isa.as_str(),
            "hardwareIsa": self.report.hardware_isa.as_str(),
            "f32Lanes": self.report.f32_lanes,
            "supported": supported,
            "verified": self.verified_ok,
        })
    }

    /// Runs a real bit-exact comparison between active ISA and portable scalar `unpack_u4_to_u16`.
    pub fn verify_unpack_u4(&mut self, words: &[u64]) -> bool {
        let out_len = words.len() * 16;
        let mut active = vec![0u16; out_len];
        let mut scalar = vec![0u16; out_len];
        unpack_u4_to_u16(words, &mut active);
        unpack_u4_to_u16_with_isa(words, &mut scalar, Isa::Scalar);
        let ok = active == scalar;
        self.verified_ok = Some(ok);
        ok
    }
}

impl Default for SimdComputeSubsystem {
    fn default() -> Self {
        Self::new()
    }
}

impl Subsystem for SimdComputeSubsystem {
    fn descriptor(&self) -> SubsystemDescriptor {
        SubsystemDescriptor {
            id: SIMD_COMPUTE_ID,
            dependencies: SIMD_DEPS,
            update_priority: 10,
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn init(&mut self, ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
        let sample = [0x0123_4567_89AB_CDEFu64, 0xFEDC_BA98_7654_3210u64];
        let ok = self.verify_unpack_u4(&sample);
        if let Some(diag) = ctx.diagnostics.as_deref_mut() {
            diag.registry()
                .counter("hg.native.simd.verifications", &[])
                .add(1);
        }
        if !ok {
            return Err(EngineError::Failed {
                message: "SIMD unpack_u4_to_u16 diverged from scalar fallback".to_owned(),
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hg_core::{BudgetConfig, Engine, EngineConfig, SubsystemBudgetLimit, WorkerPoolConfig};
    use std::collections::HashMap;

    #[test]
    fn managed_subsystems_initialize_verify_simd_and_shutdown_in_reverse() {
        let dir = tempfile::tempdir().unwrap();
        let store_dir = dir.path().join("store");
        let mut budgets = HashMap::new();
        budgets.insert(
            CHUNK_STORE_ID.as_str().to_owned(),
            SubsystemBudgetLimit {
                soft_limit_bytes: 64 * 1024,
                hard_limit_bytes: 1024 * 1024,
            },
        );

        let mut engine = Engine::builder(EngineConfig::default())
            .unwrap()
            .with_worker_pool_config(WorkerPoolConfig {
                worker_count: Some(1),
                ..WorkerPoolConfig::default()
            })
            .with_budget_config(BudgetConfig {
                global_hard_limit_bytes: 4 * 1024 * 1024,
                global_soft_ratio: 0.85,
                subsystems: budgets,
            })
            .register_subsystem(ChunkStoreSubsystem::new())
            .unwrap()
            .register_subsystem(SimdComputeSubsystem::new())
            .unwrap()
            .build()
            .unwrap();

        engine.initialize().unwrap();
        engine.start().unwrap();

        let mem = Arc::clone(engine.memory());
        engine
            .subsystems_mut()
            .get_mut::<ChunkStoreSubsystem>()
            .unwrap()
            .open_and_probe(&store_dir, &mem)
            .unwrap();

        assert!(engine
            .subsystems()
            .get::<SimdComputeSubsystem>()
            .unwrap()
            .capabilities_json()["verified"]
            .as_bool()
            .unwrap_or(false));

        let snap = engine.diagnostics_snapshot();
        assert!(snap
            .counters
            .iter()
            .any(|c| c.name == "hg.native.simd.verifications" && c.value == 1.0));

        engine.shutdown().unwrap();
        assert_eq!(engine.memory().report().global_used_bytes, 0);
    }
}
