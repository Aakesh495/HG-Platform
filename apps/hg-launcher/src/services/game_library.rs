//! Opt-in, read-only Windows game library discovery, validation, and clean-environment launching.
//!
//! Security guarantees:
//! - Scanning is strictly opt-in and bounded (`MAX_VDF_BYTES`, `MAX_SCAN_DEPTH`, `MAX_SCAN_RESULTS`).
//! - Never writes to external game directories or Windows registry.
//! - External game launches strip launcher-internal secrets (such as `HG_NATIVE_SESSION_TOKEN`).

use anyhow::{anyhow, Result};
use hg_logging::unix_millis_now;
use hg_platform_core::{GameEntryDto, GameEntryStatus, GameSource};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use uuid::Uuid;
use walkdir::WalkDir;

/// Maximum VDF/ACF text file size accepted during read-only Steam library parsing.
pub const MAX_VDF_BYTES: usize = 512 * 1024;
/// Maximum directory depth for opt-in local folder scanning.
pub const MAX_SCAN_DEPTH: usize = 3;
/// Maximum executables returned from a single folder scan.
pub const MAX_SCAN_RESULTS: usize = 200;

/// Sensitive environment variable names removed before launching third-party games.
pub const STRIPPED_LAUNCH_ENV_VARS: &[&str] = &[
    "HG_NATIVE_SESSION_TOKEN",
    "HG_MS_CLIENT_ID",
    "HG_CURSEFORGE_API_KEY",
];

/// Maximum total length of user-supplied external launch arguments.
pub const MAX_LAUNCH_ARGS_BYTES: usize = 2048;
/// Maximum number of whitespace-separated external launch arguments.
pub const MAX_LAUNCH_ARGS_COUNT: usize = 64;

/// Validates user-supplied external game launch arguments before spawning a process.
pub fn validate_launch_args(args: &str) -> Result<Vec<String>> {
    if args.len() > MAX_LAUNCH_ARGS_BYTES {
        return Err(anyhow!(
            "Launch arguments exceed {MAX_LAUNCH_ARGS_BYTES} bytes"
        ));
    }
    if args.chars().any(|c| c.is_control()) {
        return Err(anyhow!(
            "Launch arguments must not contain control characters or newlines"
        ));
    }
    let tokens: Vec<String> = args.split_whitespace().map(str::to_owned).collect();
    if tokens.len() > MAX_LAUNCH_ARGS_COUNT {
        return Err(anyhow!(
            "Launch arguments exceed {MAX_LAUNCH_ARGS_COUNT} token limit"
        ));
    }
    Ok(tokens)
}

/// Validates a user-supplied executable path and computes its availability status.
pub fn validate_game_exe(exe_path: &str) -> Result<GameEntryStatus> {
    if exe_path.trim().is_empty() || exe_path.contains('\0') {
        return Err(anyhow!(
            "Executable path must be non-empty without null bytes"
        ));
    }
    let p = Path::new(exe_path);
    if !p.is_absolute() {
        return Err(anyhow!("Executable path must be absolute: {exe_path}"));
    }
    Ok(if p.is_file() {
        GameEntryStatus::Ready
    } else {
        GameEntryStatus::Missing
    })
}

/// Builds a [`GameEntryDto`] from a custom executable path chosen by the user.
pub fn build_custom_game_entry(
    exe_path: &Path,
    title_override: Option<&str>,
) -> Result<GameEntryDto> {
    let exe_str = exe_path
        .to_str()
        .ok_or_else(|| anyhow!("Executable path is not valid UTF-8"))?;
    let status = validate_game_exe(exe_str)?;
    let install_dir = exe_path
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let title = title_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| {
            exe_path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Custom Game".to_owned())
        });
    let now = unix_millis_now();
    Ok(GameEntryDto {
        id: Uuid::new_v4().to_string(),
        title,
        source: GameSource::Custom,
        install_dir,
        exe_path: exe_str.to_owned(),
        launch_args: String::new(),
        working_dir: None,
        icon_path: None,
        last_played_at: None,
        playtime_secs: 0,
        status,
        created_at: now,
        updated_at: now,
    })
}

