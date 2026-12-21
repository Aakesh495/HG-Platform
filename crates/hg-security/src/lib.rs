pub mod manifest;

pub use manifest::{
    build_signed_message, parse_strict_semver, verify_artifact_bytes, verify_artifact_file,
    verify_signed_manifest, ManifestError, ReleaseArtifact, ReleaseManifest, SignatureAlgorithm,
    SignedReleaseEnvelope, TrustedKeyRing, TrustedPublicKey, VerificationPolicy,
    ED25519_PUBLIC_KEY_LEN, ED25519_SIGNATURE_LEN, MANIFEST_SIGNATURE_DOMAIN,
    MAX_ARTIFACT_SIZE_BYTES, MAX_MANIFEST_ARTIFACTS, MAX_MANIFEST_ENVELOPE_BYTES,
    RELEASE_MANIFEST_SCHEMA_VERSION,
};

use aes_gcm::{
    aead::{Aead, KeyInit},
    Aes256Gcm, Nonce,
};
use anyhow::{anyhow, Context, Result};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use rand::RngCore;
use regex::Regex;
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha512};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use url::Url;
use zip::ZipArchive;

/// Encrypts and decrypts secrets at rest.
/// On Windows, uses native DPAPI (`CryptProtectData` / `CryptUnprotectData`),
/// and can also migrate legacy `aes:` fallback blobs and Chromium OSCrypt `dpapi:` blobs.
pub struct SecretProtector {
    data_dir: Option<PathBuf>,
}

impl SecretProtector {
    pub fn new(data_dir: Option<PathBuf>) -> Self {
        Self { data_dir }
    }

    pub fn is_encrypted_blob(val: &str) -> bool {
        let t = val.trim();
        t.starts_with("rustdpapi:") || t.starts_with("dpapi:") || t.starts_with("aes:")
    }

    pub fn encrypt(&self, plaintext: &str) -> Result<String> {
        #[cfg(windows)]
        {
            let encrypted = dpapi_protect(plaintext.as_bytes())?;
            Ok(format!("rustdpapi:{}", B64.encode(&encrypted)))
        }
        #[cfg(not(windows))]
        {
            self.encrypt_aes_fallback(plaintext)
        }
    }

    pub fn decrypt(&self, blob: &str) -> Result<String> {
        let trimmed = blob.trim();
        if let Some(rest) = trimmed.strip_prefix("rustdpapi:") {
            #[cfg(windows)]
            {
                let raw = B64
                    .decode(rest)
                    .context("Invalid base64 in rustdpapi blob")?;
                let plain = dpapi_unprotect(&raw)?;
                return String::from_utf8(plain).context("Invalid UTF-8 in decrypted secret");
            }
            #[cfg(not(windows))]
            {
                let _ = rest;
                return Err(anyhow!("DPAPI decryption requires Windows"));
            }
        }

        if let Some(rest) = trimmed.strip_prefix("aes:") {
            return self.decrypt_aes_fallback(rest);
        }

        if let Some(rest) = trimmed.strip_prefix("dpapi:") {
            #[cfg(windows)]
            {
                let raw = B64.decode(rest).context("Invalid base64 in dpapi blob")?;
                if let Ok(plain) = dpapi_unprotect(&raw) {
                    if let Ok(s) = String::from_utf8(plain) {
                        return Ok(s);
                    }
                }
                if let Some(data_dir) = &self.data_dir {
                    if let Ok(s) = decrypt_chromium_os_crypt(&raw, data_dir) {
                        return Ok(s);
                    }
                }
                return Err(anyhow!(
                    "Could not decrypt legacy DPAPI secret; please re-authenticate or re-enter key"
                ));
            }
            #[cfg(not(windows))]
            {
                let _ = rest;
                return Err(anyhow!("DPAPI decryption requires Windows"));
            }
        }

        // Plaintext fallback (legacy unencrypted settings migration)
        Ok(trimmed.to_string())
    }

    fn fallback_key() -> [u8; 32] {
        let host = std::env::var("COMPUTERNAME")
            .or_else(|_| std::env::var("HOSTNAME"))
            .unwrap_or_else(|_| "unknown-host".to_string());
        let user = std::env::var("USERNAME")
            .or_else(|_| std::env::var("USER"))
            .unwrap_or_else(|_| "unknown-user".to_string());
        let mut hasher = Sha256::new();
        hasher.update(format!("{host}|{user}|hg-launcher-fallback-key").as_bytes());
        hasher.finalize().into()
    }

