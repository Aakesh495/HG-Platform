//! Strict, bounded big-endian NBT (Named Binary Tag) parser and writer.
//!
//! Enforces configurable limits on recursion depth, total tag count, string length,
//! array element counts, and decompressed payload size to defend against malformed
//! or maliciously crafted archives (zip/gzip/lz4 bombs and stack-overflow payloads).
//!
//! Supports **Java Modified UTF-8** (used by `java.io.DataInput.readUTF` in NBT):
//! - Embedded NUL encoded as two bytes `0xC0 0x80` -> `'\0'`.
//! - Supplementary Unicode scalar values (`U+10000..=U+10FFFF`) encoded as CESU-8
//!   UTF-16 surrogate pairs (`0xED 0xA0..=0xAF ... 0xED 0xB0..=0xBF ...`).
//! - Strict rejection of raw `0x00`, lone surrogates, overlong sequences, and invalid bytes.

use std::collections::BTreeMap;
use std::io::{Read, Write};

use flate2::read::{GzDecoder, ZlibDecoder};
use flate2::write::{GzEncoder, ZlibEncoder};
use flate2::Compression;

use super::loader::{McWorldError, McWorldResult};
use super::lz4::decompress_lz4_java_bounded;

/// Default safety bounds for untrusted NBT decoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NbtLimits {
    /// Maximum nested `Compound` / `List` recursion depth.
    pub max_depth: usize,
    /// Maximum total tag nodes parsed across a single document.
    pub max_tags: usize,
    /// Maximum byte length of a single `TAG_String`.
    pub max_string_bytes: usize,
    /// Maximum element count in a single `List`, `ByteArray`, `IntArray`, or `LongArray`.
    pub max_array_len: usize,
    /// Maximum decompressed output bytes accepted by [`decompress_bounded`].
    pub max_decompressed_bytes: usize,
}

impl Default for NbtLimits {
    fn default() -> Self {
        Self {
            max_depth: 64,
            max_tags: 250_000,
            max_string_bytes: 64 * 1024,
            max_array_len: 1_048_576,
            max_decompressed_bytes: 16 * 1024 * 1024,
        }
    }
}

/// Supported NBT stream compression wrappers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NbtCompression {
    /// Raw uncompressed big-endian NBT.
    None,
    /// GZip (RFC 1952), used by `level.dat` and `.mca` compression type `1`.
    GZip,
    /// Zlib (RFC 1950), default `.mca` compression type `2`.
    Zlib,
    /// `lz4-java` `LZ4Block` stream (`.mca` compression type `4`).
    Lz4Java,
}

/// Complete representation of all 13 standard big-endian NBT tag types (`0..=12`).
#[derive(Debug, Clone, PartialEq)]
pub enum NbtTag {
    /// `TAG_Byte` (1).
    Byte(i8),
    /// `TAG_Short` (2).
    Short(i16),
    /// `TAG_Int` (3).
    Int(i32),
    /// `TAG_Long` (4).
    Long(i64),
    /// `TAG_Float` (5).
    Float(f32),
    /// `TAG_Double` (6).
    Double(f64),
    /// `TAG_Byte_Array` (7).
    ByteArray(Vec<i8>),
    /// `TAG_String` (8).
    String(String),
    /// `TAG_List` (9).
    List(Vec<NbtTag>),
    /// `TAG_Compound` (10) using deterministic `BTreeMap` key ordering.
    Compound(BTreeMap<String, NbtTag>),
    /// `TAG_Int_Array` (11).
    IntArray(Vec<i32>),
    /// `TAG_Long_Array` (12).
    LongArray(Vec<i64>),
}

