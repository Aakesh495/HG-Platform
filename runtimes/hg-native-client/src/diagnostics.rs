//! MIT-side validated JSON DTO for `hg-native.exe`'s `GetStatus.engine` diagnostic payload.
//!
//! Intentionally keeps **zero dependency** on `hg-core` (`LGPL-3.0-or-later`), communicating
//! strictly across the versioned `hg-ipc` v1 JSON boundary.

use serde::{Deserialize, Serialize};

/// Maximum number of subsystem timing rows accepted from an untrusted IPC payload.
pub const MAX_DTO_SUBSYSTEMS: usize = 64;
/// Maximum number of recent error rows accepted from an untrusted IPC payload.
pub const MAX_DTO_ERRORS: usize = 64;
/// Maximum character length retained for any untrusted display string.
pub const MAX_DTO_TEXT_LEN: usize = 256;

/// Frame statistics DTO matching `hg_core::FrameStats` JSON fields.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NativeFrameStatsDto {
    pub frame_index: u64,
    pub tick_index: u64,
    pub last_frame_dt_ms: f64,
    pub last_steps_executed: u32,
    pub last_alpha: f64,
    pub total_clamped_frames: u64,
    pub total_dropped_ticks: u64,
    pub paused: bool,
}

/// Worker pool statistics DTO matching `hg_core::WorkerPoolStats` JSON fields.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NativeWorkerStatsDto {
    pub worker_count: usize,
    pub queue_capacity: usize,
    pub queue_depth: usize,
    pub active_workers: usize,
    pub submitted: u64,
    pub completed: u64,
    pub cancelled: u64,
    pub panicked: u64,
    pub rejected: u64,
    pub shutting_down: bool,
}

/// Logical memory budget report DTO matching `hg_core::MemoryBudgetReport` JSON fields.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NativeMemoryReportDto {
    pub global_used_bytes: u64,
    pub global_peak_bytes: u64,
    pub global_hard_limit_bytes: u64,
    pub global_soft_limit_bytes: u64,
    pub total_violations: u64,
}

/// Per-subsystem timing row DTO matching `hg_core::SubsystemTimingSnapshot`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NativeSubsystemTimingDto {
    pub id: String,
    pub last_fixed_update_ms: f64,
    pub last_frame_update_ms: f64,
}

/// Error record DTO matching `hg_core::ErrorRecord`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NativeErrorRecordDto {
    pub timestamp_ns: u64,
    pub source: String,
    pub message: String,
}

/// Validated, bounded DTO for `GetStatus.engine` (`DiagnosticSnapshot`).
///
/// Missing optional fields default safely; unknown future fields are ignored.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NativeEngineDiagnosticsDto {
    pub engine_state: String,
    pub health: String,
    pub uptime_ms: u64,
    pub frame_stats: NativeFrameStatsDto,
    pub worker_pool: NativeWorkerStatsDto,
    pub memory: NativeMemoryReportDto,
    pub subsystems: Vec<NativeSubsystemTimingDto>,
    pub slow_event_count: usize,
    pub recent_errors: Vec<NativeErrorRecordDto>,
}

/// Sanitizes an untrusted display string (strips control chars and enforces length bound).
fn sanitize_display(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control() || *c == ' ')
        .take(MAX_DTO_TEXT_LEN)
        .collect()
}

