use crate::core::memory::{build_jvm_args, clamp_safe_memory_mb};
use crate::database::models::{AccountProfile, DownloadProgress, Installation, LoaderType};
use crate::minecraft::assets::download_assets;
use crate::minecraft::java::{
    detect_java_runtimes, install_adoptium_temurin, probe_java_executable,
    required_java_major_for_mc, JavaRuntime,
};
use crate::minecraft::libraries::extract_native_jar;
use crate::minecraft::versions::{
    evaluate_rules, fetch_fabric_loader_versions, fetch_fabric_profile_json, fetch_forge_versions,
    fetch_mojang_manifest, fetch_neoforge_versions, fetch_quilt_loader_versions,
    fetch_quilt_profile_json, loader_default_maven_base, maven_coords_to_path,
};
use crate::network::{download_file_verified, make_progress, DownloadSpec};
use crate::security::HashAlgorithm;
use anyhow::{anyhow, Result};
use reqwest::Client;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Instant, SystemTime};
use tokio::sync::{mpsc, Semaphore};

/// Precise stage timings collected during `launch_minecraft_process_instrumented`.
#[derive(Debug, Clone, Default)]
pub struct LaunchTimings {
    pub version_resolve_ms: f64,
    pub version_cache_hit: bool,
    pub library_validate_ms: f64,
    pub libraries_checked: usize,
    pub libraries_missing: usize,
    pub native_prep_ms: f64,
    pub asset_validate_ms: f64,
    pub asset_index_id: String,
    pub asset_index_exists: bool,
    pub java_detect_ms: f64,
    pub java_cache_hit: bool,
    pub java_version: String,
    pub jvm_args_ms: f64,
    pub jvm_args_count: usize,
    pub game_args_count: usize,
    pub spawn_ms: f64,
}

#[derive(Clone)]
struct CachedLaunchMetadata {
    ver_mtime: Option<SystemTime>,
    base_mtime: Option<SystemTime>,
    ver_json: Value,
    base_json_opt: Option<Value>,
    main_class: String,
    jar_id: String,
    asset_index_id: String,
    req_java_major: u32,
    rel_lib_paths: Vec<String>,
}

fn launch_meta_cache() -> &'static Mutex<HashMap<String, CachedLaunchMetadata>> {
    static CACHE: OnceLock<Mutex<HashMap<String, CachedLaunchMetadata>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn file_mtime(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).ok().and_then(|m| m.modified().ok())
}

fn load_launch_metadata_cached(
    versions_dir: &Path,
    version_id: &str,
    base_version: &str,
) -> Result<(CachedLaunchMetadata, bool)> {
    let ver_json_path = versions_dir
        .join(version_id)
        .join(format!("{version_id}.json"));
    if !ver_json_path.is_file() {
        return Err(anyhow!(
            "Version JSON not found at {}. Please install the version first.",
            ver_json_path.display()
        ));
    }

    let cache_key = ver_json_path.to_string_lossy().to_ascii_lowercase();
    let cur_ver_mtime = file_mtime(&ver_json_path);

    if let Some(entry) = launch_meta_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&cache_key)
        .cloned()
    {
        let base_ok = match entry.ver_json["inheritsFrom"].as_str() {
            Some(parent_id) => {
                let p = versions_dir
                    .join(parent_id)
                    .join(format!("{parent_id}.json"));
                p.is_file() && file_mtime(&p) == entry.base_mtime
            }
            None => true,
        };
        if entry.ver_mtime == cur_ver_mtime && base_ok {
            return Ok((entry, true));
        }
    }

    let ver_json: Value = serde_json::from_str(&fs::read_to_string(&ver_json_path)?)?;
    let (base_json_opt, base_mtime) = match ver_json["inheritsFrom"].as_str() {
        Some(parent_id) => {
            let p = versions_dir
                .join(parent_id)
                .join(format!("{parent_id}.json"));
            let mtime = file_mtime(&p);
            let raw = fs::read_to_string(&p).map_err(|e| {
                anyhow!(
                    "Parent Minecraft version JSON '{}' not found at {}: {e}",
                    parent_id,
                    p.display()
                )
            })?;
            let parsed = serde_json::from_str::<Value>(&raw)
                .map_err(|e| anyhow!("Failed to parse parent version JSON {}: {e}", p.display()))?;
            (Some(parsed), mtime)
        }
        None => (None, None),
    };

    let effective_base = base_json_opt.as_ref().unwrap_or(&ver_json);
    let main_class = ver_json["mainClass"]
        .as_str()
        .or_else(|| effective_base["mainClass"].as_str())
        .unwrap_or("net.minecraft.client.main.Main")
        .to_string();
    let jar_id = effective_base["id"]
        .as_str()
        .unwrap_or(base_version)
        .to_string();
    let asset_index_id = effective_base["assetIndex"]["id"]
        .as_str()
        .unwrap_or("legacy")
        .to_string();
    let req_java_major = effective_base["javaVersion"]["majorVersion"]
        .as_u64()
        .map(|v| v as u32)
        .unwrap_or_else(|| required_java_major_for_mc(base_version));

    let mut rel_lib_paths = Vec::new();
    let mut seen_rel = HashSet::new();
    for doc in [Some(&ver_json), base_json_opt.as_ref()]
        .into_iter()
        .flatten()
    {
        if let Some(libs) = doc["libraries"].as_array() {
            for lib in libs {
                if !evaluate_rules(lib["rules"].as_array()) {
                    continue;
                }
                let rel_opt = lib["downloads"]["artifact"]["path"]
                    .as_str()
                    .map(String::from)
                    .or_else(|| lib["name"].as_str().and_then(maven_coords_to_path));
                if let Some(rel) = rel_opt {
                    let norm = rel.replace('/', std::path::MAIN_SEPARATOR_STR);
                    if seen_rel.insert(norm.clone()) {
                        rel_lib_paths.push(norm);
                    }
                }
            }
        }
    }

    let meta = CachedLaunchMetadata {
        ver_mtime: cur_ver_mtime,
        base_mtime,
        ver_json,
        base_json_opt,
        main_class,
        jar_id,
        asset_index_id,
        req_java_major,
        rel_lib_paths,
    };
    launch_meta_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(cache_key, meta.clone());
    Ok((meta, false))
}

