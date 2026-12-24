//! Pure-Rust, safe (`#![forbid(unsafe_code)]`) decoder for the `lz4-java`
//! `LZ4BlockInputStream` format used by Minecraft Java Edition `.mca` region files
//! (`compression = 4`).
//!
//! ## Wire Format (per block, concatenated until EOF)
//! - Bytes `0..8`: ASCII magic `b"LZ4Block"`
//! - Byte `8`: `token`
//!   - High nibble (`token & 0xF0`): `0x10` = raw uncompressed, `0x20` = LZ4 block
//!   - Low nibble (`token & 0x0F`): compression level (`log2(block_size) - 10`, valid `0..=15`)
//! - Bytes `9..13`: `compressed_len` (`u32`, little-endian)
//! - Bytes `13..17`: `decompressed_len` (`u32`, little-endian)
//! - Bytes `17..21`: `checksum` (`u32`, little-endian) =
//!   `XXHash32(decompressed, seed = 0x9747_b28c) & 0x0FFF_FFFF`
//!
//! Note: This is `lz4-java`'s block stream format, NOT the standard LZ4 Frame format.

use super::loader::{McWorldError, McWorldResult};

/// 8-byte ASCII stream magic emitted by `net.jpountz.lz4.LZ4BlockOutputStream`.
pub const LZ4_BLOCK_MAGIC: &[u8; 8] = b"LZ4Block";
/// Fixed byte length of each `LZ4Block` header.
pub const LZ4_BLOCK_HEADER_LEN: usize = 21;
/// Compression method flag: uncompressed raw block.
pub const LZ4_METHOD_RAW: u8 = 0x10;
/// Compression method flag: LZ4 block-compressed payload.
pub const LZ4_METHOD_LZ4: u8 = 0x20;
/// Default `XXHash32` seed used by `lz4-java` (`LZ4BlockOutputStream`).
pub const LZ4_JAVA_XXHASH_SEED: u32 = 0x9747_b28c;
/// 28-bit mask applied by `StreamingXXHash32.asChecksum().getValue()`.
pub const LZ4_JAVA_CHECKSUM_MASK: u32 = 0x0FFF_FFFF;

/// Computes `XXHash32` (32-bit, little-endian lane order) over `data` with `seed`.
pub fn xxhash32(data: &[u8], seed: u32) -> u32 {
    const P1: u32 = 0x9E37_79B1;
    const P2: u32 = 0x85EB_CA77;
    const P3: u32 = 0xC2B2_AE3D;
    const P4: u32 = 0x27D4_EB2F;
    const P5: u32 = 0x1656_67B1;

    let mut pos = 0usize;
    let mut h: u32;

    if data.len() >= 16 {
        let mut v1 = seed.wrapping_add(P1).wrapping_add(P2);
        let mut v2 = seed.wrapping_add(P2);
        let mut v3 = seed;
        let mut v4 = seed.wrapping_sub(P1);

        while pos + 16 <= data.len() {
            v1 = xxh_round(v1, read_u32_le(&data[pos..pos + 4]), P1, P2);
            v2 = xxh_round(v2, read_u32_le(&data[pos + 4..pos + 8]), P1, P2);
            v3 = xxh_round(v3, read_u32_le(&data[pos + 8..pos + 12]), P1, P2);
            v4 = xxh_round(v4, read_u32_le(&data[pos + 12..pos + 16]), P1, P2);
            pos += 16;
        }
        h = v1
            .rotate_left(1)
            .wrapping_add(v2.rotate_left(7))
            .wrapping_add(v3.rotate_left(12))
            .wrapping_add(v4.rotate_left(18));
    } else {
        h = seed.wrapping_add(P5);
    }

    h = h.wrapping_add(data.len() as u32);

    while pos + 4 <= data.len() {
        h = h
            .wrapping_add(read_u32_le(&data[pos..pos + 4]).wrapping_mul(P3))
            .rotate_left(17)
            .wrapping_mul(P4);
        pos += 4;
    }

    while pos < data.len() {
        h = h
            .wrapping_add(u32::from(data[pos]).wrapping_mul(P5))
            .rotate_left(11)
            .wrapping_mul(P1);
        pos += 1;
    }

    h ^= h >> 15;
    h = h.wrapping_mul(P2);
    h ^= h >> 13;
    h = h.wrapping_mul(P3);
    h ^= h >> 16;
    h
}

