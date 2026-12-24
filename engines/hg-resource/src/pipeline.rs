//! Modular resource import pipeline with format detection, content hashing, and validation.

use std::any::Any;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{ResourceError, ResourceResult};
use crate::identity::{AssetId, ResourceKind};

/// Computes lowercase SHA-256 hex digest of raw asset bytes.
pub fn content_sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// Extracts lowercased file extension without leading dot (empty string if none).
pub fn extension_of(logical_path: &str) -> String {
    logical_path
        .rsplit('/')
        .next()
        .and_then(|name| name.rsplit_once('.'))
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default()
}

/// Extracted metadata stored alongside every imported/decoded resource.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportedMetadata {
    /// Stable resource identifier.
    pub asset_id: AssetId,
    /// Normalized logical path (never an absolute OS path).
    pub logical_path: String,
    /// Resource category.
    pub kind: ResourceKind,
    /// Format extension detected at import time.
    pub format: String,
    /// SHA-256 content hash of raw input bytes.
    pub content_hash: String,
    /// Raw byte length of the source asset.
    pub raw_size_bytes: u64,
    /// Schema/importer version number.
    pub format_version: u32,
}

/// Type-erased decoded CPU resource produced by a [`ResourceImporter`].
pub struct DecodedPayload {
    /// Concrete decoded asset boxed for type-checked retrieval.
    pub data: Box<dyn Any + Send + Sync>,
    /// Rust `type_name::<T>()` recorded for mismatch diagnostics.
    pub type_name: &'static str,
    /// Estimated CPU memory footprint in bytes.
    pub cpu_bytes: u64,
    /// Content hash of the source bytes.
    pub content_hash: String,
    /// Importer format version.
    pub format_version: u32,
}

/// Modular importer converting validated raw bytes into a typed CPU payload.
pub trait ResourceImporter: Send + Sync + 'static {
    /// Resource kind handled by this importer.
    fn kind(&self) -> ResourceKind;
    /// File extensions accepted (lowercased, without dots). Empty slice accepts any extension.
    fn extensions(&self) -> &'static [&'static str];
    /// Format schema version emitted by this importer.
    fn format_version(&self) -> u32 {
        1
    }
    /// Decodes and validates raw source bytes.
    fn import(&self, asset_id: AssetId, raw_bytes: &[u8]) -> ResourceResult<DecodedPayload>;
}

/// Built-in importer preserving validated raw binary bytes.
pub struct BinaryImporter {
    kind: ResourceKind,
}

impl BinaryImporter {
    /// Creates a binary importer for the given [`ResourceKind`].
    pub const fn new(kind: ResourceKind) -> Self {
        Self { kind }
    }
}

impl ResourceImporter for BinaryImporter {
    fn kind(&self) -> ResourceKind {
        self.kind
    }

    fn extensions(&self) -> &'static [&'static str] {
        &[]
    }

    fn import(&self, _asset_id: AssetId, raw_bytes: &[u8]) -> ResourceResult<DecodedPayload> {
        let data = raw_bytes.to_vec();
        Ok(DecodedPayload {
            cpu_bytes: data.len() as u64,
            type_name: std::any::type_name::<Vec<u8>>(),
            data: Box::new(data),
            content_hash: content_sha256_hex(raw_bytes),
            format_version: self.format_version(),
        })
    }
}

/// Built-in importer validating strict UTF-8 text resources (shaders, localization, configs).
pub struct TextUtf8Importer {
    kind: ResourceKind,
    exts: &'static [&'static str],
}

impl TextUtf8Importer {
    /// Creates a UTF-8 text importer for `kind` and accepted extensions.
    pub const fn new(kind: ResourceKind, exts: &'static [&'static str]) -> Self {
        Self { kind, exts }
    }
}

impl ResourceImporter for TextUtf8Importer {
    fn kind(&self) -> ResourceKind {
        self.kind
    }

    fn extensions(&self) -> &'static [&'static str] {
        self.exts
    }

    fn import(&self, asset_id: AssetId, raw_bytes: &[u8]) -> ResourceResult<DecodedPayload> {
        let text = std::str::from_utf8(raw_bytes)
            .map_err(|e| ResourceError::DecodeFailed {
                asset_id,
                message: format!("invalid UTF-8: {e}"),
            })?
            .to_owned();
        Ok(DecodedPayload {
            cpu_bytes: text.len() as u64,
            type_name: std::any::type_name::<String>(),
            data: Box::new(text),
            content_hash: content_sha256_hex(raw_bytes),
            format_version: self.format_version(),
        })
    }
}

/// Built-in JSON importer validating structured metadata/configuration assets without executing code.
pub struct JsonImporter<T: for<'de> Deserialize<'de> + Send + Sync + 'static> {
    kind: ResourceKind,
    _marker: std::marker::PhantomData<fn() -> T>,
}

impl<T: for<'de> Deserialize<'de> + Send + Sync + 'static> Default for JsonImporter<T> {
    fn default() -> Self {
        Self::new(ResourceKind::Config)
    }
}

impl<T: for<'de> Deserialize<'de> + Send + Sync + 'static> JsonImporter<T> {
    /// Creates a typed JSON importer for `kind`.
    pub const fn new(kind: ResourceKind) -> Self {
        Self {
            kind,
            _marker: std::marker::PhantomData,
        }
    }
}

impl<T: for<'de> Deserialize<'de> + Send + Sync + 'static> ResourceImporter for JsonImporter<T> {
    fn kind(&self) -> ResourceKind {
        self.kind
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["json"]
    }

    fn import(&self, asset_id: AssetId, raw_bytes: &[u8]) -> ResourceResult<DecodedPayload> {
        let value: T =
            serde_json::from_slice(raw_bytes).map_err(|e| ResourceError::DecodeFailed {
                asset_id,
                message: format!("invalid JSON: {e}"),
            })?;
        Ok(DecodedPayload {
            cpu_bytes: (raw_bytes.len() + std::mem::size_of::<T>()) as u64,
            type_name: std::any::type_name::<T>(),
            data: Box::new(value),
            content_hash: content_sha256_hex(raw_bytes),
            format_version: self.format_version(),
        })
    }
}