impl NbtTag {
    /// Returns the binary NBT tag type ID (`1..=12`).
    pub const fn type_id(&self) -> u8 {
        match self {
            Self::Byte(_) => 1,
            Self::Short(_) => 2,
            Self::Int(_) => 3,
            Self::Long(_) => 4,
            Self::Float(_) => 5,
            Self::Double(_) => 6,
            Self::ByteArray(_) => 7,
            Self::String(_) => 8,
            Self::List(_) => 9,
            Self::Compound(_) => 10,
            Self::IntArray(_) => 11,
            Self::LongArray(_) => 12,
        }
    }

    /// Returns this tag as a compound map if it is [`NbtTag::Compound`].
    pub fn as_compound(&self) -> Option<&BTreeMap<String, NbtTag>> {
        match self {
            Self::Compound(map) => Some(map),
            _ => None,
        }
    }

    /// Returns this tag as a string slice if it is [`NbtTag::String`].
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s.as_str()),
            _ => None,
        }
    }

    /// Returns this tag as an `i8` if it is [`NbtTag::Byte`].
    pub fn as_i8(&self) -> Option<i8> {
        match self {
            Self::Byte(v) => Some(*v),
            _ => None,
        }
    }

    /// Returns this tag as an `i32` if it is [`NbtTag::Int`].
    pub fn as_i32(&self) -> Option<i32> {
        match self {
            Self::Int(v) => Some(*v),
            _ => None,
        }
    }

    /// Returns this tag as an `i64` if it is [`NbtTag::Long`].
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Long(v) => Some(*v),
            _ => None,
        }
    }

    /// Returns this tag as an `f32` if it is [`NbtTag::Float`].
    pub fn as_f32(&self) -> Option<f32> {
        match self {
            Self::Float(v) => Some(*v),
            _ => None,
        }
    }

    /// Returns this tag as an `f64` if it is [`NbtTag::Double`].
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Double(v) => Some(*v),
            _ => None,
        }
    }

    /// Returns this tag as a byte slice if it is [`NbtTag::ByteArray`].
    pub fn as_byte_array(&self) -> Option<&[i8]> {
        match self {
            Self::ByteArray(items) => Some(items.as_slice()),
            _ => None,
        }
    }

    /// Returns this tag as a list slice if it is [`NbtTag::List`].
    pub fn as_list(&self) -> Option<&[NbtTag]> {
        match self {
            Self::List(items) => Some(items.as_slice()),
            _ => None,
        }
    }

    /// Returns this tag as an `i32` array slice if it is [`NbtTag::IntArray`].
    pub fn as_int_array(&self) -> Option<&[i32]> {
        match self {
            Self::IntArray(items) => Some(items.as_slice()),
            _ => None,
        }
    }

    /// Returns this tag as an `i64` array slice if it is [`NbtTag::LongArray`].
    pub fn as_long_array(&self) -> Option<&[i64]> {
        match self {
            Self::LongArray(items) => Some(items.as_slice()),
            _ => None,
        }
    }
}

