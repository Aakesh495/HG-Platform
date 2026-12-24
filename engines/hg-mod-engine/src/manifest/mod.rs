//! Strict versioned `.hgmod` v1 manifest schema (`deny_unknown_fields`).

use std::collections::{BTreeMap, BTreeSet};

use hg_resource::ResourceKind;
use serde::{Deserialize, Serialize};

use crate::archive::validate_relative_package_path;
use crate::config::MOD_PACKAGE_FORMAT_VERSION;
use crate::error::{ModError, ModResult};
use crate::identity::{ModId, ModIdentity, ModVersion, ModVersionReq};
use crate::permissions::ModCapability;

/// Maximum raw manifest JSON file size (`256 KiB`).
pub const MAX_MANIFEST_BYTES: usize = 256 * 1024;
/// Maximum display name length in bytes.
pub const MAX_DISPLAY_NAME_LEN: usize = 128;
/// Maximum description length in bytes.
pub const MAX_DESCRIPTION_LEN: usize = 1024;
/// Maximum declared dependencies or conflicts per manifest.
pub const MAX_DECLARED_DEPS: usize = 64;
/// Maximum declared assets per manifest.
pub const MAX_DECLARED_ASSETS: usize = 512;
/// Maximum integrity hash entries per manifest.
pub const MAX_INTEGRITY_ENTRIES: usize = 512;

/// Execution runtime model declared by a mod package.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModRuntimeKind {
    /// Restricted data-driven mod (no executable code).
    Declarative,
    /// Sandboxed pure-Rust `wasmi` WebAssembly module (fuel & memory limited, no WASI).
    Wasm,
}

/// Human-readable package metadata (never trusted for privilege decisions).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModMetadata {
    /// Short display title.
    pub name: String,
    /// Author or publisher string.
    pub author: String,
    /// Plain-text summary.
    pub description: String,
    /// SPDX license identifier or expression (e.g., `"MIT"`, `"LGPL-3.0-or-later"`).
    pub license: String,
}

/// Dependency or conflict edge declared in a manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModDependency {
    /// Target mod identifier.
    pub id: ModId,
    /// SemVer constraint required (or conflicting).
    pub version: ModVersionReq,
    /// Optional human-readable reason.
    #[serde(default)]
    pub reason: Option<String>,
}

/// Declared namespaced asset included inside the mod package.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModAssetDeclaration {
    /// Package-relative logical path (must stay confined beneath package root).
    pub path: String,
    /// Engine resource category.
    pub kind: ResourceKind,
}

/// Configuration schema definition embedded in the manifest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModConfigSchema {
    /// Monotonically increasing configuration schema version (`>= 1`).
    pub schema_version: u32,
    /// Default configuration JSON object.
    #[serde(default)]
    pub defaults: BTreeMap<String, serde_json::Value>,
    /// Allowed top-level configuration keys (strict rejection of unknown keys on load).
    #[serde(default)]
    pub allowed_keys: BTreeSet<String>,
}

/// Entry-point specification matching [`ModRuntimeKind`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModEntryPoints {
    /// Relative path to the `.wasm` module (required for `wasm`, forbidden for `declarative`).
    #[serde(default)]
    pub wasm_module: Option<String>,
    /// Event names this mod requests to subscribe to (checked against allowlist).
    #[serde(default)]
    pub event_subscriptions: BTreeSet<String>,
    /// Optional declarative data records (JSON key-value payloads for data-driven mods).
    #[serde(default)]
    pub declarative_content: BTreeMap<String, serde_json::Value>,
}

