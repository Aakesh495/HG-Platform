use crate::mod_manager::modrinth::{fetch_project_versions, ModrinthVersion};
use anyhow::Result;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;
use zip::ZipArchive;

/// Full offline scan result from reading mod JAR metadata in a `mods/` directory.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalDependencyScanResult {
    pub nodes: Vec<LocalModNode>,
    pub report: DependencyReport,
    /// Filenames whose metadata format is missing, invalid, or unsupported.
    pub unsupported_jars: Vec<String>,
}

const MAX_METADATA_JSON_BYTES: u64 = 512 * 1024;
const MAX_MOD_JARS_TO_SCAN: usize = 512;

fn parse_fabric_or_quilt_dep_req(val: &Value) -> Option<String> {
    match val {
        Value::String(s) => {
            let trimmed = s.trim();
            (!trimmed.is_empty() && trimmed != "*").then(|| trimmed.to_owned())
        }
        Value::Array(arr) => arr
            .iter()
            .filter_map(|v| v.as_str())
            .map(str::trim)
            .find(|s| !s.is_empty() && *s != "*")
            .map(str::to_owned),
        _ => None,
    }
}

fn read_zip_entry_capped(archive: &mut ZipArchive<File>, entry_name: &str) -> Option<String> {
    let mut entry = archive.by_name(entry_name).ok()?;
    if entry.size() > MAX_METADATA_JSON_BYTES {
        return None;
    }
    let mut text = String::new();
    entry
        .by_ref()
        .take(MAX_METADATA_JSON_BYTES + 1)
        .read_to_string(&mut text)
        .ok()?;
    (text.len() as u64 <= MAX_METADATA_JSON_BYTES).then_some(text)
}

fn parse_fabric_json(file_name: &str, text: &str) -> Option<LocalModNode> {
    let v: Value = serde_json::from_str(text).ok()?;
    let mod_id = v.get("id")?.as_str()?.trim().to_owned();
    if mod_id.is_empty() {
        return None;
    }
    let version = v
        .get("version")
        .and_then(|x| x.as_str())
        .unwrap_or("0.0.0")
        .trim()
        .to_owned();
    let mut required_deps = Vec::new();
    if let Some(deps) = v.get("depends").and_then(|d| d.as_object()) {
        for (dep_id, req) in deps {
            if matches!(
                dep_id.as_str(),
                "minecraft" | "java" | "fabricloader" | "quilt_loader"
            ) {
                continue;
            }
            required_deps.push(LocalDependencyReq {
                mod_id: dep_id.clone(),
                version_req: parse_fabric_or_quilt_dep_req(req),
            });
        }
    }
    Some(LocalModNode {
        mod_id,
        version,
        file_name: file_name.to_owned(),
        required_deps,
    })
}

fn parse_quilt_json(file_name: &str, text: &str) -> Option<LocalModNode> {
    let v: Value = serde_json::from_str(text).ok()?;
    let loader = v.get("quilt_loader")?;
    let mod_id = loader.get("id")?.as_str()?.trim().to_owned();
    if mod_id.is_empty() {
        return None;
    }
    let version = loader
        .get("version")
        .and_then(|x| x.as_str())
        .unwrap_or("0.0.0")
        .trim()
        .to_owned();
    let mut required_deps = Vec::new();
    if let Some(deps) = loader.get("depends").and_then(|d| d.as_array()) {
        for item in deps {
            if item
                .get("optional")
                .and_then(|o| o.as_bool())
                .unwrap_or(false)
            {
                continue;
            }
            let Some(dep_id) = item.get("id").and_then(|s| s.as_str()).map(str::trim) else {
                continue;
            };
            if matches!(
                dep_id,
                "minecraft" | "java" | "quilt_loader" | "fabricloader"
            ) {
                continue;
            }
            let version_req = item.get("versions").and_then(parse_fabric_or_quilt_dep_req);
            required_deps.push(LocalDependencyReq {
                mod_id: dep_id.to_owned(),
                version_req,
            });
        }
    }
    Some(LocalModNode {
        mod_id,
        version,
        file_name: file_name.to_owned(),
        required_deps,
    })
}

fn parse_toml_kv(line: &str) -> Option<(&str, String)> {
    let trimmed = line.split('#').next()?.trim();
    let (k, v_raw) = trimmed.split_once('=')?;
    let key = k.trim();
    let val = v_raw.trim().trim_matches('"').trim_matches('\'').to_owned();
    Some((key, val))
}

