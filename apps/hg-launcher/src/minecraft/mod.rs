pub mod assets;
pub mod java;
pub mod launcher;
pub mod libraries;
pub mod native_compat;
pub mod native_manager;
pub mod versions;
pub mod world_profiles;

pub use java::{
    detect_java_runtimes, install_adoptium_temurin, required_java_major_for_mc, JavaRuntime,
};
pub use launcher::{
    install_installation, launch_minecraft_process, launch_minecraft_process_instrumented,
    launch_minecraft_process_with_options, LaunchTimings,
};
pub use native_compat::{
    parse_mojang_version_json, NativeCompatStatus, NativeVersionCompat, ParsedArtifact,
    ParsedVersionJson, VersionCompatibilityRegistry,
};
pub use native_manager::{
    build_native_launch_args, ensure_account_owns_minecraft, list_install_states,
    load_installed_metadata, prepare_version_resources, remove_version, reverify_version,
    sha1_file_hex, validate_archive_rel_path, validate_safe_segment, InstallStateRecord,
    NativeInstallState, NativeStoragePaths, PreparedResourceManifest, VerificationReport,
};
pub use versions::{
    fetch_fabric_loader_versions, fetch_forge_versions, fetch_mojang_manifest,
    fetch_neoforge_versions, fetch_quilt_loader_versions, MojangVersionEntry,
};
pub use world_profiles::{
    backup_world_zip, list_worlds, ping_minecraft_server, restore_world_zip,
    verify_instance_integrity, InstanceIntegrityReport, ServerStatusResult, WorldInfo,
};
