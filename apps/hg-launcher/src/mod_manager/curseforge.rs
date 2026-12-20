use anyhow::{anyhow, Result};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const CURSEFORGE_API_BASE: &str = "https://api.curseforge.com/v1";
const MINECRAFT_GAME_ID: u32 = 432;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CurseForgeHit {
    pub id: u64,
    pub slug: String,
    pub name: String,
    pub summary: String,
    pub download_count: u64,
    pub logo_url: Option<String>,
    pub latest_file_url: Option<String>,
    pub latest_file_name: Option<String>,
    pub latest_file_sha1: Option<String>,
}

fn loader_to_cf_id(loader: &str) -> Option<&'static str> {
    match loader.to_ascii_lowercase().as_str() {
        "forge" => Some("1"),
        "fabric" => Some("4"),
        "quilt" => Some("5"),
        "neoforge" => Some("6"),
        _ => None,
    }
}

pub async fn search_curseforge(
    client: &Client,
    api_key: &str,
    query: &str,
    mc_version: Option<&str>,
    loader: Option<&str>,
    limit: usize,
) -> Result<Vec<CurseForgeHit>> {
    let key = api_key.trim();
    if key.is_empty() {
        return Err(anyhow!(
            "CurseForge API key is not configured. Add your key in Settings to search CurseForge."
        ));
    }

    let mut params = vec![
        ("gameId", MINECRAFT_GAME_ID.to_string()),
        ("searchFilter", query.to_string()),
        ("pageSize", limit.clamp(1, 50).to_string()),
        ("sortField", "2".to_string()), // popularity
        ("sortOrder", "desc".to_string()),
    ];
    if let Some(v) = mc_version.filter(|s| !s.is_empty()) {
        params.push(("gameVersion", v.to_string()));
    }
    if let Some(l) = loader.and_then(loader_to_cf_id) {
        params.push(("modLoaderType", l.to_string()));
    }

    let resp = client
        .get(format!("{CURSEFORGE_API_BASE}/mods/search"))
        .header("x-api-key", key)
        .query(&params)
        .send()
        .await?;

    if !resp.status().is_success() {
        return Err(anyhow!("CurseForge API error: HTTP {}", resp.status()));
    }
    let body: Value = resp.json().await?;
    let hits = body["data"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|m| {
            let latest = m["latestFiles"].as_array().and_then(|arr| arr.first());
            let sha1 = latest
                .and_then(|f| f["hashes"].as_array())
                .and_then(|hs| hs.iter().find(|h| h["algo"].as_u64() == Some(1)))
                .and_then(|h| h["value"].as_str())
                .map(String::from);

            CurseForgeHit {
                id: m["id"].as_u64().unwrap_or(0),
                slug: m["slug"].as_str().unwrap_or_default().to_string(),
                name: m["name"].as_str().unwrap_or_default().to_string(),
                summary: m["summary"].as_str().unwrap_or_default().to_string(),
                download_count: m["downloadCount"].as_u64().unwrap_or(0),
                logo_url: m["logo"]["thumbnailUrl"].as_str().map(String::from),
                latest_file_url: latest
                    .and_then(|f| f["downloadUrl"].as_str())
                    .map(String::from),
                latest_file_name: latest
                    .and_then(|f| f["fileName"].as_str())
                    .map(String::from),
                latest_file_sha1: sha1,
            }
        })
        .collect();
    Ok(hits)
}
