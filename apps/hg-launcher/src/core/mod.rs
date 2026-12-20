pub mod cache;
pub mod hardware;
pub mod memory;
pub mod optimization;
pub mod performance;

pub use cache::TtlCache;
pub use hardware::{detect_hardware_specs, detect_hardware_specs_fast, HardwareSpecs};
pub use memory::{build_jvm_args, calculate_recommended_heap_mb, clamp_safe_memory_mb};
pub use optimization::{
    apply_options_preset, build_performance_presets, list_heavy_background_processes,
    sample_live_telemetry, set_windows_gpu_preference, undo_options_preset, HeavyProcessInfo,
    LiveTelemetrySample, PerformancePresetInfo,
};
pub use performance::{
    analyze_smart_optimizer, run_native_benchmark, CORE_PERFORMANCE_MOD_SLUGS, CORE_PERF_CATALOG,
    EXTENDED_PERFORMANCE_MOD_SLUGS, EXTENDED_PERF_CATALOG,
};