fn parse_forge_or_neoforge_toml(file_name: &str, text: &str) -> Option<LocalModNode> {
    let mut section = String::new();
    let mut mod_id = String::new();
    let mut version = "0.0.0".to_owned();
    let mut deps: Vec<(String, Option<String>, bool)> = Vec::new();
    let mut cur_dep: Option<(String, Option<String>, bool)> = None;

    let flush_dep = |cur: &mut Option<(String, Option<String>, bool)>,
                     out: &mut Vec<(String, Option<String>, bool)>| {
        if let Some(d) = cur.take() {
            if !d.0.is_empty() {
                out.push(d);
            }
        }
    };

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with("[[") && line.ends_with("]]") {
            flush_dep(&mut cur_dep, &mut deps);
            section = line[2..line.len() - 2].trim().to_owned();
            if section.starts_with("dependencies.") {
                cur_dep = Some((String::new(), None, false));
            }
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            flush_dep(&mut cur_dep, &mut deps);
            section = line[1..line.len() - 1].trim().to_owned();
            continue;
        }
        let Some((k, v)) = parse_toml_kv(line) else {
            continue;
        };
        if section == "mods" {
            if k == "modId" && mod_id.is_empty() {
                mod_id = v;
            } else if k == "version" && version == "0.0.0" {
                version = v;
            }
        } else if section.starts_with("dependencies.") {
            if let Some(d) = cur_dep.as_mut() {
                match k {
                    "modId" => d.0 = v,
                    "versionRange" if !v.is_empty() => d.1 = Some(v),
                    "mandatory" => d.2 = v.eq_ignore_ascii_case("true"),
                    "type" => d.2 = v.eq_ignore_ascii_case("required"),
                    _ => {}
                }
            }
        }
    }
    flush_dep(&mut cur_dep, &mut deps);

    if mod_id.is_empty() {
        return None;
    }
    let required_deps = deps
        .into_iter()
        .filter(|(id, _, required)| {
            *required && !matches!(id.as_str(), "minecraft" | "forge" | "neoforge" | "java")
        })
        .map(|(id, req, _)| LocalDependencyReq {
            mod_id: id,
            version_req: req,
        })
        .collect();

    Some(LocalModNode {
        mod_id,
        version,
        file_name: file_name.to_owned(),
        required_deps,
    })
}

/// Scans enabled `.jar` files in `mods_dir` for supported metadata (`fabric.mod.json`,
/// `quilt.mod.json`, `META-INF/mods.toml`, `META-INF/neoforge.mods.toml`), runs offline
/// dependency validation, and explicitly lists JARs with unsupported or unreadable metadata.
pub fn scan_local_mod_dependencies(mods_dir: &Path) -> LocalDependencyScanResult {
    scan_mod_jars_filtered(mods_dir, None)
}

/// Evaluates offline dependencies for the exact mod set that **would** be enabled if
/// `target_entries` were applied, without toggling or modifying any file on disk.
pub fn scan_local_mod_dependencies_for_profile(
    mods_dir: &Path,
    target_entries: &[crate::mod_manager::profiles::ModProfileEntry],
) -> LocalDependencyScanResult {
    let mut desired: BTreeMap<String, bool> = BTreeMap::new();
    for entry in target_entries {
        desired.insert(entry.file_name.to_ascii_lowercase(), entry.enabled);
    }
    scan_mod_jars_filtered(mods_dir, Some(&desired))
}

