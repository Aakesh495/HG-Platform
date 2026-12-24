//! Strict versioned script manifest schema (`#[serde(deny_unknown_fields)]`).

use std::collections::{BTreeMap, BTreeSet};

use hg_mod_engine::validate_relative_package_path;
use serde::{Deserialize, Serialize};

use crate::api::check_script_api_compatibility;
use crate::config::{
    MAX_SCRIPT_FUEL_PER_CALL, MAX_WASM_MEMORY_BYTES, SCRIPT_MANIFEST_FORMAT_VERSION,
};
use crate::error::{ScriptError, ScriptResult};
use crate::permissions::ScriptCapability;
use crate::script::{ScriptId, ScriptPriority, ScriptVersion, ScriptVersionReq};

/// Maximum accepted raw manifest JSON bytes (`128 KiB`).
pub const MAX_SCRIPT_MANIFEST_BYTES: usize = 128 * 1024;
/// Maximum display name/author length in bytes.
pub const MAX_SCRIPT_META_STR_LEN: usize = 128;
/// Maximum description length in bytes.
pub const MAX_SCRIPT_DESCRIPTION_LEN: usize = 1024;
/// Maximum optional script dependencies declared in one manifest.
pub const MAX_SCRIPT_DEPS: usize = 32;
/// Maximum declared resource lookup keys per script.
pub const MAX_SCRIPT_RESOURCES: usize = 128;
/// Maximum declared event subscriptions per script.
pub const MAX_SCRIPT_EVENTS: usize = 64;

/// Execution backend kind declared by a script manifest.
///
/// Only pure-Rust `wasmi` WebAssembly is supported in Phase 11; an optional text scripting
/// backend is intentionally deferred behind [`crate::ScriptRuntime`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScriptRuntimeKind {
    /// Sandboxed pure-Rust `wasmi` WebAssembly module (zero WASI imports).
    Wasm,
}

/// Human-readable script metadata (never trusted for privilege decisions).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScriptMetadata {
    /// Display name.
    pub name: String,
    /// Author or publisher string.
    pub author: String,
    /// Plain-text description.
    pub description: String,
    /// Optional SPDX license identifier.
    #[serde(default)]
    pub license: Option<String>,
}

/// Optional script dependency edge (strict SemVer constraint).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScriptDependency {
    /// Target script ID.
    pub id: ScriptId,
    /// SemVer constraint.
    pub version: ScriptVersionReq,
    /// Optional note explaining why the dependency is used.
    #[serde(default)]
    pub reason: Option<String>,
}

/// Requested execution limits for a script (clamped against host configuration).
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScriptExecutionLimits {
    /// Optional requested fuel budget per invocation (cannot exceed host limit).
    #[serde(default)]
    pub max_fuel_per_call: Option<u64>,
    /// Optional requested linear memory ceiling in bytes (cannot exceed host limit).
    #[serde(default)]
    pub max_memory_bytes: Option<usize>,
    /// Optional requested table element limit (cannot exceed host limit).
    #[serde(default)]
    pub max_table_elements: Option<usize>,
    /// Requested scheduling priority bucket.
    #[serde(default)]
    pub priority: ScriptPriority,
}

/// Versioned configuration schema declared inside a script manifest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScriptConfigSchema {
    /// Monotonically increasing schema version (`>= 1`).
    pub schema_version: u32,
    /// Default key-value entries.
    #[serde(default)]
    pub defaults: BTreeMap<String, serde_json::Value>,
    /// Allowed configuration keys (rejects unknown keys when non-empty).
    #[serde(default)]
    pub allowed_keys: BTreeSet<String>,
}