    #[allow(dead_code)]
    pub fn encrypt_aes_fallback(&self, plaintext: &str) -> Result<String> {
        let key = Self::fallback_key();
        let cipher = Aes256Gcm::new_from_slice(&key).map_err(|e| anyhow!("AES key error: {e}"))?;
        let mut iv = [0u8; 12];
        rand::thread_rng().fill_bytes(&mut iv);
        let nonce = Nonce::from_slice(&iv);
        let mut ciphertext = cipher
            .encrypt(nonce, plaintext.as_bytes())
            .map_err(|e| anyhow!("AES encrypt failed: {e}"))?;
        let split_at = ciphertext.len().saturating_sub(16);
        let tag = ciphertext.split_off(split_at);
        Ok(format!(
            "aes:{}:{}:{}",
            B64.encode(iv),
            B64.encode(tag),
            B64.encode(ciphertext)
        ))
    }

    fn decrypt_aes_fallback(&self, rest: &str) -> Result<String> {
        let parts: Vec<&str> = rest.split(':').collect();
        if parts.len() != 3 {
            return Err(anyhow!("Malformed aes secret blob"));
        }
        let iv = B64.decode(parts[0])?;
        let tag = B64.decode(parts[1])?;
        let mut data = B64.decode(parts[2])?;
        data.extend_from_slice(&tag);
        let key = Self::fallback_key();
        let cipher = Aes256Gcm::new_from_slice(&key).map_err(|e| anyhow!("AES key error: {e}"))?;
        let nonce = Nonce::from_slice(&iv);
        let plain = cipher
            .decrypt(nonce, data.as_slice())
            .map_err(|e| anyhow!("AES decrypt failed: {e}"))?;
        String::from_utf8(plain).context("Invalid UTF-8 in AES secret")
    }
}

#[cfg(windows)]
fn dpapi_protect(data: &[u8]) -> Result<Vec<u8>> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    let input = CRYPT_INTEGER_BLOB {
        cbData: data.len() as u32,
        pbData: data.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    // SAFETY: `input` points to a live immutable slice for the duration of the call;
    // on success Windows allocates `output.pbData` of length `output.cbData`, which we copy
    // into a Vec and immediately release with `LocalFree`.
    let ok = unsafe {
        CryptProtectData(
            &input,
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null_mut(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
    };
    if ok == 0 {
        return Err(anyhow!("CryptProtectData failed"));
    }
    let slice = unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize) };
    let res = slice.to_vec();
    unsafe { LocalFree(output.pbData as *mut _) };
    Ok(res)
}

#[cfg(windows)]
fn dpapi_unprotect(data: &[u8]) -> Result<Vec<u8>> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    let input = CRYPT_INTEGER_BLOB {
        cbData: data.len() as u32,
        pbData: data.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    // SAFETY: `input` points to a live immutable slice for the duration of the call;
    // on success Windows allocates `output.pbData` of length `output.cbData`, which we copy
    // into a Vec and immediately release with `LocalFree`.
    let ok = unsafe {
        CryptUnprotectData(
            &input,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null_mut(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
    };
    if ok == 0 {
        return Err(anyhow!("CryptUnprotectData failed"));
    }
    let slice = unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize) };
    let res = slice.to_vec();
    unsafe { LocalFree(output.pbData as *mut _) };
    Ok(res)
}

#[cfg(windows)]
fn decrypt_chromium_os_crypt(blob: &[u8], data_dir: &Path) -> Result<String> {
    if blob.len() < 3 + 12 + 16 || &blob[..3] != b"v10" {
        return Err(anyhow!("Not a Chromium v10 OSCrypt blob"));
    }
    let local_state_path = data_dir.join("chromium-cache").join("Local State");
    let raw_json = fs::read_to_string(&local_state_path)?;
    let parsed: serde_json::Value = serde_json::from_str(&raw_json)?;
    let enc_key_b64 = parsed["os_crypt"]["encrypted_key"]
        .as_str()
        .ok_or_else(|| anyhow!("Missing os_crypt.encrypted_key"))?;
    let enc_key = B64.decode(enc_key_b64)?;
    if enc_key.len() <= 5 || &enc_key[..5] != b"DPAPI" {
        return Err(anyhow!("Unexpected encrypted_key prefix"));
    }
    let master_key = dpapi_unprotect(&enc_key[5..])?;
    let cipher = Aes256Gcm::new_from_slice(&master_key)
        .map_err(|e| anyhow!("Invalid OSCrypt master key: {e}"))?;
    let nonce = Nonce::from_slice(&blob[3..15]);
    let plain = cipher
        .decrypt(nonce, &blob[15..])
        .map_err(|e| anyhow!("OSCrypt AES-GCM decrypt failed: {e}"))?;
    String::from_utf8(plain).context("Invalid UTF-8 in OSCrypt secret")
}