/// Strictly validated `.hgmod` v1 package manifest.
///
/// Uses `#[serde(deny_unknown_fields)]` to reject unexpected or spoofed keys.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModManifest {
    /// Package format schema version (must equal [`MOD_PACKAGE_FORMAT_VERSION`]).
    pub format_version: u32,
    /// Globally unique mod identifier.
    pub id: ModId,
    /// Exact semantic version.
    pub version: ModVersion,
    /// Human-readable metadata and SPDX license.
    pub metadata: ModMetadata,
    /// Compatible HG Engine SemVer range.
    pub engine_version: ModVersionReq,
    /// Compatible HG Mod API SemVer range.
    pub mod_api_version: ModVersionReq,
    /// Selected sandbox runtime kind.
    pub runtime: ModRuntimeKind,
    /// Required dependencies (must resolve or load fails).
    #[serde(default)]
    pub dependencies: Vec<ModDependency>,
    /// Optional dependencies (validated when present, skipped if absent).
    #[serde(default)]
    pub optional_dependencies: Vec<ModDependency>,
    /// Explicit mod incompatibilities.
    #[serde(default)]
    pub conflicts: Vec<ModDependency>,
    /// Explicit capability requests (validated against host allowlist; deny-by-default).
    #[serde(default)]
    pub permissions: BTreeSet<ModCapability>,
    /// Declared package assets registered under `<mod_id>:<path>`.
    #[serde(default)]
    pub assets: Vec<ModAssetDeclaration>,
    /// Entry-point definitions.
    #[serde(default)]
    pub entry_points: ModEntryPoints,
    /// Optional versioned configuration schema.
    #[serde(default)]
    pub config_schema: Option<ModConfigSchema>,
    /// Per-file SHA-256 lowercase hex integrity digests keyed by normalized relative path.
    #[serde(default)]
    pub integrity: BTreeMap<String, String>,
    /// Whether this mod declares itself compatible with safe hot reload.
    #[serde(default)]
    pub hot_reloadable: bool,
    /// Whether multiplayer clients/servers require this mod to match exactly.
    #[serde(default = "default_true")]
    pub network_required: bool,
}

const fn default_true() -> bool {
    true
}

impl ModManifest {
    /// Parses raw UTF-8 JSON bytes into a strictly validated [`ModManifest`].
    pub fn from_json_bytes(bytes: &[u8]) -> ModResult<Self> {
        if bytes.len() > MAX_MANIFEST_BYTES {
            return Err(ModError::InvalidManifest(format!(
                "manifest size {} exceeds limit {MAX_MANIFEST_BYTES} bytes",
                bytes.len()
            )));
        }
        let manifest: Self = serde_json::from_slice(bytes)
            .map_err(|e| ModError::InvalidManifest(format!("strict JSON parse failed: {e}")))?;
        manifest.validate()?;
        Ok(manifest)
    }

    /// Canonical [`ModIdentity`] of this package.
    pub fn identity(&self) -> ModIdentity {
        ModIdentity::new(self.id.clone(), self.version.clone())
    }

