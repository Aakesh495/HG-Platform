//! Validated configuration and safety limits for the HG Mod Engine.
//!
//! Defaults are tuned for modest Windows hardware (AMD Ryzen 7 5825U, 16 GB RAM).

use std::collections::BTreeSet;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::error::{ModError, ModResult};
use crate::permissions::ModCapability;

/// Current `.hgmod` package format version supported by this build.
pub const MOD_PACKAGE_FORMAT_VERSION: u32 = 1;
/// Current HG Mod API version exposed to mods.
pub const MOD_API_VERSION: &str = "1.0.0";
/// Current HG Engine version reported for compatibility validation.
pub const HG_ENGINE_VERSION: &str = "0.10.0";

/// Default maximum installed/discovered mod count.
pub const DEFAULT_MAX_MODS: usize = 64;
/// Default maximum compressed `.hgmod` package size (`32 MiB`).
pub const DEFAULT_MAX_PACKAGE_BYTES: u64 = 32 * 1024 * 1024;
/// Default maximum uncompressed archive size (`64 MiB`).
pub const DEFAULT_MAX_UNCOMPRESSED_BYTES: u64 = 64 * 1024 * 1024;
/// Default maximum single archive entry size (`16 MiB`).
pub const DEFAULT_MAX_ENTRY_BYTES: u64 = 16 * 1024 * 1024;
/// Default maximum entry count per archive.
pub const DEFAULT_MAX_ARCHIVE_ENTRIES: usize = 512;
/// Default maximum compression ratio (uncompressed / compressed) for entries > 64 KiB.
pub const DEFAULT_MAX_COMPRESSION_RATIO: u64 = 100;
/// Default per-mod WASM linear memory ceiling (`16 MiB`).
pub const DEFAULT_WASM_MAX_MEMORY_BYTES: usize = 16 * 1024 * 1024;
/// Default per-mod WASM table element ceiling.
pub const DEFAULT_WASM_MAX_TABLE_ELEMENTS: usize = 1024;
/// Default WASM fuel budget per single guest invocation.
pub const DEFAULT_WASM_FUEL_PER_CALL: u64 = 1_000_000;
/// Hard upper ceiling for `wasm_fuel_per_call` to prevent unbounded execution via config.
pub const MAX_WASM_FUEL_PER_CALL: u64 = 100_000_000;
/// Default maximum WASM module binary size (`4 MiB`).
pub const DEFAULT_MAX_WASM_MODULE_BYTES: usize = 4 * 1024 * 1024;
/// Default bounded event queue depth.
pub const DEFAULT_EVENT_QUEUE_CAPACITY: usize = 256;
/// Default maximum recursive event dispatch depth.
pub const DEFAULT_MAX_EVENT_RECURSION: usize = 4;
/// Default maximum log messages accepted per mod per second/window.
pub const DEFAULT_MAX_MOD_LOGS_PER_WINDOW: usize = 64;

/// Central validated configuration controlling HG Mod Engine resource, security,
/// and runtime limits.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModEngineConfig {
    /// Optional root directory containing installed mod packages and private per-mod storage.
    pub mods_root: Option<PathBuf>,
    /// HG engine SemVer advertised for mod compatibility checks.
    pub engine_version: String,
    /// HG Mod API SemVer advertised for mod compatibility checks.
    pub mod_api_version: String,
    /// Maximum mods tracked simultaneously.
    pub max_mods: usize,
    /// Maximum compressed `.hgmod` archive size in bytes.
    pub max_package_bytes: u64,
    /// Maximum total extracted size across an entire archive in bytes.
    pub max_uncompressed_bytes: u64,
    /// Maximum uncompressed size of any single file inside a package.
    pub max_entry_bytes: u64,
    /// Maximum file/directory entries permitted in one package archive.
    pub max_archive_entries: usize,
    /// Maximum allowed decompression ratio (`uncompressed / compressed`) for non-tiny entries.
    pub max_compression_ratio: u64,
    /// Maximum raw `.wasm` binary size in bytes.
    pub max_wasm_module_bytes: usize,
    /// Maximum linear memory bytes allowed per WASM mod instance.
    pub wasm_max_memory_bytes: usize,
    /// Maximum table elements allowed per WASM mod instance.
    pub wasm_max_table_elements: usize,
    /// Fuel budget granted per individual WASM callback invocation.
    pub wasm_fuel_per_call: u64,
    /// Bounded queue capacity for controlled mod events.
    pub event_queue_capacity: usize,
    /// Maximum nested event dispatch depth (recursion protection).
    pub max_event_recursion: usize,
    /// Maximum host log lines accepted per mod per reset window.
    pub max_mod_logs_per_window: usize,
    /// Capabilities that the host policy permits mods to be granted (deny-by-default otherwise).
    pub allowed_capabilities: BTreeSet<ModCapability>,
    /// Whether unsigned local packages are permitted (must be explicitly opted in).
    pub allow_unsigned_local: bool,
    /// Trusted Ed25519 publisher public keys for signed `.hgmod` verification.
    #[serde(default)]
    pub trusted_signing_keys: Vec<crate::signing::ModTrustedKey>,
    /// Revoked signing key identifiers (always rejected even if listed as trusted).
    #[serde(default)]
    pub revoked_key_ids: BTreeSet<String>,
    /// Logical memory budget ceiling advertised to `hg-core::MemoryBudgetManager`.
    pub memory_budget_bytes: u64,
}

