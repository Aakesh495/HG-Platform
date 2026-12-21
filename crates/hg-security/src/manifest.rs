//! Fail-closed signed release and update manifest verification.
//!
//! Uses `ring`'s vetted Ed25519 implementation (`ring::signature::ED25519`) and SHA-256
//! artifact digests. Signatures are computed over the exact UTF-8 `manifest_json` payload
//! prefixed with an explicit domain-separation tag ([`MANIFEST_SIGNATURE_DOMAIN`]), preventing
//! canonicalization or key-reordering mismatches.
//!
//! This module only verifies manifests and artifact bytes; it **never** downloads or executes
//! binaries automatically and provides no bypass or insecure fallback mode.

use base64::{engine::general_purpose::STANDARD as B64, Engine};
use ring::signature::{UnparsedPublicKey, ED25519};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use thiserror::Error;
use url::Url;

use crate::sanitize_file_name;

/// Current supported envelope and manifest schema version.
pub const RELEASE_MANIFEST_SCHEMA_VERSION: u32 = 1;

/// Domain-separation prefix included before raw manifest bytes when signing/verifying.
pub const MANIFEST_SIGNATURE_DOMAIN: &[u8] = b"HG-RELEASE-MANIFEST-V1\0";

/// Maximum accepted raw envelope size in bytes (1 MiB).
pub const MAX_MANIFEST_ENVELOPE_BYTES: usize = 1024 * 1024;

/// Maximum number of artifacts allowed in a single manifest.
pub const MAX_MANIFEST_ARTIFACTS: usize = 64;

/// Maximum single artifact size permitted by schema validation (4 GiB).
pub const MAX_ARTIFACT_SIZE_BYTES: u64 = 4 * 1024 * 1024 * 1024;

/// Exact Ed25519 public key length in bytes.
pub const ED25519_PUBLIC_KEY_LEN: usize = 32;

/// Exact Ed25519 signature length in bytes.
pub const ED25519_SIGNATURE_LEN: usize = 64;

/// Errors returned during fail-closed manifest or artifact verification.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ManifestError {
    /// Envelope exceeded maximum allowed byte length.
    #[error("Manifest envelope exceeds maximum size ({0} bytes)")]
    EnvelopeTooLarge(usize),
    /// Envelope or manifest JSON could not be parsed strictly.
    #[error("Malformed manifest JSON: {0}")]
    MalformedJson(String),
    /// Schema version is unsupported.
    #[error(
        "Unsupported manifest schema version: {0} (expected {RELEASE_MANIFEST_SCHEMA_VERSION})"
    )]
    UnsupportedSchemaVersion(u32),
    /// Signature algorithm is unsupported.
    #[error("Unsupported signature algorithm: {0}")]
    UnsupportedAlgorithm(String),
    /// Signing key ID is missing, malformed, or not in the trusted key ring.
    #[error("Untrusted or unknown signing key id: '{0}'")]
    UnknownKey(String),
    /// Signing key has been explicitly revoked.
    #[error("Signing key '{0}' is revoked")]
    RevokedKey(String),
    /// Signing key is not yet valid or has expired.
    #[error("Signing key '{0}' is outside its validity window at unix timestamp {1}")]
    KeyOutsideValidity(String, u64),
    /// Base64 or length error in the Ed25519 signature.
    #[error("Invalid signature encoding: {0}")]
    InvalidSignatureEncoding(String),
    /// Cryptographic signature verification failed.
    #[error("Cryptographic signature verification failed for key '{0}'")]
    InvalidSignature(String),
    /// Manifest timestamp validity window is invalid or expired.
    #[error("Manifest expired or not yet valid (now={now}, issued_at={issued_at}, expires_at={expires_at})")]
    ManifestExpiredOrFuture {
        /// Verification timestamp (Unix seconds).
        now: u64,
        /// Manifest issue timestamp (Unix seconds).
        issued_at: u64,
        /// Manifest expiration timestamp (Unix seconds).
        expires_at: u64,
    },
    /// Release version string is invalid.
    #[error("Invalid semantic version string: '{0}'")]
    InvalidVersion(String),
    /// Release version violates rollback / monotonicity policy.
    #[error(
        "Rollback rejected: manifest version {candidate} is older than required minimum {minimum}"
    )]
    RollbackRejected {
        /// Candidate manifest version.
        candidate: String,
        /// Current installed or minimum accepted version.
        minimum: String,
    },
    /// Artifact list or metadata failed validation.
    #[error("Invalid artifact metadata: {0}")]
    InvalidArtifact(String),
    /// Artifact download URL failed HTTPS or host policy validation.
    #[error("Rejected artifact URL '{0}': {1}")]
    InvalidUrl(String, String),
    /// Artifact byte length did not match manifest metadata.
    #[error("Artifact size mismatch for '{id}': expected {expected} bytes, got {actual} bytes")]
    ArtifactSizeMismatch {
        /// Artifact identifier.
        id: String,
        /// Declared byte size.
        expected: u64,
        /// Observed byte size.
        actual: u64,
    },
    /// Artifact SHA-256 digest did not match manifest metadata.
    #[error("Artifact SHA-256 mismatch for '{id}': expected {expected}, got {actual}")]
    ArtifactHashMismatch {
        /// Artifact identifier.
        id: String,
        /// Declared SHA-256 hex digest.
        expected: String,
        /// Observed SHA-256 hex digest.
        actual: String,
    },
    /// I/O error reading an artifact file.
    #[error("Failed to read artifact '{id}': {message}")]
    Io {
        /// Artifact identifier.
        id: String,
        /// Error message.
        message: String,
    },
}

