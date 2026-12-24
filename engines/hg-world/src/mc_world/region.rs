//! Anvil `.mca` region file reader with strict sector bounds, `LZ4Block`, and `.mcc` support.
//!
//! Layout:
//! - Sector 0 (bytes `0..4096`): 1,024 4-byte location entries (`offset: u24 BE`, `count: u8`).
//! - Sector 1 (bytes `4096..8192`): 1,024 4-byte Unix timestamp entries (`u32 BE`).
//! - Sectors 2+: chunk payloads prefixed with `length: u32 BE` and `compression: u8`:
//!   - `1` = GZip (RFC 1952)
//!   - `2` = Zlib (RFC 1950, default)
//!   - `3` = Uncompressed raw NBT
//!   - `4` = `lz4-java` `LZ4Block` stream
//!   - `0x80` bit set = external overflow file `c.<chunk_x>.<chunk_z>.mcc` in the same folder

use std::fs;
use std::path::{Path, PathBuf};

use super::loader::{McWorldError, McWorldResult};
use super::nbt::{decompress_bounded, read_nbt, NbtCompression, NbtLimits, NbtTag};

/// Size of a single Anvil region sector in bytes (`4,096`).
pub const REGION_SECTOR_BYTES: usize = 4096;
/// Number of chunks along each horizontal edge of one region (`32 × 32 = 1,024`).
pub const REGION_EDGE_CHUNKS: usize = 32;
/// Total chunk slots per region file.
pub const REGION_CHUNK_SLOTS: usize = REGION_EDGE_CHUNKS * REGION_EDGE_CHUNKS;
/// Minimum valid `.mca` header size (location table + timestamp table).
pub const REGION_HEADER_BYTES: usize = REGION_SECTOR_BYTES * 2;
/// Default maximum region file size allowed when reading untrusted files (64 MiB).
pub const MAX_REGION_FILE_BYTES: u64 = 64 * 1024 * 1024;
/// Default maximum external `.mcc` overflow file size (32 MiB).
pub const MAX_EXTERNAL_CHUNK_BYTES: u64 = 32 * 1024 * 1024;

/// Compression scheme recorded in a chunk's 5-byte `.mca` header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McRegionCompression {
    /// Type `1` — GZip (RFC 1952).
    GZip,
    /// Type `2` — Zlib (RFC 1950, Minecraft default).
    Zlib,
    /// Type `3` — Uncompressed raw NBT.
    Uncompressed,
    /// Type `4` — `lz4-java` `LZ4Block` stream.
    Lz4,
    /// High bit `0x80` — external `c.<cx>.<cz>.mcc` overflow file with base codec ID (`1..=4`).
    ExternalOverflow(u8),
}

/// Decoded header metadata for a single chunk slot inside a `.mca` file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct McRegionEntry {
    /// Region-local chunk X (`0..32`).
    pub local_x: u8,
    /// Region-local chunk Z (`0..32`).
    pub local_z: u8,
    /// First sector index (`>= 2`).
    pub sector_offset: u32,
    /// Allocated sector count (`>= 1`).
    pub sector_count: u8,
    /// Last-modified Unix timestamp in seconds.
    pub timestamp: u32,
}

/// Read-only in-memory view of a validated Anvil `.mca` region file.
#[derive(Debug, Clone)]
pub struct McRegionFile {
    /// Region X coordinate (`r.<region_x>.<region_z>.mca`).
    pub region_x: i32,
    /// Region Z coordinate (`r.<region_x>.<region_z>.mca`).
    pub region_z: i32,
    /// Parent directory containing this `.mca` file (used to safely resolve `.mcc` overflow files).
    base_dir: Option<PathBuf>,
    entries: Vec<Option<McRegionEntry>>,
    bytes: Vec<u8>,
}

impl McRegionFile {
    /// Parses a `.mca` file filename `r.<rx>.<rz>.mca` strictly without accepting path separators.
    pub fn parse_region_filename(file_name: &str) -> Option<(i32, i32)> {
        let stem = file_name.strip_prefix("r.")?.strip_suffix(".mca")?;
        let mut parts = stem.split('.');
        let rx: i32 = parts.next()?.parse().ok()?;
        let rz: i32 = parts.next()?.parse().ok()?;
        if parts.next().is_some() {
            return None;
        }
        Some((rx, rz))
    }

