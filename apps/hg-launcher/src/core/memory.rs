use crate::database::models::{GcType, JvmPresetId};

/// Computes a safe Java heap allocation (in MB) based on total and available system RAM.
pub fn calculate_recommended_heap_mb(
    total_ram_mb: u64,
    available_ram_mb: u64,
    is_modded: bool,
) -> u32 {
    let base = if is_modded {
        if total_ram_mb >= 16000 {
            6144
        } else if total_ram_mb >= 8000 {
            4096
        } else {
            2560
        }
    } else if total_ram_mb >= 16000 {
        4096
    } else if total_ram_mb >= 8000 {
        3072
    } else {
        2048
    };
    let safe_cap = (available_ram_mb.saturating_sub(1536)).max(1024) as u32;
    base.min(safe_cap).clamp(1024, 16384)
}

/// Returns a safe memory allocation capped strictly below system total RAM so JVM cannot
/// request more physical memory than exists on the machine.
pub fn clamp_safe_memory_mb(requested_mb: u32, total_ram_mb: u64) -> u32 {
    let hard_max = if total_ram_mb > 2048 {
        (total_ram_mb - 1024).clamp(1024, 65536) as u32
    } else {
        1536
    };
    requested_mb.clamp(512, hard_max)
}

/// Builds deduplicated JVM arguments for the given preset, GC type, and Java major version.
pub fn build_jvm_args(
    memory_mb: u32,
    gc_type: GcType,
    preset: Option<JvmPresetId>,
    custom_args: &str,
    java_major: u32,
    always_pre_touch: bool,
    large_pages: bool,
) -> Vec<String> {
    let custom_tokens: Vec<&str> = custom_args
        .split_whitespace()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .collect();

    let has_custom_xmx = custom_tokens.iter().any(|t| t.starts_with("-Xmx"));
    let has_custom_xms = custom_tokens.iter().any(|t| t.starts_with("-Xms"));
    let custom_gc_flag = custom_tokens.iter().find(|t| {
        t.starts_with("-XX:+UseG1GC")
            || t.starts_with("-XX:+UseZGC")
            || t.starts_with("-XX:+UseShenandoahGC")
            || t.starts_with("-XX:+UseParallelGC")
            || t.starts_with("-XX:+UseSerialGC")
    });

    let clamped_mem = memory_mb.clamp(512, 65536);
    let mut args = Vec::new();
    if !has_custom_xmx {
        args.push(format!("-Xmx{clamped_mem}M"));
    }
    if !has_custom_xms {
        // Start initial heap at 25% (512-1536 MB) for faster JVM startup and lower idle RAM pressure
        args.push(format!("-Xms{}M", (clamped_mem / 4).clamp(512, 1536)));
    }

    let preset_eff = preset.unwrap_or(JvmPresetId::HgG1gc);
    let preset_gc = match preset_eff {
        JvmPresetId::HgG1gc | JvmPresetId::Aikar => "-XX:+UseG1GC",
        JvmPresetId::ZgcGen => {
            if java_major >= 21 {
                "-XX:+UseZGC"
            } else {
                "-XX:+UseG1GC"
            }
        }
        JvmPresetId::Custom => match gc_type {
            GcType::G1GC => "-XX:+UseG1GC",
            GcType::ZGC => "-XX:+UseZGC",
            GcType::Shenandoah => "-XX:+UseShenandoahGC",
            GcType::ParallelGC => "-XX:+UseParallelGC",
        },
    };
    let conflict_gc = custom_gc_flag
        .map(|&flag| flag != preset_gc)
        .unwrap_or(false);

    if !conflict_gc {
        let g1_region_mb = if clamped_mem >= 8192 { 16 } else { 8 };
        match preset_eff {
            JvmPresetId::HgG1gc => {
                args.extend([
                    "-XX:+UnlockExperimentalVMOptions".to_string(),
                    "-XX:+UseG1GC".to_string(),
                    "-XX:G1NewSizePercent=20".to_string(),
                    "-XX:G1ReservePercent=20".to_string(),
                    "-XX:MaxGCPauseMillis=50".to_string(),
                    format!("-XX:G1HeapRegionSize={g1_region_mb}M"),
                ]);
            }
            JvmPresetId::Aikar => {
                args.extend([
                    "-XX:+UseG1GC".to_string(),
                    "-XX:+ParallelRefProcEnabled".to_string(),
                    "-XX:MaxGCPauseMillis=200".to_string(),
                    "-XX:+UnlockExperimentalVMOptions".to_string(),
                    "-XX:+DisableExplicitGC".to_string(),
                    "-XX:G1NewSizePercent=30".to_string(),
                    "-XX:G1MaxNewSizePercent=40".to_string(),
                    "-XX:G1HeapRegionSize=8M".to_string(),
                    "-XX:G1ReservePercent=20".to_string(),
                    "-XX:G1HeapWastePercent=5".to_string(),
                    "-XX:G1MixedGCCountTarget=4".to_string(),
                    "-XX:InitiatingHeapOccupancyPercent=15".to_string(),
                    "-XX:G1MixedGCLiveThresholdPercent=90".to_string(),
                    "-XX:G1RSetUpdatingPauseTimePercent=5".to_string(),
                    "-XX:SurvivorRatio=32".to_string(),
                    "-XX:+PerfDisableSharedMem".to_string(),
                    "-XX:MaxTenuringThreshold=1".to_string(),
                ]);
            }
            JvmPresetId::ZgcGen => {
                if java_major >= 24 {
                    // Java 24+ uses Generational ZGC by default; -XX:+ZGenerational is deprecated/removed
                    args.push("-XX:+UseZGC".to_string());
                } else if java_major >= 21 {
                    args.push("-XX:+UseZGC".to_string());
                    args.push("-XX:+ZGenerational".to_string());
                } else {
                    args.push("-XX:+UseG1GC".to_string());
                }
            }
            JvmPresetId::Custom => match gc_type {
                GcType::G1GC => args.push("-XX:+UseG1GC".to_string()),
                GcType::ZGC => args.push("-XX:+UseZGC".to_string()),
                GcType::Shenandoah => args.push("-XX:+UseShenandoahGC".to_string()),
                GcType::ParallelGC => args.push("-XX:+UseParallelGC".to_string()),
            },
        }
    }

    if always_pre_touch {
        args.push("-XX:+AlwaysPreTouch".to_string());
    }
    if large_pages {
        args.push("-XX:+UseLargePages".to_string());
    }

    for t in custom_tokens {
        if !args.iter().any(|existing| existing == t) {
            args.push(t.to_string());
        }
    }
    args
}
