use crate::database::models::{AccountProfile, AccountType};
use crate::database::LauncherDatabase;
use crate::security::SecretProtector;
use anyhow::{anyhow, Result};
use chrono::Utc;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

/// Computes Mojang-compatible v3 UUID for `OfflinePlayer:<username>`.
pub fn offline_player_uuid(username: &str) -> String {
    let name = format!("OfflinePlayer:{username}");
    let digest = md5_bytes(name.as_bytes());
    let mut b = digest;
    b[6] = (b[6] & 0x0f) | 0x30; // version 3
    b[8] = (b[8] & 0x3f) | 0x80; // variant RFC 4122
    Uuid::from_bytes(b).hyphenated().to_string()
}

fn md5_bytes(data: &[u8]) -> [u8; 16] {
    use md5::{Digest, Md5};
    let mut hasher = Md5::new();
    hasher.update(data);
    hasher.finalize().into()
}

pub fn create_offline_account(db: &LauncherDatabase, username: &str) -> Result<AccountProfile> {
    let trimmed = username.trim();
    if trimmed.len() < 2
        || trimmed.len() > 16
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return Err(anyhow!(
            "Offline username must be 2–16 characters (letters, numbers, underscore)."
        ));
    }
    let now = Utc::now().timestamp_millis();
    let uuid = offline_player_uuid(trimmed);
    let acc = AccountProfile {
        id: Uuid::new_v4().to_string(),
        account_type: AccountType::Offline,
        username: trimmed.to_string(),
        uuid,
        is_active: true,
        has_valid_token: false,
        token_expires_at: None,
        owns_minecraft: None,
        skin_url: None,
        preferred_java_path: None,
        preferred_memory_mb: None,
        preferred_width: None,
        preferred_height: None,
        encrypted_token_blob: None,
        created_at: now,
        last_used_at: now,
    };
    db.upsert_account(&acc)?;
    Ok(acc)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceCodePrompt {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub message: String,
    pub interval: u64,
    pub expires_in: u64,
}

pub async fn start_ms_device_code(client: &Client, client_id: &str) -> Result<DeviceCodePrompt> {
    let cid = client_id.trim();
    if cid.is_empty() {
        return Err(anyhow!(
            "Microsoft Client ID is not configured. Set it in Settings -> Accounts."
        ));
    }
    let resp = client
        .post("https://login.microsoftonline.com/consumers/oauth2/v2.0/devicecode")
        .form(&[
            ("client_id", cid),
            ("scope", "XboxLive.signin offline_access"),
        ])
        .send()
        .await?;
    if !resp.status().is_success() {
        return Err(anyhow!(
            "Microsoft device code failed: HTTP {}",
            resp.status()
        ));
    }
    let v: Value = resp.json().await?;
    Ok(DeviceCodePrompt {
        device_code: v["device_code"].as_str().unwrap_or_default().to_string(),
        user_code: v["user_code"].as_str().unwrap_or_default().to_string(),
        verification_uri: v["verification_uri"]
            .as_str()
            .unwrap_or("https://microsoft.com/link")
            .to_string(),
        message: v["message"].as_str().unwrap_or_default().to_string(),
        interval: v["interval"].as_u64().unwrap_or(5),
        expires_in: v["expires_in"].as_u64().unwrap_or(900),
    })
}

pub async fn complete_ms_device_code(
    client: &Client,
    db: &LauncherDatabase,
    protector: &SecretProtector,
    client_id: &str,
    device_code: &str,
) -> Result<AccountProfile> {
    let tok_resp: Value = client
        .post("https://login.microsoftonline.com/consumers/oauth2/v2.0/token")
        .form(&[
            ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
            ("client_id", client_id.trim()),
            ("device_code", device_code),
        ])
        .send()
        .await?
        .json()
        .await?;

    let ms_access = tok_resp["access_token"].as_str().ok_or_else(|| {
        anyhow!(
            "{}",
            tok_resp["error_description"]
                .as_str()
                .unwrap_or("Authorization pending or failed")
        )
    })?;
    let ms_refresh = tok_resp["refresh_token"].as_str().unwrap_or_default();

    // Xbox Live auth
    let xbl: Value = client
        .post("https://user.auth.xboxlive.com/user/authenticate")
        .json(&serde_json::json!({
            "Properties": {
                "AuthMethod": "RPS",
                "SiteName": "user.auth.xboxlive.com",
                "RpsTicket": format!("d={ms_access}")
            },
            "RelyingParty": "http://auth.xboxlive.com",
            "TokenType": "JWT"
        }))
        .send()
        .await?
        .json()
        .await?;

    let xbl_token = xbl["Token"]
        .as_str()
        .ok_or_else(|| anyhow!("Xbox Live authentication failed"))?;
    let uhs = xbl["DisplayClaims"]["xui"][0]["uhs"]
        .as_str()
        .ok_or_else(|| anyhow!("Missing Xbox Live userhash"))?;

    // XSTS auth
    let xsts: Value = client
        .post("https://xsts.auth.xboxlive.com/xsts/authorize")
        .json(&serde_json::json!({
            "Properties": {
                "SandboxId": "RETAIL",
                "UserTokens": [xbl_token]
            },
            "RelyingParty": "rp://api.minecraftservices.com/",
            "TokenType": "JWT"
        }))
        .send()
        .await?
        .json()
        .await?;
    let xsts_token = xsts["Token"]
        .as_str()
        .ok_or_else(|| anyhow!("XSTS authentication failed"))?;

    // Minecraft Services login
    let mc_login: Value = client
        .post("https://api.minecraftservices.com/authentication/login_with_xbox")
        .json(&serde_json::json!({
            "identityToken": format!("XBL3.0 x={uhs};{xsts_token}")
        }))
        .send()
        .await?
        .json()
        .await?;
    let mc_access = mc_login["access_token"]
        .as_str()
        .ok_or_else(|| anyhow!("Minecraft Services login failed"))?;
    let expires_in = mc_login["expires_in"].as_i64().unwrap_or(86400);

    // Profile
    let profile: Value = client
        .get("https://api.minecraftservices.com/minecraft/profile")
        .bearer_auth(mc_access)
        .send()
        .await?
        .json()
        .await?;
    let username = profile["name"]
        .as_str()
        .ok_or_else(|| anyhow!("Account does not own Minecraft: Java Edition"))?
        .to_string();
    let uuid = profile["id"].as_str().unwrap_or_default().to_string();
    let skin_url = profile["skins"][0]["url"].as_str().map(String::from);

    let secret_payload = serde_json::json!({
        "mcAccessToken": mc_access,
        "msRefreshToken": ms_refresh,
    })
    .to_string();
    let encrypted_blob = protector.encrypt(&secret_payload)?;
    let now = Utc::now().timestamp_millis();

    let acc = AccountProfile {
        id: Uuid::new_v4().to_string(),
        account_type: AccountType::Microsoft,
        username,
        uuid,
        is_active: true,
        has_valid_token: true,
        token_expires_at: Some(now + expires_in * 1000),
        owns_minecraft: Some(true),
        skin_url,
        preferred_java_path: None,
        preferred_memory_mb: None,
        preferred_width: None,
        preferred_height: None,
        encrypted_token_blob: Some(encrypted_blob),
        created_at: now,
        last_used_at: now,
    };
    db.upsert_account(&acc)?;
    Ok(acc)
}