fn scan_mod_jars_filtered(
    mods_dir: &Path,
    target_enabled: Option<&BTreeMap<String, bool>>,
) -> LocalDependencyScanResult {
    let mut result = LocalDependencyScanResult::default();
    if !mods_dir.is_dir() {
        return result;
    }
    let Ok(rd) = fs::read_dir(mods_dir) else {
        return result;
    };
    let mut paths: Vec<(std::path::PathBuf, String)> = Vec::new();
    for entry in rd.filter_map(Result::ok) {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let Some(fname) = p.file_name().and_then(|n| n.to_str()).map(str::to_owned) else {
            continue;
        };
        let lower = fname.to_ascii_lowercase();
        match target_enabled {
            None => {
                if lower.ends_with(".jar") {
                    paths.push((p, fname));
                }
            }
            Some(map) => {
                let (base_name, currently_enabled) =
                    if let Some(b) = fname.strip_suffix(".disabled") {
                        if !b.to_ascii_lowercase().ends_with(".jar") {
                            continue;
                        }
                        (b.to_owned(), false)
                    } else if lower.ends_with(".jar") {
                        (fname, true)
                    } else {
                        continue;
                    };
                let will_be_enabled = map
                    .get(&base_name.to_ascii_lowercase())
                    .copied()
                    .unwrap_or(currently_enabled);
                if will_be_enabled {
                    paths.push((p, base_name));
                }
            }
        }
    }
    paths.sort_by(|a, b| a.1.cmp(&b.1));
    paths.truncate(MAX_MOD_JARS_TO_SCAN);

    for (path, file_name) in paths {
        let Ok(file) = File::open(&path) else {
            result
                .unsupported_jars
                .push(format!("{file_name} (unreadable file)"));
            continue;
        };
        let Ok(mut archive) = ZipArchive::new(file) else {
            result
                .unsupported_jars
                .push(format!("{file_name} (invalid JAR/ZIP archive)"));
            continue;
        };

        let parsed = read_zip_entry_capped(&mut archive, "fabric.mod.json")
            .and_then(|t| parse_fabric_json(&file_name, &t))
            .or_else(|| {
                read_zip_entry_capped(&mut archive, "quilt.mod.json")
                    .and_then(|t| parse_quilt_json(&file_name, &t))
            })
            .or_else(|| {
                read_zip_entry_capped(&mut archive, "META-INF/neoforge.mods.toml")
                    .and_then(|t| parse_forge_or_neoforge_toml(&file_name, &t))
            })
            .or_else(|| {
                read_zip_entry_capped(&mut archive, "META-INF/mods.toml")
                    .and_then(|t| parse_forge_or_neoforge_toml(&file_name, &t))
            });

        match parsed {
            Some(node) => result.nodes.push(node),
            None => result
                .unsupported_jars
                .push(format!("{file_name} (unsupported or missing metadata)")),
        }
    }

    result.report = validate_local_dependency_graph(&result.nodes);
    result
}

/// A single local mod node for offline dependency validation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalModNode {
    pub mod_id: String,
    pub version: String,
    pub file_name: String,
    pub required_deps: Vec<LocalDependencyReq>,
}

/// A required dependency constraint referencing another mod ID.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalDependencyReq {
    pub mod_id: String,
    /// Optional exact or minimum version (e.g. `"0.5.8"` or `">=0.5.0"`).
    pub version_req: Option<String>,
}

/// Result of offline deterministic dependency graph validation.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DependencyReport {
    pub duplicate_mod_ids: Vec<String>,
    pub missing_dependencies: Vec<String>,
    pub incompatible_versions: Vec<String>,
    pub dependency_cycles: Vec<String>,
}

impl DependencyReport {
    pub fn is_clean(&self) -> bool {
        self.duplicate_mod_ids.is_empty()
            && self.missing_dependencies.is_empty()
            && self.incompatible_versions.is_empty()
            && self.dependency_cycles.is_empty()
    }
}

fn parse_simple_ver(v: &str) -> Option<(u64, u64, u64)> {
    let parts: Vec<&str> = v.trim().trim_start_matches('v').split('.').collect();
    if parts.is_empty() || parts.len() > 3 {
        return None;
    }
    let major = parts[0].parse::<u64>().ok()?;
    let minor = parts
        .get(1)
        .map(|s| s.parse::<u64>().ok())
        .unwrap_or(Some(0))?;
    let patch = parts
        .get(2)
        .map(|s| s.parse::<u64>().ok())
        .unwrap_or(Some(0))?;
    Some((major, minor, patch))
}

fn satisfies_version_req(actual: &str, req: &str) -> bool {
    let trimmed = req.trim();
    if trimmed.is_empty() || trimmed == "*" {
        return true;
    }
    let Some(actual_v) = parse_simple_ver(actual) else {
        return actual == trimmed;
    };
    if let Some(min_s) = trimmed.strip_prefix(">=") {
        return parse_simple_ver(min_s).is_some_and(|min_v| actual_v >= min_v);
    }
    if let Some(max_s) = trimmed.strip_prefix("<=") {
        return parse_simple_ver(max_s).is_some_and(|max_v| actual_v <= max_v);
    }
    if let Some(exact_s) = trimmed.strip_prefix('=') {
        return parse_simple_ver(exact_s).is_some_and(|ex| actual_v == ex);
    }
    parse_simple_ver(trimmed)
        .map(|ex| actual_v == ex)
        .unwrap_or(actual == trimmed)
}