/// Installs a Minecraft installation (Vanilla, Fabric, Quilt, Forge, NeoForge) and emits progress.
pub async fn install_installation(
    client: &Client,
    data_dir: &Path,
    inst: &mut Installation,
    concurrency: usize,
    progress_tx: Option<mpsc::UnboundedSender<DownloadProgress>>,
) -> Result<()> {
    let mc_root = data_dir.join("minecraft");
    let versions_dir = mc_root.join("versions");
    let libraries_dir = mc_root.join("libraries");
    fs::create_dir_all(&inst.game_dir)?;
    fs::create_dir_all(&versions_dir)?;
    fs::create_dir_all(&libraries_dir)?;

    let emit = |stage: &str, done: usize, total: usize, status: &str| {
        if let Some(tx) = &progress_tx {
            let _ = tx.send(make_progress(
                &inst.id, &inst.name, stage, done, total, 0, 0, 0.0, status,
            ));
        }
    };

    emit("Fetching Mojang version manifest", 0, 5, "downloading");
    let manifest = fetch_mojang_manifest(client).await?;
    let entry = manifest
        .into_iter()
        .find(|v| v.id == inst.base_version)
        .ok_or_else(|| {
            anyhow!(
                "Minecraft version {} not found in manifest",
                inst.base_version
            )
        })?;

    // Download base version JSON
    let base_ver_dir = versions_dir.join(&inst.base_version);
    fs::create_dir_all(&base_ver_dir)?;
    let base_json_path = base_ver_dir.join(format!("{}.json", inst.base_version));
    download_file_verified(
        client,
        &DownloadSpec {
            url: entry.url,
            dest_path: base_json_path.clone(),
            expected_hash: Some((entry.sha1, HashAlgorithm::Sha1)),
            expected_size: None,
        },
        None,
        None,
    )
    .await?;

    let base_json: Value = serde_json::from_str(&fs::read_to_string(&base_json_path)?)?;

    // Download base client JAR
    emit("Downloading Minecraft client JAR", 1, 5, "downloading");
    if let Some(client_dl) = base_json["downloads"]["client"].as_object() {
        let url = client_dl["url"].as_str().unwrap_or_default().to_string();
        let sha1 = client_dl["sha1"].as_str().map(String::from);
        let size = client_dl["size"].as_u64();
        let jar_path = base_ver_dir.join(format!("{}.jar", inst.base_version));
        download_file_verified(
            client,
            &DownloadSpec {
                url,
                dest_path: jar_path,
                expected_hash: sha1.map(|h| (h, HashAlgorithm::Sha1)),
                expected_size: size,
            },
            None,
            None,
        )
        .await?;
    }

    // Download base libraries + extract natives
    emit("Downloading libraries & natives", 2, 5, "downloading");
    let natives_dir = base_ver_dir.join("natives");
    download_version_libraries(
        client,
        &base_json,
        &libraries_dir,
        &natives_dir,
        LoaderType::Vanilla,
        concurrency,
    )
    .await?;

    // Download assets
    emit("Downloading game assets", 3, 5, "downloading");
    if let Some(asset_idx) = base_json["assetIndex"].as_object() {
        let idx_id = asset_idx["id"].as_str().unwrap_or("legacy");
        let idx_url = asset_idx["url"].as_str().unwrap_or_default();
        let idx_sha1 = asset_idx["sha1"].as_str();
        if !idx_url.is_empty() {
            download_assets(client, &mc_root, idx_id, idx_url, idx_sha1, concurrency).await?;
        }
    }

    // Install mod loader if non-vanilla
    emit("Configuring mod loader", 4, 5, "downloading");
    match inst.loader_type {
        LoaderType::Vanilla => {
            inst.version_id = inst.base_version.clone();
        }
        LoaderType::Fabric => {
            let loader_ver = match &inst.loader_version {
                Some(v) if !v.is_empty() => v.clone(),
                _ => fetch_fabric_loader_versions(client, &inst.base_version)
                    .await?
                    .into_iter()
                    .next()
                    .ok_or_else(|| anyhow!("No Fabric loader found for {}", inst.base_version))?,
            };
            inst.loader_version = Some(loader_ver.clone());
            let profile =
                fetch_fabric_profile_json(client, &inst.base_version, &loader_ver).await?;
            let ver_id = profile["id"]
                .as_str()
                .map(String::from)
                .unwrap_or_else(|| format!("fabric-loader-{}-{}", loader_ver, inst.base_version));
            inst.version_id = ver_id.clone();
            let ver_dir = versions_dir.join(&ver_id);
            fs::create_dir_all(&ver_dir)?;
            fs::write(
                ver_dir.join(format!("{ver_id}.json")),
                serde_json::to_string_pretty(&profile)?,
            )?;
            download_version_libraries(
                client,
                &profile,
                &libraries_dir,
                &natives_dir,
                LoaderType::Fabric,
                concurrency,
            )
            .await?;
        }
        LoaderType::Quilt => {
            let loader_ver = match &inst.loader_version {
                Some(v) if !v.is_empty() => v.clone(),
                _ => fetch_quilt_loader_versions(client, &inst.base_version)
                    .await?
                    .into_iter()
                    .next()
                    .ok_or_else(|| anyhow!("No Quilt loader found for {}", inst.base_version))?,
            };
            inst.loader_version = Some(loader_ver.clone());
            let profile = fetch_quilt_profile_json(client, &inst.base_version, &loader_ver).await?;
            let ver_id = profile["id"]
                .as_str()
                .map(String::from)
                .unwrap_or_else(|| format!("quilt-loader-{}-{}", loader_ver, inst.base_version));
            inst.version_id = ver_id.clone();
            let ver_dir = versions_dir.join(&ver_id);
            fs::create_dir_all(&ver_dir)?;
            fs::write(
                ver_dir.join(format!("{ver_id}.json")),
                serde_json::to_string_pretty(&profile)?,
            )?;
            download_version_libraries(
                client,
                &profile,
                &libraries_dir,
                &natives_dir,
                LoaderType::Quilt,
                concurrency,
            )
            .await?;
        }
        LoaderType::Forge => {
            let loader_ver = match &inst.loader_version {
                Some(v) if !v.is_empty() => v.clone(),
                _ => fetch_forge_versions(client, &inst.base_version)
                    .await?
                    .into_iter()
                    .next()
                    .ok_or_else(|| anyhow!("No Forge version found for {}", inst.base_version))?,
            };
            inst.loader_version = Some(loader_ver.clone());
            let full_ver = format!("{}-{}", inst.base_version, loader_ver);
            let installer_url = format!(
                "https://maven.minecraftforge.net/net/minecraftforge/forge/{full_ver}/forge-{full_ver}-installer.jar"
            );
            run_modloader_installer(
                client,
                data_dir,
                &mc_root,
                &installer_url,
                &inst.base_version,
            )
            .await?;
            // Locate installed forge version folder
            inst.version_id =
                find_installed_loader_version(&versions_dir, &inst.base_version, "forge")
                    .unwrap_or_else(|| format!("{}-forge-{}", inst.base_version, loader_ver));
        }
        LoaderType::Neoforge => {
            let loader_ver = match &inst.loader_version {
                Some(v) if !v.is_empty() => v.clone(),
                _ => fetch_neoforge_versions(client, &inst.base_version)
                    .await?
                    .into_iter()
                    .next()
                    .ok_or_else(|| {
                        anyhow!("No NeoForge version found for {}", inst.base_version)
                    })?,
            };
            inst.loader_version = Some(loader_ver.clone());
            let installer_url = format!(
                "https://maven.neoforged.net/releases/net/neoforged/neoforge/{loader_ver}/neoforge-{loader_ver}-installer.jar"
            );
            run_modloader_installer(
                client,
                data_dir,
                &mc_root,
                &installer_url,
                &inst.base_version,
            )
            .await?;
            inst.version_id =
                find_installed_loader_version(&versions_dir, &inst.base_version, "neoforge")
                    .unwrap_or_else(|| format!("neoforge-{loader_ver}"));
        }
    }

    inst.is_installed = true;
    inst.integrity_status = "ok".to_string();
    emit("Installation complete", 5, 5, "completed");
    Ok(())
}