/// Supported release manifest signature algorithms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SignatureAlgorithm {
    /// Ed25519 signature over [`MANIFEST_SIGNATURE_DOMAIN`] concatenated with `manifest_json`.
    Ed25519,
}

/// Outer signed envelope carrying the exact UTF-8 manifest JSON bytes and its signature.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignedReleaseEnvelope {
    /// Envelope schema version (must equal [`RELEASE_MANIFEST_SCHEMA_VERSION`]).
    pub schema_version: u32,
    /// Signature algorithm identifier (must be `"ed25519"`).
    pub algorithm: String,
    /// Identifier of the signing key in the [`TrustedKeyRing`].
    pub key_id: String,
    /// Standard base64-encoded 64-byte Ed25519 signature.
    pub signature_base64: String,
    /// Exact UTF-8 JSON representation of [`ReleaseManifest`] covered by the signature.
    pub manifest_json: String,
}

/// Verified inner release manifest payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleaseManifest {
    /// Manifest schema version (must equal [`RELEASE_MANIFEST_SCHEMA_VERSION`]).
    pub schema_version: u32,
    /// Product identifier (e.g. `"hg-platform"`).
    pub product: String,
    /// Release channel (e.g. `"stable"`, `"beta"`).
    pub channel: String,
    /// Strict semantic version (`MAJOR.MINOR.PATCH`).
    pub version: String,
    /// Monotonic release sequence number used to prevent same-version replay.
    pub sequence: u64,
    /// Unix timestamp (seconds) when the manifest was issued.
    pub issued_at_unix_secs: u64,
    /// Unix timestamp (seconds) when the manifest expires.
    pub expires_at_unix_secs: u64,
    /// Optional human-readable release notes URL (must be HTTPS if present).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_notes_url: Option<String>,
    /// Artifacts belonging to this release.
    pub artifacts: Vec<ReleaseArtifact>,
}

/// Metadata for a single release artifact.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleaseArtifact {
    /// Unique artifact identifier within the manifest (e.g. `"hg-launcher-win-x64"`).
    pub id: String,
    /// Safe leaf filename (must not contain traversal or directory separators).
    pub file_name: String,
    /// Target platform triple (e.g. `"x86_64-pc-windows-msvc"`).
    pub target: String,
    /// HTTPS download URL.
    pub url: String,
    /// Exact byte size of the artifact.
    pub size_bytes: u64,
    /// Expected lowercase or uppercase 64-char hex SHA-256 digest.
    pub sha256: String,
}

/// A trusted Ed25519 public key entry supporting rotation and revocation.
#[derive(Debug, Clone)]
pub struct TrustedPublicKey {
    /// Key identifier referenced by [`SignedReleaseEnvelope::key_id`].
    pub key_id: String,
    /// Raw 32-byte Ed25519 public key.
    pub public_key_bytes: [u8; ED25519_PUBLIC_KEY_LEN],
    /// Optional inclusive start timestamp (Unix seconds).
    pub not_before_unix_secs: Option<u64>,
    /// Optional inclusive expiration timestamp (Unix seconds).
    pub not_after_unix_secs: Option<u64>,
    /// When `true`, signatures from this key are always rejected.
    pub revoked: bool,
}

/// Key ring containing trusted release-signing public keys.
#[derive(Debug, Clone, Default)]
pub struct TrustedKeyRing {
    keys: BTreeMap<String, TrustedPublicKey>,
}

