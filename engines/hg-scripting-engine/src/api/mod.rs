//! Versioned `hg_script_v1` guest-host ABI definition and compatibility validation.
//!
//! This ABI is versioned **independently** from `hg-mod-engine`'s `hg_mod_v1` ABI so script
//! execution contracts can evolve cleanly without breaking mod package compatibility.

use crate::error::{ScriptError, ScriptResult};
use crate::script::{ScriptId, ScriptVersion, ScriptVersionReq};

/// Canonical WASM import module name exposed to HG scripts.
pub const SCRIPT_HOST_MODULE: &str = "hg_script_v1";
/// Current semantic version of the HG Script API.
pub const SCRIPT_API_VERSION: &str = "1.0.0";
/// Numeric version code returned by `hg_script_api_version()` (`major * 10000 + minor * 100 + patch`).
pub const SCRIPT_API_VERSION_CODE: i32 = 10_000;

/// Maximum UTF-8 bytes accepted in one `hg_script_log` host call.
pub const MAX_LOG_BYTES: usize = 512;
/// Maximum UTF-8 bytes accepted for a config or storage key in guest calls.
pub const MAX_KEY_BYTES: usize = 64;
/// Maximum value bytes accepted in one `hg_script_storage_set` host call.
pub const MAX_STORAGE_VALUE_BYTES: usize = 16 * 1024;
/// Maximum resource lookup key bytes accepted in `hg_script_resource_exists`.
pub const MAX_RESOURCE_KEY_BYTES: usize = 128;
/// Maximum deferred task tag bytes in `hg_script_defer_task`.
pub const MAX_DEFERRED_TAG_BYTES: usize = 64;
/// Maximum deferred task payload bytes in `hg_script_defer_task`.
pub const MAX_DEFERRED_PAYLOAD_BYTES: usize = 1024;
/// Maximum deferred task requests a script may enqueue during a single host call.
pub const MAX_DEFERRED_REQUESTS_PER_CALL: usize = 8;

/// Numeric status codes returned by bounded `hg_script_v1` host imports.
pub mod status {
    /// Operation succeeded.
    pub const OK: i32 = 0;
    /// Requested key or resource was not found.
    pub const NOT_FOUND: i32 = -1;
    /// Caller lacks required capability.
    pub const PERMISSION_DENIED: i32 = -2;
    /// Provided input pointer, length, key, or UTF-8 string was invalid.
    pub const INVALID_INPUT: i32 = -3;
    /// Provided output buffer was too small to hold the result.
    pub const BUFFER_TOO_SMALL: i32 = -4;
    /// Quota, rate limit, or per-call deferred-task cap exceeded.
    pub const LIMIT_EXCEEDED: i32 = -5;
}

/// All host import function names registered under [`SCRIPT_HOST_MODULE`].
pub const HG_SCRIPT_V1_IMPORTS: &[&str] = &[
    "hg_script_api_version",
    "hg_script_get_tick",
    "hg_script_get_id",
    "hg_script_has_capability",
    "hg_script_log",
    "hg_script_config_get",
    "hg_script_storage_get",
    "hg_script_storage_set",
    "hg_script_resource_exists",
    "hg_script_defer_task",
];

/// Verifies that a script's required API version range matches the host `hg_script_v1` version.
pub fn check_script_api_compatibility(
    script_id: &ScriptId,
    required: &ScriptVersionReq,
    host_api_version: &str,
) -> ScriptResult<()> {
    let host_ver = ScriptVersion::parse(host_api_version)?;
    if !required.matches(&host_ver) {
        return Err(ScriptError::IncompatibleVersion {
            script_id: script_id.clone(),
            reason: format!(
                "script requires HG Script API {required}, host provides {host_api_version}"
            ),
        });
    }
    Ok(())
}

/// Encodes a SemVer version as `major * 10000 + minor * 100 + patch` (saturating).
pub fn encode_api_version_code(version: &ScriptVersion) -> i32 {
    let v = version.inner();
    let major = v.major.min(200) as i32;
    let minor = v.minor.min(99) as i32;
    let patch = v.patch.min(99) as i32;
    major * 10_000 + minor * 100 + patch
}

/// Deterministic networking metadata summary for verifying script compatibility across sessions.
///
/// Reuses SHA-256 content digests; **does not** replace transport encryption or authentication
/// (see Phase 9 `hg-networking` limitations).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptCompatibilityEntry {
    /// Script identifier.
    pub id: ScriptId,
    /// Exact script version.
    pub version: ScriptVersion,
    /// Required HG Script API version range.
    pub script_api_version: String,
    /// SHA-256 lowercase hex digest of the script module bytes.
    pub module_digest: String,
}

/// Computes a deterministic SHA-256 digest over a sorted slice of [`ScriptCompatibilityEntry`].
pub fn compute_script_set_digest(entries: &[ScriptCompatibilityEntry]) -> String {
    use sha2::{Digest, Sha256};
    let mut sorted: Vec<&ScriptCompatibilityEntry> = entries.iter().collect();
    sorted.sort_by(|a, b| a.id.cmp(&b.id).then_with(|| a.version.cmp(&b.version)));
    let mut hasher = Sha256::new();
    hasher.update(b"HGSCRIPT_SET_V1\0");
    for e in sorted {
        hasher.update(e.id.as_str().as_bytes());
        hasher.update(b"\0");
        hasher.update(e.version.to_string().as_bytes());
        hasher.update(b"\0");
        hasher.update(e.script_api_version.as_bytes());
        hasher.update(b"\0");
        hasher.update(e.module_digest.as_bytes());
        hasher.update(b"\n");
    }
    hex::encode(hasher.finalize())
}