#[inline]
fn xxh_round(acc: u32, input: u32, p1: u32, p2: u32) -> u32 {
    acc.wrapping_add(input.wrapping_mul(p2))
        .rotate_left(13)
        .wrapping_mul(p1)
}

#[inline]
fn read_u32_le(slice: &[u8]) -> u32 {
    u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]])
}

/// Computes the 28-bit masked `lz4-java` block checksum.
#[inline]
pub fn lz4_java_checksum(decompressed: &[u8]) -> u32 {
    xxhash32(decompressed, LZ4_JAVA_XXHASH_SEED) & LZ4_JAVA_CHECKSUM_MASK
}

/// Decompresses an `lz4-java` `LZ4Block` stream while strictly enforcing `max_bytes`.
pub fn decompress_lz4_java_bounded(input: &[u8], max_bytes: usize) -> McWorldResult<Vec<u8>> {
    if input.is_empty() {
        return Err(McWorldError::DecompressionFailed(
            "lz4: empty input stream".into(),
        ));
    }

    let mut pos = 0usize;
    let mut output = Vec::new();

    while pos < input.len() {
        let header = input.get(pos..pos + LZ4_BLOCK_HEADER_LEN).ok_or_else(|| {
            McWorldError::DecompressionFailed(format!(
                "lz4: truncated block header at offset {pos} (need {LZ4_BLOCK_HEADER_LEN} bytes, have {})",
                input.len().saturating_sub(pos)
            ))
        })?;
        pos += LZ4_BLOCK_HEADER_LEN;

        if &header[0..8] != LZ4_BLOCK_MAGIC {
            return Err(McWorldError::DecompressionFailed(
                "lz4: invalid LZ4Block magic header".into(),
            ));
        }
        let token = header[8];
        let method = token & 0xF0;
        if method != LZ4_METHOD_RAW && method != LZ4_METHOD_LZ4 {
            return Err(McWorldError::DecompressionFailed(format!(
                "lz4: unsupported compression method token 0x{method:02x}"
            )));
        }

        let compressed_len = read_u32_le(&header[9..13]) as usize;
        let decompressed_len = read_u32_le(&header[13..17]) as usize;
        let expected_check = read_u32_le(&header[17..21]);

        if compressed_len == 0 && decompressed_len == 0 {
            if expected_check != 0 {
                return Err(McWorldError::DecompressionFailed(format!(
                    "lz4: non-zero end-of-stream checksum 0x{expected_check:08x}"
                )));
            }
            break;
        }

        let total_after = output.len().checked_add(decompressed_len).ok_or_else(|| {
            McWorldError::NbtLimitExceeded("lz4: decompressed length overflow".into())
        })?;
        if total_after > max_bytes {
            return Err(McWorldError::NbtLimitExceeded(format!(
                "lz4: decompressed output {total_after} bytes exceeds limit {max_bytes}"
            )));
        }

        let payload = input.get(pos..pos + compressed_len).ok_or_else(|| {
            McWorldError::DecompressionFailed(format!(
                "lz4: truncated block payload at offset {pos} (need {compressed_len} bytes, have {})",
                input.len().saturating_sub(pos)
            ))
        })?;
        pos += compressed_len;

        let block_start = output.len();
        match method {
            LZ4_METHOD_RAW => {
                if compressed_len != decompressed_len {
                    return Err(McWorldError::DecompressionFailed(format!(
                        "lz4: raw block length mismatch compressed={compressed_len} decompressed={decompressed_len}"
                    )));
                }
                output.extend_from_slice(payload);
            }
            LZ4_METHOD_LZ4 => {
                decode_lz4_block(payload, decompressed_len, &mut output)?;
            }
            _ => unreachable!(),
        }

        let block_out = &output[block_start..];
        if block_out.len() != decompressed_len {
            return Err(McWorldError::DecompressionFailed(format!(
                "lz4: decoded block length {} != header decompressed_len {decompressed_len}",
                block_out.len()
            )));
        }
        let actual_check = lz4_java_checksum(block_out);
        if actual_check != expected_check {
            return Err(McWorldError::DecompressionFailed(format!(
                "lz4: XXHash32 checksum mismatch (got 0x{actual_check:08x}, expected 0x{expected_check:08x})"
            )));
        }
    }

    Ok(output)
}

