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
pub use installer::{
    create_backup_snapshot, export_mrpack, import_mrpack, install_modrinth_project,
    scan_mod_jar_security, toggle_mod_file, uninstall_mod_file,
};
pub use modrinth::{
    fetch_project_details, fetch_project_versions, search_modrinth, search_modrinth_with_category,
    ModrinthHit, ModrinthProjectDetails, ModrinthSearchResponse, ModrinthVersion,
};
pub use profiles::{
    apply_mod_profile_entries, capture_mod_profile_entries, restore_backup_archive, ModProfile,
    ModProfileEntry,
};
