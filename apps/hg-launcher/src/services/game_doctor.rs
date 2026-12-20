use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DoctorDiagnosis {
    pub severity: String, // "ok" | "warning" | "critical"
    pub title: String,
    pub evidence: String,
    pub fix_suggestion: String,
}

pub fn diagnose_game_logs(game_dir: &Path) -> Vec<DoctorDiagnosis> {
    let mut findings = Vec::new();
    let mut texts = Vec::new();

    let latest_log = game_dir.join("logs").join("latest.log");
    if let Ok(s) = fs::read_to_string(&latest_log) {
        texts.push(("logs/latest.log".to_string(), s));
    }

    let crash_dir = game_dir.join("crash-reports");
    if crash_dir.is_dir() {
        if let Ok(entries) = fs::read_dir(&crash_dir) {
            let mut files: Vec<_> = entries
                .filter_map(Result::ok)
                .filter(|e| e.path().is_file())
                .collect();
            files.sort_by_key(|e| std::cmp::Reverse(e.metadata().and_then(|m| m.modified()).ok()));
            if let Some(latest_crash) = files.first() {
                if let Ok(s) = fs::read_to_string(latest_crash.path()) {
                    texts.push((
                        format!(
                            "crash-reports/{}",
                            latest_crash.file_name().to_string_lossy()
                        ),
                        s,
                    ));
                }
            }
        }
    }

    for (source, text) in &texts {
        if text.contains("UnsupportedClassVersionError") {
            findings.push(DoctorDiagnosis {
                severity: "critical".into(),
                title: "Java Version Mismatch".into(),
                evidence: format!("Detected UnsupportedClassVersionError in {source}"),
                fix_suggestion: "Switch this installation to Java 21 (for MC 1.20.5+) or Java 17 (for MC 1.18–1.20.4).".into(),
            });
        }
        if text.contains("OutOfMemoryError") {
            findings.push(DoctorDiagnosis {
                severity: "critical".into(),
                title: "Out of Memory (Heap Exhaustion)".into(),
                evidence: format!("Detected java.lang.OutOfMemoryError in {source}"),
                fix_suggestion: "Increase allocated RAM in Installation Settings or install FerriteCore.".into(),
            });
        }
        if text.contains("MixinApplyError") || text.contains("MixinTransformerError") {
            findings.push(DoctorDiagnosis {
                severity: "critical".into(),
                title: "Mixin Conflict Between Mods".into(),
                evidence: format!("Detected Mixin failure in {source}"),
                fix_suggestion: "Enable Safe Mode or disable recently added mods to isolate the conflicting mod.".into(),
            });
        }
        if text.contains("ModResolutionException")
            || text.contains("Missing or unsupported mandatory dependencies")
        {
            findings.push(DoctorDiagnosis {
                severity: "critical".into(),
                title: "Missing Mod Dependency".into(),
                evidence: format!("Detected dependency resolution failure in {source}"),
                fix_suggestion:
                    "Open Compatibility Scan in Mods to identify and install missing dependencies."
                        .into(),
            });
        }
        if text.contains("GLFW error") || text.contains("Pixel format not accelerated") {
            findings.push(DoctorDiagnosis {
                severity: "warning".into(),
                title: "OpenGL / GPU Driver Error".into(),
                evidence: format!("Detected GLFW/OpenGL error in {source}"),
                fix_suggestion: "Update GPU drivers and set javaw.exe to High Performance GPU in Performance Center.".into(),
            });
        }
    }

    if findings.is_empty() {
        findings.push(DoctorDiagnosis {
            severity: "ok".into(),
            title: "No Crash Signatures Detected".into(),
            evidence: if texts.is_empty() {
                "No logs or crash reports found yet.".into()
            } else {
                "Scanned latest logs and crash reports cleanly.".into()
            },
            fix_suggestion: "Everything looks healthy.".into(),
        });
    }
    findings
}

/// Non-destructively toggles Safe Mode by moving `.jar` mods to `.jar.safemode` (and back on restore).
pub fn enable_safe_mode(game_dir: &Path) -> Result<usize> {
    let mods_dir = game_dir.join("mods");
    if !mods_dir.is_dir() {
        return Ok(0);
    }
    let mut count = 0usize;
    for entry in fs::read_dir(&mods_dir)?.filter_map(Result::ok) {
        let p = entry.path();
        if p.is_file() && p.extension().and_then(|e| e.to_str()) == Some("jar") {
            let dest = format!("{}.safemode", p.display());
            fs::rename(&p, dest)?;
            count += 1;
        }
    }
    Ok(count)
}

pub fn restore_safe_mode(game_dir: &Path) -> Result<usize> {
    let mods_dir = game_dir.join("mods");
    if !mods_dir.is_dir() {
        return Ok(0);
    }
    let mut count = 0usize;
    for entry in fs::read_dir(&mods_dir)?.filter_map(Result::ok) {
        let p = entry.path();
        let s = p.to_string_lossy().to_string();
        if p.is_file() && s.ends_with(".jar.safemode") {
            let dest = Path::new(s.trim_end_matches(".safemode"));
            fs::rename(&p, dest)?;
            count += 1;
        }
    }
    Ok(count)
}
