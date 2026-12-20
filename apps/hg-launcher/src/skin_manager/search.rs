use crate::skin_manager::importer::normalize_skin_png;
use anyhow::{anyhow, Result};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SkinSearchSort {
    Latest,
    Popular,
    Trending,
}

impl SkinSearchSort {
    pub fn label(self) -> &'static str {
        match self {
            Self::Latest => "Latest",
            Self::Popular => "Popular",
            Self::Trending => "Trending",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OnlineSkinResult {
    pub id: String,
    pub name: String,
    pub creator: Option<String>,
    pub provider: String,
    pub model: String,
    pub texture_url: String,
    pub source_page_url: Option<String>,
    /// Raw normalized 64x64 PNG bytes fetched for immediate thumbnail & 3D preview!
    #[serde(skip)]
    pub png_bytes: Option<Vec<u8>>,
}

/// Searches authorized public skin APIs (Mojang Profile, Crafty.gg v2, MineSkin v2) with
/// sort modes (Latest / Popular / Trending) and pagination.
/// Note: MinecraftSkins.com does not offer an official public API and its ToS forbids
/// automated scraping, so MinecraftSkins.com browsing is handled via user-initiated browser flow.
pub async fn search_online_skins(
    client: &Client,
    query: &str,
    sort: SkinSearchSort,
    page: u32,
) -> Result<Vec<OnlineSkinResult>> {
    let q = query.trim();
    let page = page.max(1);
    let mut results = Vec::new();

    // 1. Mojang exact username lookup if query is a valid Minecraft username (page 1)
    if page == 1
        && !q.is_empty()
        && q.len() >= 3
        && q.len() <= 16
        && q.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        let profile_url = format!("https://api.mojang.com/users/profiles/minecraft/{q}");
        if let Ok(resp) = client.get(&profile_url).send().await {
            if resp.status().is_success() {
                if let Ok(v) = resp.json::<Value>().await {
                    if let Some(uuid) = v["id"].as_str() {
                        let sess_url = format!(
                            "https://sessionserver.mojang.com/session/minecraft/profile/{uuid}"
                        );
                        if let Ok(s_resp) = client.get(&sess_url).send().await {
                            if let Ok(sess) = s_resp.json::<Value>().await {
                                if let Some(val_b64) = sess["properties"]
                                    .as_array()
                                    .and_then(|a| a.iter().find(|x| x["name"] == "textures"))
                                    .and_then(|x| x["value"].as_str())
                                {
                                    if let Ok(decoded) = B64.decode(val_b64) {
                                        if let Ok(tex_json) =
                                            serde_json::from_slice::<Value>(&decoded)
                                        {
                                            if let Some(tex_url) =
                                                tex_json["textures"]["SKIN"]["url"].as_str()
                                            {
                                                let model = if tex_json["textures"]["SKIN"]
                                                    ["metadata"]["model"]
                                                    .as_str()
                                                    == Some("slim")
                                                {
                                                    "slim"
                                                } else {
                                                    "classic"
                                                };
                                                let png =
                                                    client.get(tex_url).send().await.ok().and_then(
                                                        |r| {
                                                            if r.status().is_success() {
                                                                Some(r)
                                                            } else {
                                                                None
                                                            }
                                                        },
                                                    );
                                                let png_bytes = match png {
                                                    Some(r) => {
                                                        r.bytes().await.ok().map(|b| b.to_vec())
                                                    }
                                                    None => None,
                                                };
                                                let player_name =
                                                    v["name"].as_str().unwrap_or(q).to_string();
                                                results.push(OnlineSkinResult {
                                                    id: format!("mojang_{uuid}"),
                                                    name: player_name.clone(),
                                                    creator: Some("Mojang Profile".to_string()),
                                                    provider: "mojang".to_string(),
                                                    model: model.to_string(),
                                                    texture_url: tex_url.to_string(),
                                                    source_page_url: Some(format!(
                                                        "https://namemc.com/profile/{uuid}"
                                                    )),
                                                    png_bytes,
                                                });
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // 2. Crafty.gg public API v2 (supports search, latest/popular/trending, and pagination)
    let crafty_url = if !q.is_empty() {
        format!(
            "https://api.crafty.gg/api/v2/skins?search={}&per_page=10&page={page}",
            url::form_urlencoded::byte_serialize(q.as_bytes()).collect::<String>()
        )
    } else {
        match sort {
            SkinSearchSort::Popular => {
                format!("https://api.crafty.gg/api/v2/skins/trending?sort=current_players&limit=10&page={page}")
            }
            SkinSearchSort::Trending => {
                format!("https://api.crafty.gg/api/v2/skins/trending?sort=increase&limit=10&page={page}")
            }
            SkinSearchSort::Latest => {
                format!("https://api.crafty.gg/api/v2/skins?per_page=10&page={page}")
            }
        }
    };

    let mut candidates: Vec<(String, String, Option<String>, String, String, String)> = Vec::new();
    if let Ok(resp) = client.get(&crafty_url).send().await {
        if resp.status().is_success() {
            if let Ok(v) = resp.json::<Value>().await {
                if let Some(arr) = v["data"].as_array() {
                    for s in arr {
                        let Some(hash) = s["hash"].as_str() else {
                            continue;
                        };
                        if s["banned"].as_bool() == Some(true) {
                            continue;
                        }
                        let creator = s["first_player"]["username"]
                            .as_str()
                            .map(|u| u.to_string());
                        let name = creator
                            .as_ref()
                            .map(|u| format!("{u}'s Skin"))
                            .unwrap_or_else(|| format!("Skin #{}", &hash[..6.min(hash.len())]));
                        let model = if s["slim"].as_bool() == Some(true) {
                            "slim"
                        } else {
                            "classic"
                        };
                        let id = format!(
                            "crafty_{}",
                            s["id"].as_str().unwrap_or(&hash[..8.min(hash.len())])
                        );
                        let tex_url = format!("https://textures.minecraft.net/texture/{hash}");
                        let page_url = format!("https://crafty.gg/skins/{hash}");
                        candidates.push((
                            id,
                            name,
                            creator,
                            "crafty.gg".to_string(),
                            tex_url,
                            page_url,
                        ));
                        let _ = model; // validated from PNG bytes below
                    }
                }
            }
        }
    }

    // 3. MineSkin v2 API fallback/supplement (`https://api.mineskin.org/v2/skins?size=24`)
    if candidates.is_empty() && page == 1 {
        let ms_url = "https://api.mineskin.org/v2/skins?size=24";
        if let Ok(resp) = client.get(ms_url).send().await {
            if resp.status().is_success() {
                if let Ok(v) = resp.json::<Value>().await {
                    if let Some(arr) = v["skins"].as_array() {
                        let q_lower = q.to_ascii_lowercase();
                        for s in arr {
                            let Some(tex) = s["texture"].as_str() else {
                                continue;
                            };
                            let uuid = s["uuid"].as_str().unwrap_or_default().to_string();
                            let short_id = s["shortId"].as_str().unwrap_or_default();
                            let raw_name = s["name"].as_str().unwrap_or_default().trim();
                            let display_name = if raw_name.is_empty() {
                                format!(
                                    "MineSkin #{}",
                                    if short_id.is_empty() {
                                        &tex[..6.min(tex.len())]
                                    } else {
                                        short_id
                                    }
                                )
                            } else {
                                raw_name.to_string()
                            };
                            if q_lower.is_empty()
                                || display_name.to_ascii_lowercase().contains(&q_lower)
                                || uuid.contains(&q_lower)
                                || raw_name.is_empty()
                            {
                                let tex_url =
                                    format!("https://textures.minecraft.net/texture/{tex}");
                                let page_url = format!("https://mineskin.org/skins/{uuid}");
                                candidates.push((
                                    format!("mineskin_{uuid}"),
                                    display_name,
                                    Some("MineSkin Community".to_string()),
                                    "mineskin".to_string(),
                                    tex_url,
                                    page_url,
                                ));
                            }
                            if candidates.len() >= 10 {
                                break;
                            }
                        }
                    }
                }
            }
        }
    }

    // Fetch actual 64x64 PNG bytes concurrently for real thumbnails + model detection
    let mut handles = Vec::new();
    for (id, name, creator, provider, tex_url, page_url) in candidates {
        let c = client.clone();
        handles.push(tokio::spawn(async move {
            let bytes = match c.get(&tex_url).send().await {
                Ok(r) if r.status().is_success() => r.bytes().await.ok().map(|b| b.to_vec()),
                _ => None,
            };
            let (norm_bytes, model) = match bytes {
                Some(ref raw) => match normalize_skin_png(raw) {
                    Ok((n, m, _, _)) => (Some(n), m),
                    Err(_) => (None, "classic".to_string()),
                },
                None => (None, "classic".to_string()),
            };
            OnlineSkinResult {
                id,
                name,
                creator,
                provider,
                model,
                texture_url: tex_url,
                source_page_url: Some(page_url),
                png_bytes: norm_bytes,
            }
        }));
    }
    for h in handles {
        if let Ok(item) = h.await {
            if item.png_bytes.is_some() {
                results.push(item);
            }
        }
    }

    if results.is_empty() {
        return Err(anyhow!(
            "No skins found for \"{q}\" (page {page}). Try a Minecraft username (e.g. Notch), switch sort mode, or use 'Search MinecraftSkins.com (Browser)'."
        ));
    }
    Ok(results)
}