/// Extracts quoted key-value pairs from simple Valve VDF/ACF text files safely and boundedly.
pub fn parse_vdf_kv_pairs(input: &str) -> Result<Vec<(String, String)>> {
    if input.len() > MAX_VDF_BYTES {
        return Err(anyhow!(
            "VDF/ACF input exceeds {MAX_VDF_BYTES} byte limit ({} bytes)",
            input.len()
        ));
    }
    let mut pairs = Vec::new();
    for raw_line in input.lines().take(10_000) {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with("//") || line == "{" || line == "}" {
            continue;
        }
        let mut quoted = Vec::with_capacity(2);
        let mut chars = line.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == '"' {
                let mut val = String::new();
                while let Some(inner) = chars.next() {
                    if inner == '\\' {
                        if let Some(esc) = chars.next() {
                            val.push(esc);
                        }
                    } else if inner == '"' {
                        break;
                    } else {
                        val.push(inner);
                    }
                }
                quoted.push(val);
                if quoted.len() == 2 {
                    break;
                }
            }
        }
        if quoted.len() == 2 {
            pairs.push((quoted[0].clone(), quoted[1].clone()));
        }
    }
    Ok(pairs)
}

/// Parses Steam library folder paths from a `libraryfolders.vdf` string.
pub fn parse_steam_library_paths(vdf_content: &str) -> Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for (k, v) in parse_vdf_kv_pairs(vdf_content)? {
        if k.eq_ignore_ascii_case("path") && !v.trim().is_empty() {
            paths.push(PathBuf::from(v));
        }
    }
    Ok(paths)
}

/// Parses a single Steam `appmanifest_*.acf` string into `(name, installdir)` if present.
pub fn parse_steam_appmanifest(acf_content: &str) -> Result<Option<(String, String)>> {
    let mut name = None;
    let mut installdir = None;
    for (k, v) in parse_vdf_kv_pairs(acf_content)? {
        if k.eq_ignore_ascii_case("name") {
            name = Some(v);
        } else if k.eq_ignore_ascii_case("installdir") {
            installdir = Some(v);
        }
    }
    Ok(match (name, installdir) {
        (Some(n), Some(d)) if !n.trim().is_empty() && !d.trim().is_empty() => Some((n, d)),
        _ => None,
    })
}

fn is_ignored_helper_exe(name_lower: &str) -> bool {
    const IGNORED: &[&str] = &[
        "unins",
        "uninstall",
        "setup",
        "crashhandler",
        "crashreporter",
        "unitycrashhandler",
        "vc_redist",
        "dxsetup",
        "dotnet",
        "prereq",
    ];
    IGNORED.iter().any(|tok| name_lower.contains(tok))
}

/// Opt-in, read-only, bounded directory scan discovering candidate Windows game executables.
pub fn scan_folder_for_games(root: &Path) -> Result<Vec<GameEntryDto>> {
    if !root.is_dir() {
        return Err(anyhow!(
            "Selected scan directory does not exist: {}",
            root.display()
        ));
    }
    let now = unix_millis_now();
    let mut found = Vec::new();
    for entry in WalkDir::new(root)
        .max_depth(MAX_SCAN_DEPTH)
        .follow_links(false)
        .into_iter()
        .filter_map(Result::ok)
    {
        if found.len() >= MAX_SCAN_RESULTS {
            break;
        }
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            continue;
        };
        if !ext.eq_ignore_ascii_case("exe") {
            continue;
        }
        let fname = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if is_ignored_helper_exe(&fname) {
            continue;
        }
        let Some(exe_str) = path.to_str() else {
            continue;
        };
        let title = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Game".to_owned());
        let install_dir = path
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        found.push(GameEntryDto {
            id: Uuid::new_v4().to_string(),
            title,
            source: GameSource::LocalFolder,
            install_dir,
            exe_path: exe_str.to_owned(),
            launch_args: String::new(),
            working_dir: None,
            icon_path: None,
            last_played_at: None,
            playtime_secs: 0,
            status: GameEntryStatus::Ready,
            created_at: now,
            updated_at: now,
        });
    }
    Ok(found)
}

/// Refreshes disk availability for a batch of stored game entries without mutating files.
pub fn refresh_game_statuses(games: &mut [GameEntryDto]) {
    for g in games {
        g.status = if Path::new(&g.exe_path).is_file() {
            GameEntryStatus::Ready
        } else {
            GameEntryStatus::Missing
        };
    }
}