#[derive(Debug, Clone, Copy)]
pub enum HashAlgorithm {
    Sha1,
    Sha256,
    Sha512,
}

pub fn compute_file_hash(file_path: &Path, algorithm: HashAlgorithm) -> Result<String> {
    let mut file = File::open(file_path)?;
    let mut buf = [0u8; 65536];
    match algorithm {
        HashAlgorithm::Sha1 => {
            let mut h = Sha1::new();
            loop {
                let n = file.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                h.update(&buf[..n]);
            }
            Ok(hex::encode(h.finalize()))
        }
        HashAlgorithm::Sha256 => {
            let mut h = Sha256::new();
            loop {
                let n = file.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                h.update(&buf[..n]);
            }
            Ok(hex::encode(h.finalize()))
        }
        HashAlgorithm::Sha512 => {
            let mut h = Sha512::new();
            loop {
                let n = file.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                h.update(&buf[..n]);
            }
            Ok(hex::encode(h.finalize()))
        }
    }
}

pub fn verify_file_hash(
    file_path: &Path,
    expected_hash: &str,
    algorithm: HashAlgorithm,
) -> Result<bool> {
    if !file_path.exists() {
        return Ok(false);
    }
    let actual = compute_file_hash(file_path, algorithm)?;
    Ok(actual.eq_ignore_ascii_case(expected_hash.trim()))
}

pub fn sanitize_file_name(name: &str) -> Result<String> {
    let normalized = name.replace('\\', "/");
    let base = normalized.rsplit('/').next().unwrap_or("");
    let cleaned: String = base
        .chars()
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
                || (c as u32) < 0x20
            {
                '_'
            } else {
                c
            }
        })
        .collect::<String>()
        .trim()
        .to_string();

    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        return Err(anyhow!("Invalid filename rejected: \"{name}\""));
    }
    Ok(cleaned)
}

pub fn resolve_safe_child_path(base_dir: &Path, file_name: &str) -> Result<PathBuf> {
    let safe = sanitize_file_name(file_name)?;
    let root = fs::canonicalize(base_dir).unwrap_or_else(|_| base_dir.to_path_buf());
    let target = root.join(&safe);
    if !target.starts_with(&root) {
        return Err(anyhow!(
            "Path traversal blocked for filename: \"{file_name}\""
        ));
    }
    Ok(target)
}

pub fn resolve_safe_relative_path(base_dir: &Path, rel: &str) -> Result<PathBuf> {
    let norm = rel.replace('\\', "/");
    if norm.is_empty() || norm.contains('\0') || norm.starts_with('/') {
        return Err(anyhow!("Invalid relative path rejected: \"{rel}\""));
    }
    let mut out = base_dir.to_path_buf();
    for seg in norm.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." || seg.contains(':') {
            return Err(anyhow!("Path traversal rejected in: \"{rel}\""));
        }
        out.push(seg);
    }
    Ok(out)
}

pub struct SafeExtractOptions {
    pub max_total_bytes: u64,
    pub max_entry_count: usize,
    pub allow_overwrite: bool,
}

impl Default for SafeExtractOptions {
    fn default() -> Self {
        Self {
            max_total_bytes: 1024 * 1024 * 1024, // 1 GB
            max_entry_count: 10_000,
            allow_overwrite: true,
        }
    }
}

pub fn extract_zip_safely(
    zip_path: &Path,
    dest_dir: &Path,
    opts: SafeExtractOptions,
) -> Result<usize> {
    fs::create_dir_all(dest_dir)?;
    let file = File::open(zip_path)?;
    let mut archive = ZipArchive::new(file)?;
    if archive.len() > opts.max_entry_count {
        return Err(anyhow!(
            "Archive exceeds max entry limit ({} > {})",
            archive.len(),
            opts.max_entry_count
        ));
    }

    let mut total_bytes: u64 = 0;
    let mut extracted = 0usize;

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let entry_name = entry
            .name()
            .map(|n| n.into_owned())
            .map_err(|e| anyhow!("Invalid archive entry name: {e}"))?;
        if entry.is_symlink() {
            return Err(anyhow!("Symlink entry rejected in archive: {entry_name}"));
        }
        let enclosed = entry
            .enclosed_name()
            .ok_or_else(|| anyhow!("Zip-slip path traversal rejected: {entry_name}"))?;
        let target = dest_dir.join(enclosed);

        if entry.is_dir() {
            fs::create_dir_all(&target)?;
            continue;
        }

        if target.exists() && !opts.allow_overwrite {
            continue;
        }

        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut outfile = File::create(&target)?;
        let remaining = opts.max_total_bytes.saturating_sub(total_bytes);
        let written = io::copy(
            &mut (&mut entry).take(remaining.saturating_add(1)),
            &mut outfile,
        )?;
        if written > remaining {
            drop(outfile);
            let _ = fs::remove_file(&target);
            return Err(anyhow!("Archive exceeds max extracted size limit"));
        }
        total_bytes = total_bytes.saturating_add(written);
        extracted += 1;
    }
    Ok(extracted)
}