/// Validates a local mod dependency graph deterministically offline.
/// Detects duplicate mod IDs, missing required dependencies, incompatible versions, and cycles.
pub fn validate_local_dependency_graph(nodes: &[LocalModNode]) -> DependencyReport {
    let mut report = DependencyReport::default();
    let mut by_id: BTreeMap<&str, Vec<&LocalModNode>> = BTreeMap::new();
    let mut dup_set: BTreeSet<String> = BTreeSet::new();

    for node in nodes {
        let entry = by_id.entry(node.mod_id.as_str()).or_default();
        if !entry.is_empty() {
            dup_set.insert(node.mod_id.clone());
        }
        entry.push(node);
    }
    report.duplicate_mod_ids = dup_set.into_iter().collect();

    for node in nodes {
        for dep in &node.required_deps {
            match by_id.get(dep.mod_id.as_str()) {
                None => report.missing_dependencies.push(format!(
                    "{} ({}) requires missing mod '{}'",
                    node.mod_id, node.file_name, dep.mod_id
                )),
                Some(targets) => {
                    if let Some(req) = &dep.version_req {
                        if !targets
                            .iter()
                            .any(|t| satisfies_version_req(&t.version, req))
                        {
                            report.incompatible_versions.push(format!(
                                "{} requires {} {}, found {}",
                                node.mod_id, dep.mod_id, req, targets[0].version
                            ));
                        }
                    }
                }
            }
        }
    }

    // Deterministic DFS cycle detection across all duplicate nodes per mod ID.
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Color {
        Unvisited,
        Visiting,
        Done,
    }
    let mut adj: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for (&id, group) in &by_id {
        let edges = adj.entry(id).or_default();
        for node in group {
            for dep in &node.required_deps {
                let target = dep.mod_id.as_str();
                if by_id.contains_key(target) {
                    edges.insert(target);
                }
            }
        }
    }

    let mut colors: BTreeMap<&str, Color> = by_id.keys().map(|k| (*k, Color::Unvisited)).collect();
    let mut stack: Vec<&str> = Vec::new();
    let mut reported_cycles: BTreeSet<String> = BTreeSet::new();

    fn dfs<'a>(
        id: &'a str,
        adj: &BTreeMap<&'a str, BTreeSet<&'a str>>,
        colors: &mut BTreeMap<&'a str, Color>,
        stack: &mut Vec<&'a str>,
        out: &mut BTreeSet<String>,
    ) {
        colors.insert(id, Color::Visiting);
        stack.push(id);
        if let Some(targets) = adj.get(id) {
            for &target in targets {
                match colors.get(target).copied().unwrap_or(Color::Unvisited) {
                    Color::Unvisited => dfs(target, adj, colors, stack, out),
                    Color::Visiting => {
                        if let Some(pos) = stack.iter().position(|s| *s == target) {
                            let mut cycle: Vec<&str> = stack[pos..].to_vec();
                            cycle.push(target);
                            out.insert(cycle.join(" -> "));
                        }
                    }
                    Color::Done => {}
                }
            }
        }
        stack.pop();
        colors.insert(id, Color::Done);
    }

    let keys: Vec<&str> = by_id.keys().copied().collect();
    for k in keys {
        if colors.get(k).copied() == Some(Color::Unvisited) {
            dfs(k, &adj, &mut colors, &mut stack, &mut reported_cycles);
        }
    }
    report.dependency_cycles = reported_cycles.into_iter().collect();
    report
}

