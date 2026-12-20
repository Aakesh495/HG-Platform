use crate::network::{download_file_verified, DownloadSpec};
use crate::security::HashAlgorithm;
use anyhow::Result;
use reqwest::Client;
use serde_json::Value;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use tokio::sync::Semaphore;

pub const RESOURCES_BASE_URL: &str = "https://resources.download.minecraft.net";

pub async fn download_assets(
    client: &Client,
    mc_root: &Path,
    asset_index_id: &str,
    asset_index_url: &str,
    asset_index_sha1: Option<&str>,
    concurrency: usize,
) -> Result<usize> {
    let indexes_dir = mc_root.join("assets").join("indexes");
    let objects_dir = mc_root.join("assets").join("objects");
    fs::create_dir_all(&indexes_dir)?;
    fs::create_dir_all(&objects_dir)?;

    let index_path = indexes_dir.join(format!("{asset_index_id}.json"));
    let index_spec = DownloadSpec {
        url: asset_index_url.to_string(),
        dest_path: index_path.clone(),
        expected_hash: asset_index_sha1.map(|h| (h.to_string(), HashAlgorithm::Sha1)),
        expected_size: None,
    };
    download_file_verified(client, &index_spec, None, None).await?;

    let raw = fs::read_to_string(&index_path)?;
    let parsed: Value = serde_json::from_str(&raw)?;
    let Some(objects) = parsed["objects"].as_object() else {
        return Ok(0);
    };

    let sem = Arc::new(Semaphore::new(concurrency.clamp(1, 32)));
    let mut handles = Vec::new();
    let total = objects.len();

    for (_name, obj) in objects {
        let Some(hash) = obj["hash"].as_str() else {
            continue;
        };
        if hash.len() < 2 {
            continue;
        }
        let prefix = &hash[..2];
        let dest = objects_dir.join(prefix).join(hash);
        if dest.is_file() {
            continue;
        }
        let url = format!("{RESOURCES_BASE_URL}/{prefix}/{hash}");
        let spec = DownloadSpec {
            url,
            dest_path: dest,
            expected_hash: Some((hash.to_string(), HashAlgorithm::Sha1)),
            expected_size: obj["size"].as_u64(),
        };
        let client_cl = client.clone();
        let sem_cl = sem.clone();
        handles.push(tokio::spawn(async move {
            let _permit = sem_cl
                .acquire()
                .await
                .map_err(|e| anyhow::anyhow!("Asset semaphore closed: {e}"))?;
            download_file_verified(&client_cl, &spec, None, None).await
        }));
    }

    let mut failures = 0usize;
    let mut first_err: Option<String> = None;
    for h in handles {
        match h.await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                failures += 1;
                if first_err.is_none() {
                    first_err = Some(e.to_string());
                }
            }
            Err(e) => {
                failures += 1;
                if first_err.is_none() {
                    first_err = Some(e.to_string());
                }
            }
        }
    }
    if failures > 0 {
        return Err(anyhow::anyhow!(
            "Failed to download {failures} asset(s): {}",
            first_err.unwrap_or_else(|| "unknown error".to_string())
        ));
    }
    Ok(total)
}