/// Parses and validates a `GetStatus` IPC JSON response payload's `"engine"` object.
pub fn parse_engine_diagnostics(
    status_data: &serde_json::Value,
) -> Result<NativeEngineDiagnosticsDto, String> {
    let engine_val = status_data
        .get("engine")
        .ok_or_else(|| "GetStatus response missing 'engine' diagnostics object".to_owned())?;
    if !engine_val.is_object() {
        return Err("GetStatus 'engine' field is not a JSON object".to_owned());
    }

    let mut dto: NativeEngineDiagnosticsDto = serde_json::from_value(engine_val.clone())
        .map_err(|e| format!("Malformed engine diagnostics JSON: {e}"))?;

    // Validate/sanitize untrusted strings and enforce hard display bounds.
    dto.engine_state = if dto.engine_state.is_empty() {
        "Unknown".to_owned()
    } else {
        sanitize_display(&dto.engine_state)
    };
    dto.health = if dto.health.is_empty() {
        "Unknown".to_owned()
    } else {
        sanitize_display(&dto.health)
    };

    dto.subsystems.truncate(MAX_DTO_SUBSYSTEMS);
    for sub in &mut dto.subsystems {
        sub.id = sanitize_display(&sub.id);
        if !sub.last_fixed_update_ms.is_finite() || sub.last_fixed_update_ms < 0.0 {
            sub.last_fixed_update_ms = 0.0;
        }
        if !sub.last_frame_update_ms.is_finite() || sub.last_frame_update_ms < 0.0 {
            sub.last_frame_update_ms = 0.0;
        }
    }

    dto.recent_errors.truncate(MAX_DTO_ERRORS);
    for err in &mut dto.recent_errors {
        err.source = sanitize_display(&err.source);
        err.message = sanitize_display(&err.message);
    }

    Ok(dto)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_golden_engine_diagnostics_snapshot() {
        let payload = json!({
            "state": "Running",
            "healthy": true,
            "engine": {
                "engineState": "Running",
                "health": "Healthy",
                "uptimeMs": 4200,
                "frameStats": {
                    "frameIndex": 120,
                    "tickIndex": 120,
                    "lastFrameDtMs": 16.6,
                    "lastStepsExecuted": 1,
                    "lastAlpha": 0.25,
                    "totalClampedFrames": 0,
                    "totalDroppedTicks": 0,
                    "paused": false
                },
                "workerPool": {
                    "workerCount": 1,
                    "queueCapacity": 64,
                    "queueDepth": 2,
                    "activeWorkers": 1,
                    "submitted": 10,
                    "completed": 8,
                    "cancelled": 0,
                    "panicked": 0,
                    "rejected": 0,
                    "shuttingDown": false
                },
                "memory": {
                    "globalUsedBytes": 1024,
                    "globalPeakBytes": 2048,
                    "globalHardLimitBytes": 268435456,
                    "globalSoftLimitBytes": 228170137,
                    "totalViolations": 0
                },
                "subsystems": [
                    { "id": "hg_chunk_store", "lastFixedUpdateMs": 0.25, "lastFrameUpdateMs": 0.1 }
                ],
                "slowEventCount": 1,
                "recentErrors": [],
                "futureUnknownField": { "nested": true }
            }
        });

        let dto = parse_engine_diagnostics(&payload).expect("valid DTO");
        assert_eq!(dto.engine_state, "Running");
        assert_eq!(dto.health, "Healthy");
        assert_eq!(dto.uptime_ms, 4200);
        assert_eq!(dto.frame_stats.tick_index, 120);
        assert_eq!(dto.worker_pool.completed, 8);
        assert_eq!(dto.memory.global_used_bytes, 1024);
        assert_eq!(dto.subsystems.len(), 1);
        assert_eq!(dto.subsystems[0].id, "hg_chunk_store");
    }

    #[test]
    fn defaults_missing_optional_fields_and_ignores_unknown_fields() {
        let minimal = json!({ "engine": { "unexpected": 123 } });
        let dto = parse_engine_diagnostics(&minimal).expect("defaults cleanly");
        assert_eq!(dto.engine_state, "Unknown");
        assert_eq!(dto.health, "Unknown");
        assert_eq!(dto.worker_pool.worker_count, 0);
        assert!(dto.subsystems.is_empty());
    }

    #[test]
    fn rejects_missing_or_malformed_engine_object() {
        assert!(parse_engine_diagnostics(&json!({})).is_err());
        assert!(parse_engine_diagnostics(&json!({ "engine": "not-an-object" })).is_err());
        assert!(parse_engine_diagnostics(&json!({ "engine": { "uptimeMs": "bad" } })).is_err());
    }

    #[test]
    fn sanitizes_control_chars_and_bounds_collections() {
        let long_msg = "x".repeat(MAX_DTO_TEXT_LEN + 100);
        let errors: Vec<_> = (0..(MAX_DTO_ERRORS + 10))
            .map(|i| json!({ "timestampNs": i, "source": "s\n1", "message": long_msg }))
            .collect();
        let payload = json!({
            "engine": {
                "engineState": "Run\x07ning",
                "health": "Degraded",
                "recentErrors": errors
            }
        });
        let dto = parse_engine_diagnostics(&payload).expect("sanitized");
        assert_eq!(dto.engine_state, "Running");
        assert_eq!(dto.recent_errors.len(), MAX_DTO_ERRORS);
        assert_eq!(dto.recent_errors[0].source, "s1");
        assert_eq!(dto.recent_errors[0].message.len(), MAX_DTO_TEXT_LEN);
    }
}