/// Safely extracts a zip archive into a sibling staging directory and swaps it into `target_dir`.
///
/// If `target_dir` already exists, it is temporarily renamed to a `.hg-restore-prev` sibling
/// so that any extraction or swap failure leaves the original directory intact (rollback on error).
pub fn extract_zip_to_staged_and_swap(
    zip_path: &Path,
    target_dir: &Path,
    opts: SafeExtractOptions,
) -> Result<usize> {
    let parent = target_dir
        .parent()
        .ok_or_else(|| anyhow!("Target directory has no parent: {}", target_dir.display()))?;
    let name = target_dir
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| {
            anyhow!(
                "Target directory has invalid name: {}",
                target_dir.display()
            )
        })?;
    fs::create_dir_all(parent)?;

    let stage_dir = parent.join(format!(".{name}.hg-stage"));
    let prev_dir = parent.join(format!(".{name}.hg-prev"));
    if stage_dir.exists() {
        let _ = fs::remove_dir_all(&stage_dir);
    }

    let extracted = match extract_zip_safely(zip_path, &stage_dir, opts) {
        Ok(n) => n,
        Err(e) => {
            let _ = fs::remove_dir_all(&stage_dir);
            return Err(e);
        }
    };

    if prev_dir.exists() {
        fs::remove_dir_all(&prev_dir)?;
    }

    let had_existing = target_dir.exists();
    if had_existing {
        if let Err(e) = fs::rename(target_dir, &prev_dir) {
            let _ = fs::remove_dir_all(&stage_dir);
            return Err(e).context("Failed to preserve existing directory before swap");
        }
    }

    if let Err(e) = fs::rename(&stage_dir, target_dir) {
        if had_existing {
            let _ = fs::rename(&prev_dir, target_dir);
        }
        let _ = fs::remove_dir_all(&stage_dir);
        return Err(e).context("Failed to swap staged restore directory into place");
    }

    if had_existing {
        let _ = fs::remove_dir_all(&prev_dir);
    }

    Ok(extracted)
}

pub fn is_trusted_modrinth_url(raw_url: &str) -> bool {
    let Ok(parsed) = Url::parse(raw_url) else {
        return false;
    };
    if parsed.scheme() != "https" {
        return false;
    }
    let Some(host) = parsed.host_str().map(|h| h.to_ascii_lowercase()) else {
        return false;
    };
    matches!(
        host.as_str(),
        "api.modrinth.com"
            | "cdn.modrinth.com"
            | "cdn-raw.modrinth.com"
            | "staging-api.modrinth.com"
            | "staging-cdn.modrinth.com"
            | "modrinth.com"
    ) || host.ends_with(".modrinth.com")
}

pub fn is_trusted_curseforge_url(raw_url: &str) -> bool {
    let Ok(parsed) = Url::parse(raw_url) else {
        return false;
    };
    if parsed.scheme() != "https" {
        return false;
    }
    let Some(host) = parsed.host_str().map(|h| h.to_ascii_lowercase()) else {
        return false;
    };
    matches!(
        host.as_str(),
        "api.curseforge.com"
            | "edge.forgecdn.net"
            | "mediafilez.forgecdn.net"
            | "media.forgecdn.net"
    ) || host.ends_with(".forgecdn.net")
}

pub fn is_trusted_content_url(raw_url: &str) -> bool {
    is_trusted_modrinth_url(raw_url) || is_trusted_curseforge_url(raw_url)
}