/// Strictly validated script manifest (`formatVersion = 1`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScriptManifest {
    /// Format version (must equal [`SCRIPT_MANIFEST_FORMAT_VERSION`]).
    pub format_version: u32,
    /// Globally unique script identifier.
    pub id: ScriptId,
    /// Exact semantic version.
    pub version: ScriptVersion,
    /// Human-readable metadata.
    pub metadata: ScriptMetadata,
    /// Execution runtime backend (`wasm`).
    pub runtime: ScriptRuntimeKind,
    /// Normalized relative path to the `.wasm` entry module.
    pub entry_module: String,
    /// Required HG Engine version range.
    pub engine_version: ScriptVersionReq,
    /// Required HG Script API (`hg_script_v1`) version range.
    pub script_api_version: ScriptVersionReq,
    /// Explicit requested capability set (deny-by-default).
    #[serde(default)]
    pub permissions: BTreeSet<ScriptCapability>,
    /// Declared event topics this script may subscribe to.
    #[serde(default)]
    pub event_subscriptions: BTreeSet<String>,
    /// Declared approved logical resource keys this script may query.
    #[serde(default)]
    pub resource_dependencies: BTreeSet<String>,
    /// Optional script dependencies.
    #[serde(default)]
    pub optional_dependencies: Vec<ScriptDependency>,
    /// Optional execution budget overrides (always bounded by host policy).
    #[serde(default)]
    pub execution_limits: ScriptExecutionLimits,
    /// Optional versioned configuration schema.
    #[serde(default)]
    pub config_schema: Option<ScriptConfigSchema>,
    /// Whether this script declares itself eligible for controlled hot reload.
    #[serde(default)]
    pub hot_reloadable: bool,
}

impl ScriptManifest {
    /// Parses UTF-8 JSON bytes into a strictly validated [`ScriptManifest`].
    pub fn from_json_bytes(bytes: &[u8]) -> ScriptResult<Self> {
        if bytes.len() > MAX_SCRIPT_MANIFEST_BYTES {
            return Err(ScriptError::InvalidManifest(format!(
                "manifest size {} exceeds limit {MAX_SCRIPT_MANIFEST_BYTES} bytes",
                bytes.len()
            )));
        }
        let manifest: Self = serde_json::from_slice(bytes)
            .map_err(|e| ScriptError::InvalidManifest(format!("strict JSON parse failed: {e}")))?;
        manifest.validate()?;
        Ok(manifest)
    }

