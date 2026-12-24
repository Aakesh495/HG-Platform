//! # `hg-resource` — HG Resource Engine
//!
//! Safe (`#![forbid(unsafe_code)]`), `LGPL-3.0-or-later` centralized asset management runtime
//! providing stable content/path identity, typed generational/versioned handles, confined I/O,
//! modular importers, size-aware LRU caching with pin protection, dependency graphs with cycle
//! detection, bounded async loading via `hg_core::WorkerPool`, opt-in hot reloading, and
//! diagnostics integrated with `hg-core` and `hg-performance`.
//!
//! ## Licensing Boundary
//! Licensed under `LGPL-3.0-or-later`. MIT-licensed launcher crates (`apps/hg-launcher`,
//! `crates/*`, `runtimes/hg-native-client`) must never depend on `hg-resource`.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod cache;
pub mod diagnostics;
pub mod error;
pub mod graph;
pub mod hot_reload;
pub mod identity;
pub mod integration;
pub mod pipeline;
pub mod registry;
pub mod runtime;
pub mod security;

pub use cache::{CacheStats, ResourceCachePolicy, DEFAULT_CACHE_BUDGET_BYTES};
pub use diagnostics::ResourceDiagnosticsSnapshot;
pub use error::{ResourceError, ResourceResult};
pub use graph::{ResourceDependencyGraph, DEFAULT_MAX_DEPENDENCY_DEPTH};
pub use hot_reload::{HotReloadConfig, HotReloadWatcher};
pub use identity::{
    normalize_logical_path, AssetHandle, AssetId, AssetLoadState, ResourceKind, UntypedHandle,
};
pub use integration::{ResourceEngineSubsystem, RESOURCE_ENGINE_SUBSYSTEM_ID};
pub use pipeline::{
    content_sha256_hex, extension_of, BinaryImporter, DecodedPayload, ImportedMetadata,
    JsonImporter, ResourceImporter, TextUtf8Importer,
};
pub use registry::ResourceRegistry;
pub use runtime::{AsyncResourceRuntime, CompletedAssetLoad, LoadRequest};
pub use security::{ConfinedAssetRoot, DEFAULT_MAX_FILE_BYTES};
