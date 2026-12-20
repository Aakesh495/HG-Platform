use anyhow::{anyhow, Result};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;

pub const MODRINTH_API_BASE: &str = "https://api.modrinth.com/v2";

const KNOWN_LOADERS: &[&str] = &["fabric", "forge", "neoforge", "quilt"];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModrinthHit {
    pub project_id: String,
    pub slug: String,
    pub title: String,
    pub description: String,
    pub author: String,
    pub downloads: u64,
    pub follows: u64,
    pub icon_url: Option<String>,
    pub project_type: String,
    pub categories: Vec<String>,
    pub loaders: Vec<String>,
    pub versions: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModrinthSearchResponse {
    pub hits: Vec<ModrinthHit>,
    pub offset: usize,
    pub limit: usize,
    pub total_hits: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModrinthProjectDetails {
    pub project_id: String,
    pub slug: String,
    pub title: String,
    pub description: String,
    pub body: String,
    pub authors: Vec<String>,
    pub downloads: u64,
    pub followers: u64,
    pub icon_url: Option<String>,
    pub project_type: String,
    pub license_id: String,
    pub project_url: String,
    pub loaders: Vec<String>,
    pub game_versions: Vec<String>,
    pub versions: Vec<ModrinthVersion>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModrinthVersionFile {
    pub url: String,
    pub filename: String,
    pub primary: bool,
    pub size: u64,
    pub sha512: Option<String>,
    pub sha1: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModrinthDep {
    pub version_id: Option<String>,
    pub project_id: Option<String>,
    pub dependency_type: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModrinthVersion {
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub version_number: String,
    pub version_type: String,
    pub game_versions: Vec<String>,
    pub loaders: Vec<String>,
    pub dependencies: Vec<ModrinthDep>,
    pub files: Vec<ModrinthVersionFile>,
}

async fn get_json_with_retry(client: &Client, url: &str, query: &[(&str, &str)]) -> Result<Value> {
    let mut last_err = String::new();
    for attempt in 0..3 {
        let mut req = client.get(url);
        if !query.is_empty() {
            req = req.query(query);
        }
        match req.send().await {
            Ok(resp) => {
                if resp.status().is_success() {
                    return Ok(resp.json::<Value>().await?);
                }
                let status = resp.status();
                last_err = format!("HTTP {status}");
                if status.as_u16() == 429 || status.is_server_error() {
                    tokio::time::sleep(Duration::from_millis(600 * (attempt as u64 + 1))).await;
                    continue;
                }
                return Err(anyhow!("Modrinth API error ({status}) for {url}"));
            }
            Err(e) => {
                last_err = e.to_string();
                if attempt < 2 {
                    tokio::time::sleep(Duration::from_millis(500 * (attempt as u64 + 1))).await;
                }
            }
        }
    }
    Err(anyhow!("Modrinth request failed after retries: {last_err}"))
}

/// Ported directly from `legacy-electron/electron/core/modding.ts` (`searchModrinth`).
#[allow(clippy::too_many_arguments)]
pub async fn search_modrinth(
    client: &Client,
    query: &str,
    project_type: &str,
    mc_version: Option<&str>,
    loader: Option<&str>,
    sort_by: Option<&str>,
    offset: usize,
    limit: usize,
) -> Result<ModrinthSearchResponse> {
    search_modrinth_with_category(
        client,
        query,
        project_type,
        mc_version,
        loader,
        None,
        sort_by,
        offset,
        limit,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn search_modrinth_with_category(
    client: &Client,
    query: &str,
    project_type: &str,
    mc_version: Option<&str>,
    loader: Option<&str>,
    category: Option<&str>,
    sort_by: Option<&str>,
    offset: usize,
    limit: usize,
) -> Result<ModrinthSearchResponse> {
    let mut facets: Vec<Vec<String>> = vec![vec![format!("project_type:{project_type}")]];
    if let Some(v) = mc_version
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "all")
    {
        facets.push(vec![format!("versions:{v}")]);
    }
    if project_type == "mod" || project_type == "modpack" {
        if let Some(l) = loader
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != "vanilla" && *s != "all")
        {
            facets.push(vec![format!("categories:{l}")]);
        }
    }
    if let Some(cat) = category
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "all")
    {
        facets.push(vec![format!("categories:{cat}")]);
    }

    let clamped_limit = limit.clamp(1, 50);
    let index = sort_by.filter(|s| !s.is_empty()).unwrap_or_else(|| {
        if query.trim().is_empty() {
            "downloads"
        } else {
            "relevance"
        }
    });

    let facets_json = serde_json::to_string(&facets)?;
    let limit_str = clamped_limit.to_string();
    let offset_str = offset.to_string();

    let body = get_json_with_retry(
        client,
        &format!("{MODRINTH_API_BASE}/search"),
        &[
            ("query", query.trim()),
            ("limit", &limit_str),
            ("offset", &offset_str),
            ("index", index),
            ("facets", &facets_json),
        ],
    )
    .await?;

    let hits = body["hits"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|h| {
            let categories: Vec<String> = h["categories"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|c| c.as_str().map(String::from))
                .collect();
            let loaders: Vec<String> = categories
                .iter()
                .filter(|c| KNOWN_LOADERS.contains(&c.to_ascii_lowercase().as_str()))
                .cloned()
                .collect();
            ModrinthHit {
                project_id: h["project_id"].as_str().unwrap_or_default().to_string(),
                slug: h["slug"].as_str().unwrap_or_default().to_string(),
                title: h["title"].as_str().unwrap_or_default().to_string(),
                description: h["description"].as_str().unwrap_or_default().to_string(),
                author: h["author"].as_str().unwrap_or("Unknown").to_string(),
                downloads: h["downloads"].as_u64().unwrap_or(0),
                follows: h["follows"].as_u64().unwrap_or(0),
                icon_url: h["icon_url"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(String::from),
                project_type: h["project_type"]
                    .as_str()
                    .unwrap_or(project_type)
                    .to_string(),
                categories,
                loaders,
                versions: h["versions"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect(),
            }
        })
        .collect();

    Ok(ModrinthSearchResponse {
        hits,
        offset: body["offset"].as_u64().unwrap_or(offset as u64) as usize,
        limit: body["limit"].as_u64().unwrap_or(clamped_limit as u64) as usize,
        total_hits: body["total_hits"].as_u64().unwrap_or(0) as usize,
    })
}

pub async fn fetch_project_details(
    client: &Client,
    project_id_or_slug: &str,
    mc_version: Option<&str>,
    loader: Option<&str>,
) -> Result<ModrinthProjectDetails> {
    let project_url_api = format!(
        "{MODRINTH_API_BASE}/project/{}",
        url::form_urlencoded::byte_serialize(project_id_or_slug.as_bytes()).collect::<String>()
    );
    let project = get_json_with_retry(client, &project_url_api, &[]).await?;
    let versions = fetch_project_versions(client, project_id_or_slug, mc_version, loader).await?;

    let members_url = format!("{project_url_api}/members");
    let authors = match get_json_with_retry(client, &members_url, &[]).await {
        Ok(val) => val
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|m| m["user"]["username"].as_str().map(String::from))
            .collect(),
        Err(_) => Vec::new(),
    };

    let ptype = project["project_type"]
        .as_str()
        .unwrap_or("mod")
        .to_string();
    let slug = project["slug"].as_str().unwrap_or_default().to_string();

    Ok(ModrinthProjectDetails {
        project_id: project["id"].as_str().unwrap_or_default().to_string(),
        slug: slug.clone(),
        title: project["title"].as_str().unwrap_or_default().to_string(),
        description: project["description"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
        body: project["body"].as_str().unwrap_or_default().to_string(),
        authors,
        downloads: project["downloads"].as_u64().unwrap_or(0),
        followers: project["followers"].as_u64().unwrap_or(0),
        icon_url: project["icon_url"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(String::from),
        project_type: ptype.clone(),
        license_id: project["license"]["id"]
            .as_str()
            .unwrap_or("Unknown")
            .to_string(),
        project_url: format!("https://modrinth.com/{ptype}/{slug}"),
        loaders: project["loaders"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|l| l.as_str().map(String::from))
            .collect(),
        game_versions: project["game_versions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|g| g.as_str().map(String::from))
            .collect(),
        versions,
    })
}

pub async fn fetch_project_versions(
    client: &Client,
    id_or_slug: &str,
    mc_version: Option<&str>,
    loader: Option<&str>,
) -> Result<Vec<ModrinthVersion>> {
    let mut url = format!("{MODRINTH_API_BASE}/project/{id_or_slug}/version");
    let mut params = Vec::new();
    if let Some(v) = mc_version
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "all")
    {
        params.push(("game_versions", serde_json::to_string(&vec![v])?));
    }
    if let Some(l) = loader
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "vanilla" && *s != "all")
    {
        params.push(("loaders", serde_json::to_string(&vec![l])?));
    }
    if !params.is_empty() {
        let qs: Vec<String> = params
            .into_iter()
            .map(|(k, v)| {
                format!(
                    "{k}={}",
                    url::form_urlencoded::byte_serialize(v.as_bytes()).collect::<String>()
                )
            })
            .collect();
        url.push('?');
        url.push_str(&qs.join("&"));
    }

    let val = get_json_with_retry(client, &url, &[]).await?;
    let arr = val.as_array().cloned().unwrap_or_default();
    let versions = arr
        .into_iter()
        .map(|v| ModrinthVersion {
            id: v["id"].as_str().unwrap_or_default().to_string(),
            project_id: v["project_id"].as_str().unwrap_or_default().to_string(),
            name: v["name"].as_str().unwrap_or_default().to_string(),
            version_number: v["version_number"].as_str().unwrap_or_default().to_string(),
            version_type: v["version_type"].as_str().unwrap_or("release").to_string(),
            game_versions: v["game_versions"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|g| g.as_str().map(String::from))
                .collect(),
            loaders: v["loaders"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|l| l.as_str().map(String::from))
                .collect(),
            dependencies: v["dependencies"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|d| ModrinthDep {
                    version_id: d["version_id"].as_str().map(String::from),
                    project_id: d["project_id"].as_str().map(String::from),
                    dependency_type: d["dependency_type"]
                        .as_str()
                        .unwrap_or("optional")
                        .to_string(),
                })
                .collect(),
            files: v["files"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|f| ModrinthVersionFile {
                    url: f["url"].as_str().unwrap_or_default().to_string(),
                    filename: f["filename"].as_str().unwrap_or_default().to_string(),
                    primary: f["primary"].as_bool().unwrap_or(false),
                    size: f["size"].as_u64().unwrap_or(0),
                    sha512: f["hashes"]["sha512"].as_str().map(String::from),
                    sha1: f["hashes"]["sha1"].as_str().map(String::from),
                })
                .collect(),
        })
        .collect();
    Ok(versions)
}
