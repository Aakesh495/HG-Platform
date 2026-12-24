//! Backward-compatible multiplayer mod compatibility adapter over `hg-networking`.
//!
//! Exchanges versioned `HGMN` envelopes inside `hg_networking::MessageType::Payload`
//! without modifying the wire header or protocol version.
//!
//! ## Security Note
//! This adapter validates mod identity/version/digest compatibility only. Plain TCP/UDP
//! transports in `hg-networking` are **unencrypted** and suitable only for loopback/LAN.
//! Internet multiplayer must enable encrypted TLS 1.3 transport (`--features quinn-quic`).

use std::collections::BTreeMap;

use hg_networking::{DeliveryMode, MessageType, Packet, PROTOCOL_VERSION};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::config::MOD_API_VERSION;
use crate::error::{ModError, ModResult};
use crate::identity::{ModId, ModVersion};
use crate::package::ModPackage;

/// 4-byte envelope magic identifying mod compatibility payloads (`"HGMN"`).
pub const MOD_NET_MAGIC: [u8; 4] = *b"HGMN";
/// Mod compatibility envelope schema version.
pub const MOD_NET_VERSION: u16 = 1;
/// Hard cap for serialized compatibility handshake payload (`32 KiB`).
pub const MAX_MOD_HANDSHAKE_BYTES: usize = 32 * 1024;
/// Maximum mod entries allowed in one handshake message.
pub const MAX_MOD_HANDSHAKE_ENTRIES: usize = 256;

/// Single mod entry exchanged during session compatibility validation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NetworkModEntry {
    /// Mod identifier.
    pub id: ModId,
    /// Exact semantic version.
    pub version: ModVersion,
    /// SHA-256 package digest.
    pub digest: String,
    /// Whether mismatching this mod must reject the connection.
    pub required: bool,
}

/// Versioned mod-set compatibility announcement sent by server or client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModCompatibilityList {
    /// HG Mod API SemVer spoken by this peer.
    pub mod_api_version: ModVersion,
    /// Deterministic SHA-256 digest over all required mods sorted by [`ModId`].
    pub mod_set_digest: String,
    /// Sorted list of installed mods.
    pub mods: Vec<NetworkModEntry>,
}

/// Server-authoritative compatibility verdict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModCompatibilityVerdict {
    /// Client satisfies every server compatibility requirement.
    Compatible,
    /// Client rejected with explicit mismatch details.
    Incompatible(Vec<String>),
}

impl ModCompatibilityList {
    /// Builds a deterministic compatibility list from loaded packages.
    pub fn from_packages(packages: &[ModPackage]) -> ModResult<Self> {
        let mut entries: Vec<NetworkModEntry> = packages
            .iter()
            .map(|p| NetworkModEntry {
                id: p.manifest.id.clone(),
                version: p.manifest.version.clone(),
                digest: p.package_digest.clone(),
                required: p.manifest.network_required,
            })
            .collect();
        entries.sort_by(|a, b| a.id.cmp(&b.id));
        if entries.len() > MAX_MOD_HANDSHAKE_ENTRIES {
            return Err(ModError::NetworkCompatibility(format!(
                "mod list exceeds limit {MAX_MOD_HANDSHAKE_ENTRIES}"
            )));
        }
        let mod_set_digest = compute_mod_set_digest(&entries);
        Ok(Self {
            mod_api_version: ModVersion::parse(MOD_API_VERSION)?,
            mod_set_digest,
            mods: entries,
        })
    }

    /// Encodes this list into a bounded `hg_networking::Packet` (`MessageType::Payload`).
    pub fn encode_packet(&self, sequence: u32, max_packet_bytes: usize) -> ModResult<Packet> {
        self.validate()?;
        let json = serde_json::to_vec(self)
            .map_err(|e| ModError::NetworkCompatibility(format!("encode failed: {e}")))?;
        let total_payload = 6usize
            .checked_add(json.len())
            .ok_or_else(|| ModError::NetworkCompatibility("payload size overflow".to_owned()))?;
        if total_payload > MAX_MOD_HANDSHAKE_BYTES {
            return Err(ModError::NetworkCompatibility(format!(
                "handshake payload {total_payload} exceeds limit {MAX_MOD_HANDSHAKE_BYTES}"
            )));
        }
        let mut payload = Vec::with_capacity(total_payload);
        payload.extend_from_slice(&MOD_NET_MAGIC);
        payload.extend_from_slice(&MOD_NET_VERSION.to_be_bytes());
        payload.extend_from_slice(&json);
        let pkt = Packet::new(
            PROTOCOL_VERSION,
            DeliveryMode::ReliableOrdered,
            MessageType::Payload,
            sequence,
            payload,
        );
        // Validate against transport packet ceiling early.
        let _ = pkt
            .encode(max_packet_bytes)
            .map_err(|e| ModError::NetworkCompatibility(e.to_string()))?;
        Ok(pkt)
    }

