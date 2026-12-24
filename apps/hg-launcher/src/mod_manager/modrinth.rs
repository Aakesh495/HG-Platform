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

/// Available update for an installed local mod JAR matched by Modrinth SHA-1 hash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModUpdateCandidate {
    pub file_name: String,
    pub project_id: String,
    pub installed_hash: String,
    pub latest_version_id: String,
    pub latest_version_number: String,
    pub latest_file_name: String,
    pub download_url: String,
    pub sha512: Option<String>,
}

/// Result of a non-destructive Modrinth hash-based update check.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModUpdateCheckResult {
    pub updates: Vec<ModUpdateCandidate>,
    pub up_to_date_count: usize,
    pub unmatched_files: Vec<String>,
    pub checked_at_ms: i64,
}

const MAX_UPDATE_CHECK_FILES: usize = 256;

fn compute_file_sha1_hex(path: &std::path::Path) -> Result<String> {
    use sha1::{Digest, Sha1};
    use std::io::Read;
    let mut f = std::fs::File::open(path)?;
    let mut hasher = Sha1::new();
    let mut buf = [0u8; 32 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Checks enabled `.jar` files in `mods_dir` against the official Modrinth v2 hash update API.
/// Never modifies or replaces any installed mod file.
pub async fn check_mod_updates_by_hashes(
    client: &Client,
    mods_dir: &std::path::Path,
    mc_version: &str,
    loader: &str,
) -> Result<ModUpdateCheckResult> {
    check_mod_updates_with_base(client, MODRINTH_API_BASE, mods_dir, mc_version, loader).await
}

pub async fn check_mod_updates_with_base(
    client: &Client,
    api_base: &str,
    mods_dir: &std::path::Path,
    mc_version: &str,
    loader: &str,
) -> Result<ModUpdateCheckResult> {
    let mut result = ModUpdateCheckResult {
        checked_at_ms: hg_logging::unix_millis_now(),
        ..Default::default()
    };
    if !mods_dir.is_dir() {
        return Ok(result);
    }

    let mut hash_to_file: std::collections::BTreeMap<String, String> =
        std::collections::BTreeMap::new();
    let mut entries: Vec<_> = std::fs::read_dir(mods_dir)?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("jar"))
        })
        .collect();
    entries.sort();
    entries.truncate(MAX_UPDATE_CHECK_FILES);

    for path in entries {
        let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if let Ok(hash) = compute_file_sha1_hex(&path) {
            hash_to_file.insert(hash, fname.to_owned());
        }
    }

    if hash_to_file.is_empty() {
        return Ok(result);
    }

    let hashes: Vec<String> = hash_to_file.keys().cloned().collect();
    let loader_norm = loader.trim().to_ascii_lowercase();
    let loaders = if loader_norm.is_empty() || loader_norm == "vanilla" {
        vec![]
    } else {
        vec![loader_norm]
    };
    let game_versions = if mc_version.trim().is_empty() {
        vec![]
    } else {
        vec![mc_version.trim().to_owned()]
    };

    let url = format!("{}/version_files/update", api_base.trim_end_matches('/'));
    let payload = serde_json::json!({
        "hashes": hashes,
        "algorithm": "sha1",
        "loaders": loaders,
        "game_versions": game_versions,
    });
    let resp = client
        .post(&url)
        .json(&payload)
        .send()
        .await
        .map_err(|e| anyhow!("Modrinth update check failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(anyhow!(
            "Modrinth update API returned HTTP {}",
            resp.status()
        ));
    }
    let body: Value = resp.json().await?;
    let obj = body
        .as_object()
        .ok_or_else(|| anyhow!("Unexpected Modrinth update API response format"))?;

    for (hash, fname) in &hash_to_file {
        let Some(ver) = obj.get(hash) else {
            result.unmatched_files.push(fname.clone());
            continue;
        };
        let files = ver["files"].as_array().cloned().unwrap_or_default();
        let Some(primary) = files
            .iter()
            .find(|f| f["primary"].as_bool().unwrap_or(false))
            .or_else(|| files.first())
        else {
            result.unmatched_files.push(fname.clone());
            continue;
        };
        let latest_sha1 = primary["hashes"]["sha1"].as_str().unwrap_or_default();
        if !latest_sha1.is_empty() && latest_sha1.eq_ignore_ascii_case(hash) {
            result.up_to_date_count += 1;
            continue;
        }
        result.updates.push(ModUpdateCandidate {
            file_name: fname.clone(),
            project_id: ver["project_id"].as_str().unwrap_or_default().to_owned(),
            installed_hash: hash.clone(),
            latest_version_id: ver["id"].as_str().unwrap_or_default().to_owned(),
            latest_version_number: ver["version_number"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            latest_file_name: primary["filename"].as_str().unwrap_or_default().to_owned(),
            download_url: primary["url"].as_str().unwrap_or_default().to_owned(),
            sha512: primary["hashes"]["sha512"].as_str().map(String::from),
        });
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[test]
    fn modrinth_hash_update_checker_detects_update_up_to_date_and_http_error() {
        let dir = tempfile::tempdir().unwrap();
        let jar_upd = dir.path().join("alpha.jar");
        let jar_cur = dir.path().join("beta.jar");
        let jar_unk = dir.path().join("local.jar");
        std::fs::write(&jar_upd, b"alpha-old").unwrap();
        std::fs::write(&jar_cur, b"beta-current").unwrap();
        std::fs::write(&jar_unk, b"unknown-mod").unwrap();
        let h_upd = compute_file_sha1_hex(&jar_upd).unwrap();
        let h_cur = compute_file_sha1_hex(&jar_cur).unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let h_upd_s = h_upd.clone();
        let h_cur_s = h_cur.clone();
        let srv = std::thread::spawn(move || {
            let body = serde_json::json!({
                h_upd_s: {
                    "id": "v2",
                    "project_id": "proj-alpha",
                    "version_number": "2.0.0",
                    "files": [{
                        "filename": "alpha-2.0.0.jar",
                        "url": "https://cdn.modrinth.com/alpha-2.0.0.jar",
                        "primary": true,
                        "hashes": { "sha1": "0000000000000000000000000000000000000001", "sha512": "abcd" }
                    }]
                },
                h_cur_s.clone(): {
                    "id": "v1",
                    "project_id": "proj-beta",
                    "version_number": "1.0.0",
                    "files": [{
                        "filename": "beta-1.0.0.jar",
                        "url": "https://cdn.modrinth.com/beta-1.0.0.jar",
                        "primary": true,
                        "hashes": { "sha1": h_cur_s }
                    }]
                }
            })
            .to_string();
            for status in ["200 OK", "503 Service Unavailable"] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut req_buf = [0u8; 2048];
                let _ = stream.read(&mut req_buf);
                let resp_body = if status.starts_with("200") {
                    body.as_str()
                } else {
                    "err"
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                    resp_body.len()
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        });

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let client = Client::new();
        let base = format!("http://{addr}/v2");
        let res = rt
            .block_on(check_mod_updates_with_base(
                &client,
                &base,
                dir.path(),
                "1.21.1",
                "fabric",
            ))
            .unwrap();
        assert_eq!(res.updates.len(), 1);
        assert_eq!(res.updates[0].file_name, "alpha.jar");
        assert_eq!(res.updates[0].latest_version_number, "2.0.0");
        assert_eq!(res.up_to_date_count, 1);
        assert_eq!(res.unmatched_files, vec!["local.jar"]);
        // Installed file must NOT have been modified.
        assert_eq!(std::fs::read(&jar_upd).unwrap(), b"alpha-old");

        let err = rt.block_on(check_mod_updates_with_base(
            &client,
            &base,
            dir.path(),
            "1.21.1",
            "fabric",
        ));
        assert!(err.is_err());
        srv.join().unwrap();
    }
}