impl TrustedKeyRing {
    /// Creates an empty key ring (rejects all manifests until keys are added).
    pub fn new() -> Self {
        Self::default()
    }

    /// Inserts or replaces a trusted public key by `key_id`.
    pub fn insert(&mut self, key: TrustedPublicKey) {
        self.keys.insert(key.key_id.clone(), key);
    }

    /// Marks an existing key as revoked. Returns `true` if the key existed.
    pub fn revoke(&mut self, key_id: &str) -> bool {
        if let Some(k) = self.keys.get_mut(key_id) {
            k.revoked = true;
            true
        } else {
            false
        }
    }

    /// Returns the number of configured keys (including revoked keys).
    pub fn len(&self) -> usize {
        self.keys.len()
    }

    /// Returns `true` if no keys are configured.
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    fn resolve_active(
        &self,
        key_id: &str,
        now_unix_secs: u64,
    ) -> Result<&TrustedPublicKey, ManifestError> {
        let key = self
            .keys
            .get(key_id)
            .ok_or_else(|| ManifestError::UnknownKey(key_id.to_owned()))?;
        if key.revoked {
            return Err(ManifestError::RevokedKey(key_id.to_owned()));
        }
        if let Some(nbf) = key.not_before_unix_secs {
            if now_unix_secs < nbf {
                return Err(ManifestError::KeyOutsideValidity(
                    key_id.to_owned(),
                    now_unix_secs,
                ));
            }
        }
        if let Some(exp) = key.not_after_unix_secs {
            if now_unix_secs > exp {
                return Err(ManifestError::KeyOutsideValidity(
                    key_id.to_owned(),
                    now_unix_secs,
                ));
            }
        }
        Ok(key)
    }
}

/// Strict policy applied when verifying a release manifest.
#[derive(Debug, Clone)]
pub struct VerificationPolicy {
    /// Current Unix timestamp in seconds.
    pub now_unix_secs: u64,
    /// Optional minimum accepted semantic version (`MAJOR.MINOR.PATCH`).
    pub min_version: Option<String>,
    /// Optional minimum accepted sequence number for anti-rollback protection.
    pub min_sequence: Option<u64>,
    /// Allowed HTTPS hostnames for artifact URLs (empty means any HTTPS host with no userinfo).
    pub allowed_hosts: Vec<String>,
    /// Allowed clock skew in seconds for `issued_at_unix_secs` slightly in the future.
    pub max_clock_skew_secs: u64,
    /// Optional expected product name.
    pub expected_product: Option<String>,
    /// Optional expected release channel.
    pub expected_channel: Option<String>,
}

impl VerificationPolicy {
    /// Constructs a strict policy at the provided Unix timestamp.
    pub fn at(now_unix_secs: u64) -> Self {
        Self {
            now_unix_secs,
            min_version: None,
            min_sequence: None,
            allowed_hosts: Vec::new(),
            max_clock_skew_secs: 300,
            expected_product: None,
            expected_channel: None,
        }
    }
}

/// Parses a strict `MAJOR.MINOR.PATCH` semantic version tuple.
pub fn parse_strict_semver(version: &str) -> Result<(u64, u64, u64), ManifestError> {
    let parts: Vec<&str> = version.split('.').collect();
    if parts.len() != 3
        || parts
            .iter()
            .any(|p| p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err(ManifestError::InvalidVersion(version.to_owned()));
    }
    let major = parts[0]
        .parse::<u64>()
        .map_err(|_| ManifestError::InvalidVersion(version.to_owned()))?;
    let minor = parts[1]
        .parse::<u64>()
        .map_err(|_| ManifestError::InvalidVersion(version.to_owned()))?;
    let patch = parts[2]
        .parse::<u64>()
        .map_err(|_| ManifestError::InvalidVersion(version.to_owned()))?;
    Ok((major, minor, patch))
}

/// Builds the domain-separated message bytes covered by the Ed25519 signature.
pub fn build_signed_message(manifest_json: &str) -> Vec<u8> {
    let mut msg = Vec::with_capacity(MANIFEST_SIGNATURE_DOMAIN.len() + manifest_json.len());
    msg.extend_from_slice(MANIFEST_SIGNATURE_DOMAIN);
    msg.extend_from_slice(manifest_json.as_bytes());
    msg
}