    /// Reads and validates a `.mca` file from disk in read-only mode.
    pub fn open(region_x: i32, region_z: i32, path: &Path) -> McWorldResult<Self> {
        let meta = fs::symlink_metadata(path)
            .map_err(|e| McWorldError::Io(format!("stat region {}: {e}", path.display())))?;
        if meta.file_type().is_symlink() {
            return Err(McWorldError::UnsafePath(format!(
                "refusing symlink region file {}",
                path.display()
            )));
        }
        if meta.len() > MAX_REGION_FILE_BYTES {
            return Err(McWorldError::InvalidRegion(format!(
                "region file size {} exceeds limit {MAX_REGION_FILE_BYTES}",
                meta.len()
            )));
        }
        let bytes = fs::read(path)
            .map_err(|e| McWorldError::Io(format!("read region {}: {e}", path.display())))?;
        let mut region = Self::from_bytes(region_x, region_z, bytes)?;
        region.base_dir = path.parent().map(Path::to_path_buf);
        Ok(region)
    }

    /// Attaches a directory for resolving external `c.<cx>.<cz>.mcc` chunk overflow files.
    pub fn with_base_dir(mut self, dir: PathBuf) -> Self {
        self.base_dir = Some(dir);
        self
    }

    /// Validates an Anvil `.mca` region buffer and indexes all present chunk slots.
    pub fn from_bytes(region_x: i32, region_z: i32, bytes: Vec<u8>) -> McWorldResult<Self> {
        if bytes.len() < REGION_HEADER_BYTES {
            return Err(McWorldError::InvalidRegion(format!(
                "region payload {} bytes smaller than 8192-byte header",
                bytes.len()
            )));
        }
        let total_sectors = bytes.len() / REGION_SECTOR_BYTES;
        let mut entries = Vec::with_capacity(REGION_CHUNK_SLOTS);
        for slot in 0..REGION_CHUNK_SLOTS {
            let loc_off = slot * 4;
            let ts_off = REGION_SECTOR_BYTES + slot * 4;
            let sector_offset =
                u32::from_be_bytes([0, bytes[loc_off], bytes[loc_off + 1], bytes[loc_off + 2]]);
            let sector_count = bytes[loc_off + 3];
            let timestamp = u32::from_be_bytes([
                bytes[ts_off],
                bytes[ts_off + 1],
                bytes[ts_off + 2],
                bytes[ts_off + 3],
            ]);
            if sector_offset == 0 && sector_count == 0 {
                entries.push(None);
                continue;
            }
            if sector_offset < 2 || sector_count == 0 {
                return Err(McWorldError::InvalidRegion(format!(
                    "slot {slot} has invalid sector range offset={sector_offset}, count={sector_count}"
                )));
            }
            let end_sector = (sector_offset as usize)
                .checked_add(sector_count as usize)
                .ok_or_else(|| McWorldError::InvalidRegion("sector overflow".to_string()))?;
            if end_sector > total_sectors {
                return Err(McWorldError::InvalidRegion(format!(
                    "slot {slot} sector range {sector_offset}..{end_sector} exceeds file sectors {total_sectors}"
                )));
            }
            let local_x = (slot % REGION_EDGE_CHUNKS) as u8;
            let local_z = (slot / REGION_EDGE_CHUNKS) as u8;
            entries.push(Some(McRegionEntry {
                local_x,
                local_z,
                sector_offset,
                sector_count,
                timestamp,
            }));
        }

        // Reject overlapping allocated sector ranges across distinct chunk slots.
        let mut occupied: Vec<(usize, usize, usize)> = entries
            .iter()
            .enumerate()
            .filter_map(|(slot, entry)| {
                entry.map(|e| {
                    (
                        e.sector_offset as usize,
                        e.sector_offset as usize + e.sector_count as usize,
                        slot,
                    )
                })
            })
            .collect();
        occupied.sort_unstable_by_key(|&(start, _, _)| start);
        for pair in occupied.windows(2) {
            if pair[0].1 > pair[1].0 {
                return Err(McWorldError::InvalidRegion(format!(
                    "overlapping region sectors between slots {} and {}",
                    pair[0].2, pair[1].2
                )));
            }
        }

        Ok(Self {
            region_x,
            region_z,
            base_dir: None,
            entries,
            bytes,
        })
    }

