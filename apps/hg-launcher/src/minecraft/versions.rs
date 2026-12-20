use crate::database::models::LoaderType;
use anyhow::{anyhow, Result};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const MOJANG_MANIFEST_URL: &str =
    "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MojangVersionEntry {
    pub id: String,
    #[serde(rename = "type")]
    pub version_type: String,
    pub url: String,
    pub time: String,
    pub release_time: String,
    pub sha1: String,
}

#[derive(Debug, Deserialize)]
struct PistonManifestResponse {
    versions: Vec<MojangVersionEntry>,
}

pub async fn fetch_mojang_manifest(client: &Client) -> Result<Vec<MojangVersionEntry>> {
    let resp: PistonManifestResponse = client.get(MOJANG_MANIFEST_URL).send().await?.json().await?;
    Ok(resp.versions)
}

pub async fn fetch_fabric_loader_versions(
    client: &Client,
    mc_version: &str,
) -> Result<Vec<String>> {
    let url = format!("https://meta.fabricmc.net/v2/versions/loader/{mc_version}");
    let items: Vec<Value> = client.get(&url).send().await?.json().await?;
    Ok(items
        .into_iter()
        .filter_map(|v| v["loader"]["version"].as_str().map(String::from))
        .collect())
}

pub async fn fetch_quilt_loader_versions(client: &Client, mc_version: &str) -> Result<Vec<String>> {
    let url = format!("https://meta.quiltmc.org/v3/versions/loader/{mc_version}");
    let items: Vec<Value> = client.get(&url).send().await?.json().await?;
    Ok(items
        .into_iter()
        .filter_map(|v| v["loader"]["version"].as_str().map(String::from))
        .collect())
}

pub async fn fetch_fabric_profile_json(
    client: &Client,
    mc_version: &str,
    loader_version: &str,
) -> Result<Value> {
    let url = format!(
        "https://meta.fabricmc.net/v2/versions/loader/{mc_version}/{loader_version}/profile/json"
    );
    Ok(client.get(&url).send().await?.json().await?)
}

pub async fn fetch_quilt_profile_json(
    client: &Client,
    mc_version: &str,
    loader_version: &str,
) -> Result<Value> {
    let url = format!(
        "https://meta.quiltmc.org/v3/versions/loader/{mc_version}/{loader_version}/profile/json"
    );
    Ok(client.get(&url).send().await?.json().await?)
}

pub async fn fetch_neoforge_versions(client: &Client, mc_version: &str) -> Result<Vec<String>> {
    let url = "https://maven.neoforged.net/api/maven/versions/releases/net/neoforged/neoforge";
    let resp: Value = client.get(url).send().await?.json().await?;
    let prefix = format!("{}.", mc_version.strip_prefix("1.").unwrap_or(mc_version));
    let versions: Vec<String> = resp["versions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str())
        .filter(|v| v.starts_with(&prefix))
        .rev()
        .map(String::from)
        .collect();
    Ok(versions)
}

pub async fn fetch_forge_versions(client: &Client, mc_version: &str) -> Result<Vec<String>> {
    let url = "https://files.minecraftforge.net/net/minecraftforge/forge/promotions_slim.json";
    let resp: Value = client.get(url).send().await?.json().await?;
    let promos = resp["promos"]
        .as_object()
        .ok_or_else(|| anyhow!("Malformed Forge promotions JSON"))?;
    let mut out = Vec::new();
    for suffix in ["recommended", "latest"] {
        let key = format!("{mc_version}-{suffix}");
        if let Some(ver) = promos.get(&key).and_then(|v| v.as_str()) {
            if !out.contains(&ver.to_string()) {
                out.push(ver.to_string());
            }
        }
    }
    Ok(out)
}

/// Evaluates Mojang `rules` array for Windows x64.
pub fn evaluate_rules(rules: Option<&Vec<Value>>) -> bool {
    let Some(rules) = rules else {
        return true;
    };
    let mut allowed = false;
    for rule in rules {
        let action = rule["action"].as_str().unwrap_or("allow");
        let os_match = if let Some(os) = rule.get("os") {
            let name_ok = os
                .get("name")
                .and_then(|v| v.as_str())
                .map(|n| n == "windows")
                .unwrap_or(true);
            let arch_ok = os
                .get("arch")
                .and_then(|v| v.as_str())
                .map(|a| a == "x86_64" || a == "x64")
                .unwrap_or(true);
            name_ok && arch_ok
        } else {
            true
        };
        let features_ok = rule.get("features").is_none();
        if os_match && features_ok {
            allowed = action == "allow";
        }
    }
    allowed
}

/// Converts Maven coordinates (`group:artifact:version[:classifier][@ext]`) to relative repository path.
pub fn maven_coords_to_path(coords: &str) -> Option<String> {
    let (main, ext) = if let Some((m, e)) = coords.split_once('@') {
        (m, e)
    } else {
        (coords, "jar")
    };
    let parts: Vec<&str> = main.split(':').collect();
    if parts.len() < 3 {
        return None;
    }
    let group_path = parts[0].replace('.', "/");
    let artifact = parts[1];
    let version = parts[2];
    let classifier = parts.get(3).copied();
    let filename = match classifier {
        Some(c) => format!("{artifact}-{version}-{c}.{ext}"),
        None => format!("{artifact}-{version}.{ext}"),
    };
    Some(format!("{group_path}/{artifact}/{version}/{filename}"))
}

pub fn loader_default_maven_base(loader: LoaderType) -> &'static str {
    match loader {
        LoaderType::Fabric => "https://maven.fabricmc.net/",
        LoaderType::Quilt => "https://maven.quiltmc.org/repository/release/",
        LoaderType::Forge => "https://maven.minecraftforge.net/",
        LoaderType::Neoforge => "https://maven.neoforged.net/releases/",
        LoaderType::Vanilla => "https://libraries.minecraft.net/",
    }
}