/// Verifies a raw JSON [`SignedReleaseEnvelope`] fail-closed against `key_ring` and `policy`.
///
/// Steps performed in order:
/// 1. Size limit check on `envelope_json`.
/// 2. Strict JSON deserialization (`deny_unknown_fields`).
/// 3. Envelope schema version and algorithm check (`ed25519` only).
/// 4. Trusted key lookup, revocation check, and key validity window check.
/// 5. Cryptographic Ed25519 signature verification over `MANIFEST_SIGNATURE_DOMAIN || manifest_json`.
/// 6. Strict inner [`ReleaseManifest`] deserialization (`deny_unknown_fields`).
/// 7. Schema version, product/channel match, validity window, semantic version & sequence rollback checks.
/// 8. Artifact metadata, unique ID/filename, path safety, SHA-256 hex format, and HTTPS URL checks.
pub fn verify_signed_manifest(
    envelope_json: &[u8],
    key_ring: &TrustedKeyRing,
    policy: &VerificationPolicy,
) -> Result<ReleaseManifest, ManifestError> {
    if envelope_json.len() > MAX_MANIFEST_ENVELOPE_BYTES {
        return Err(ManifestError::EnvelopeTooLarge(envelope_json.len()));
    }
    let envelope: SignedReleaseEnvelope = serde_json::from_slice(envelope_json)
        .map_err(|e| ManifestError::MalformedJson(e.to_string()))?;

    if envelope.schema_version != RELEASE_MANIFEST_SCHEMA_VERSION {
        return Err(ManifestError::UnsupportedSchemaVersion(
            envelope.schema_version,
        ));
    }
    if envelope.algorithm != "ed25519" {
        return Err(ManifestError::UnsupportedAlgorithm(envelope.algorithm));
    }

    let key = key_ring.resolve_active(&envelope.key_id, policy.now_unix_secs)?;
    let sig_bytes = B64
        .decode(envelope.signature_base64.trim())
        .map_err(|e| ManifestError::InvalidSignatureEncoding(e.to_string()))?;
    if sig_bytes.len() != ED25519_SIGNATURE_LEN {
        return Err(ManifestError::InvalidSignatureEncoding(format!(
            "expected {ED25519_SIGNATURE_LEN} bytes, got {}",
            sig_bytes.len()
        )));
    }

    let msg = build_signed_message(&envelope.manifest_json);
    let pk = UnparsedPublicKey::new(&ED25519, &key.public_key_bytes);
    pk.verify(&msg, &sig_bytes)
        .map_err(|_| ManifestError::InvalidSignature(envelope.key_id.clone()))?;

    let manifest: ReleaseManifest = serde_json::from_str(&envelope.manifest_json)
        .map_err(|e| ManifestError::MalformedJson(e.to_string()))?;

    validate_manifest(&manifest, policy)?;
    Ok(manifest)
}

fn validate_https_url(raw: &str, allowed_hosts: &[String]) -> Result<(), ManifestError> {
    let parsed =
        Url::parse(raw).map_err(|e| ManifestError::InvalidUrl(raw.to_owned(), e.to_string()))?;
    if parsed.scheme() != "https" {
        return Err(ManifestError::InvalidUrl(
            raw.to_owned(),
            "only https:// URLs are permitted".to_owned(),
        ));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(ManifestError::InvalidUrl(
            raw.to_owned(),
            "userinfo in URL is not permitted".to_owned(),
        ));
    }
    let Some(host) = parsed.host_str().map(|h| h.to_ascii_lowercase()) else {
        return Err(ManifestError::InvalidUrl(
            raw.to_owned(),
            "missing hostname".to_owned(),
        ));
    };
    if !allowed_hosts.is_empty()
        && !allowed_hosts
            .iter()
            .any(|allowed| host == allowed.to_ascii_lowercase())
    {
        return Err(ManifestError::InvalidUrl(
            raw.to_owned(),
            format!("host '{host}' is not in allowed_hosts"),
        ));
    }
    Ok(())
}