    /// Returns metadata for all generated chunk slots in deterministic `(local_z, local_x)` order.
    pub fn present_entries(&self) -> impl Iterator<Item = McRegionEntry> + '_ {
        self.entries.iter().copied().flatten()
    }

    /// Returns the number of populated chunk slots in this region.
    pub fn present_count(&self) -> usize {
        self.entries.iter().filter(|e| e.is_some()).count()
    }

    /// Returns the header entry for local slot `(local_x, local_z)` (`0..32`).
    pub fn entry(&self, local_x: u8, local_z: u8) -> Option<McRegionEntry> {
        if usize::from(local_x) >= REGION_EDGE_CHUNKS || usize::from(local_z) >= REGION_EDGE_CHUNKS
        {
            return None;
        }
        let slot = usize::from(local_x) + usize::from(local_z) * REGION_EDGE_CHUNKS;
        self.entries[slot]
    }

    /// Extracts the raw compressed chunk payload and compression scheme for `(local_x, local_z)`.
    pub fn chunk_payload(
        &self,
        local_x: u8,
        local_z: u8,
    ) -> McWorldResult<Option<(McRegionCompression, &[u8])>> {
        let Some(entry) = self.entry(local_x, local_z) else {
            return Ok(None);
        };
        let start = (entry.sector_offset as usize)
            .checked_mul(REGION_SECTOR_BYTES)
            .ok_or_else(|| McWorldError::InvalidRegion("sector offset overflow".to_string()))?;
        let max_len = (entry.sector_count as usize)
            .checked_mul(REGION_SECTOR_BYTES)
            .ok_or_else(|| McWorldError::InvalidRegion("sector length overflow".to_string()))?;
        let sector_slice = self
            .bytes
            .get(start..start + max_len)
            .ok_or_else(|| McWorldError::InvalidRegion("sector slice out of bounds".to_string()))?;
        if sector_slice.len() < 5 {
            return Err(McWorldError::InvalidRegion(
                "chunk sector smaller than 5-byte prefix".to_string(),
            ));
        }
        let declared_len = u32::from_be_bytes([
            sector_slice[0],
            sector_slice[1],
            sector_slice[2],
            sector_slice[3],
        ]) as usize;
        if declared_len == 0 || declared_len.saturating_add(4) > sector_slice.len() {
            return Err(McWorldError::InvalidRegion(format!(
                "invalid chunk payload length {declared_len} inside {}-byte sector span",
                sector_slice.len()
            )));
        }
        let comp_byte = sector_slice[4];
        let compression = if comp_byte & 0x80 != 0 {
            McRegionCompression::ExternalOverflow(comp_byte & 0x7F)
        } else {
            match comp_byte {
                1 => McRegionCompression::GZip,
                2 => McRegionCompression::Zlib,
                3 => McRegionCompression::Uncompressed,
                4 => McRegionCompression::Lz4,
                other => {
                    return Err(McWorldError::UnsupportedCompression(format!(
                        "unknown .mca compression id {other}"
                    )));
                }
            }
        };
        let payload = &sector_slice[5..4 + declared_len];
        Ok(Some((compression, payload)))
    }

    /// Decompresses and parses the root NBT compound for local chunk `(local_x, local_z)`.
    ///
    /// Automatically resolves external `c.<cx>.<cz>.mcc` overflow files safely inside
    /// the same region directory when `compression & 0x80 != 0`.
    pub fn read_chunk_nbt(
        &self,
        local_x: u8,
        local_z: u8,
        limits: &NbtLimits,
    ) -> McWorldResult<Option<NbtTag>> {
        let Some((compression, payload)) = self.chunk_payload(local_x, local_z)? else {
            return Ok(None);
        };
        let decompressed = match compression {
            McRegionCompression::GZip => {
                decompress_bounded(payload, NbtCompression::GZip, limits.max_decompressed_bytes)?
            }
            McRegionCompression::Zlib => {
                decompress_bounded(payload, NbtCompression::Zlib, limits.max_decompressed_bytes)?
            }
            McRegionCompression::Uncompressed => {
                decompress_bounded(payload, NbtCompression::None, limits.max_decompressed_bytes)?
            }
            McRegionCompression::Lz4 => decompress_bounded(
                payload,
                NbtCompression::Lz4Java,
                limits.max_decompressed_bytes,
            )?,
            McRegionCompression::ExternalOverflow(inner_id) => {
                let inner_comp = match inner_id {
                    1 => NbtCompression::GZip,
                    2 => NbtCompression::Zlib,
                    3 => NbtCompression::None,
                    4 => NbtCompression::Lz4Java,
                    other => {
                        return Err(McWorldError::UnsupportedCompression(format!(
                            "unknown external .mcc compression id {other}"
                        )));
                    }
                };
                let ext_bytes = self.read_external_chunk_file(local_x, local_z, limits)?;
                decompress_bounded(&ext_bytes, inner_comp, limits.max_decompressed_bytes)?
            }
        };
        let (_name, root) = read_nbt(&decompressed, limits)?;
        Ok(Some(root))
    }

    fn read_external_chunk_file(
        &self,
        local_x: u8,
        local_z: u8,
        limits: &NbtLimits,
    ) -> McWorldResult<Vec<u8>> {
        let Some(base_dir) = self.base_dir.as_deref() else {
            return Err(McWorldError::MissingExternalChunk(
                "external .mcc chunk referenced but region has no base directory".into(),
            ));
        };
        let chunk_x = self
            .region_x
            .checked_mul(REGION_EDGE_CHUNKS as i32)
            .and_then(|v| v.checked_add(i32::from(local_x)))
            .ok_or_else(|| McWorldError::InvalidRegion("external chunk_x overflow".into()))?;
        let chunk_z = self
            .region_z
            .checked_mul(REGION_EDGE_CHUNKS as i32)
            .and_then(|v| v.checked_add(i32::from(local_z)))
            .ok_or_else(|| McWorldError::InvalidRegion("external chunk_z overflow".into()))?;

        // Filename is generated strictly from validated integers — zero untrusted path input.
        let file_name = format!("c.{chunk_x}.{chunk_z}.mcc");
        let path = base_dir.join(&file_name);
        if !path.exists() {
            return Err(McWorldError::MissingExternalChunk(format!(
                "missing external chunk file '{file_name}'"
            )));
        }

        let meta = fs::symlink_metadata(&path)
            .map_err(|e| McWorldError::Io(format!("stat external chunk {file_name}: {e}")))?;
        if meta.file_type().is_symlink() {
            return Err(McWorldError::UnsafePath(format!(
                "refusing symlink external chunk file '{file_name}'"
            )));
        }
        if !meta.is_file() {
            return Err(McWorldError::UnsafePath(format!(
                "external chunk '{file_name}' is not a regular file"
            )));
        }

        // Verify canonical containment inside `base_dir` to defeat reparse/junction escapes.
        let canon_base = base_dir
            .canonicalize()
            .map_err(|e| McWorldError::Io(format!("canonicalize region dir: {e}")))?;
        let canon_file = path
            .canonicalize()
            .map_err(|e| McWorldError::Io(format!("canonicalize {file_name}: {e}")))?;
        if canon_file.parent() != Some(canon_base.as_path()) {
            return Err(McWorldError::UnsafePath(format!(
                "external chunk '{file_name}' escapes region directory"
            )));
        }

        let max_file = MAX_EXTERNAL_CHUNK_BYTES.min(limits.max_decompressed_bytes as u64);
        if meta.len() == 0 {
            return Err(McWorldError::InvalidRegion(format!(
                "external chunk '{file_name}' is empty"
            )));
        }
        if meta.len() > max_file {
            return Err(McWorldError::NbtLimitExceeded(format!(
                "external chunk '{file_name}' ({} bytes) exceeds limit {max_file}",
                meta.len()
            )));
        }

        fs::read(&canon_file)
            .map_err(|e| McWorldError::Io(format!("read external chunk {file_name}: {e}")))
    }
}