/// Decodes a single raw LZ4 block into `out`, stopping at exactly `expected_len` new bytes.
fn decode_lz4_block(src: &[u8], expected_len: usize, out: &mut Vec<u8>) -> McWorldResult<()> {
    let start_len = out.len();
    out.reserve(expected_len.min(64 * 1024));
    let mut i = 0usize;

    while i < src.len() {
        let token = src[i];
        i += 1;

        // Literal run length.
        let mut lit_len = usize::from(token >> 4);
        if lit_len == 15 {
            lit_len = read_lz4_extra_len(src, &mut i, lit_len)?;
        }
        let lit_end = i.checked_add(lit_len).ok_or_else(|| {
            McWorldError::DecompressionFailed("lz4: literal offset overflow".into())
        })?;
        let lit = src.get(i..lit_end).ok_or_else(|| {
            McWorldError::DecompressionFailed("lz4: truncated literal sequence".into())
        })?;
        i = lit_end;

        let written_after_lit = (out.len() - start_len)
            .checked_add(lit_len)
            .ok_or_else(|| McWorldError::DecompressionFailed("lz4: output overflow".into()))?;
        if written_after_lit > expected_len {
            return Err(McWorldError::DecompressionFailed(
                "lz4: literals exceed declared decompressed_len".into(),
            ));
        }
        out.extend_from_slice(lit);

        // Last sequence omits offset + match.
        if i == src.len() {
            break;
        }

        let off_bytes = src.get(i..i + 2).ok_or_else(|| {
            McWorldError::DecompressionFailed("lz4: truncated match offset".into())
        })?;
        i += 2;
        let offset = usize::from(u16::from_le_bytes([off_bytes[0], off_bytes[1]]));
        if offset == 0 || offset > (out.len() - start_len) {
            return Err(McWorldError::DecompressionFailed(format!(
                "lz4: invalid match offset {offset} (current block output {})",
                out.len() - start_len
            )));
        }

        let mut match_len = usize::from(token & 0x0F) + 4;
        if (token & 0x0F) == 15 {
            match_len = read_lz4_extra_len(src, &mut i, match_len)?;
        }

        let written_after_match = (out.len() - start_len)
            .checked_add(match_len)
            .ok_or_else(|| McWorldError::DecompressionFailed("lz4: match overflow".into()))?;
        if written_after_match > expected_len {
            return Err(McWorldError::DecompressionFailed(
                "lz4: match exceeds declared decompressed_len".into(),
            ));
        }

        // Byte-by-byte copy handles overlapping matches safely without unsafe code.
        for _ in 0..match_len {
            let src_idx = out.len() - offset;
            let b = out[src_idx];
            out.push(b);
        }
    }

    if out.len() - start_len != expected_len {
        return Err(McWorldError::DecompressionFailed(format!(
            "lz4: block underflow (got {} bytes, expected {expected_len})",
            out.len() - start_len
        )));
    }
    Ok(())
}

fn read_lz4_extra_len(src: &[u8], pos: &mut usize, mut total: usize) -> McWorldResult<usize> {
    loop {
        let byte = *src.get(*pos).ok_or_else(|| {
            McWorldError::DecompressionFailed("lz4: truncated length extension".into())
        })?;
        *pos += 1;
        total = total.checked_add(usize::from(byte)).ok_or_else(|| {
            McWorldError::DecompressionFailed("lz4: length extension overflow".into())
        })?;
        if byte != 255 {
            return Ok(total);
        }
    }
}

/// Encodes `data` as an `lz4-java` raw `LZ4Block` stream (used in deterministic tests).
pub fn encode_lz4_java_raw_block(data: &[u8]) -> McWorldResult<Vec<u8>> {
    let len = u32::try_from(data.len())
        .map_err(|_| McWorldError::DecompressionFailed("lz4: payload exceeds u32".into()))?;
    let check = lz4_java_checksum(data);
    let mut out = Vec::with_capacity(LZ4_BLOCK_HEADER_LEN * 2 + data.len());
    out.extend_from_slice(LZ4_BLOCK_MAGIC);
    out.push(LZ4_METHOD_RAW | 0x06); // level 6 => 64 KiB default block size
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&check.to_le_bytes());
    out.extend_from_slice(data);
    // Append end-of-stream marker block.
    out.extend_from_slice(LZ4_BLOCK_MAGIC);
    out.push(LZ4_METHOD_RAW | 0x06);
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    Ok(out)
}
