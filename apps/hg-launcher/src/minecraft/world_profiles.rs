use anyhow::{anyhow, Result};
use flate2::read::GzDecoder;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{Cursor, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::Path;
use std::time::{Duration, Instant};
use walkdir::WalkDir;
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldInfo {
    pub folder_name: String,
    pub level_name: String,
    pub game_type: String,
    pub last_played: i64,
    pub size_bytes: u64,
    pub is_corrupted: bool,
    pub path: String,
}

pub fn list_worlds(game_dir: &Path) -> Result<Vec<WorldInfo>> {
    let saves_dir = game_dir.join("saves");
    if !saves_dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut worlds = Vec::new();
    for entry in fs::read_dir(&saves_dir)?.filter_map(Result::ok) {
        if !entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            continue;
        }
        let folder_name = entry.file_name().to_string_lossy().to_string();
        let level_dat = entry.path().join("level.dat");
        let size_bytes: u64 = WalkDir::new(entry.path())
            .into_iter()
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_file())
            .filter_map(|e| e.metadata().ok().map(|m| m.len()))
            .sum();

        match parse_level_dat(&level_dat) {
            Ok((level_name, game_type, last_played)) => worlds.push(WorldInfo {
                folder_name,
                level_name,
                game_type,
                last_played,
                size_bytes,
                is_corrupted: false,
                path: entry.path().to_string_lossy().to_string(),
            }),
            Err(_) => worlds.push(WorldInfo {
                folder_name: folder_name.clone(),
                level_name: folder_name,
                game_type: "Unknown".to_string(),
                last_played: 0,
                size_bytes,
                is_corrupted: true,
                path: entry.path().to_string_lossy().to_string(),
            }),
        }
    }
    worlds.sort_by_key(|a| std::cmp::Reverse(a.last_played));
    Ok(worlds)
}

/// Minimal pure-Rust gzipped NBT parser to extract LevelName, GameType, and LastPlayed from `level.dat`.
pub fn parse_level_dat(path: &Path) -> Result<(String, String, i64)> {
    if !path.is_file() {
        return Err(anyhow!("level.dat missing"));
    }
    let file = File::open(path)?;
    let mut gz = GzDecoder::new(file);
    let mut bytes = Vec::new();
    gz.read_to_end(&mut bytes)?;
    if bytes.len() < 4 || bytes[0] != 10 {
        return Err(anyhow!("Invalid NBT root tag"));
    }

    let mut level_name = String::new();
    let mut game_type = "Survival".to_string();
    let mut last_played = 0i64;

    // Scan for known NBT keys cleanly
    let mut cur = Cursor::new(&bytes);
    parse_nbt_compound_scan(&mut cur, &mut level_name, &mut game_type, &mut last_played)?;

    if level_name.is_empty() {
        level_name = "Minecraft World".to_string();
    }
    Ok((level_name, game_type, last_played))
}

fn read_u16_be(cur: &mut Cursor<&Vec<u8>>) -> Result<u16> {
    let mut b = [0u8; 2];
    cur.read_exact(&mut b)?;
    Ok(u16::from_be_bytes(b))
}

fn read_i32_be(cur: &mut Cursor<&Vec<u8>>) -> Result<i32> {
    let mut b = [0u8; 4];
    cur.read_exact(&mut b)?;
    Ok(i32::from_be_bytes(b))
}

fn read_i64_be(cur: &mut Cursor<&Vec<u8>>) -> Result<i64> {
    let mut b = [0u8; 8];
    cur.read_exact(&mut b)?;
    Ok(i64::from_be_bytes(b))
}

fn read_nbt_string(cur: &mut Cursor<&Vec<u8>>) -> Result<String> {
    let len = read_u16_be(cur)? as usize;
    let mut buf = vec![0u8; len];
    cur.read_exact(&mut buf)?;
    Ok(String::from_utf8_lossy(&buf).to_string())
}