/// Decodes a Java Modified UTF-8 byte sequence (including `0xC0 0x80` embedded NUL
/// and CESU-8 UTF-16 surrogate pairs) strictly into a Rust `String`.
pub fn decode_modified_utf8(bytes: &[u8]) -> McWorldResult<String> {
    if bytes.is_ascii() && !bytes.contains(&0) {
        return String::from_utf8(bytes.to_vec())
            .map_err(|e| McWorldError::InvalidNbt(format!("invalid ASCII string: {e}")));
    }

    let mut out = String::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        let b0 = bytes[i];
        match b0 {
            0x00 => {
                return Err(McWorldError::InvalidNbt(
                    "raw NUL byte invalid in Java modified UTF-8 (expected 0xC0 0x80)".into(),
                ));
            }
            0x01..=0x7F => {
                out.push(b0 as char);
                i += 1;
            }
            0xC0..=0xDF => {
                let b1 = *bytes.get(i + 1).ok_or_else(|| {
                    McWorldError::InvalidNbt("truncated 2-byte modified UTF-8".into())
                })?;
                if (b1 & 0xC0) != 0x80 {
                    return Err(McWorldError::InvalidNbt(
                        "invalid continuation byte in 2-byte modified UTF-8".into(),
                    ));
                }
                let cp = ((u32::from(b0 & 0x1F)) << 6) | u32::from(b1 & 0x3F);
                // Java modified UTF-8 permits 0xC0 0x80 strictly for U+0000; reject other overlongs.
                if cp != 0 && cp < 0x80 {
                    return Err(McWorldError::InvalidNbt(format!(
                        "overlong 2-byte modified UTF-8 encoding for U+{cp:04X}"
                    )));
                }
                let ch = char::from_u32(cp)
                    .ok_or_else(|| McWorldError::InvalidNbt("invalid 2-byte scalar".into()))?;
                out.push(ch);
                i += 2;
            }
            0xE0..=0xEF => {
                let unit = read_cesu8_3byte(bytes, i)?;
                i += 3;
                if (0xD800..=0xDBFF).contains(&unit) {
                    // High surrogate must be immediately followed by a 3-byte low surrogate.
                    let low = read_cesu8_3byte(bytes, i).map_err(|_| {
                        McWorldError::InvalidNbt("lone high surrogate in modified UTF-8".into())
                    })?;
                    if !(0xDC00..=0xDFFF).contains(&low) {
                        return Err(McWorldError::InvalidNbt(
                            "high surrogate not followed by valid low surrogate".into(),
                        ));
                    }
                    i += 3;
                    let cp =
                        0x1_0000 + ((u32::from(unit - 0xD800)) << 10) + u32::from(low - 0xDC00);
                    let ch = char::from_u32(cp).ok_or_else(|| {
                        McWorldError::InvalidNbt("invalid surrogate-pair scalar".into())
                    })?;
                    out.push(ch);
                } else if (0xDC00..=0xDFFF).contains(&unit) {
                    return Err(McWorldError::InvalidNbt(
                        "unexpected lone low surrogate in modified UTF-8".into(),
                    ));
                } else {
                    let ch = char::from_u32(u32::from(unit))
                        .ok_or_else(|| McWorldError::InvalidNbt("invalid 3-byte scalar".into()))?;
                    out.push(ch);
                }
            }
            _ => {
                return Err(McWorldError::InvalidNbt(format!(
                    "invalid leading byte 0x{b0:02x} in Java modified UTF-8"
                )));
            }
        }
    }
    Ok(out)
}

fn read_cesu8_3byte(bytes: &[u8], i: usize) -> McWorldResult<u16> {
    let b0 = *bytes
        .get(i)
        .ok_or_else(|| McWorldError::InvalidNbt("truncated 3-byte modified UTF-8".into()))?;
    let b1 = *bytes
        .get(i + 1)
        .ok_or_else(|| McWorldError::InvalidNbt("truncated 3-byte modified UTF-8".into()))?;
    let b2 = *bytes
        .get(i + 2)
        .ok_or_else(|| McWorldError::InvalidNbt("truncated 3-byte modified UTF-8".into()))?;
    if !(0xE0..=0xEF).contains(&b0) || (b1 & 0xC0) != 0x80 || (b2 & 0xC0) != 0x80 {
        return Err(McWorldError::InvalidNbt(
            "invalid 3-byte modified UTF-8 sequence".into(),
        ));
    }
    let val = ((u16::from(b0 & 0x0F)) << 12) | ((u16::from(b1 & 0x3F)) << 6) | u16::from(b2 & 0x3F);
    if val < 0x0800 {
        return Err(McWorldError::InvalidNbt(format!(
            "overlong 3-byte modified UTF-8 encoding for U+{val:04X}"
        )));
    }
    Ok(val)
}