/// Recursively resolves required Modrinth dependencies for a target version.
pub async fn resolve_required_dependencies(
    client: &Client,
    root_version: &ModrinthVersion,
    mc_version: &str,
    loader: &str,
) -> Result<Vec<ModrinthVersion>> {
    let mut resolved = Vec::new();
    let mut visited = HashSet::<String>::new();
    visited.insert(root_version.project_id.clone());

    let mut queue: Vec<String> = root_version
        .dependencies
        .iter()
        .filter(|d| d.dependency_type == "required")
        .filter_map(|d| d.project_id.clone())
        .collect();

    while let Some(dep_proj_id) = queue.pop() {
        if !visited.insert(dep_proj_id.clone()) {
            continue;
        }
        let versions =
            fetch_project_versions(client, &dep_proj_id, Some(mc_version), Some(loader)).await?;
        if let Some(best) = versions.into_iter().next() {
            for sub in &best.dependencies {
                if sub.dependency_type == "required" {
                    if let Some(pid) = &sub.project_id {
                        if !visited.contains(pid) {
                            queue.push(pid.clone());
                        }
                    }
                }
            }
            resolved.push(best);
        }
    }
    Ok(resolved)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_clean_graph_and_detects_missing_and_incompatible_deps() {
        let nodes = vec![
            LocalModNode {
                mod_id: "fabric-api".to_owned(),
                version: "0.100.0".to_owned(),
                file_name: "fabric-api.jar".to_owned(),
                required_deps: vec![],
            },
            LocalModNode {
                mod_id: "cool-mod".to_owned(),
                version: "1.0.0".to_owned(),
                file_name: "cool-mod.jar".to_owned(),
                required_deps: vec![LocalDependencyReq {
                    mod_id: "fabric-api".to_owned(),
                    version_req: Some(">=0.95.0".to_owned()),
                }],
            },
        ];
        assert!(validate_local_dependency_graph(&nodes).is_clean());

        let broken = vec![
            LocalModNode {
                mod_id: "bad-mod".to_owned(),
                version: "1.0.0".to_owned(),
                file_name: "bad.jar".to_owned(),
                required_deps: vec![
                    LocalDependencyReq {
                        mod_id: "missing-lib".to_owned(),
                        version_req: None,
                    },
                    LocalDependencyReq {
                        mod_id: "fabric-api".to_owned(),
                        version_req: Some(">=0.110.0".to_owned()),
                    },
                ],
            },
            nodes[0].clone(),
        ];
        let report = validate_local_dependency_graph(&broken);
        assert_eq!(report.missing_dependencies.len(), 1);
        assert_eq!(report.incompatible_versions.len(), 1);
        assert!(!report.is_clean());
    }

    #[test]
    fn detects_duplicate_mod_ids_and_cycles() {
        let nodes = vec![
            LocalModNode {
                mod_id: "a".to_owned(),
                version: "1.0.0".to_owned(),
                file_name: "a1.jar".to_owned(),
                required_deps: vec![LocalDependencyReq {
                    mod_id: "b".to_owned(),
                    version_req: None,
                }],
            },
            LocalModNode {
                mod_id: "a".to_owned(),
                version: "1.1.0".to_owned(),
                file_name: "a2.jar".to_owned(),
                required_deps: vec![],
            },
            LocalModNode {
                mod_id: "b".to_owned(),
                version: "1.0.0".to_owned(),
                file_name: "b.jar".to_owned(),
                required_deps: vec![LocalDependencyReq {
                    mod_id: "a".to_owned(),
                    version_req: None,
                }],
            },
        ];
        let report = validate_local_dependency_graph(&nodes);
        assert_eq!(report.duplicate_mod_ids, vec!["a"]);
        assert_eq!(report.dependency_cycles.len(), 1);
    }

    #[test]
    fn scans_fabric_neoforge_and_flags_unsupported_jars() {
        use std::io::Write;
        use zip::write::SimpleFileOptions;

        let dir = tempfile::tempdir().unwrap();
        let write_jar = |name: &str, entry: &str, body: &[u8]| {
            let f = File::create(dir.path().join(name)).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            zw.start_file(entry, SimpleFileOptions::default()).unwrap();
            zw.write_all(body).unwrap();
            zw.finish().unwrap();
        };

        write_jar(
            "dep-mod.jar",
            "fabric.mod.json",
            br#"{"id":"lib-mod","version":"1.0.0","depends":{"missing-api":">=2.0.0"}}"#,
        );
        write_jar(
            "neo-mod.jar",
            "META-INF/neoforge.mods.toml",
            b"[[mods]]\nmodId=\"neo-test\"\nversion=\"1.2.0\"\n[[dependencies.neo-test]]\nmodId=\"lib-mod\"\ntype=\"required\"\nversionRange=\">=1.0.0\"\n",
        );
        write_jar("legacy.jar", "mcmod.info", br#"[{"modid":"old"}]"#);

        let scan = scan_local_mod_dependencies(dir.path());
        assert_eq!(scan.nodes.len(), 2);
        assert_eq!(scan.unsupported_jars.len(), 1);
        assert!(scan.unsupported_jars[0].contains("legacy.jar"));
        assert_eq!(scan.report.missing_dependencies.len(), 1);
        assert!(scan.report.missing_dependencies[0].contains("missing-api"));
    }
}