fn validate_manifest(
    manifest: &ReleaseManifest,
    policy: &VerificationPolicy,
) -> Result<(), ManifestError> {
    if manifest.schema_version != RELEASE_MANIFEST_SCHEMA_VERSION {
        return Err(ManifestError::UnsupportedSchemaVersion(
            manifest.schema_version,
        ));
    }
    if manifest.product.trim().is_empty() || manifest.channel.trim().is_empty() {
        return Err(ManifestError::MalformedJson(
            "product and channel must be non-empty".to_owned(),
        ));
    }
    if let Some(exp_prod) = &policy.expected_product {
        if &manifest.product != exp_prod {
            return Err(ManifestError::MalformedJson(format!(
                "unexpected product '{}' (expected '{exp_prod}')",
                manifest.product
            )));
        }
    }
    if let Some(exp_ch) = &policy.expected_channel {
        if &manifest.channel != exp_ch {
            return Err(ManifestError::MalformedJson(format!(
                "unexpected channel '{}' (expected '{exp_ch}')",
                manifest.channel
            )));
        }
    }

    if manifest.expires_at_unix_secs <= manifest.issued_at_unix_secs
        || policy.now_unix_secs > manifest.expires_at_unix_secs
        || manifest.issued_at_unix_secs
            > policy
                .now_unix_secs
                .saturating_add(policy.max_clock_skew_secs)
    {
        return Err(ManifestError::ManifestExpiredOrFuture {
            now: policy.now_unix_secs,
            issued_at: manifest.issued_at_unix_secs,
            expires_at: manifest.expires_at_unix_secs,
        });
    }

    let candidate_ver = parse_strict_semver(&manifest.version)?;
    if let Some(min_ver_str) = &policy.min_version {
        let min_ver = parse_strict_semver(min_ver_str)?;
        if candidate_ver < min_ver {
            return Err(ManifestError::RollbackRejected {
                candidate: manifest.version.clone(),
                minimum: min_ver_str.clone(),
            });
        }
    }
    if let Some(min_seq) = policy.min_sequence {
        if manifest.sequence < min_seq {
            return Err(ManifestError::RollbackRejected {
                candidate: format!("{} (seq {})", manifest.version, manifest.sequence),
                minimum: format!("seq {min_seq}"),
            });
        }
    }

    if let Some(notes_url) = &manifest.release_notes_url {
        validate_https_url(notes_url, &[])?;
    }

    if manifest.artifacts.is_empty() || manifest.artifacts.len() > MAX_MANIFEST_ARTIFACTS {
        return Err(ManifestError::InvalidArtifact(format!(
            "artifact count {} must be within 1..={MAX_MANIFEST_ARTIFACTS}",
            manifest.artifacts.len()
        )));
    }

    let mut seen_ids = std::collections::BTreeSet::new();
    let mut seen_files = std::collections::BTreeSet::new();
    for art in &manifest.artifacts {
        if art.id.trim().is_empty() {
            return Err(ManifestError::InvalidArtifact(
                "empty artifact id".to_owned(),
            ));
        }
        if !seen_ids.insert(art.id.as_str()) {
            return Err(ManifestError::InvalidArtifact(format!(
                "duplicate artifact id '{}'",
                art.id
            )));
        }
        if art.target.trim().is_empty() {
            return Err(ManifestError::InvalidArtifact(format!(
                "empty target for artifact '{}'",
                art.id
            )));
        }
        if art.file_name.contains('/') || art.file_name.contains('\\') {
            return Err(ManifestError::InvalidArtifact(format!(
                "artifact file_name '{}' must not contain path separators",
                art.file_name
            )));
        }
        let sanitized = sanitize_file_name(&art.file_name)
            .map_err(|e| ManifestError::InvalidArtifact(e.to_string()))?;
        if sanitized != art.file_name {
            return Err(ManifestError::InvalidArtifact(format!(
                "unsafe artifact file_name '{}'",
                art.file_name
            )));
        }
        if !seen_files.insert(art.file_name.as_str()) {
            return Err(ManifestError::InvalidArtifact(format!(
                "duplicate artifact file_name '{}'",
                art.file_name
            )));
        }
        if art.size_bytes == 0 || art.size_bytes > MAX_ARTIFACT_SIZE_BYTES {
            return Err(ManifestError::InvalidArtifact(format!(
                "artifact '{}' size {} out of bounds",
                art.id, art.size_bytes
            )));
        }
        if art.sha256.len() != 64 || !art.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(ManifestError::InvalidArtifact(format!(
                "artifact '{}' sha256 must be 64 hexadecimal characters",
                art.id
            )));
        }
        validate_https_url(&art.url, &policy.allowed_hosts)?;
    }

    Ok(())
}

/// Verifies an in-memory artifact slice against declared size and SHA-256 digest.
pub fn verify_artifact_bytes(
    artifact: &ReleaseArtifact,
    bytes: &[u8],
) -> Result<(), ManifestError> {
    let actual_len = bytes.len() as u64;
    if actual_len != artifact.size_bytes {
        return Err(ManifestError::ArtifactSizeMismatch {
            id: artifact.id.clone(),
            expected: artifact.size_bytes,
            actual: actual_len,
        });
    }
    let actual_hex = hex::encode(Sha256::digest(bytes));
    if !actual_hex.eq_ignore_ascii_case(&artifact.sha256) {
        return Err(ManifestError::ArtifactHashMismatch {
            id: artifact.id.clone(),
            expected: artifact.sha256.to_ascii_lowercase(),
            actual: actual_hex,
        });
    }
    Ok(())
}