/// Encodes a Rust `&str` into Java Modified UTF-8 (`0xC0 0x80` for NUL, CESU-8 pairs for astral).
pub fn encode_modified_utf8(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    for ch in s.chars() {
        let cp = ch as u32;
        if cp == 0 {
            out.push(0xC0);
            out.push(0x80);
        } else if cp <= 0x7F {
            out.push(cp as u8);
        } else if cp <= 0x07FF {
            out.push(0xC0 | ((cp >> 6) as u8));
            out.push(0x80 | ((cp & 0x3F) as u8));
        } else if cp <= 0xFFFF {
            push_cesu8_unit(&mut out, cp as u16);
        } else {
            let mut units = [0u16; 2];
            ch.encode_utf16(&mut units);
            push_cesu8_unit(&mut out, units[0]);
            push_cesu8_unit(&mut out, units[1]);
        }
    }
    out
}

#[inline]
fn push_cesu8_unit(out: &mut Vec<u8>, u: u16) {
    out.push(0xE0 | ((u >> 12) as u8));
    out.push(0x80 | (((u >> 6) & 0x3F) as u8));
    out.push(0x80 | ((u & 0x3F) as u8));
}

/// Decompresses `input` using `compression` while strictly enforcing `max_bytes`.
pub fn decompress_bounded(
    input: &[u8],
    compression: NbtCompression,
    max_bytes: usize,
) -> McWorldResult<Vec<u8>> {
    match compression {
        NbtCompression::None => {
            if input.len() > max_bytes {
                return Err(McWorldError::NbtLimitExceeded(format!(
                    "uncompressed payload length {} exceeds limit {max_bytes}",
                    input.len()
                )));
            }
            Ok(input.to_vec())
        }
        NbtCompression::GZip => read_limited(GzDecoder::new(input), max_bytes, "gzip"),
        NbtCompression::Zlib => read_limited(ZlibDecoder::new(input), max_bytes, "zlib"),
        NbtCompression::Lz4Java => decompress_lz4_java_bounded(input, max_bytes),
    }
}

fn read_limited<R: Read>(reader: R, max_bytes: usize, label: &str) -> McWorldResult<Vec<u8>> {
    let limit = (max_bytes as u64).saturating_add(1);
    let mut out = Vec::new();
    reader
        .take(limit)
        .read_to_end(&mut out)
        .map_err(|e| McWorldError::DecompressionFailed(format!("{label}: {e}")))?;
    if out.len() > max_bytes {
        return Err(McWorldError::NbtLimitExceeded(format!(
            "{label} decompressed output exceeds limit {max_bytes} bytes"
        )));
    }
    Ok(out)
}

/// Detects compression wrapper from magic bytes (GZip, Zlib, `LZ4Block`, else raw NBT)
/// and parses the root named compound.
pub fn read_nbt_auto(input: &[u8], limits: &NbtLimits) -> McWorldResult<(String, NbtTag)> {
    let compression = match input {
        [0x1F, 0x8B, ..] => NbtCompression::GZip,
        [0x78, 0x01 | 0x5E | 0x9C | 0xDA, ..] => NbtCompression::Zlib,
        b if b.starts_with(b"LZ4Block") => NbtCompression::Lz4Java,
        _ => NbtCompression::None,
    };
    let raw = decompress_bounded(input, compression, limits.max_decompressed_bytes)?;
    read_nbt(&raw, limits)
}

/// Parses an uncompressed big-endian NBT document whose root must be `TAG_Compound` (10).
pub fn read_nbt(bytes: &[u8], limits: &NbtLimits) -> McWorldResult<(String, NbtTag)> {
    let mut cursor = NbtCursor {
        bytes,
        pos: 0,
        limits,
        tags_seen: 0,
    };
    let root_id = cursor.read_u8()?;
    if root_id != 10 {
        return Err(McWorldError::InvalidNbt(format!(
            "expected root TAG_Compound (10), got tag type {root_id}"
        )));
    }
    let name = cursor.read_string()?;
    let root = cursor.read_payload(10, 0)?;
    Ok((name, root))
}

struct NbtCursor<'a> {
    bytes: &'a [u8],
    pos: usize,
    limits: &'a NbtLimits,
    tags_seen: usize,
}