async fn run_modloader_installer(
    client: &Client,
    data_dir: &Path,
    mc_root: &Path,
    installer_url: &str,
    base_mc: &str,
) -> Result<()> {
    let installer_jar = data_dir.join("cache").join("loader-installer.jar");
    download_file_verified(
        client,
        &DownloadSpec {
            url: installer_url.to_string(),
            dest_path: installer_jar.clone(),
            expected_hash: None,
            expected_size: None,
        },
        None,
        None,
    )
    .await?;

    let req_major = required_java_major_for_mc(base_mc);
    let runtimes = detect_java_runtimes(data_dir);
    let java_exe = runtimes
        .iter()
        .find(|r| r.major_version >= req_major)
        .or_else(|| runtimes.first())
        .map(|r| PathBuf::from(&r.path));

    let java_path = match java_exe {
        Some(p) => p,
        None => PathBuf::from(
            install_adoptium_temurin(client, data_dir, req_major)
                .await?
                .path,
        ),
    };

    // Ensure launcher_profiles.json exists for Forge/NeoForge installer
    let profiles_json = mc_root.join("launcher_profiles.json");
    if !profiles_json.exists() {
        fs::write(&profiles_json, r#"{"profiles":{}}"#)?;
    }

    let java_cli = {
        let candidate = java_path.with_file_name("java.exe");
        if candidate.is_file() {
            candidate
        } else {
            java_path
        }
    };
    let mut cmd = Command::new(&java_cli);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let out = cmd
        .arg("-jar")
        .arg(&installer_jar)
        .arg("--installClient")
        .arg(mc_root)
        .output()?;

    if !out.status.success() {
        return Err(anyhow!(
            "Mod loader installer failed: {}\n{}",
            String::from_utf8_lossy(&out.stderr),
            String::from_utf8_lossy(&out.stdout)
        ));
    }
    Ok(())
}

fn find_installed_loader_version(
    versions_dir: &Path,
    base_mc: &str,
    keyword: &str,
) -> Option<String> {
    let entries = fs::read_dir(versions_dir).ok()?;
    for e in entries.filter_map(Result::ok) {
        let name = e.file_name().to_string_lossy().to_string();
        let lower = name.to_ascii_lowercase();
        if lower.contains(keyword)
            && (lower.contains(base_mc) || keyword == "neoforge")
            && e.path().join(format!("{name}.json")).is_file()
        {
            return Some(name);
        }
    }
    None
}

async fn download_version_libraries(
    client: &Client,
    ver_json: &Value,
    libraries_dir: &Path,
    natives_dir: &Path,
    loader: LoaderType,
    concurrency: usize,
) -> Result<()> {
    let Some(libs) = ver_json["libraries"].as_array() else {
        return Ok(());
    };
    let sem = Arc::new(Semaphore::new(concurrency.clamp(1, 32)));
    let mut handles = Vec::new();
    let mut native_jars = Vec::new();

    for lib in libs {
        if !evaluate_rules(lib["rules"].as_array()) {
            continue;
        }
        // Standard Mojang artifact
        if let Some(art) = lib["downloads"]["artifact"].as_object() {
            if let (Some(path_rel), Some(url)) = (
                art.get("path").and_then(|v| v.as_str()),
                art.get("url").and_then(|v| v.as_str()),
            ) {
                let dest = libraries_dir.join(path_rel.replace('/', std::path::MAIN_SEPARATOR_STR));
                let sha1 = art.get("sha1").and_then(|v| v.as_str()).map(String::from);
                let size = art.get("size").and_then(|v| v.as_u64());
                if path_rel.contains("natives-windows") {
                    native_jars.push(dest.clone());
                }
                let spec = DownloadSpec {
                    url: url.to_string(),
                    dest_path: dest,
                    expected_hash: sha1.map(|h| (h, HashAlgorithm::Sha1)),
                    expected_size: size,
                };
                let c = client.clone();
                let s = sem.clone();
                handles.push(tokio::spawn(async move {
                    let _p = s.acquire().await.ok()?;
                    download_file_verified(&c, &spec, None, None).await.ok()
                }));
            }
        } else if let Some(name) = lib["name"].as_str() {
            // Fabric / Quilt / Forge style Maven coordinate
            if let Some(rel) = maven_coords_to_path(name) {
                let base_url = lib["url"]
                    .as_str()
                    .unwrap_or_else(|| loader_default_maven_base(loader));
                let url = format!("{}/{rel}", base_url.trim_end_matches('/'));
                let dest = libraries_dir.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
                let spec = DownloadSpec {
                    url,
                    dest_path: dest,
                    expected_hash: None,
                    expected_size: None,
                };
                let c = client.clone();
                let s = sem.clone();
                handles.push(tokio::spawn(async move {
                    let _p = s.acquire().await.ok()?;
                    download_file_verified(&c, &spec, None, None).await.ok()
                }));
            }
        }

        // Legacy natives classifier
        if let Some(win_native_key) = lib["natives"]["windows"].as_str() {
            let key = win_native_key.replace("${arch}", "64");
            if let Some(art) = lib["downloads"]["classifiers"][&key].as_object() {
                if let (Some(path_rel), Some(url)) = (
                    art.get("path").and_then(|v| v.as_str()),
                    art.get("url").and_then(|v| v.as_str()),
                ) {
                    let dest =
                        libraries_dir.join(path_rel.replace('/', std::path::MAIN_SEPARATOR_STR));
                    native_jars.push(dest.clone());
                    let sha1 = art.get("sha1").and_then(|v| v.as_str()).map(String::from);
                    let spec = DownloadSpec {
                        url: url.to_string(),
                        dest_path: dest,
                        expected_hash: sha1.map(|h| (h, HashAlgorithm::Sha1)),
                        expected_size: None,
                    };
                    let c = client.clone();
                    let s = sem.clone();
                    handles.push(tokio::spawn(async move {
                        let _p = s.acquire().await.ok()?;
                        download_file_verified(&c, &spec, None, None).await.ok()
                    }));
                }
            }
        }
    }

    for h in handles {
        if let Ok(Some(())) = h.await {
            // ok
        }
    }

    for jar in native_jars {
        let _ = extract_native_jar(&jar, natives_dir);
    }
    Ok(())
}

fn is_two_token_jvm_flag(arg: &str) -> bool {
    matches!(
        arg,
        "--add-opens"
            | "--add-exports"
            | "--add-modules"
            | "--add-reads"
            | "--patch-module"
            | "--module-path"
            | "-p"
            | "--upgrade-module-path"
            | "--limit-modules"
    )
}

fn collect_json_jvm_args(doc: &Value, subst: &dyn Fn(&str) -> String, out: &mut Vec<String>) {
    let Some(arr) = doc["arguments"]["jvm"].as_array() else {
        return;
    };
    let mut raw_tokens = Vec::new();
    for item in arr {
        if let Some(s) = item.as_str() {
            raw_tokens.push(subst(s));
        } else if let Some(obj) = item.as_object() {
            if !evaluate_rules(obj.get("rules").and_then(|r| r.as_array())) {
                continue;
            }
            match obj.get("value") {
                Some(Value::String(s)) => raw_tokens.push(subst(s)),
                Some(Value::Array(vals)) => {
                    for v in vals {
                        if let Some(s) = v.as_str() {
                            raw_tokens.push(subst(s));
                        }
                    }
                }
                _ => {}
            }
        }
    }

    let mut i = 0;
    while i < raw_tokens.len() {
        let tok = raw_tokens[i].as_str();
        if tok.trim().is_empty() {
            i += 1;
            continue;
        }
        if tok == "-cp" || tok == "-classpath" {
            i += if i + 1 < raw_tokens.len() { 2 } else { 1 };
            continue;
        }
        // Group flag+operand pairs (e.g. repeated --add-opens / --add-exports used by NeoForge/Forge)
        // so deduplication only removes exact identical pairs instead of stripping the flag keyword.
        if is_two_token_jvm_flag(tok) && i + 1 < raw_tokens.len() {
            let operand = raw_tokens[i + 1].as_str();
            let already_present = out.windows(2).any(|w| w[0] == tok && w[1] == operand);
            if !already_present {
                out.push(tok.to_string());
                out.push(operand.to_string());
            }
            i += 2;
            continue;
        }
        if !out.iter().any(|x| x == tok) {
            out.push(tok.to_string());
        }
        i += 1;
    }
}

/// Launches the specified Minecraft installation and returns the spawned `Child` process.
pub fn launch_minecraft_process(
    data_dir: &Path,
    inst: &Installation,
    account: &AccountProfile,
    access_token: &str,
) -> Result<Child> {
    launch_minecraft_process_with_options(data_dir, inst, account, access_token, &[], 0, "Normal")
}

/// Optimized launch entrypoint using cached Java runtimes, system RAM guard, and process priority.
pub fn launch_minecraft_process_with_options(
    data_dir: &Path,
    inst: &Installation,
    account: &AccountProfile,
    access_token: &str,
    cached_runtimes: &[JavaRuntime],
    total_ram_mb: u64,
    process_priority: &str,
) -> Result<Child> {
    let (child, _timings) = launch_minecraft_process_instrumented(
        data_dir,
        inst,
        account,
        access_token,
        cached_runtimes,
        total_ram_mb,
        process_priority,
    )?;
    Ok(child)
}

/// Instrumented launch entrypoint returning both the spawned `Child` and precise stage timings.
pub fn launch_minecraft_process_instrumented(
    data_dir: &Path,
    inst: &Installation,
    account: &AccountProfile,
    access_token: &str,
    cached_runtimes: &[JavaRuntime],
    total_ram_mb: u64,
    process_priority: &str,
) -> Result<(Child, LaunchTimings)> {
    let mut timings = LaunchTimings::default();
    let mc_root = data_dir.join("minecraft");
    let versions_dir = mc_root.join("versions");
    let libraries_dir = mc_root.join("libraries");

    // 1. Version resolution (uses mtime-validated in-memory cache)
    let t_ver = Instant::now();
    let (meta, version_cache_hit) =
        load_launch_metadata_cached(&versions_dir, &inst.version_id, &inst.base_version)?;
    timings.version_resolve_ms = t_ver.elapsed().as_secs_f64() * 1000.0;
    timings.version_cache_hit = version_cache_hit;

    let effective_base = meta.base_json_opt.as_ref().unwrap_or(&meta.ver_json);

    // 2. Library validation (checks every required library and client JAR exist)
    let t_lib = Instant::now();
    let mut cp_entries = Vec::with_capacity(meta.rel_lib_paths.len() + 1);
    for rel in &meta.rel_lib_paths {
        timings.libraries_checked += 1;
        let full = libraries_dir.join(rel);
        if full.is_file() {
            cp_entries.push(full.to_string_lossy().to_string());
        } else {
            timings.libraries_missing += 1;
        }
    }

    let client_jar = versions_dir
        .join(&meta.jar_id)
        .join(format!("{}.jar", meta.jar_id));
    if !client_jar.is_file() {
        return Err(anyhow!(
            "Minecraft client JAR missing at {}. Run Install / Repair on this profile.",
            client_jar.display()
        ));
    }
    cp_entries.push(client_jar.to_string_lossy().to_string());
    let cp_sep = hg_runtime_java::classpath_separator();
    let classpath = cp_entries.join(cp_sep);
    timings.library_validate_ms = t_lib.elapsed().as_secs_f64() * 1000.0;

    // 3. Native directory preparation
    let t_nat = Instant::now();
    let natives_dir = versions_dir.join(&inst.base_version).join("natives");
    for sub in ["", "java", "jna", "lwjgl", "netty"] {
        let dir = if sub.is_empty() {
            natives_dir.clone()
        } else {
            natives_dir.join(sub)
        };
        if !dir.is_dir() {
            let _ = fs::create_dir_all(&dir);
        }
    }
    if !Path::new(&inst.game_dir).is_dir() {
        let _ = fs::create_dir_all(&inst.game_dir);
    }
    timings.native_prep_ms = t_nat.elapsed().as_secs_f64() * 1000.0;

    // 4. Asset index validation
    let t_asset = Instant::now();
    let asset_index_path = mc_root
        .join("assets")
        .join("indexes")
        .join(format!("{}.json", meta.asset_index_id));
    timings.asset_index_id = meta.asset_index_id.clone();
    timings.asset_index_exists = asset_index_path.is_file();
    timings.asset_validate_ms = t_asset.elapsed().as_secs_f64() * 1000.0;

    // 5. Java runtime detection (prefer cached runtimes to avoid spawning javaw -version)
    let t_java = Instant::now();
    let req_major = meta.req_java_major;
    let mut java_cache_hit = true;
    let mut java_rt_opt = inst
        .java_path
        .as_deref()
        .filter(|p| !p.trim().is_empty() && Path::new(p).is_file())
        .and_then(|p| {
            cached_runtimes
                .iter()
                .find(|r| r.path.eq_ignore_ascii_case(p))
                .cloned()
                .or_else(|| {
                    java_cache_hit = false;
                    probe_java_executable(Path::new(p), false)
                })
        })
        .or_else(|| {
            cached_runtimes
                .iter()
                .filter(|r| Path::new(&r.path).is_file())
                .find(|r| r.major_version >= req_major)
                .cloned()
        });

    if java_rt_opt.is_none() {
        java_cache_hit = false;
        let runtimes = detect_java_runtimes(data_dir);
        java_rt_opt = runtimes
            .iter()
            .find(|r| r.major_version >= req_major)
            .cloned()
            .or_else(|| runtimes.into_iter().next());
    }

    let java_rt = java_rt_opt.ok_or_else(|| {
        anyhow!(
            "No valid Java {req_major}+ runtime found. Install Temurin Java in Settings -> Java."
        )
    })?;
    if !Path::new(&java_rt.path).is_file() {
        return Err(anyhow!("Java executable not found at {}", java_rt.path));
    }
    timings.java_detect_ms = t_java.elapsed().as_secs_f64() * 1000.0;
    timings.java_cache_hit = java_cache_hit;
    timings.java_version = java_rt.version.clone();

    // 6. JVM & game argument generation
    let t_args = Instant::now();
    let safe_mem = if total_ram_mb > 0 {
        clamp_safe_memory_mb(inst.memory_mb, total_ram_mb)
    } else {
        inst.memory_mb
    };

    let mut jvm_args = build_jvm_args(
        safe_mem,
        inst.gc_type,
        inst.jvm_preset,
        &inst.jvm_args,
        java_rt.major_version,
        false,
        false,
    );

    let lib_dir_str = libraries_dir.to_string_lossy().to_string();
    let natives_str = natives_dir.to_string_lossy().to_string();
    let subst_arg = |raw: &str| -> String {
        raw.replace("${library_directory}", &lib_dir_str)
            .replace("${classpath_separator}", cp_sep)
            .replace("${version_name}", &inst.version_id)
            .replace("${natives_directory}", &natives_str)
            .replace("${launcher_name}", "HG-Launcher")
            .replace("${launcher_version}", "1.1.0")
            .replace("${classpath}", &classpath)
    };

    // Include base Minecraft JVM args (critical for Java 21/25 native access, exports, StackShadowPages, LWJGL/Netty extract paths)
    collect_json_jvm_args(effective_base, &subst_arg, &mut jvm_args);
    // Include loader-specific JVM arguments (Fabric / Quilt / Forge / NeoForge)
    if meta.base_json_opt.is_some() {
        collect_json_jvm_args(&meta.ver_json, &subst_arg, &mut jvm_args);
    }

    if !jvm_args
        .iter()
        .any(|a| a.starts_with("-Djava.library.path="))
    {
        jvm_args.push(format!("-Djava.library.path={natives_str}"));
    }
    if !jvm_args
        .iter()
        .any(|a| a.starts_with("-Dminecraft.launcher.brand="))
    {
        jvm_args.push("-Dminecraft.launcher.brand=HG-Launcher".to_string());
    }
    if !jvm_args
        .iter()
        .any(|a| a.starts_with("-Dminecraft.launcher.version="))
    {
        jvm_args.push("-Dminecraft.launcher.version=1.1.0".to_string());
    }

    if !jvm_args.iter().any(|a| a == "-cp" || a == "-classpath") {
        jvm_args.push("-cp".to_string());
        jvm_args.push(classpath.clone());
    }

    let mut game_args = vec![
        "--username".to_string(),
        account.username.clone(),
        "--version".to_string(),
        inst.version_id.clone(),
        "--gameDir".to_string(),
        inst.game_dir.clone(),
        "--assetsDir".to_string(),
        mc_root.join("assets").to_string_lossy().to_string(),
        "--assetIndex".to_string(),
        meta.asset_index_id.clone(),
        "--uuid".to_string(),
        account.uuid.clone(),
        "--accessToken".to_string(),
        if access_token.is_empty() {
            "offline-token".to_string()
        } else {
            access_token.to_string()
        },
        "--userType".to_string(),
        if account.account_type == crate::database::models::AccountType::Microsoft {
            "msa".to_string()
        } else {
            "legacy".to_string()
        },
        "--versionType".to_string(),
        "release".to_string(),
        "--width".to_string(),
        inst.resolution_width.to_string(),
        "--height".to_string(),
        inst.resolution_height.to_string(),
    ];

    if meta.base_json_opt.is_some() {
        if let Some(extra_game) = meta.ver_json["arguments"]["game"].as_array() {
            let mut skip_next = false;
            for item in extra_game {
                if let Some(s) = item.as_str() {
                    if skip_next {
                        skip_next = false;
                        continue;
                    }
                    if s.starts_with("--") && game_args.iter().any(|g| g == s) {
                        skip_next = true;
                        continue;
                    }
                    game_args.push(subst_arg(s));
                }
            }
        }
    }
    timings.jvm_args_ms = t_args.elapsed().as_secs_f64() * 1000.0;
    timings.jvm_args_count = jvm_args.len();
    timings.game_args_count = game_args.len();

    // 7. Spawn Java process
    let t_spawn = Instant::now();
    let mut cmd = Command::new(&java_rt.path);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let prio_flag = match process_priority {
            "High" => 0x0000_0080,        // HIGH_PRIORITY_CLASS
            "AboveNormal" => 0x0000_8000, // ABOVE_NORMAL_PRIORITY_CLASS
            _ => 0,
        };
        if prio_flag != 0 {
            cmd.creation_flags(prio_flag);
        }
    }
    cmd.current_dir(&inst.game_dir)
        .args(&jvm_args)
        .arg(&meta.main_class)
        .args(&game_args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let child = cmd.spawn()?;
    timings.spawn_ms = t_spawn.elapsed().as_secs_f64() * 1000.0;
    Ok((child, timings))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn collect_json_jvm_args_preserves_repeated_pair_flags_and_dedups_exact_pairs() {
        let doc = json!({
            "arguments": {
                "jvm": [
                    "--add-opens", "java.base/java.util.jar=cpw.mods.securejarhandler",
                    "--add-opens", "java.base/java.lang.invoke=cpw.mods.securejarhandler",
                    "--add-opens", "java.base/java.lang.invoke=cpw.mods.securejarhandler",
                    "--add-exports", "java.base/sun.security.util=cpw.mods.securejarhandler",
                    "--add-exports", "jdk.naming.dns/com.sun.jndi.dns=java.naming",
                    "-cp", "ignored.jar",
                    "-Dfoo=bar",
                    "-Dfoo=bar"
                ]
            }
        });
        let mut out = Vec::new();
        collect_json_jvm_args(&doc, &|s| s.to_string(), &mut out);
        assert_eq!(
            out,
            vec![
                "--add-opens",
                "java.base/java.util.jar=cpw.mods.securejarhandler",
                "--add-opens",
                "java.base/java.lang.invoke=cpw.mods.securejarhandler",
                "--add-exports",
                "java.base/sun.security.util=cpw.mods.securejarhandler",
                "--add-exports",
                "jdk.naming.dns/com.sun.jndi.dns=java.naming",
                "-Dfoo=bar",
            ]
        );
    }
}