    /// Runs full structural, path, dependency, limit, and secret-key validation.
    pub fn validate(&self) -> ScriptResult<()> {
        if self.format_version != SCRIPT_MANIFEST_FORMAT_VERSION {
            return Err(ScriptError::UnsupportedFormatVersion {
                found: self.format_version,
                expected: SCRIPT_MANIFEST_FORMAT_VERSION,
            });
        }
        if self.metadata.name.trim().is_empty()
            || self.metadata.name.len() > MAX_SCRIPT_META_STR_LEN
            || self.metadata.name.chars().any(char::is_control)
        {
            return Err(ScriptError::InvalidManifest(
                "metadata.name must be non-empty, <= 128 bytes, and contain no control characters"
                    .to_owned(),
            ));
        }
        if self.metadata.author.trim().is_empty()
            || self.metadata.author.len() > MAX_SCRIPT_META_STR_LEN
            || self.metadata.author.chars().any(char::is_control)
        {
            return Err(ScriptError::InvalidManifest(
                "metadata.author must be non-empty, <= 128 bytes, and contain no control characters"
                    .to_owned(),
            ));
        }
        if self.metadata.description.len() > MAX_SCRIPT_DESCRIPTION_LEN {
            return Err(ScriptError::InvalidManifest(
                "metadata.description exceeds 1024 bytes".to_owned(),
            ));
        }
        if let Some(ref lic) = self.metadata.license {
            if lic.trim().is_empty() || lic.len() > MAX_SCRIPT_META_STR_LEN {
                return Err(ScriptError::InvalidManifest(
                    "metadata.license must be non-empty and <= 128 bytes".to_owned(),
                ));
            }
        }

        // Entry module path validation (must stay relative and end in .wasm).
        let norm_entry = validate_relative_package_path(&self.entry_module)
            .map_err(|e| ScriptError::InvalidManifest(format!("invalid entryModule: {e}")))?;
        if !norm_entry.to_ascii_lowercase().ends_with(".wasm") {
            return Err(ScriptError::InvalidManifest(
                "entryModule must end with '.wasm'".to_owned(),
            ));
        }

        // Limits sanity check before any resource allocation.
        if let Some(fuel) = self.execution_limits.max_fuel_per_call {
            if fuel == 0 || fuel > MAX_SCRIPT_FUEL_PER_CALL {
                return Err(ScriptError::InvalidManifest(format!(
                    "executionLimits.maxFuelPerCall must be within 1..={MAX_SCRIPT_FUEL_PER_CALL}"
                )));
            }
        }
        if let Some(mem) = self.execution_limits.max_memory_bytes {
            if !(64 * 1024..=MAX_WASM_MEMORY_BYTES).contains(&mem) {
                return Err(ScriptError::InvalidManifest(format!(
                    "executionLimits.maxMemoryBytes must be within 65536..={MAX_WASM_MEMORY_BYTES}"
                )));
            }
        }
        if let Some(tables) = self.execution_limits.max_table_elements {
            if tables == 0 || tables > 65_536 {
                return Err(ScriptError::InvalidManifest(
                    "executionLimits.maxTableElements must be within 1..=65536".to_owned(),
                ));
            }
        }

        if self.event_subscriptions.len() > MAX_SCRIPT_EVENTS {
            return Err(ScriptError::InvalidManifest(format!(
                "eventSubscriptions exceeds limit {MAX_SCRIPT_EVENTS}"
            )));
        }
        for topic in &self.event_subscriptions {
            if topic.is_empty() || topic.len() > 64 || topic.chars().any(char::is_control) {
                return Err(ScriptError::InvalidManifest(format!(
                    "invalid event subscription topic '{topic}'"
                )));
            }
        }

        if self.resource_dependencies.len() > MAX_SCRIPT_RESOURCES {
            return Err(ScriptError::InvalidManifest(format!(
                "resourceDependencies exceeds limit {MAX_SCRIPT_RESOURCES}"
            )));
        }
        for res in &self.resource_dependencies {
            if res.is_empty()
                || res.len() > 128
                || res.contains("..")
                || res.contains('\\')
                || res.contains(':')
                || res.chars().any(char::is_control)
            {
                return Err(ScriptError::InvalidManifest(format!(
                    "invalid logical resource dependency '{res}'"
                )));
            }
        }

        if self.optional_dependencies.len() > MAX_SCRIPT_DEPS {
            return Err(ScriptError::InvalidManifest(format!(
                "optionalDependencies exceeds limit {MAX_SCRIPT_DEPS}"
            )));
        }
        let mut seen = BTreeSet::new();
        for dep in &self.optional_dependencies {
            if dep.id == self.id {
                return Err(ScriptError::InvalidManifest(format!(
                    "script '{}' cannot depend on itself",
                    self.id
                )));
            }
            if !seen.insert(dep.id.clone()) {
                return Err(ScriptError::InvalidManifest(format!(
                    "duplicate optional dependency '{}' in script '{}'",
                    dep.id, self.id
                )));
            }
        }

        if let Some(ref schema) = self.config_schema {
            if schema.schema_version == 0 {
                return Err(ScriptError::InvalidManifest(
                    "configSchema.schemaVersion must be >= 1".to_owned(),
                ));
            }
            crate::storage::validate_secret_free_keys(&self.id, &schema.defaults)?;
            if !schema.allowed_keys.is_empty() {
                for key in schema.defaults.keys() {
                    if !schema.allowed_keys.contains(key) {
                        return Err(ScriptError::InvalidManifest(format!(
                            "config default key '{key}' is not listed in allowedKeys"
                        )));
                    }
                }
            }
        }

        Ok(())
    }

    /// Checks compatibility against host HG Engine version and `hg_script_v1` API version.
    pub fn check_host_compatibility(
        &self,
        engine_version: &str,
        script_api_version: &str,
    ) -> ScriptResult<()> {
        let eng = ScriptVersion::parse(engine_version)?;
        if !self.engine_version.matches(&eng) {
            return Err(ScriptError::IncompatibleVersion {
                script_id: self.id.clone(),
                reason: format!(
                    "requires HG Engine {}, host provides {engine_version}",
                    self.engine_version
                ),
            });
        }
        check_script_api_compatibility(&self.id, &self.script_api_version, script_api_version)
    }
}