impl Default for ModEngineConfig {
    fn default() -> Self {
        let mut allowed = BTreeSet::new();
        allowed.insert(ModCapability::Log);
        allowed.insert(ModCapability::ReadOwnData);
        allowed.insert(ModCapability::WriteOwnData);
        allowed.insert(ModCapability::ReadDeclaredAssets);
        allowed.insert(ModCapability::RegisterModAssets);
        allowed.insert(ModCapability::SubscribeEvents);
        Self {
            mods_root: None,
            engine_version: HG_ENGINE_VERSION.to_owned(),
            mod_api_version: MOD_API_VERSION.to_owned(),
            max_mods: DEFAULT_MAX_MODS,
            max_package_bytes: DEFAULT_MAX_PACKAGE_BYTES,
            max_uncompressed_bytes: DEFAULT_MAX_UNCOMPRESSED_BYTES,
            max_entry_bytes: DEFAULT_MAX_ENTRY_BYTES,
            max_archive_entries: DEFAULT_MAX_ARCHIVE_ENTRIES,
            max_compression_ratio: DEFAULT_MAX_COMPRESSION_RATIO,
            max_wasm_module_bytes: DEFAULT_MAX_WASM_MODULE_BYTES,
            wasm_max_memory_bytes: DEFAULT_WASM_MAX_MEMORY_BYTES,
            wasm_max_table_elements: DEFAULT_WASM_MAX_TABLE_ELEMENTS,
            wasm_fuel_per_call: DEFAULT_WASM_FUEL_PER_CALL,
            event_queue_capacity: DEFAULT_EVENT_QUEUE_CAPACITY,
            max_event_recursion: DEFAULT_MAX_EVENT_RECURSION,
            max_mod_logs_per_window: DEFAULT_MAX_MOD_LOGS_PER_WINDOW,
            allowed_capabilities: allowed,
            // Fail-closed by default: unsigned local packages require explicit opt-in.
            allow_unsigned_local: false,
            trusted_signing_keys: Vec::new(),
            revoked_key_ids: BTreeSet::new(),
            memory_budget_bytes: 32 * 1024 * 1024,
        }
    }
}

impl ModEngineConfig {
    /// Validates every numeric bound and version string.
    pub fn validate(self) -> ModResult<Self> {
        semver::Version::parse(&self.engine_version).map_err(|e| ModError::InvalidConfig {
            field: "engine_version",
            message: e.to_string(),
        })?;
        semver::Version::parse(&self.mod_api_version).map_err(|e| ModError::InvalidConfig {
            field: "mod_api_version",
            message: e.to_string(),
        })?;
        if self.max_mods == 0 || self.max_mods > 1024 {
            return Err(ModError::InvalidConfig {
                field: "max_mods",
                message: "must be within 1..=1024".to_owned(),
            });
        }
        if self.max_package_bytes < 1024 {
            return Err(ModError::InvalidConfig {
                field: "max_package_bytes",
                message: "must be >= 1024 bytes".to_owned(),
            });
        }
        if self.max_uncompressed_bytes < self.max_entry_bytes || self.max_entry_bytes == 0 {
            return Err(ModError::InvalidConfig {
                field: "max_uncompressed_bytes",
                message: "must satisfy 0 < max_entry_bytes <= max_uncompressed_bytes".to_owned(),
            });
        }
        if self.max_archive_entries == 0 || self.max_archive_entries > 10_000 {
            return Err(ModError::InvalidConfig {
                field: "max_archive_entries",
                message: "must be within 1..=10000".to_owned(),
            });
        }
        if self.max_compression_ratio == 0 || self.max_compression_ratio > 1000 {
            return Err(ModError::InvalidConfig {
                field: "max_compression_ratio",
                message: "must be within 1..=1000".to_owned(),
            });
        }
        if self.max_wasm_module_bytes < 64 || self.max_wasm_module_bytes > 64 * 1024 * 1024 {
            return Err(ModError::InvalidConfig {
                field: "max_wasm_module_bytes",
                message: "must be within 64..=67108864 bytes".to_owned(),
            });
        }
        if self.wasm_max_memory_bytes < 64 * 1024 || self.wasm_max_memory_bytes > 256 * 1024 * 1024
        {
            return Err(ModError::InvalidConfig {
                field: "wasm_max_memory_bytes",
                message: "must be within 64 KiB..=256 MiB".to_owned(),
            });
        }
        if self.wasm_max_table_elements == 0 || self.wasm_max_table_elements > 65_536 {
            return Err(ModError::InvalidConfig {
                field: "wasm_max_table_elements",
                message: "must be within 1..=65536".to_owned(),
            });
        }
        if self.wasm_fuel_per_call == 0 || self.wasm_fuel_per_call > MAX_WASM_FUEL_PER_CALL {
            return Err(ModError::InvalidConfig {
                field: "wasm_fuel_per_call",
                message: format!("must be within 1..={MAX_WASM_FUEL_PER_CALL}"),
            });
        }
        if self.event_queue_capacity == 0 || self.event_queue_capacity > 65_536 {
            return Err(ModError::InvalidConfig {
                field: "event_queue_capacity",
                message: "must be within 1..=65536".to_owned(),
            });
        }
        if self.max_event_recursion == 0 || self.max_event_recursion > 32 {
            return Err(ModError::InvalidConfig {
                field: "max_event_recursion",
                message: "must be within 1..=32".to_owned(),
            });
        }
        if self.memory_budget_bytes == 0 {
            return Err(ModError::InvalidConfig {
                field: "memory_budget_bytes",
                message: "must be > 0".to_owned(),
            });
        }
        Ok(self)
    }
}