    /// Strictly decodes and validates a `ModCompatibilityList` from an incoming `Packet`.
    pub fn decode_packet(packet: &Packet) -> ModResult<Self> {
        if packet.header.message_type != MessageType::Payload {
            return Err(ModError::NetworkCompatibility(
                "expected MessageType::Payload for mod handshake".to_owned(),
            ));
        }
        let raw = &packet.payload;
        if raw.len() < 6 || raw.len() > MAX_MOD_HANDSHAKE_BYTES {
            return Err(ModError::NetworkCompatibility(format!(
                "invalid handshake payload length {}",
                raw.len()
            )));
        }
        if raw[0..4] != MOD_NET_MAGIC {
            return Err(ModError::NetworkCompatibility(
                "invalid HGMN envelope magic".to_owned(),
            ));
        }
        let ver = u16::from_be_bytes([raw[4], raw[5]]);
        if ver != MOD_NET_VERSION {
            return Err(ModError::NetworkCompatibility(format!(
                "unsupported HGMN version {ver} (expected {MOD_NET_VERSION})"
            )));
        }
        let list: Self = serde_json::from_slice(&raw[6..])
            .map_err(|e| ModError::NetworkCompatibility(format!("malformed payload JSON: {e}")))?;
        list.validate()?;
        Ok(list)
    }

    /// Verifies duplicate IDs, entry count, digest format, and recomputes `mod_set_digest`.
    pub fn validate(&self) -> ModResult<()> {
        if self.mods.len() > MAX_MOD_HANDSHAKE_ENTRIES {
            return Err(ModError::NetworkCompatibility(format!(
                "mod list exceeds max {MAX_MOD_HANDSHAKE_ENTRIES}"
            )));
        }
        let mut by_id = BTreeMap::new();
        for m in &self.mods {
            if m.digest.len() != 64 || !m.digest.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(ModError::NetworkCompatibility(format!(
                    "invalid SHA-256 digest for mod '{}'",
                    m.id
                )));
            }
            if by_id.insert(m.id.clone(), ()).is_some() {
                return Err(ModError::NetworkCompatibility(format!(
                    "duplicate mod '{}' in compatibility list",
                    m.id
                )));
            }
        }
        let mut sorted = self.mods.clone();
        sorted.sort_by(|a, b| a.id.cmp(&b.id));
        let expected = compute_mod_set_digest(&sorted);
        if !self.mod_set_digest.eq_ignore_ascii_case(&expected) {
            return Err(ModError::NetworkCompatibility(format!(
                "mod_set_digest mismatch (expected {expected}, got {})",
                self.mod_set_digest
            )));
        }
        Ok(())
    }

    /// Server-authoritative comparison checking whether `client` matches `self` (server).
    pub fn validate_client(&self, client: &Self) -> ModCompatibilityVerdict {
        let mut issues = Vec::new();
        if self.mod_api_version != client.mod_api_version {
            issues.push(format!(
                "HG Mod API mismatch (server {}, client {})",
                self.mod_api_version, client.mod_api_version
            ));
        }

        let client_map: BTreeMap<&ModId, &NetworkModEntry> =
            client.mods.iter().map(|m| (&m.id, m)).collect();
        let server_map: BTreeMap<&ModId, &NetworkModEntry> =
            self.mods.iter().map(|m| (&m.id, m)).collect();

        for srv in self.mods.iter().filter(|m| m.required) {
            match client_map.get(&srv.id) {
                None => issues.push(format!("missing required mod '{}'", srv.id)),
                Some(cli) => {
                    if cli.version != srv.version {
                        issues.push(format!(
                            "version mismatch for '{}' (server {}, client {})",
                            srv.id, srv.version, cli.version
                        ));
                    } else if !cli.digest.eq_ignore_ascii_case(&srv.digest) {
                        issues.push(format!(
                            "digest mismatch for '{}' (server {}, client {})",
                            srv.id, srv.digest, cli.digest
                        ));
                    }
                }
            }
        }

        // Reject clients presenting required mods the server does not have.
        for cli in client.mods.iter().filter(|m| m.required) {
            if !server_map.contains_key(&cli.id) {
                issues.push(format!(
                    "client requires mod '{}' not present on server",
                    cli.id
                ));
            }
        }

        if issues.is_empty() {
            ModCompatibilityVerdict::Compatible
        } else {
            ModCompatibilityVerdict::Incompatible(issues)
        }
    }
}

/// Computes deterministic SHA-256 over sorted required mod `(id, version, digest)` entries.
pub fn compute_mod_set_digest(entries: &[NetworkModEntry]) -> String {
    let mut sorted: Vec<&NetworkModEntry> = entries.iter().filter(|e| e.required).collect();
    sorted.sort_by(|a, b| a.id.cmp(&b.id));
    let mut hasher = Sha256::new();
    hasher.update(b"HG-MOD-SET-V1\0");
    for e in sorted {
        hasher.update(e.id.as_str().as_bytes());
        hasher.update(*b"@");
        hasher.update(e.version.to_string().as_bytes());
        hasher.update(*b":");
        hasher.update(e.digest.to_ascii_lowercase().as_bytes());
        hasher.update(*b"\n");
    }
    hex::encode(hasher.finalize())
}