/// Redacts bearer tokens and encrypted secret blobs using cached compiled regexes.
pub fn redact_secrets(input: &str) -> String {
    static BEARER_RE: OnceLock<Regex> = OnceLock::new();
    static BLOB_RE: OnceLock<Regex> = OnceLock::new();
    static KV_RE: OnceLock<Regex> = OnceLock::new();

    let bearer_re = BEARER_RE.get_or_init(|| {
        Regex::new(r"(?i)(Bearer\s+)[A-Za-z0-9\-._~+/]+=*").expect("valid bearer regex")
    });
    let blob_re = BLOB_RE.get_or_init(|| {
        Regex::new(r"\b(dpapi|rustdpapi|aes):[A-Za-z0-9+/=:]+\b").expect("valid blob regex")
    });
    let kv_re = KV_RE.get_or_init(|| {
        Regex::new(
            r#"(?i)((?:session_token|access_token|accessToken|api_key|apiKey)["']?\s*[:=]\s*["']?)[A-Za-z0-9\-._~+/=]{8,}"#,
        )
        .expect("valid kv regex")
    });

    let after_bearer = bearer_re.replace_all(input, "${1}[REDACTED]");
    let after_blob = blob_re.replace_all(&after_bearer, "[REDACTED_SECRET]");
    kv_re
        .replace_all(&after_blob, "${1}[REDACTED]")
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_traversal_rejected() {
        let base = Path::new("safe_root");
        assert!(resolve_safe_relative_path(base, "../etc/passwd").is_err());
        assert!(resolve_safe_relative_path(base, "a/../../b").is_err());
        assert!(resolve_safe_relative_path(base, "/abs/path").is_err());
        assert!(resolve_safe_relative_path(base, "C:evil").is_err());
        assert!(resolve_safe_relative_path(base, "mods/ok.jar").is_ok());
    }

    #[test]
    fn redact_secrets_scrubs_tokens_and_blobs() {
        let raw = "Authorization: Bearer abc.def_123== rustdpapi:AAAA== aes:iv:tag:ct";
        let out = redact_secrets(raw);
        assert!(!out.contains("abc.def_123"));
        assert!(!out.contains("AAAA=="));
        assert!(!out.contains("iv:tag:ct"));
        assert!(out.contains("Bearer [REDACTED]"));
        assert!(out.contains("[REDACTED_SECRET]"));
    }

    #[test]
    fn dpapi_or_aes_roundtrip() {
        let p = SecretProtector::new(None);
        let enc = p.encrypt("hg-secret-test").expect("encrypt");
        assert!(SecretProtector::is_encrypted_blob(&enc));
        let dec = p.decrypt(&enc).expect("decrypt");
        assert_eq!(dec, "hg-secret-test");
    }

    #[test]
    fn staged_swap_replaces_existing_and_preserves_on_corrupt_zip() {
        use std::io::Write;
        use zip::write::SimpleFileOptions;

        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("world");
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("level.dat"), b"old-data").unwrap();

        // Corrupt zip must fail without touching the existing directory.
        let bad_zip = dir.path().join("bad.zip");
        fs::write(&bad_zip, b"not-a-zip").unwrap();
        assert!(
            extract_zip_to_staged_and_swap(&bad_zip, &target, SafeExtractOptions::default())
                .is_err()
        );
        assert_eq!(fs::read(target.join("level.dat")).unwrap(), b"old-data");

        // Valid zip swaps cleanly.
        let good_zip = dir.path().join("good.zip");
        {
            let f = File::create(&good_zip).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            zw.start_file("level.dat", SimpleFileOptions::default())
                .unwrap();
            zw.write_all(b"new-data").unwrap();
            zw.finish().unwrap();
        }
        let n = extract_zip_to_staged_and_swap(&good_zip, &target, SafeExtractOptions::default())
            .unwrap();
        assert_eq!(n, 1);
        assert_eq!(fs::read(target.join("level.dat")).unwrap(), b"new-data");
    }

    #[test]
    fn staged_swap_rejects_zip_slip_and_keeps_original() {
        use std::io::Write;
        use zip::write::SimpleFileOptions;

        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("instance");
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("keep.txt"), b"safe").unwrap();

        let slip_zip = dir.path().join("slip.zip");
        {
            let f = File::create(&slip_zip).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            zw.start_file("../escape.txt", SimpleFileOptions::default())
                .unwrap();
            zw.write_all(b"evil").unwrap();
            zw.finish().unwrap();
        }
        assert!(
            extract_zip_to_staged_and_swap(&slip_zip, &target, SafeExtractOptions::default())
                .is_err()
        );
        assert_eq!(fs::read(target.join("keep.txt")).unwrap(), b"safe");
        assert!(!dir.path().join("escape.txt").exists());
    }
}