impl<'a> NbtCursor<'a> {
    fn bump_tags(&mut self) -> McWorldResult<()> {
        self.tags_seen = self.tags_seen.saturating_add(1);
        if self.tags_seen > self.limits.max_tags {
            return Err(McWorldError::NbtLimitExceeded(format!(
                "tag count exceeds limit {}",
                self.limits.max_tags
            )));
        }
        Ok(())
    }

    fn take(&mut self, n: usize) -> McWorldResult<&'a [u8]> {
        let end = self
            .pos
            .checked_add(n)
            .ok_or_else(|| McWorldError::InvalidNbt("offset overflow".to_string()))?;
        if end > self.bytes.len() {
            return Err(McWorldError::InvalidNbt(format!(
                "unexpected EOF at offset {} (need {n} bytes, have {})",
                self.pos,
                self.bytes.len().saturating_sub(self.pos)
            )));
        }
        let slice = &self.bytes[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn read_u8(&mut self) -> McWorldResult<u8> {
        Ok(self.take(1)?[0])
    }

    fn read_i8(&mut self) -> McWorldResult<i8> {
        Ok(self.read_u8()? as i8)
    }

    fn read_i16(&mut self) -> McWorldResult<i16> {
        let b: [u8; 2] = self
            .take(2)?
            .try_into()
            .map_err(|_| McWorldError::InvalidNbt("short slice conversion failed".to_string()))?;
        Ok(i16::from_be_bytes(b))
    }

    fn read_u16(&mut self) -> McWorldResult<u16> {
        let b: [u8; 2] = self
            .take(2)?
            .try_into()
            .map_err(|_| McWorldError::InvalidNbt("u16 slice conversion failed".to_string()))?;
        Ok(u16::from_be_bytes(b))
    }

    fn read_i32(&mut self) -> McWorldResult<i32> {
        let b: [u8; 4] = self
            .take(4)?
            .try_into()
            .map_err(|_| McWorldError::InvalidNbt("int slice conversion failed".to_string()))?;
        Ok(i32::from_be_bytes(b))
    }

    fn read_i64(&mut self) -> McWorldResult<i64> {
        let b: [u8; 8] = self
            .take(8)?
            .try_into()
            .map_err(|_| McWorldError::InvalidNbt("long slice conversion failed".to_string()))?;
        Ok(i64::from_be_bytes(b))
    }

    fn read_f32(&mut self) -> McWorldResult<f32> {
        let b: [u8; 4] = self
            .take(4)?
            .try_into()
            .map_err(|_| McWorldError::InvalidNbt("float slice conversion failed".to_string()))?;
        Ok(f32::from_be_bytes(b))
    }

    fn read_f64(&mut self) -> McWorldResult<f64> {
        let b: [u8; 8] = self
            .take(8)?
            .try_into()
            .map_err(|_| McWorldError::InvalidNbt("double slice conversion failed".to_string()))?;
        Ok(f64::from_be_bytes(b))
    }

    fn read_len(&mut self, label: &str) -> McWorldResult<usize> {
        let raw = self.read_i32()?;
        if raw < 0 {
            return Err(McWorldError::InvalidNbt(format!(
                "negative {label} length {raw}"
            )));
        }
        let len = raw as usize;
        if len > self.limits.max_array_len {
            return Err(McWorldError::NbtLimitExceeded(format!(
                "{label} length {len} exceeds limit {}",
                self.limits.max_array_len
            )));
        }
        Ok(len)
    }

    fn read_string(&mut self) -> McWorldResult<String> {
        let len = self.read_u16()? as usize;
        if len > self.limits.max_string_bytes {
            return Err(McWorldError::NbtLimitExceeded(format!(
                "string length {len} exceeds limit {}",
                self.limits.max_string_bytes
            )));
        }
        let slice = self.take(len)?;
        decode_modified_utf8(slice)
    }

    fn read_payload(&mut self, tag_id: u8, depth: usize) -> McWorldResult<NbtTag> {
        self.bump_tags()?;
        if depth > self.limits.max_depth {
            return Err(McWorldError::NbtLimitExceeded(format!(
                "nesting depth exceeds limit {}",
                self.limits.max_depth
            )));
        }
        match tag_id {
            1 => Ok(NbtTag::Byte(self.read_i8()?)),
            2 => Ok(NbtTag::Short(self.read_i16()?)),
            3 => Ok(NbtTag::Int(self.read_i32()?)),
            4 => Ok(NbtTag::Long(self.read_i64()?)),
            5 => Ok(NbtTag::Float(self.read_f32()?)),
            6 => Ok(NbtTag::Double(self.read_f64()?)),
            7 => {
                let len = self.read_len("byte_array")?;
                let bytes = self.take(len)?;
                Ok(NbtTag::ByteArray(bytes.iter().map(|&b| b as i8).collect()))
            }
            8 => Ok(NbtTag::String(self.read_string()?)),
            9 => {
                let elem_id = self.read_u8()?;
                let len = self.read_len("list")?;
                if len == 0 {
                    return Ok(NbtTag::List(Vec::new()));
                }
                if elem_id == 0 {
                    return Err(McWorldError::InvalidNbt(
                        "non-empty TAG_List with TAG_End element type".to_string(),
                    ));
                }
                if elem_id > 12 {
                    return Err(McWorldError::InvalidNbt(format!(
                        "unknown TAG_List element type {elem_id}"
                    )));
                }
                let mut items =
                    Vec::with_capacity(len.min(self.bytes.len().saturating_sub(self.pos)));
                for _ in 0..len {
                    items.push(self.read_payload(elem_id, depth + 1)?);
                }
                Ok(NbtTag::List(items))
            }
            10 => {
                let mut map = BTreeMap::new();
                loop {
                    let field_id = self.read_u8()?;
                    if field_id == 0 {
                        break;
                    }
                    if field_id > 12 {
                        return Err(McWorldError::InvalidNbt(format!(
                            "unknown TAG_Compound field type {field_id}"
                        )));
                    }
                    let key = self.read_string()?;
                    let value = self.read_payload(field_id, depth + 1)?;
                    map.insert(key, value);
                }
                Ok(NbtTag::Compound(map))
            }
            11 => {
                let len = self.read_len("int_array")?;
                let bytes = self.take(len.checked_mul(4).ok_or_else(|| {
                    McWorldError::NbtLimitExceeded("int_array byte length overflow".to_string())
                })?)?;
                let mut out = Vec::with_capacity(len);
                for chunk in bytes.as_chunks::<4>().0 {
                    out.push(i32::from_be_bytes(*chunk));
                }
                Ok(NbtTag::IntArray(out))
            }
            12 => {
                let len = self.read_len("long_array")?;
                let bytes = self.take(len.checked_mul(8).ok_or_else(|| {
                    McWorldError::NbtLimitExceeded("long_array byte length overflow".to_string())
                })?)?;
                let mut out = Vec::with_capacity(len);
                for chunk in bytes.as_chunks::<8>().0 {
                    out.push(i64::from_be_bytes(*chunk));
                }
                Ok(NbtTag::LongArray(out))
            }
            other => Err(McWorldError::InvalidNbt(format!(
                "unknown NBT tag type {other}"
            ))),
        }
    }
}

/// Encodes a root `TAG_Compound` into uncompressed big-endian NBT bytes.
pub fn write_nbt(root_name: &str, root: &NbtTag) -> McWorldResult<Vec<u8>> {
    if !matches!(root, NbtTag::Compound(_)) {
        return Err(McWorldError::InvalidNbt(format!(
            "root NBT tag must be TAG_Compound, got type {}",
            root.type_id()
        )));
    }
    let mut out = Vec::new();
    out.push(10);
    write_string(&mut out, root_name)?;
    write_payload(&mut out, root)?;
    Ok(out)
}

/// Encodes a root `TAG_Compound` and wraps it in GZip (RFC 1952).
pub fn write_nbt_gzip(root_name: &str, root: &NbtTag) -> McWorldResult<Vec<u8>> {
    let raw = write_nbt(root_name, root)?;
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder
        .write_all(&raw)
        .map_err(|e| McWorldError::Io(format!("gzip encode: {e}")))?;
    encoder
        .finish()
        .map_err(|e| McWorldError::Io(format!("gzip finish: {e}")))
}

/// Encodes a root `TAG_Compound` and wraps it in Zlib (RFC 1950).
pub fn write_nbt_zlib(root_name: &str, root: &NbtTag) -> McWorldResult<Vec<u8>> {
    let raw = write_nbt(root_name, root)?;
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder
        .write_all(&raw)
        .map_err(|e| McWorldError::Io(format!("zlib encode: {e}")))?;
    encoder
        .finish()
        .map_err(|e| McWorldError::Io(format!("zlib finish: {e}")))
}

fn write_string(out: &mut Vec<u8>, s: &str) -> McWorldResult<()> {
    let bytes = encode_modified_utf8(s);
    let len = u16::try_from(bytes.len()).map_err(|_| {
        McWorldError::InvalidNbt(format!("string exceeds u16 length: {} bytes", bytes.len()))
    })?;
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(&bytes);
    Ok(())
}

fn write_payload(out: &mut Vec<u8>, tag: &NbtTag) -> McWorldResult<()> {
    match tag {
        NbtTag::Byte(v) => out.push(*v as u8),
        NbtTag::Short(v) => out.extend_from_slice(&v.to_be_bytes()),
        NbtTag::Int(v) => out.extend_from_slice(&v.to_be_bytes()),
        NbtTag::Long(v) => out.extend_from_slice(&v.to_be_bytes()),
        NbtTag::Float(v) => out.extend_from_slice(&v.to_be_bytes()),
        NbtTag::Double(v) => out.extend_from_slice(&v.to_be_bytes()),
        NbtTag::ByteArray(items) => {
            let len = i32::try_from(items.len())
                .map_err(|_| McWorldError::InvalidNbt("byte_array too large".to_string()))?;
            out.extend_from_slice(&len.to_be_bytes());
            out.extend(items.iter().map(|&b| b as u8));
        }
        NbtTag::String(s) => write_string(out, s)?,
        NbtTag::List(items) => {
            let elem_id = items.first().map_or(0, NbtTag::type_id);
            out.push(elem_id);
            let len = i32::try_from(items.len())
                .map_err(|_| McWorldError::InvalidNbt("list too large".to_string()))?;
            out.extend_from_slice(&len.to_be_bytes());
            for item in items {
                if item.type_id() != elem_id {
                    return Err(McWorldError::InvalidNbt(
                        "heterogeneous TAG_List elements are not allowed".to_string(),
                    ));
                }
                write_payload(out, item)?;
            }
        }
        NbtTag::Compound(map) => {
            for (k, v) in map {
                out.push(v.type_id());
                write_string(out, k)?;
                write_payload(out, v)?;
            }
            out.push(0); // TAG_End
        }
        NbtTag::IntArray(items) => {
            let len = i32::try_from(items.len())
                .map_err(|_| McWorldError::InvalidNbt("int_array too large".to_string()))?;
            out.extend_from_slice(&len.to_be_bytes());
            for &v in items {
                out.extend_from_slice(&v.to_be_bytes());
            }
        }
        NbtTag::LongArray(items) => {
            let len = i32::try_from(items.len())
                .map_err(|_| McWorldError::InvalidNbt("long_array too large".to_string()))?;
            out.extend_from_slice(&len.to_be_bytes());
            for &v in items {
                out.extend_from_slice(&v.to_be_bytes());
            }
        }
    }
    Ok(())
}