fn skip_nbt_payload(
    tag: u8,
    cur: &mut Cursor<&Vec<u8>>,
    name: &str,
    level_name: &mut String,
    game_type: &mut String,
    last_played: &mut i64,
) -> Result<()> {
    match tag {
        0 => {}
        1 => {
            let mut b = [0u8; 1];
            cur.read_exact(&mut b)?;
        }
        2 => {
            let _ = read_u16_be(cur)?;
        }
        3 => {
            let v = read_i32_be(cur)?;
            if name == "GameType" {
                *game_type = match v {
                    1 => "Creative",
                    2 => "Adventure",
                    3 => "Spectator",
                    _ => "Survival",
                }
                .to_string();
            }
        }
        4 => {
            let v = read_i64_be(cur)?;
            if name == "LastPlayed" {
                *last_played = v;
            }
        }
        5 => {
            let _ = read_i32_be(cur)?;
        }
        6 => {
            let _ = read_i64_be(cur)?;
        }
        7 => {
            let len = read_i32_be(cur)?.max(0) as usize;
            cur.set_position(cur.position() + len as u64);
        }
        8 => {
            let s = read_nbt_string(cur)?;
            if name == "LevelName" {
                *level_name = s;
            }
        }
        9 => {
            let mut b = [0u8; 1];
            cur.read_exact(&mut b)?;
            let item_tag = b[0];
            let len = read_i32_be(cur)?.max(0) as usize;
            for _ in 0..len {
                skip_nbt_payload(item_tag, cur, "", level_name, game_type, last_played)?;
            }
        }
        10 => loop {
            let mut b = [0u8; 1];
            if cur.read_exact(&mut b).is_err() || b[0] == 0 {
                break;
            }
            let child_name = read_nbt_string(cur)?;
            skip_nbt_payload(b[0], cur, &child_name, level_name, game_type, last_played)?;
        },
        11 => {
            let len = read_i32_be(cur)?.max(0) as usize;
            cur.set_position(cur.position() + (len * 4) as u64);
        }
        12 => {
            let len = read_i32_be(cur)?.max(0) as usize;
            cur.set_position(cur.position() + (len * 8) as u64);
        }
        _ => return Err(anyhow!("Unknown NBT tag {tag}")),
    }
    Ok(())
}

fn parse_nbt_compound_scan(
    cur: &mut Cursor<&Vec<u8>>,
    level_name: &mut String,
    game_type: &mut String,
    last_played: &mut i64,
) -> Result<()> {
    let mut root = [0u8; 1];
    cur.read_exact(&mut root)?;
    if root[0] != 10 {
        return Err(anyhow!("Expected TAG_Compound"));
    }
    let _root_name = read_nbt_string(cur)?;
    skip_nbt_payload(10, cur, "", level_name, game_type, last_played)
}

pub fn backup_world_zip(world_dir: &Path, dest_zip: &Path) -> Result<u64> {
    if let Some(p) = dest_zip.parent() {
        fs::create_dir_all(p)?;
    }
    let file = File::create(dest_zip)?;
    let mut zip = ZipWriter::new(file);
    let opts = SimpleFileOptions::default();

    for entry in WalkDir::new(world_dir).into_iter().filter_map(Result::ok) {
        if !entry.file_type().is_file() {
            continue;
        }
        let rel = entry
            .path()
            .strip_prefix(world_dir)
            .unwrap_or(entry.path())
            .to_string_lossy()
            .replace('\\', "/");
        zip.start_file(rel, opts)?;
        let mut f = File::open(entry.path())?;
        std::io::copy(&mut f, &mut zip)?;
    }
    zip.finish()?;
    Ok(fs::metadata(dest_zip)?.len())
}

/// Restores a zipped Minecraft world backup into `target_world_dir` via staged extraction and swap.
///
/// The existing world directory is preserved untouched if validation or extraction fails
/// (including corrupt zips, zip-slip traversal entries, or symlink entries).
pub fn restore_world_zip(zip_path: &Path, target_world_dir: &Path) -> Result<usize> {
    if !zip_path.is_file() {
        return Err(anyhow!(
            "World backup zip not found: {}",
            zip_path.display()
        ));
    }
    crate::security::extract_zip_to_staged_and_swap(
        zip_path,
        target_world_dir,
        crate::security::SafeExtractOptions::default(),
    )
}

/// Integrity check summary for a Minecraft instance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstanceIntegrityReport {
    pub healthy: bool,
    pub issues: Vec<String>,
}

/// Validates that a Minecraft instance directory exists, has no dangling staging recovery,
/// and has a compatible Java major version available.
pub fn verify_instance_integrity(
    game_dir: &Path,
    required_java_major: u32,
    detected_java_majors: &[u32],
) -> InstanceIntegrityReport {
    let mut issues = Vec::new();
    if !game_dir.is_dir() {
        issues.push(format!(
            "Instance directory missing: {}",
            game_dir.display()
        ));
    }
    if let (Some(parent), Some(name)) = (
        game_dir.parent(),
        game_dir.file_name().and_then(|n| n.to_str()),
    ) {
        if parent.join(format!(".{name}.hg-prev")).exists() {
            issues.push(
                "Interrupted restore backup (.hg-prev) detected — run recovery before launching."
                    .to_owned(),
            );
        }
    }
    if !detected_java_majors
        .iter()
        .any(|m| *m >= required_java_major)
    {
        issues.push(format!(
            "No compatible Java runtime found (requires Java {required_java_major}+)"
        ));
    }
    InstanceIntegrityReport {
        healthy: issues.is_empty(),
        issues,
    }
}

