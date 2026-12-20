use anyhow::{anyhow, Result};
use hg_security::{verify_file_hash, HashAlgorithm};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const USER_AGENT: &str = "HATTODI/HG-Launcher/1.1.0";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadProgress {
    pub task_id: String,
    pub label: String,
    pub stage: String,
    pub completed_files: usize,
    pub total_files: usize,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub speed_bytes_per_sec: f64,
    pub percent: f32,
    pub status: String,
    pub error: Option<String>,
}

pub fn build_http_client() -> Result<Client> {
    Ok(Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(60))
        .connect_timeout(Duration::from_secs(15))
        .build()?)
}

#[derive(Debug, Clone)]
pub struct DownloadSpec {
    pub url: String,
    pub dest_path: std::path::PathBuf,
    pub expected_hash: Option<(String, HashAlgorithm)>,
    pub expected_size: Option<u64>,
}

/// Downloads a file with optional HTTP Range resume, cancellation, retry, and hash verification.
pub async fn download_file_verified(
    client: &Client,
    spec: &DownloadSpec,
    cancel_flag: Option<&Arc<AtomicBool>>,
    mut on_chunk: Option<&mut (dyn FnMut(u64, u64, f64) + Send)>,
) -> Result<()> {
    if let Some(cancel) = cancel_flag {
        if cancel.load(Ordering::Relaxed) {
            return Err(anyhow!("Download cancelled"));
        }
    }

    if let Some((ref hash, algo)) = spec.expected_hash {
        if spec.dest_path.exists() && verify_file_hash(&spec.dest_path, hash, algo)? {
            return Ok(());
        }
    }

    if let Some(parent) = spec.dest_path.parent() {
        fs::create_dir_all(parent)?;
    }

    let part_path = spec.dest_path.with_extension("part");
    let existing_len = if part_path.exists() {
        fs::metadata(&part_path)?.len()
    } else {
        0
    };

    let mut resp = {
        let mut last_err = None;
        let mut ok_resp = None;
        for attempt in 0..3 {
            let mut req = client.get(&spec.url);
            if existing_len > 0 {
                req = req.header(reqwest::header::RANGE, format!("bytes={existing_len}-"));
            }
            match req.send().await {
                Ok(r) => {
                    ok_resp = Some(r);
                    break;
                }
                Err(e) => {
                    last_err = Some(e);
                    if attempt < 2 {
                        tokio::time::sleep(Duration::from_millis(500 * (attempt as u64 + 1))).await;
                    }
                }
            }
        }
        match ok_resp {
            Some(r) => r,
            None => return Err(anyhow!("Request failed for {}: {:?}", spec.url, last_err)),
        }
    };
    let status = resp.status();
    if !status.is_success() && status != reqwest::StatusCode::PARTIAL_CONTENT {
        return Err(anyhow!("HTTP {} downloading {}", status, spec.url));
    }

    let append = status == reqwest::StatusCode::PARTIAL_CONTENT && existing_len > 0;
    let total_bytes = if append {
        resp.content_length()
            .map(|c| c + existing_len)
            .or(spec.expected_size)
            .unwrap_or(0)
    } else {
        resp.content_length().or(spec.expected_size).unwrap_or(0)
    };

    let mut file = if append {
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(&part_path)?
    } else {
        OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&part_path)?
    };

    let mut downloaded = if append { existing_len } else { 0 };
    let started = Instant::now();

    while let Some(chunk) = resp.chunk().await? {
        if let Some(cancel) = cancel_flag {
            if cancel.load(Ordering::Relaxed) {
                return Err(anyhow!("Download cancelled"));
            }
        }
        file.write_all(&chunk)?;
        downloaded += chunk.len() as u64;
        if let Some(cb) = on_chunk.as_mut() {
            let elapsed = started.elapsed().as_secs_f64().max(0.05);
            let speed = (downloaded as f64) / elapsed;
            cb(downloaded, total_bytes, speed);
        }
    }
    file.flush()?;
    drop(file);

    if let Some((ref hash, algo)) = spec.expected_hash {
        if !verify_file_hash(&part_path, hash, algo)? {
            let _ = fs::remove_file(&part_path);
            return Err(anyhow!(
                "Hash verification failed for {}",
                spec.dest_path.display()
            ));
        }
    }

    if spec.dest_path.exists() {
        let _ = fs::remove_file(&spec.dest_path);
    }
    fs::rename(&part_path, &spec.dest_path)?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub fn make_progress(
    task_id: &str,
    label: &str,
    stage: &str,
    completed_files: usize,
    total_files: usize,
    downloaded_bytes: u64,
    total_bytes: u64,
    speed: f64,
    status: &str,
) -> DownloadProgress {
    let percent = if total_files > 0 {
        (completed_files as f32 / total_files as f32) * 100.0
    } else if total_bytes > 0 {
        (downloaded_bytes as f32 / total_bytes as f32) * 100.0
    } else {
        0.0
    };
    DownloadProgress {
        task_id: task_id.to_string(),
        label: label.to_string(),
        stage: stage.to_string(),
        completed_files,
        total_files,
        downloaded_bytes,
        total_bytes,
        speed_bytes_per_sec: speed,
        percent: percent.clamp(0.0, 100.0),
        status: status.to_string(),
        error: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn make_progress_clamps_and_prioritizes_file_ratio() {
        let p = make_progress("t1", "Assets", "download", 15, 10, 50, 100, 1024.0, "ok");
        assert_eq!(p.percent, 100.0);

        let p2 = make_progress("t2", "Lib", "download", 0, 0, 25, 100, 512.0, "ok");
        assert!((p2.percent - 25.0).abs() < f32::EPSILON);

        let p3 = make_progress("t3", "Empty", "idle", 0, 0, 0, 0, 0.0, "pending");
        assert_eq!(p3.percent, 0.0);
    }

    #[test]
    fn http_client_builds_with_timeouts() {
        let client = build_http_client();
        assert!(client.is_ok());
    }
}