/// Launches a registered external game executable with sensitive launcher env vars stripped.
pub fn launch_external_game(game: &GameEntryDto) -> Result<u32> {
    if validate_game_exe(&game.exe_path)? != GameEntryStatus::Ready {
        return Err(anyhow!(
            "Game executable not found: '{}'. Relink or remove it.",
            game.exe_path
        ));
    }
    let mut cmd = Command::new(&game.exe_path);
    let cwd = game
        .working_dir
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .or_else(|| Path::new(&game.exe_path).parent().map(Path::to_path_buf));
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    for tok in validate_launch_args(&game.launch_args)? {
        cmd.arg(tok);
    }
    for var in STRIPPED_LAUNCH_ENV_VARS {
        cmd.env_remove(var);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let child = cmd
        .spawn()
        .map_err(|e| anyhow!("Failed to launch '{}': {e}", game.title))?;
    Ok(child.id())
}

/// Scans a Steam `steamapps` directory read-only for `appmanifest_*.acf` entries.
pub fn scan_steamapps_manifests(steamapps_dir: &Path) -> Result<Vec<(String, PathBuf)>> {
    if !steamapps_dir.is_dir() {
        return Ok(Vec::new());
    }
    let common_dir = steamapps_dir.join("common");
    let mut results = Vec::new();
    for entry in fs::read_dir(steamapps_dir)?
        .filter_map(Result::ok)
        .take(MAX_SCAN_RESULTS)
    {
        let fname = entry.file_name().to_string_lossy().into_owned();
        if !(fname.starts_with("appmanifest_") && fname.ends_with(".acf")) {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.len() as usize > MAX_VDF_BYTES {
            continue;
        }
        let Ok(text) = fs::read_to_string(entry.path()) else {
            continue;
        };
        if let Ok(Some((name, installdir))) = parse_steam_appmanifest(&text) {
            let game_dir = common_dir.join(installdir);
            if game_dir.is_dir() {
                results.push((name, game_dir));
            }
        }
    }
    Ok(results)
}

fn find_steam_root() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let hkcu = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
        if let Ok(key) = hkcu.open_subkey("Software\\Valve\\Steam") {
            if let Ok(path_s) = key.get_value::<String, _>("SteamPath") {
                let p = PathBuf::from(path_s);
                if p.is_dir() {
                    return Some(p);
                }
            }
        }
    }
    for candidate in [r"C:\Program Files (x86)\Steam", r"C:\Program Files\Steam"] {
        let p = PathBuf::from(candidate);
        if p.is_dir() {
            return Some(p);
        }
    }
    None
}

fn find_primary_game_exe(game_dir: &Path) -> Option<PathBuf> {
    let mut best: Option<(u64, PathBuf)> = None;
    for entry in WalkDir::new(game_dir)
        .max_depth(3)
        .follow_links(false)
        .into_iter()
        .filter_map(Result::ok)
    {
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            continue;
        };
        if !ext.eq_ignore_ascii_case("exe") {
            continue;
        }
        let fname = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if is_ignored_helper_exe(&fname) {
            continue;
        }
        let sz = entry.metadata().map(|m| m.len()).unwrap_or(0);
        if best.as_ref().is_none_or(|(best_sz, _)| sz > *best_sz) {
            best = Some((sz, path.to_path_buf()));
        }
    }
    best.map(|(_, p)| p)
}

