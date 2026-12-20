use crate::network::{download_file_verified, DownloadSpec};
use crate::security::{extract_zip_safely, SafeExtractOptions};
use anyhow::{anyhow, Result};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JavaRuntime {
    pub path: String,
    pub version: String,
    pub major_version: u32,
    pub vendor: String,
    pub architecture: String, // "x64" | "x86" | "arm64" | "unknown"
    pub is_valid: bool,
    pub is_managed: bool,
}

pub fn required_java_major_for_mc(mc_version: &str) -> u32 {
    let parts: Vec<u32> = mc_version
        .split('.')
        .filter_map(|p| p.split('-').next()?.parse::<u32>().ok())
        .collect();
    if parts.is_empty() {
        return 21;
    }
    // MC 26.x+ -> Java 25
    if parts[0] >= 26 {
        return 25;
    }
    let minor = parts.get(1).copied().unwrap_or(0);
    let patch = parts.get(2).copied().unwrap_or(0);
    if parts[0] == 1 {
        if minor > 20 || (minor == 20 && patch >= 5) {
            return 21;
        }
        if minor >= 18 {
            return 17;
        }
        if minor == 17 {
            return 16;
        }
        return 8;
    }
    21
}

pub fn parse_java_major(version_str: &str) -> u32 {
    let clean = version_str.trim().trim_matches('"');
    if let Some(rest) = clean.strip_prefix("1.") {
        return rest
            .split(['.', '_', '-'])
            .next()
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(8);
    }
    clean
        .split(['.', '_', '-', '+'])
        .next()
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(0)
}

pub fn probe_java_executable(java_exe: &Path, is_managed: bool) -> Option<JavaRuntime> {
    if !java_exe.is_file() {
        return None;
    }
    #[cfg(windows)]
    let output = {
        use std::os::windows::process::CommandExt;
        Command::new(java_exe)
            .creation_flags(0x08000000)
            .arg("-version")
            .output()
            .ok()?
    };
    #[cfg(not(windows))]
    let output = Command::new(java_exe).arg("-version").output().ok()?;

    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let combined = format!("{stderr}\n{stdout}");

    let mut version = String::new();
    for line in combined.lines() {
        if let Some(idx) = line.find("version \"") {
            let after = &line[idx + 9..];
            if let Some(end) = after.find('"') {
                version = after[..end].to_string();
                break;
            }
        }
    }
    if version.is_empty() {
        return None;
    }

    let major_version = parse_java_major(&version);
    let lower = combined.to_ascii_lowercase();
    let vendor = if lower.contains("temurin") || lower.contains("adoptium") {
        "Eclipse Temurin"
    } else if lower.contains("microsoft") {
        "Microsoft"
    } else if lower.contains("zulu") || lower.contains("azul") {
        "Azul Zulu"
    } else if lower.contains("graal") {
        "GraalVM"
    } else if lower.contains("oracle") || lower.contains("hotspot") {
        "Oracle / OpenJDK"
    } else {
        "OpenJDK"
    }
    .to_string();

    let architecture =
        if lower.contains("64-bit") || lower.contains("amd64") || lower.contains("x86_64") {
            "x64"
        } else if lower.contains("aarch64") || lower.contains("arm64") {
            "arm64"
        } else {
            "x86"
        }
        .to_string();

    Some(JavaRuntime {
        path: java_exe.to_string_lossy().to_string(),
        version,
        major_version,
        vendor,
        architecture,
        is_valid: major_version > 0,
        is_managed,
    })
}