/// Verifies an on-disk artifact file in streaming fashion against declared size and SHA-256 digest.
pub fn verify_artifact_file(artifact: &ReleaseArtifact, path: &Path) -> Result<(), ManifestError> {
    let mut file = File::open(path).map_err(|e| ManifestError::Io {
        id: artifact.id.clone(),
        message: e.to_string(),
    })?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total: u64 = 0;
    loop {
        let n = file.read(&mut buf).map_err(|e| ManifestError::Io {
            id: artifact.id.clone(),
            message: e.to_string(),
        })?;
        if n == 0 {
            break;
        }
        total = total.saturating_add(n as u64);
        if total > artifact.size_bytes {
            return Err(ManifestError::ArtifactSizeMismatch {
                id: artifact.id.clone(),
                expected: artifact.size_bytes,
                actual: total,
            });
        }
        hasher.update(&buf[..n]);
    }
    if total != artifact.size_bytes {
        return Err(ManifestError::ArtifactSizeMismatch {
            id: artifact.id.clone(),
            expected: artifact.size_bytes,
            actual: total,
        });
    }
    let actual_hex = hex::encode(hasher.finalize());
    if !actual_hex.eq_ignore_ascii_case(&artifact.sha256) {
        return Err(ManifestError::ArtifactHashMismatch {
            id: artifact.id.clone(),
            expected: artifact.sha256.to_ascii_lowercase(),
            actual: actual_hex,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::rand::SystemRandom;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    const NOW: u64 = 1_760_000_000;

    fn generate_keypair() -> (Ed25519KeyPair, [u8; ED25519_PUBLIC_KEY_LEN]) {
        let rng = SystemRandom::new();
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).expect("pkcs8");
        let kp = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).expect("kp");
        let mut pub_bytes = [0u8; ED25519_PUBLIC_KEY_LEN];
        pub_bytes.copy_from_slice(kp.public_key().as_ref());
        (kp, pub_bytes)
    }

    fn sample_manifest(artifact_bytes: &[u8]) -> ReleaseManifest {
        ReleaseManifest {
            schema_version: RELEASE_MANIFEST_SCHEMA_VERSION,
            product: "hg-platform".to_owned(),
            channel: "stable".to_owned(),
            version: "1.2.0".to_owned(),
            sequence: 10,
            issued_at_unix_secs: NOW - 60,
            expires_at_unix_secs: NOW + 3600,
            release_notes_url: Some("https://releases.hgplatform.example/1.2.0".to_owned()),
            artifacts: vec![ReleaseArtifact {
                id: "hg-launcher-win-x64".to_owned(),
                file_name: "hg-launcher-1.2.0.zip".to_owned(),
                target: "x86_64-pc-windows-msvc".to_owned(),
                url: "https://releases.hgplatform.example/dl/hg-launcher-1.2.0.zip".to_owned(),
                size_bytes: artifact_bytes.len() as u64,
                sha256: hex::encode(Sha256::digest(artifact_bytes)),
            }],
        }
    }

    fn sign_envelope(
        kp: &Ed25519KeyPair,
        key_id: &str,
        manifest_json: &str,
    ) -> SignedReleaseEnvelope {
        let msg = build_signed_message(manifest_json);
        let sig = kp.sign(&msg);
        SignedReleaseEnvelope {
            schema_version: RELEASE_MANIFEST_SCHEMA_VERSION,
            algorithm: "ed25519".to_owned(),
            key_id: key_id.to_owned(),
            signature_base64: B64.encode(sig.as_ref()),
            manifest_json: manifest_json.to_owned(),
        }
    }

    fn default_ring(key_id: &str, pub_bytes: [u8; ED25519_PUBLIC_KEY_LEN]) -> TrustedKeyRing {
        let mut ring = TrustedKeyRing::new();
        ring.insert(TrustedPublicKey {
            key_id: key_id.to_owned(),
            public_key_bytes: pub_bytes,
            not_before_unix_secs: Some(NOW - 10_000),
            not_after_unix_secs: Some(NOW + 10_000),
            revoked: false,
        });
        ring
    }

    #[test]
    fn valid_manifest_and_artifact_verify_end_to_end() {
        let payload = b"authentic-hg-release-payload";
        let (kp, pub_bytes) = generate_keypair();
        let ring = default_ring("release-2026-a", pub_bytes);
        let manifest_json = serde_json::to_string(&sample_manifest(payload)).unwrap();
        let env_bytes =
            serde_json::to_vec(&sign_envelope(&kp, "release-2026-a", &manifest_json)).unwrap();

        let mut policy = VerificationPolicy::at(NOW);
        policy.expected_product = Some("hg-platform".to_owned());
        policy.expected_channel = Some("stable".to_owned());
        policy.min_version = Some("1.1.0".to_owned());
        policy.min_sequence = Some(9);
        policy.allowed_hosts = vec!["releases.hgplatform.example".to_owned()];

        let verified = verify_signed_manifest(&env_bytes, &ring, &policy).expect("valid");
        assert_eq!(verified.version, "1.2.0");
        verify_artifact_bytes(&verified.artifacts[0], payload).expect("bytes ok");

        let dir = tempfile::tempdir().unwrap();
        let file_path = dir.path().join("hg-launcher-1.2.0.zip");
        std::fs::write(&file_path, payload).unwrap();
        verify_artifact_file(&verified.artifacts[0], &file_path).expect("file ok");
    }

    #[test]
    fn rejects_invalid_signature_and_modified_manifest() {
        let payload = b"binary-bytes";
        let (kp, pub_bytes) = generate_keypair();
        let ring = default_ring("k1", pub_bytes);
        let manifest_json = serde_json::to_string(&sample_manifest(payload)).unwrap();
        let mut env = sign_envelope(&kp, "k1", &manifest_json);
        env.manifest_json = env.manifest_json.replace("1.2.0", "1.2.1");

        let err = verify_signed_manifest(
            &serde_json::to_vec(&env).unwrap(),
            &ring,
            &VerificationPolicy::at(NOW),
        )
        .unwrap_err();
        assert_eq!(err, ManifestError::InvalidSignature("k1".to_owned()));
    }

    #[test]
    fn rejects_modified_artifact_bytes_and_file() {
        let payload = b"clean-bytes";
        let tampered = b"evil!-bytes";
        let art = sample_manifest(payload).artifacts.remove(0);

        let err = verify_artifact_bytes(&art, tampered).unwrap_err();
        assert!(matches!(err, ManifestError::ArtifactHashMismatch { .. }));

        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.zip");
        std::fs::write(&p, b"short").unwrap();
        let err_sz = verify_artifact_file(&art, &p).unwrap_err();
        assert!(matches!(err_sz, ManifestError::ArtifactSizeMismatch { .. }));
    }

    #[test]
    fn rejects_unknown_revoked_and_expired_keys() {
        let payload = b"p";
        let (kp, pub_bytes) = generate_keypair();
        let manifest_json = serde_json::to_string(&sample_manifest(payload)).unwrap();
        let env_bytes = serde_json::to_vec(&sign_envelope(&kp, "k1", &manifest_json)).unwrap();

        let empty_ring = TrustedKeyRing::new();
        assert_eq!(
            verify_signed_manifest(&env_bytes, &empty_ring, &VerificationPolicy::at(NOW))
                .unwrap_err(),
            ManifestError::UnknownKey("k1".to_owned())
        );

        let mut revoked_ring = default_ring("k1", pub_bytes);
        assert!(revoked_ring.revoke("k1"));
        assert_eq!(
            verify_signed_manifest(&env_bytes, &revoked_ring, &VerificationPolicy::at(NOW))
                .unwrap_err(),
            ManifestError::RevokedKey("k1".to_owned())
        );

        let mut expired_key_ring = TrustedKeyRing::new();
        expired_key_ring.insert(TrustedPublicKey {
            key_id: "k1".to_owned(),
            public_key_bytes: pub_bytes,
            not_before_unix_secs: Some(NOW - 5000),
            not_after_unix_secs: Some(NOW - 1),
            revoked: false,
        });
        assert!(matches!(
            verify_signed_manifest(&env_bytes, &expired_key_ring, &VerificationPolicy::at(NOW))
                .unwrap_err(),
            ManifestError::KeyOutsideValidity(_, _)
        ));
    }

    #[test]
    fn supports_key_rotation_with_multiple_trusted_keys() {
        let payload = b"rotated";
        let (_old_kp, old_pub) = generate_keypair();
        let (new_kp, new_pub) = generate_keypair();
        let mut ring = default_ring("k-old", old_pub);
        ring.insert(TrustedPublicKey {
            key_id: "k-new".to_owned(),
            public_key_bytes: new_pub,
            not_before_unix_secs: Some(NOW - 10),
            not_after_unix_secs: None,
            revoked: false,
        });
        let manifest_json = serde_json::to_string(&sample_manifest(payload)).unwrap();
        let env_bytes =
            serde_json::to_vec(&sign_envelope(&new_kp, "k-new", &manifest_json)).unwrap();
        assert!(verify_signed_manifest(&env_bytes, &ring, &VerificationPolicy::at(NOW)).is_ok());
    }

    #[test]
    fn rejects_unsupported_algorithm_and_malformed_unknown_fields() {
        let payload = b"p";
        let (kp, pub_bytes) = generate_keypair();
        let ring = default_ring("k1", pub_bytes);
        let manifest_json = serde_json::to_string(&sample_manifest(payload)).unwrap();
        let mut env = sign_envelope(&kp, "k1", &manifest_json);
        env.algorithm = "none".to_owned();
        assert_eq!(
            verify_signed_manifest(
                &serde_json::to_vec(&env).unwrap(),
                &ring,
                &VerificationPolicy::at(NOW)
            )
            .unwrap_err(),
            ManifestError::UnsupportedAlgorithm("none".to_owned())
        );

        let extra_field = br#"{"schema_version":1,"algorithm":"ed25519","key_id":"k1","signature_base64":"","manifest_json":"{}","evil":true}"#;
        assert!(matches!(
            verify_signed_manifest(extra_field, &ring, &VerificationPolicy::at(NOW)).unwrap_err(),
            ManifestError::MalformedJson(_)
        ));
    }

    #[test]
    fn rejects_expired_manifest_and_rollbacks() {
        let payload = b"p";
        let (kp, pub_bytes) = generate_keypair();
        let ring = default_ring("k1", pub_bytes);

        let mut expired = sample_manifest(payload);
        expired.expires_at_unix_secs = NOW - 1;
        let exp_bytes = serde_json::to_vec(&sign_envelope(
            &kp,
            "k1",
            &serde_json::to_string(&expired).unwrap(),
        ))
        .unwrap();
        assert!(matches!(
            verify_signed_manifest(&exp_bytes, &ring, &VerificationPolicy::at(NOW)).unwrap_err(),
            ManifestError::ManifestExpiredOrFuture { .. }
        ));

        let valid_bytes = serde_json::to_vec(&sign_envelope(
            &kp,
            "k1",
            &serde_json::to_string(&sample_manifest(payload)).unwrap(),
        ))
        .unwrap();
        let mut ver_policy = VerificationPolicy::at(NOW);
        ver_policy.min_version = Some("2.0.0".to_owned());
        assert!(matches!(
            verify_signed_manifest(&valid_bytes, &ring, &ver_policy).unwrap_err(),
            ManifestError::RollbackRejected { .. }
        ));

        let mut seq_policy = VerificationPolicy::at(NOW);
        seq_policy.min_sequence = Some(11);
        assert!(matches!(
            verify_signed_manifest(&valid_bytes, &ring, &seq_policy).unwrap_err(),
            ManifestError::RollbackRejected { .. }
        ));
    }

    #[test]
    fn rejects_non_https_urls_disallowed_hosts_and_traversal_filenames() {
        let payload = b"p";
        let (kp, pub_bytes) = generate_keypair();
        let ring = default_ring("k1", pub_bytes);

        let mut http_m = sample_manifest(payload);
        http_m.artifacts[0].url = "http://releases.hgplatform.example/a.zip".to_owned();
        let bytes = serde_json::to_vec(&sign_envelope(
            &kp,
            "k1",
            &serde_json::to_string(&http_m).unwrap(),
        ))
        .unwrap();
        assert!(matches!(
            verify_signed_manifest(&bytes, &ring, &VerificationPolicy::at(NOW)).unwrap_err(),
            ManifestError::InvalidUrl(_, _)
        ));

        let mut trav_m = sample_manifest(payload);
        trav_m.artifacts[0].file_name = "../evil.exe".to_owned();
        let bytes2 = serde_json::to_vec(&sign_envelope(
            &kp,
            "k1",
            &serde_json::to_string(&trav_m).unwrap(),
        ))
        .unwrap();
        assert!(matches!(
            verify_signed_manifest(&bytes2, &ring, &VerificationPolicy::at(NOW)).unwrap_err(),
            ManifestError::InvalidArtifact(_)
        ));
    }
}