/// Discovers installed Steam games read-only using `libraryfolders.vdf` and `appmanifest_*.acf`.
/// Deduplicates library roots and executables and skips helper/installer binaries.
pub fn discover_steam_games(steam_root: Option<&Path>) -> Result<Vec<GameEntryDto>> {
    let root = match steam_root {
        Some(p) => {
            if !p.is_dir() {
                return Err(anyhow!(
                    "Steam root folder does not exist: {}",
                    p.display()
                ));
            }
            p.to_path_buf()
        }
        None => find_steam_root().ok_or_else(|| {
            anyhow!(
                "No Steam installation found in default locations. Use 'Scan Steam Folder...' to select one manually."
            )
        })?,
    };

    let mut lib_roots: Vec<PathBuf> = vec![root.clone()];
    let vdf_path = root.join("steamapps").join("libraryfolders.vdf");
    if vdf_path.is_file() {
        let meta = fs::metadata(&vdf_path)?;
        if meta.len() as usize <= MAX_VDF_BYTES {
            let content = fs::read_to_string(&vdf_path)?;
            for lib in parse_steam_library_paths(&content)? {
                if !lib_roots.iter().any(|existing| {
                    existing
                        .to_string_lossy()
                        .eq_ignore_ascii_case(&lib.to_string_lossy())
                }) {
                    lib_roots.push(lib);
                }
            }
        }
    }

    let now = unix_millis_now();
    let mut seen_exes: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut discovered = Vec::new();
    for lib in lib_roots {
        let steamapps = lib.join("steamapps");
        if !steamapps.is_dir() {
            continue;
        }
        for (title, install_dir) in scan_steamapps_manifests(&steamapps)? {
            if discovered.len() >= MAX_SCAN_RESULTS {
                break;
            }
            let Some(exe_path) = find_primary_game_exe(&install_dir) else {
                continue;
            };
            let Some(exe_str) = exe_path.to_str() else {
                continue;
            };
            let key = exe_str.to_ascii_lowercase();
            if !seen_exes.insert(key) {
                continue;
            }
            discovered.push(GameEntryDto {
                id: Uuid::new_v4().to_string(),
                title,
                source: GameSource::Steam,
                install_dir: install_dir.to_string_lossy().into_owned(),
                exe_path: exe_str.to_owned(),
                launch_args: String::new(),
                working_dir: Some(install_dir.to_string_lossy().into_owned()),
                icon_path: None,
                last_played_at: None,
                playtime_secs: 0,
                status: GameEntryStatus::Ready,
                created_at: now,
                updated_at: now,
            });
        }
    }
    Ok(discovered)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::LauncherDatabase;

    #[test]
    fn parses_steam_vdf_and_acf_and_rejects_oversized() {
        let vdf = r#"
"libraryfolders"
{
    "0"
    {
        "path"  "C:\\SteamLibrary"
    }
    "1"
    {
        "path"  "D:\\Games\\Steam"
    }
}
"#;
        let libs = parse_steam_library_paths(vdf).unwrap();
        assert_eq!(libs.len(), 2);
        assert_eq!(libs[0], PathBuf::from(r"C:\SteamLibrary"));

        let acf = r#"
"AppState"
{
    "name"  "Sample Game"
    "installdir"  "SampleGame"
}
"#;
        assert_eq!(
            parse_steam_appmanifest(acf).unwrap(),
            Some(("Sample Game".to_owned(), "SampleGame".to_owned()))
        );

        let huge = "a".repeat(MAX_VDF_BYTES + 1);
        assert!(parse_vdf_kv_pairs(&huge).is_err());
    }

    #[test]
    fn folder_scan_skips_helpers_and_detects_missing_exe() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("MyGame.exe"), b"MZ").unwrap();
        fs::write(dir.path().join("unins000.exe"), b"MZ").unwrap();
        fs::write(dir.path().join("UnityCrashHandler64.exe"), b"MZ").unwrap();
        fs::write(dir.path().join("readme.txt"), b"hi").unwrap();

        let mut found = scan_folder_for_games(dir.path()).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].title, "MyGame");
        assert_eq!(found[0].status, GameEntryStatus::Ready);

        fs::remove_file(dir.path().join("MyGame.exe")).unwrap();
        refresh_game_statuses(&mut found);
        assert_eq!(found[0].status, GameEntryStatus::Missing);
    }

    #[test]
    fn sqlite_v4_games_crud_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let db = LauncherDatabase::open(dir.path()).unwrap();
        let exe = dir.path().join("TestApp.exe");
        fs::write(&exe, b"MZ").unwrap();

        let entry = build_custom_game_entry(&exe, Some("Test App")).unwrap();
        db.upsert_game(&entry).unwrap();

        let listed = db.list_games().unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].title, "Test App");
        assert_eq!(listed[0].status, GameEntryStatus::Ready);

        db.update_game_status(&entry.id, GameEntryStatus::Missing)
            .unwrap();
        assert_eq!(db.list_games().unwrap()[0].status, GameEntryStatus::Missing);

        db.record_game_launch(&entry.id).unwrap();
        assert!(db.list_games().unwrap()[0].last_played_at.is_some());

        db.delete_game(&entry.id).unwrap();
        assert!(db.list_games().unwrap().is_empty());
    }

    #[test]
    fn launch_arg_validation_and_v6_profiles_and_perf_sessions() {
        assert_eq!(validate_launch_args("").unwrap().len(), 0);
        assert_eq!(
            validate_launch_args("-windowed -novid").unwrap(),
            vec!["-windowed", "-novid"]
        );
        assert!(validate_launch_args("bad\0arg").is_err());
        assert!(validate_launch_args("bad\narg").is_err());
        assert!(validate_launch_args(&"a".repeat(MAX_LAUNCH_ARGS_BYTES + 1)).is_err());
        let too_many = (0..65)
            .map(|i| format!("-a{i}"))
            .collect::<Vec<_>>()
            .join(" ");
        assert!(validate_launch_args(&too_many).is_err());

        let dir = tempfile::tempdir().unwrap();
        let db = LauncherDatabase::open(dir.path()).unwrap();
        let exe = dir.path().join("Game.exe");
        fs::write(&exe, b"MZ").unwrap();
        let game = build_custom_game_entry(&exe, Some("Game")).unwrap();
        db.upsert_game(&game).unwrap();

        let prof = hg_platform_core::GameProfileDto {
            id: "gp-1".to_owned(),
            game_id: game.id.clone(),
            name: "Windowed Debug".to_owned(),
            launch_args: "-windowed".to_owned(),
            working_dir: None,
            notes: Some("test profile".to_owned()),
            created_at: 1,
            updated_at: 1,
        };
        db.upsert_game_profile(&prof).unwrap();
        assert_eq!(db.list_game_profiles(&game.id).unwrap().len(), 1);
        db.apply_game_profile(&game.id, "-windowed -novid", Some("C:/games"))
            .unwrap();
        let updated = &db.list_games().unwrap()[0];
        assert_eq!(updated.launch_args, "-windowed -novid");
        assert_eq!(updated.working_dir.as_deref(), Some("C:/games"));

        let moved_exe = dir.path().join("GameMoved.exe");
        fs::write(&moved_exe, b"MZ").unwrap();
        db.relink_game_exe(
            &game.id,
            moved_exe.to_str().unwrap(),
            dir.path().to_str().unwrap(),
        )
        .unwrap();
        assert_eq!(
            db.list_games().unwrap()[0].exe_path,
            moved_exe.to_str().unwrap()
        );

        // Relinking onto another game's exe returns a friendly conflict error.
        let other_exe = dir.path().join("OtherGame.exe");
        fs::write(&other_exe, b"MZ").unwrap();
        let other = build_custom_game_entry(&other_exe, Some("Other Game")).unwrap();
        db.upsert_game(&other).unwrap();
        let err = db
            .relink_game_exe(
                &game.id,
                other_exe.to_str().unwrap(),
                dir.path().to_str().unwrap(),
            )
            .unwrap_err();
        assert!(err.to_string().contains("Other Game"));

        let session = hg_platform_core::PerfSessionDto {
            id: "ps-1".to_owned(),
            target_kind: "system".to_owned(),
            target_id: "sys".to_owned(),
            target_name: "Host".to_owned(),
            started_at: 100,
            ended_at: 200,
            sample_count: 10,
            avg_cpu_percent: 24.5,
            peak_cpu_percent: 58.0,
            avg_ram_used_mb: 6144,
            peak_ram_used_mb: 7200,
            notes: None,
        };
        db.insert_perf_session(&session).unwrap();
        assert_eq!(db.list_perf_sessions(10).unwrap().len(), 1);
        db.update_perf_session_notes("ps-1", Some("updated note"))
            .unwrap();
        assert_eq!(
            db.list_perf_sessions(10).unwrap()[0].notes.as_deref(),
            Some("updated note")
        );
        db.delete_perf_session("ps-1").unwrap();
        assert!(db.list_perf_sessions(10).unwrap().is_empty());

        // Clone / rename / edit game profile persistence via list_all_game_profiles.
        let mut cloned = prof.clone();
        cloned.id = "gp-2".to_owned();
        cloned.name = "Windowed Copy".to_owned();
        cloned.launch_args = "-windowed -high".to_owned();
        db.upsert_game_profile(&cloned).unwrap();
        let all = db.list_all_game_profiles().unwrap();
        assert_eq!(all.get(&game.id).unwrap().len(), 2);

        db.delete_game_profile("gp-1").unwrap();
        db.delete_game_profile("gp-2").unwrap();
        assert!(db.list_game_profiles(&game.id).unwrap().is_empty());
    }

    #[test]
    fn discovers_steam_games_deduplicates_and_rejects_missing_root() {
        let dir = tempfile::tempdir().unwrap();
        assert!(discover_steam_games(Some(&dir.path().join("nope"))).is_err());

        let steamapps = dir.path().join("steamapps");
        let game_dir = steamapps.join("common").join("CoolGame");
        fs::create_dir_all(&game_dir).unwrap();
        fs::write(game_dir.join("CoolGame.exe"), vec![0u8; 4096]).unwrap();
        fs::write(game_dir.join("unins000.exe"), vec![0u8; 8192]).unwrap();
        fs::write(
            steamapps.join("appmanifest_1234.acf"),
            "\"AppState\"\n{\n  \"name\" \"Cool Game\"\n  \"installdir\" \"CoolGame\"\n}\n",
        )
        .unwrap();
        // Duplicate reference to the same root in libraryfolders.vdf should not duplicate results.
        let escaped = dir.path().to_string_lossy().replace('\\', "\\\\");
        fs::write(
            steamapps.join("libraryfolders.vdf"),
            format!("\"libraryfolders\" {{ \"0\" {{ \"path\" \"{escaped}\" }} }}"),
        )
        .unwrap();

        let found = discover_steam_games(Some(dir.path())).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].title, "Cool Game");
        assert_eq!(found[0].source, GameSource::Steam);
        assert!(found[0].exe_path.ends_with("CoolGame.exe"));
    }
}
