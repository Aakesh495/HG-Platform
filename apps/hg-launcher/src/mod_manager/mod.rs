pub mod compatibility;
pub mod curseforge;
pub mod dependencies;
pub mod installer;
pub mod modrinth;
pub mod profiles;

pub use compatibility::{
    list_installed_content, scan_compatibility, scan_compatibility_from_mods, CompatibilityReport,
    InstalledModItem,
};
pub use curseforge::{search_curseforge, CurseForgeHit};
pub use dependencies::{
    resolve_required_dependencies, scan_local_mod_dependencies,
    scan_local_mod_dependencies_for_profile, validate_local_dependency_graph, DependencyReport,
    LocalDependencyReq, LocalDependencyScanResult, LocalModNode,
};
pub use installer::{
    create_backup_snapshot, export_mrpack, import_mrpack, install_modrinth_project,
    scan_mod_jar_security, toggle_mod_file, uninstall_mod_file,
};
pub use modrinth::{
    check_mod_updates_by_hashes, check_mod_updates_with_base, fetch_project_details,
    fetch_project_versions, search_modrinth, search_modrinth_with_category, ModUpdateCandidate,
    ModUpdateCheckResult, ModrinthHit, ModrinthProjectDetails, ModrinthSearchResponse,
    ModrinthVersion,
};
pub use profiles::{
    apply_mod_profile_entries, apply_mod_profile_with_backup, capture_mod_profile_entries,
    import_local_mod_jar, restore_backup_archive, ModProfile, ModProfileEntry,
};