pub fn detect_java_runtimes(data_dir: &Path) -> Vec<JavaRuntime> {
    let mut candidates: Vec<(PathBuf, bool)> = Vec::new();
    let mut seen = HashSet::<String>::new();

    let managed_dir = data_dir.join("runtimes");
    if managed_dir.is_dir() {
        if let Ok(entries) = fs::read_dir(&managed_dir) {
            for entry in entries.filter_map(Result::ok) {
                let p = entry.path().join("bin").join("javaw.exe");
                if p.is_file() {
                    candidates.push((p, true));
                } else {
                    // Check one level deeper (Adoptium extracts to jdk-21.../bin/javaw.exe)
                    if let Ok(sub) = fs::read_dir(entry.path()) {
                        for s in sub.filter_map(Result::ok) {
                            let sp = s.path().join("bin").join("javaw.exe");
                            if sp.is_file() {
                                candidates.push((sp, true));
                            }
                        }
                    }
                }
            }
        }
    }

    if let Ok(java_home) = std::env::var("JAVA_HOME") {
        let p = PathBuf::from(java_home).join("bin").join("javaw.exe");
        candidates.push((p, false));
    }

    let search_roots = [
        r"C:\Program Files\Java",
        r"C:\Program Files\Eclipse Adoptium",
        r"C:\Program Files\Microsoft",
        r"C:\Program Files\Zulu",
        r"C:\Program Files\BellSoft",
    ];
    for root in search_roots {
        let root_path = Path::new(root);
        if root_path.is_dir() {
            if let Ok(entries) = fs::read_dir(root_path) {
                for entry in entries.filter_map(Result::ok) {
                    let p = entry.path().join("bin").join("javaw.exe");
                    if p.is_file() {
                        candidates.push((p, false));
                    }
                }
            }
        }
    }

    let mut unique_candidates: Vec<(PathBuf, bool)> = Vec::new();
    for (path, is_managed) in candidates {
        let key = path.to_string_lossy().to_ascii_lowercase();
        if path.is_file() && seen.insert(key) {
            unique_candidates.push((path, is_managed));
        }
    }

    let mut runtimes: Vec<JavaRuntime> = if unique_candidates.len() <= 1 {
        unique_candidates
            .into_iter()
            .filter_map(|(path, is_managed)| probe_java_executable(&path, is_managed))
            .collect()
    } else {
        std::thread::scope(|scope| {
            let handles: Vec<_> = unique_candidates
                .into_iter()
                .map(|(path, is_managed)| {
                    scope.spawn(move || probe_java_executable(&path, is_managed))
                })
                .collect();
            handles
                .into_iter()
                .filter_map(|h| h.join().ok().flatten())
                .collect()
        })
    };
    runtimes.sort_by_key(|a| std::cmp::Reverse(a.major_version));
    runtimes
}

pub async fn install_adoptium_temurin(
    client: &Client,
    data_dir: &Path,
    major_version: u32,
) -> Result<JavaRuntime> {
    // Query Adoptium v3 assets metadata to obtain verified download URL and SHA-256 checksum.
    let meta_url = format!(
        "https://api.adoptium.net/v3/assets/latest/{major_version}/hotspot?architecture=x64&image_type=jre&os=windows&vendor=eclipse"
    );
    let assets: serde_json::Value = client
        .get(&meta_url)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let pkg = assets
        .as_array()
        .and_then(|arr| arr.first())
        .and_then(|item| item.get("binary"))
        .and_then(|bin| bin.get("package"))
        .ok_or_else(|| {
            anyhow!("Adoptium metadata missing binary package info for Java {major_version}")
        })?;
    let url = pkg["link"]
        .as_str()
        .ok_or_else(|| anyhow!("Adoptium metadata missing download link"))?
        .to_string();
    let checksum = pkg["checksum"]
        .as_str()
        .ok_or_else(|| anyhow!("Adoptium metadata missing SHA-256 checksum"))?
        .to_string();
    let expected_size = pkg["size"].as_u64();

    let runtimes_dir = data_dir.join("runtimes");
    let target_dir = runtimes_dir.join(format!("temurin-{major_version}"));
    let zip_path = runtimes_dir.join(format!("temurin-{major_version}.zip"));
    fs::create_dir_all(&target_dir)?;

    let spec = DownloadSpec {
        url,
        dest_path: zip_path.clone(),
        expected_hash: Some((checksum, crate::security::HashAlgorithm::Sha256)),
        expected_size,
    };
    download_file_verified(client, &spec, None, None).await?;
    extract_zip_safely(&zip_path, &target_dir, SafeExtractOptions::default())?;
    let _ = fs::remove_file(&zip_path);

    // Find javaw.exe inside extracted directory
    let direct = target_dir.join("bin").join("javaw.exe");
    if direct.is_file() {
        return probe_java_executable(&direct, true)
            .ok_or_else(|| anyhow!("Installed Temurin failed java -version probe"));
    }
    for entry in fs::read_dir(&target_dir)?.filter_map(Result::ok) {
        let p = entry.path().join("bin").join("javaw.exe");
        if p.is_file() {
            return probe_java_executable(&p, true)
                .ok_or_else(|| anyhow!("Installed Temurin failed java -version probe"));
        }
    }
    Err(anyhow!(
        "Could not locate javaw.exe in downloaded Temurin archive"
    ))
}
