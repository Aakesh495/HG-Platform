//! Ed25519 package-signature verification and trust management powered by `ring`.
//!
//! ## Integrity vs. Publisher Authenticity
//! - **SHA-256 digests (`manifest.integrity` / `package_digest`)** verify that bytes were not
//!   altered or corrupted relative to the manifest, but **do not** prove who published the mod.
//! - **Ed25519 signatures ([`ModSignatureEnvelope`])** cryptographically bind `(mod_id, version,
//!   package_digest, key_id)` to a publisher's private key. The runtime embeds **zero** private
//!   keys; hosts configure explicit [`ModTrustedKey`] public keys and a revocation list.

use std::collections::BTreeSet;

use ring::signature::{Ed25519KeyPair, KeyPair, UnparsedPublicKey, ED25519};
use serde::{Deserialize, Serialize};

use crate::archive::sha256_hex;
use crate::error::{ModError, ModResult};
use crate::identity::{ModId, ModVersion};

/// Exact byte length of an Ed25519 public key.
pub const ED25519_PUBLIC_KEY_BYTES: usize = 32;
/// Exact byte length of an Ed25519 signature.
pub const ED25519_SIGNATURE_BYTES: usize = 64;

/// Host-configured trusted Ed25519 publisher public key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModTrustedKey {
    /// Human-readable stable key identifier (typically derived from key fingerprint).
    pub key_id: String,
    /// Lowercase hex-encoded 32-byte Ed25519 public key.
    pub public_key_hex: String,
    /// Optional publisher label for redacted diagnostics.
    #[serde(default)]
    pub publisher: Option<String>,
}

impl ModTrustedKey {
    /// Constructs a trusted key entry and auto-derives a deterministic `key_id` from SHA-256.
    pub fn from_public_bytes(
        bytes: &[u8; ED25519_PUBLIC_KEY_BYTES],
        publisher: Option<String>,
    ) -> Self {
        let digest = sha256_hex(bytes);
        Self {
            key_id: format!("ed25519:{}", &digest[..16]),
            public_key_hex: hex::encode(bytes),
            publisher,
        }
    }

    /// Decodes and validates the 32-byte Ed25519 public key.
    pub fn public_key_bytes(&self) -> ModResult<[u8; ED25519_PUBLIC_KEY_BYTES]> {
        let raw =
            hex::decode(&self.public_key_hex).map_err(|_| ModError::UnsignedPackageRejected {
                mod_id: self.key_id.clone(),
                reason: "trusted public key is not valid hex".to_owned(),
            })?;
        raw.try_into()
            .map_err(|_| ModError::UnsignedPackageRejected {
                mod_id: self.key_id.clone(),
                reason: format!(
                    "trusted Ed25519 public key must be {ED25519_PUBLIC_KEY_BYTES} bytes"
                ),
            })
    }
}

/// Detached Ed25519 signature envelope binding mod identity and content digest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModSignatureEnvelope {
    /// Signed mod identifier.
    pub mod_id: ModId,
    /// Signed exact semantic version.
    pub version: ModVersion,
    /// Signed canonical lowercase hex SHA-256 package digest.
    pub package_digest: String,
    /// Key identifier referencing a host-configured [`ModTrustedKey`].
    pub key_id: String,
    /// Lowercase hex-encoded 64-byte Ed25519 signature.
    pub signature_hex: String,
}

/// Builds the canonical domain-separated bytes covered by an Ed25519 mod signature.
pub fn canonical_signing_message(
    mod_id: &ModId,
    version: &ModVersion,
    package_digest: &str,
    key_id: &str,
) -> Vec<u8> {
    let mut msg = Vec::with_capacity(128);
    msg.extend_from_slice(b"HGMOD_SIG_V1\0");
    msg.extend_from_slice(mod_id.as_str().as_bytes());
    msg.push(0);
    msg.extend_from_slice(version.to_string().as_bytes());
    msg.push(0);
    msg.extend_from_slice(package_digest.to_ascii_lowercase().as_bytes());
    msg.push(0);
    msg.extend_from_slice(key_id.as_bytes());
    msg
}

/// Signs a package identity and digest using a caller-supplied Ed25519 PKCS#8 key pair.
///
/// HG Platform never embeds private signing keys inside the launcher, runtime, or repository.
pub fn sign_package_digest(
    key_pair: &Ed25519KeyPair,
    mod_id: &ModId,
    version: &ModVersion,
    package_digest: &str,
) -> ModResult<ModSignatureEnvelope> {
    let pk_bytes: [u8; ED25519_PUBLIC_KEY_BYTES] =
        key_pair.public_key().as_ref().try_into().map_err(|_| {
            ModError::UnsignedPackageRejected {
                mod_id: mod_id.as_str().to_owned(),
                reason: "invalid Ed25519 public key length".to_owned(),
            }
        })?;
    let key_id = ModTrustedKey::from_public_bytes(&pk_bytes, None).key_id;
    let msg = canonical_signing_message(mod_id, version, package_digest, &key_id);
    let sig = key_pair.sign(&msg);
    Ok(ModSignatureEnvelope {
        mod_id: mod_id.clone(),
        version: version.clone(),
        package_digest: package_digest.to_ascii_lowercase(),
        key_id,
        signature_hex: hex::encode(sig.as_ref()),
    })
}

/// Verifies `envelope` fail-closed against `trusted_keys` and `revoked_key_ids`, ensuring
/// exact match on `(mod_id, version, package_digest)`.
pub fn verify_package_signature(
    envelope: &ModSignatureEnvelope,
    expected_mod_id: &ModId,
    expected_version: &ModVersion,
    expected_digest: &str,
    trusted_keys: &[ModTrustedKey],
    revoked_key_ids: &BTreeSet<String>,
) -> ModResult<()> {
    let fail = |reason: String| ModError::UnsignedPackageRejected {
        mod_id: expected_mod_id.as_str().to_owned(),
        reason,
    };
    if &envelope.mod_id != expected_mod_id {
        return Err(fail("signature mod_id does not match package".to_owned()));
    }
    if &envelope.version != expected_version {
        return Err(fail("signature version does not match package".to_owned()));
    }
    if !envelope
        .package_digest
        .eq_ignore_ascii_case(expected_digest)
    {
        return Err(fail(
            "signature package_digest does not match package contents".to_owned(),
        ));
    }
    if revoked_key_ids.contains(&envelope.key_id) {
        return Err(fail(format!(
            "signing key '{}' is revoked",
            envelope.key_id
        )));
    }
    let trusted = trusted_keys
        .iter()
        .find(|k| k.key_id == envelope.key_id)
        .ok_or_else(|| fail(format!("untrusted signing key '{}'", envelope.key_id)))?;
    let pk_bytes = trusted.public_key_bytes()?;
    let sig_bytes = hex::decode(&envelope.signature_hex)
        .map_err(|_| fail("signature is not valid hex".to_owned()))?;
    if sig_bytes.len() != ED25519_SIGNATURE_BYTES {
        return Err(fail(format!(
            "Ed25519 signature must be {ED25519_SIGNATURE_BYTES} bytes"
        )));
    }
    let msg = canonical_signing_message(
        expected_mod_id,
        expected_version,
        expected_digest,
        &envelope.key_id,
    );
    UnparsedPublicKey::new(&ED25519, pk_bytes)
        .verify(&msg, &sig_bytes)
        .map_err(|_| fail("Ed25519 signature cryptographic verification failed".to_owned()))
}
