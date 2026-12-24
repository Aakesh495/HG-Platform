//! Stable resource identity, normalized logical paths, categories, and typed handles.
//!
//! ## Identity Strategy
//! - [`AssetId`] is a deterministic 128-bit digest derived from the SHA-256 of the normalized
//!   logical asset key (e.g., `"textures/stone.png"`), **never** an absolute OS path.
//! - [`AssetHandle<T>`] pairs a dense `slot: u32` with a `NonZeroU32` generation and an
//!   `expected_version: u64` snapshot so callers can detect both **stale released handles**
//!   and **reloaded newer versions**.

use std::fmt;
use std::hash::{Hash, Hasher};
use std::marker::PhantomData;
use std::num::NonZeroU32;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{ResourceError, ResourceResult};

/// Deterministic 128-bit resource identifier derived from a normalized logical asset key.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct AssetId(pub [u8; 16]);

impl AssetId {
    /// Derives a stable [`AssetId`] from a normalized logical key string.
    pub fn from_logical_key(key: &str) -> ResourceResult<Self> {
        let normalized = normalize_logical_path(key)?;
        let digest = Sha256::digest(normalized.as_bytes());
        let mut id = [0u8; 16];
        id.copy_from_slice(&digest[..16]);
        Ok(Self(id))
    }

    /// Creates an [`AssetId`] directly from raw 16 bytes.
    pub const fn from_bytes(bytes: [u8; 16]) -> Self {
        Self(bytes)
    }

    /// Returns a lowercase hex representation suitable for diagnostics and logs.
    pub fn to_hex(self) -> String {
        hex::encode(self.0)
    }
}

impl fmt::Debug for AssetId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "AssetId({})", self.to_hex())
    }
}

impl fmt::Display for AssetId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

/// Normalizes a logical asset path (forward slashes, lowercase extension preserved as-is,
/// rejecting empty strings, absolute prefixes, drive letters, NUL bytes, and `..` segments).
pub fn normalize_logical_path(raw: &str) -> ResourceResult<String> {
    if raw.is_empty() || raw.contains('\0') {
        return Err(ResourceError::UnsafePath(
            "logical path must be non-empty and contain no NUL bytes".to_owned(),
        ));
    }
    let replaced = raw.replace('\\', "/");
    if replaced.starts_with('/') || replaced.contains(':') {
        return Err(ResourceError::UnsafePath(
            "logical path must be relative without drive prefixes".to_owned(),
        ));
    }
    let mut parts = Vec::new();
    for seg in replaced.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err(ResourceError::UnsafePath(
                "logical path traversal ('..') is forbidden".to_owned(),
            ));
        }
        parts.push(seg);
    }
    if parts.is_empty() {
        return Err(ResourceError::UnsafePath(
            "logical path resolves to empty".to_owned(),
        ));
    }
    Ok(parts.join("/"))
}

/// Broad engine resource categories supported by the extensible type registry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResourceKind {
    // Graphics
    /// Image texture asset.
    Texture,
    /// Geometry mesh asset.
    Mesh,
    /// Composite model referencing meshes and materials.
    Model,
    /// Surface material referencing textures and shaders.
    Material,
    /// Compiled or linked shader program.
    ShaderProgram,
    /// Raw shader source text.
    ShaderSource,
    // Audio
    /// Audio clip sample data.
    AudioClip,
    /// Short sound effect asset.
    SoundEffect,
    /// Streaming music metadata.
    MusicMetadata,
    // World
    /// World configuration JSON/TOML metadata.
    WorldConfig,
    /// Environment lighting/fog/sky configuration.
    EnvironmentData,
    /// Terrain height/material metadata.
    TerrainMetadata,
    /// Procedural world-generation configuration.
    WorldGenConfig,
    // General
    /// Font asset bytes.
    Font,
    /// Raw decoded/encoded image bytes.
    Image,
    /// Generic configuration document.
    Config,
    /// Localization string table.
    Localization,
    /// Structured metadata document.
    Metadata,
    /// Opaque binary blob.
    Binary,
}

/// Strongly typed, generational, reload-versioned handle into [`crate::registry::ResourceRegistry`].
pub struct AssetHandle<T> {
    asset_id: AssetId,
    slot: u32,
    generation: NonZeroU32,
    version: u64,
    _marker: PhantomData<fn() -> T>,
}

impl<T> AssetHandle<T> {
    /// Constructs a typed handle from explicit parts.
    pub const fn from_parts(
        asset_id: AssetId,
        slot: u32,
        generation: NonZeroU32,
        version: u64,
    ) -> Self {
        Self {
            asset_id,
            slot,
            generation,
            version,
            _marker: PhantomData,
        }
    }

    /// Returns the stable [`AssetId`].
    pub const fn asset_id(&self) -> AssetId {
        self.asset_id
    }

    /// Returns the slot index.
    pub const fn slot(&self) -> u32 {
        self.slot
    }

    /// Returns the non-zero slot generation distinguishing reused slots.
    pub const fn generation(&self) -> NonZeroU32 {
        self.generation
    }

    /// Returns the resource version observed when this handle was issued.
    pub const fn version(&self) -> u64 {
        self.version
    }

    /// Erases the compile-time marker type `T` into an untyped handle metadata tuple.
    pub const fn untyped(&self) -> UntypedHandle {
        UntypedHandle {
            asset_id: self.asset_id,
            slot: self.slot,
            generation: self.generation,
            version: self.version,
        }
    }
}

/// Untyped copy of handle coordinates for dependency tracking and diagnostics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct UntypedHandle {
    /// Stable asset identifier.
    pub asset_id: AssetId,
    /// Registry slot index.
    pub slot: u32,
    /// Non-zero slot generation.
    pub generation: NonZeroU32,
    /// Resource version at handle creation time.
    pub version: u64,
}

impl<T> Clone for AssetHandle<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for AssetHandle<T> {}

impl<T> PartialEq for AssetHandle<T> {
    fn eq(&self, other: &Self) -> bool {
        self.asset_id == other.asset_id
            && self.slot == other.slot
            && self.generation == other.generation
            && self.version == other.version
    }
}

impl<T> Eq for AssetHandle<T> {}

impl<T> Hash for AssetHandle<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.asset_id.hash(state);
        self.slot.hash(state);
        self.generation.hash(state);
        self.version.hash(state);
    }
}

impl<T> fmt::Debug for AssetHandle<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AssetHandle")
            .field("asset_id", &self.asset_id)
            .field("slot", &self.slot)
            .field("generation", &self.generation)
            .field("version", &self.version)
            .finish()
    }
}

/// Lifecycle state of a registered resource.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetLoadState {
    /// Registered metadata only; payload not yet loaded.
    Unloaded,
    /// Background load is queued or running.
    Loading,
    /// Valid decoded payload is live and accessible.
    Loaded,
    /// Most recent load or reload attempt failed.
    Failed,
    /// Evicted from CPU cache (metadata retained for reload).
    Evicted,
}
