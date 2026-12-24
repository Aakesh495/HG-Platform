//! # `hg-mod-engine` — HG Mod Engine
//!
//! Safe (`#![forbid(unsafe_code)]`), `LGPL-3.0-or-later` modular modding engine for the
//! HG Platform providing:
//! - Explicit lifecycle (`Discovered → Validated → Resolved → Prepared → Loaded → Active → Unloading → Unloaded`).
//! - Strict `.hgmod` v1 manifest schema (`#[serde(deny_unknown_fields)]`).
//! - Safe archive inspection, zip-bomb/symlink/reparse/Windows-name defenses, and atomic install.
//! - Deterministic SemVer dependency resolution (required, optional, conflicts, cycle paths).
//! - Deny-by-default capability permissions enforced at the host API boundary.
//! - Isolated per-mod storage and versioned configuration with migrations and corruption recovery.
//! - Dual execution model: data-driven [`DeclarativeRuntime`] and pure-Rust fuel/memory-limited
//!   [`WasmModRuntime`] (`wasmi`, zero WASI imports).
//! - Controlled, bounded, error-isolated typed event dispatcher.
//! - Namespaced `hg-resource` integration and `hg-networking` compatibility handshake adapter.
//! - Safe scoped hot reload with rollback and [`ModEngineSubsystem`] mounted into `hg-core`.
//!
//! ## Licensing Boundary
//! Licensed under `LGPL-3.0-or-later`. MIT-licensed launcher crates (`apps/hg-launcher`,
//! `crates/*`, `runtimes/hg-native-client`) must never depend on `hg-mod-engine`.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod archive;
pub mod config;
pub mod dependency;
pub mod diagnostics;
pub mod engine;
pub mod error;
pub mod events;
pub mod hot_reload;
pub mod identity;
pub mod lifecycle;
pub mod manifest;
pub mod networking;
pub mod package;
pub mod permissions;
pub mod resources;
pub mod runtime;
pub mod signing;
pub mod storage;

pub use archive::{
    is_symlink_or_reparse_point, read_and_validate_archive, resolve_confined_path, sha256_hex,
    validate_relative_package_path, verify_sha256, write_files_atomically, VerifiedArchiveSummary,
    COMPRESSION_RATIO_THRESHOLD_BYTES, MANIFEST_FILENAME,
};
pub use config::{
    ModEngineConfig, DEFAULT_EVENT_QUEUE_CAPACITY, DEFAULT_MAX_ARCHIVE_ENTRIES,
    DEFAULT_MAX_COMPRESSION_RATIO, DEFAULT_MAX_ENTRY_BYTES, DEFAULT_MAX_EVENT_RECURSION,
    DEFAULT_MAX_MODS, DEFAULT_MAX_MOD_LOGS_PER_WINDOW, DEFAULT_MAX_PACKAGE_BYTES,
    DEFAULT_MAX_UNCOMPRESSED_BYTES, DEFAULT_MAX_WASM_MODULE_BYTES, DEFAULT_WASM_FUEL_PER_CALL,
    DEFAULT_WASM_MAX_MEMORY_BYTES, DEFAULT_WASM_MAX_TABLE_ELEMENTS, HG_ENGINE_VERSION,
    MAX_WASM_FUEL_PER_CALL, MOD_API_VERSION, MOD_PACKAGE_FORMAT_VERSION,
};
pub use dependency::{resolve_dependencies, ResolutionPlan};
pub use diagnostics::{sanitize_mod_log, ModEngineDiagnosticsSnapshot, ModStatusSnapshot};
pub use engine::{ModEngine, ModEngineSubsystem, MOD_ENGINE_SUBSYSTEM_ID};
pub use error::{ModError, ModResult};
pub use events::{
    DispatchReport, EventDisposition, EventSubscription, EventSubscriptionId, ModEvent,
    ModEventDispatcher,
};
pub use hot_reload::{validate_hot_reload_eligibility, HotReloadReport};
pub use identity::{ModId, ModIdentity, ModVersion, ModVersionReq};
pub use lifecycle::{ModLifecycleEvent, ModState};
pub use manifest::{
    ModAssetDeclaration, ModConfigSchema, ModDependency, ModEntryPoints, ModManifest, ModMetadata,
    ModRuntimeKind, MAX_MANIFEST_BYTES,
};
pub use networking::{
    compute_mod_set_digest, ModCompatibilityList, ModCompatibilityVerdict, NetworkModEntry,
    MAX_MOD_HANDSHAKE_BYTES, MAX_MOD_HANDSHAKE_ENTRIES, MOD_NET_MAGIC, MOD_NET_VERSION,
};
pub use package::{
    compute_canonical_tree_digest, discover_packages, discover_packages_isolated, install_archive,
    uninstall_mod, DiscoveryOutcome, ModPackage,
};
pub use permissions::{ModCapability, ModPermissions};
pub use resources::{
    check_mod_asset_access, namespaced_asset_key, register_package_assets, unregister_mod_assets,
};
pub use runtime::declarative::DeclarativeRuntime;
#[cfg(feature = "wasm-runtime")]
pub use runtime::wasm::{create_shared_wasm_engine, WasmModRuntime, HOST_MODULE_NAME};
pub use runtime::{ModContext, ModRuntime, RuntimeUsageSnapshot};
pub use signing::{
    canonical_signing_message, sign_package_digest, verify_package_signature, ModSignatureEnvelope,
    ModTrustedKey, ED25519_PUBLIC_KEY_BYTES, ED25519_SIGNATURE_BYTES,
};
pub use storage::{
    ConfigMigrator, ModConfigFile, ModStorage, MAX_MOD_CONFIG_BYTES, MAX_MOD_DATA_FILE_BYTES,
};