// --- Multiplayer TCP Server List Ping (SLP) ---
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerStatusResult {
    pub server_id: String,
    pub online: bool,
    pub latency_ms: Option<u64>,
    pub motd_text: String,
    pub players_online: Option<u32>,
    pub players_max: Option<u32>,
    pub version_name: String,
    pub protocol_version: Option<i32>,
    pub error: Option<String>,
}

fn encode_varint(val: i32) -> Vec<u8> {
    let mut out = Vec::new();
    let mut u = val as u32;
    loop {
        if (u & !0x7F) == 0 {
            out.push(u as u8);
            break;
        }
        out.push(((u & 0x7F) | 0x80) as u8);
        u >>= 7;
        let _ = val;
    }
    out
}

fn read_varint<R: Read>(r: &mut R) -> Result<i32> {
    let mut num_read = 0;
    let mut result = 0i32;
    loop {
        let mut b = [0u8; 1];
        r.read_exact(&mut b)?;
        let val = (b[0] & 0x7F) as i32;
        result |= val << (7 * num_read);
        num_read += 1;
        if num_read > 5 {
            return Err(anyhow!("VarInt too big"));
        }
        if (b[0] & 0x80) == 0 {
            break;
        }
    }
    Ok(result)
}

pub fn ping_minecraft_server(server_id: &str, host: &str, port: u16) -> ServerStatusResult {
    let addr_str = format!("{host}:{port}");
    let started = Instant::now();
    let Ok(mut addrs) = addr_str.to_socket_addrs() else {
        return ServerStatusResult {
            server_id: server_id.to_string(),
            online: false,
            latency_ms: None,
            motd_text: String::new(),
            players_online: None,
            players_max: None,
            version_name: String::new(),
            protocol_version: None,
            error: Some("DNS resolution failed".to_string()),
        };
    };
    let Some(sock_addr) = addrs.next() else {
        return ServerStatusResult {
            server_id: server_id.to_string(),
            online: false,
            latency_ms: None,
            motd_text: String::new(),
            players_online: None,
            players_max: None,
            version_name: String::new(),
            protocol_version: None,
            error: Some("No address resolved".to_string()),
        };
    };

    let Ok(mut stream) = TcpStream::connect_timeout(&sock_addr, Duration::from_secs(4)) else {
        return ServerStatusResult {
            server_id: server_id.to_string(),
            online: false,
            latency_ms: None,
            motd_text: String::new(),
            players_online: None,
            players_max: None,
            version_name: String::new(),
            protocol_version: None,
            error: Some("Connection timed out or refused".to_string()),
        };
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(4)));
    let latency = started.elapsed().as_millis() as u64;

    // Handshake packet
    let mut payload = Vec::new();
    payload.push(0x00); // packet id
    payload.extend(encode_varint(767)); // protocol
    payload.extend(encode_varint(host.len() as i32));
    payload.extend_from_slice(host.as_bytes());
    payload.extend_from_slice(&port.to_be_bytes());
    payload.extend(encode_varint(1)); // next state: status

    let mut packet = encode_varint(payload.len() as i32);
    packet.extend(payload);

    // Status request packet
    packet.push(0x01);
    packet.push(0x00);

    if stream.write_all(&packet).is_err() {
        return ServerStatusResult {
            server_id: server_id.to_string(),
            online: false,
            latency_ms: Some(latency),
            motd_text: String::new(),
            players_online: None,
            players_max: None,
            version_name: String::new(),
            protocol_version: None,
            error: Some("Failed to send SLP handshake".to_string()),
        };
    }

    let Ok(_len) = read_varint(&mut stream) else {
        return ServerStatusResult {
            server_id: server_id.to_string(),
            online: false,
            latency_ms: Some(latency),
            motd_text: String::new(),
            players_online: None,
            players_max: None,
            version_name: String::new(),
            protocol_version: None,
            error: Some("Invalid SLP response".to_string()),
        };
    };
    let _ = read_varint(&mut stream); // packet id
    let Ok(json_len) = read_varint(&mut stream) else {
        return ServerStatusResult {
            server_id: server_id.to_string(),
            online: false,
            latency_ms: Some(latency),
            motd_text: String::new(),
            players_online: None,
            players_max: None,
            version_name: String::new(),
            protocol_version: None,
            error: Some("Missing JSON length".to_string()),
        };
    };

    let mut buf = vec![0u8; json_len.clamp(0, 1_000_000) as usize];
    if stream.read_exact(&mut buf).is_err() {
        return ServerStatusResult {
            server_id: server_id.to_string(),
            online: false,
            latency_ms: Some(latency),
            motd_text: String::new(),
            players_online: None,
            players_max: None,
            version_name: String::new(),
            protocol_version: None,
            error: Some("Incomplete SLP JSON".to_string()),
        };
    }

    let val: serde_json::Value = serde_json::from_slice(&buf).unwrap_or_default();
    let motd_text = val["description"]["text"]
        .as_str()
        .or_else(|| val["description"].as_str())
        .unwrap_or("Minecraft Server")
        .to_string();

    ServerStatusResult {
        server_id: server_id.to_string(),
        online: true,
        latency_ms: Some(latency),
        motd_text,
        players_online: val["players"]["online"].as_u64().map(|v| v as u32),
        players_max: val["players"]["max"].as_u64().map(|v| v as u32),
        version_name: val["version"]["name"]
            .as_str()
            .unwrap_or("Unknown")
            .to_string(),
        protocol_version: val["version"]["protocol"].as_i64().map(|v| v as i32),
        error: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn world_backup_and_restore_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let world_dir = dir.path().join("MyWorld");
        fs::create_dir_all(world_dir.join("region")).unwrap();
        fs::write(world_dir.join("level.dat"), b"LEVEL_V1").unwrap();
        fs::write(world_dir.join("region/r.0.0.mca"), b"CHUNK_DATA").unwrap();

        let zip_path = dir.path().join("myworld-bak.zip");
        let sz = backup_world_zip(&world_dir, &zip_path).unwrap();
        assert!(sz > 0);

        // Mutate world then restore from backup.
        fs::write(world_dir.join("level.dat"), b"CORRUPTED").unwrap();
        let restored = restore_world_zip(&zip_path, &world_dir).unwrap();
        assert_eq!(restored, 2);
        assert_eq!(fs::read(world_dir.join("level.dat")).unwrap(), b"LEVEL_V1");
        assert_eq!(
            fs::read(world_dir.join("region/r.0.0.mca")).unwrap(),
            b"CHUNK_DATA"
        );
    }

    #[test]
    fn world_restore_preserves_existing_on_corrupt_or_traversal_zip() {
        let dir = tempfile::tempdir().unwrap();
        let world_dir = dir.path().join("SafeWorld");
        fs::create_dir_all(&world_dir).unwrap();
        fs::write(world_dir.join("level.dat"), b"KEEP").unwrap();

        let bad_zip = dir.path().join("bad.zip");
        fs::write(&bad_zip, b"not-a-zip").unwrap();
        assert!(restore_world_zip(&bad_zip, &world_dir).is_err());
        assert_eq!(fs::read(world_dir.join("level.dat")).unwrap(), b"KEEP");

        let slip_zip = dir.path().join("slip.zip");
        {
            let f = File::create(&slip_zip).unwrap();
            let mut zw = ZipWriter::new(f);
            zw.start_file("../escape.txt", SimpleFileOptions::default())
                .unwrap();
            zw.write_all(b"evil").unwrap();
            zw.finish().unwrap();
        }
        assert!(restore_world_zip(&slip_zip, &world_dir).is_err());
        assert_eq!(fs::read(world_dir.join("level.dat")).unwrap(), b"KEEP");
        assert!(!dir.path().join("escape.txt").exists());
    }

    #[test]
    fn verify_instance_integrity_flags_missing_java_and_interrupted_restore() {
        let dir = tempfile::tempdir().unwrap();
        let inst = dir.path().join("mc-inst");
        fs::create_dir_all(&inst).unwrap();

        let ok = verify_instance_integrity(&inst, 21, &[17, 21]);
        assert!(ok.healthy);

        let no_java = verify_instance_integrity(&inst, 21, &[17]);
        assert!(!no_java.healthy);
        assert_eq!(no_java.issues.len(), 1);

        fs::create_dir_all(dir.path().join(".mc-inst.hg-prev")).unwrap();
        let interrupted = verify_instance_integrity(&inst, 21, &[21]);
        assert!(!interrupted.healthy);
        assert!(interrupted.issues[0].contains(".hg-prev"));
    }
}