    /// Runs full structural, semantic, path, and self-consistency validation.
    pub fn validate(&self) -> ModResult<()> {
        if self.format_version != MOD_PACKAGE_FORMAT_VERSION {
            return Err(ModError::UnsupportedFormatVersion {
                found: self.format_version,
                expected: MOD_PACKAGE_FORMAT_VERSION,
            });
        }
        if self.metadata.name.trim().is_empty() || self.metadata.name.len() > MAX_DISPLAY_NAME_LEN {
            return Err(ModError::InvalidManifest(
                "metadata.name must be non-empty and <= 128 bytes".to_owned(),
            ));
        }
        if self.metadata.author.trim().is_empty()
            || self.metadata.author.len() > MAX_DISPLAY_NAME_LEN
        {
            return Err(ModError::InvalidManifest(
                "metadata.author must be non-empty and <= 128 bytes".to_owned(),
            ));
        }
        if self.metadata.description.len() > MAX_DESCRIPTION_LEN {
            return Err(ModError::InvalidManifest(
                "metadata.description exceeds 1024 bytes".to_owned(),
            ));
        }
        if self.metadata.license.trim().is_empty() || self.metadata.license.len() > 128 {
            return Err(ModError::InvalidManifest(
                "metadata.license must be a non-empty SPDX string <= 128 bytes".to_owned(),
            ));
        }
        if self.dependencies.len() > MAX_DECLARED_DEPS
            || self.optional_dependencies.len() > MAX_DECLARED_DEPS
            || self.conflicts.len() > MAX_DECLARED_DEPS
        {
            return Err(ModError::InvalidManifest(format!(
                "dependency/conflict list exceeds limit {MAX_DECLARED_DEPS}"
            )));
        }
        if self.assets.len() > MAX_DECLARED_ASSETS {
            return Err(ModError::InvalidManifest(format!(
                "asset list exceeds limit {MAX_DECLARED_ASSETS}"
            )));
        }
        if self.integrity.len() > MAX_INTEGRITY_ENTRIES {
            return Err(ModError::InvalidManifest(format!(
                "integrity entry count exceeds limit {MAX_INTEGRITY_ENTRIES}"
            )));
        }

        // Reject self-dependencies and duplicate entries across dep lists.
        let mut seen_deps = BTreeSet::new();
        for dep in self
            .dependencies
            .iter()
            .chain(self.optional_dependencies.iter())
        {
            if dep.id == self.id {
                return Err(ModError::InvalidManifest(format!(
                    "mod '{}' cannot depend on itself",
                    self.id
                )));
            }
            if !seen_deps.insert(dep.id.clone()) {
                return Err(ModError::InvalidManifest(format!(
                    "duplicate dependency declaration for '{}' in '{}'",
                    dep.id, self.id
                )));
            }
        }
        for c in &self.conflicts {
            if c.id == self.id {
                return Err(ModError::InvalidManifest(format!(
                    "mod '{}' cannot conflict with itself",
                    self.id
                )));
            }
        }

        // Runtime-specific entry point rules.
        match self.runtime {
            ModRuntimeKind::Declarative => {
                if self.entry_points.wasm_module.is_some() {
                    return Err(ModError::InvalidManifest(
                        "declarative mods must not specify entryPoints.wasmModule".to_owned(),
                    ));
                }
            }
            ModRuntimeKind::Wasm => {
                let wasm_path = self.entry_points.wasm_module.as_deref().ok_or_else(|| {
                    ModError::InvalidManifest(
                        "wasm mods must specify entryPoints.wasmModule".to_owned(),
                    )
                })?;
                let normalized = validate_relative_package_path(wasm_path)?;
                if !normalized.to_ascii_lowercase().ends_with(".wasm") {
                    return Err(ModError::InvalidManifest(
                        "entryPoints.wasmModule must end with '.wasm'".to_owned(),
                    ));
                }
            }
        }

        // Validate declared asset paths & case-insensitive uniqueness.
        let mut asset_keys = BTreeSet::new();
        for asset in &self.assets {
            let norm = validate_relative_package_path(&asset.path)?;
            let key = norm.to_ascii_lowercase();
            if !asset_keys.insert(key) {
                return Err(ModError::InvalidManifest(format!(
                    "duplicate or case-colliding asset declaration '{}'",
                    asset.path
                )));
            }
        }

        // Validate config schema consistency.
        if let Some(ref schema) = self.config_schema {
            if schema.schema_version == 0 {
                return Err(ModError::InvalidManifest(
                    "configSchema.schemaVersion must be >= 1".to_owned(),
                ));
            }
            if !schema.allowed_keys.is_empty() {
                for key in schema.defaults.keys() {
                    if !schema.allowed_keys.contains(key) {
                        return Err(ModError::InvalidManifest(format!(
                            "config default key '{key}' is not listed in allowedKeys"
                        )));
                    }
                }
            }
        }

        // Validate integrity map paths & SHA-256 hex strings.
        for (path, digest) in &self.integrity {
            let _ = validate_relative_package_path(path)?;
            if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(ModError::InvalidManifest(format!(
                    "invalid SHA-256 digest for integrity entry '{path}'"
                )));
            }
        }

        // Validate control characters out of display metadata & event names.
        for ev in &self.entry_points.event_subscriptions {
            if ev.is_empty() || ev.len() > 64 || ev.chars().any(char::is_control) {
                return Err(ModError::InvalidManifest(format!(
                    "invalid event subscription name '{ev}'"
                )));
            }
        }

        Ok(())
    }

    /// Checks HG engine and HG Mod API version compatibility against host versions.
    pub fn check_host_compatibility(
        &self,
        engine_version: &str,
        mod_api_version: &str,
    ) -> ModResult<()> {
        let eng = ModVersion::parse(engine_version)?;
        let api = ModVersion::parse(mod_api_version)?;
        if !self.engine_version.matches(&eng) {
            return Err(ModError::IncompatibleVersion {
                mod_id: self.id.clone(),
                reason: format!(
                    "requires HG Engine {}, host is {engine_version}",
                    self.engine_version
                ),
            });
        }
        if !self.mod_api_version.matches(&api) {
            return Err(ModError::IncompatibleVersion {
                mod_id: self.id.clone(),
                reason: format!(
                    "requires HG Mod API {}, host is {mod_api_version}",
                    self.mod_api_version
                ),
            });
        }
        Ok(())
    }
}
