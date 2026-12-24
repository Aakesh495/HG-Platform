use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use sysinfo::{CpuRefreshKind, MemoryRefreshKind, ProcessesToUpdate, RefreshKind, System};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HardwareSpecs {
    pub cpu_model: String,
    pub cpu_cores: usize,
    pub cpu_threads: usize,
    pub total_ram_mb: u64,
    pub available_ram_mb: u64,
    pub gpu_name: String,
    pub gpu_vendor: String,
    pub gpu_vram_mb: Option<u64>,
    pub is_integrated_gpu: bool,
    pub storage_type: String,
    pub memory_channels: String,
    pub os_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeavyProcessInfo {
    pub pid: u32,
    pub name: String,
    pub memory_mb: u64,
    pub cpu_percent: f32,
}

#[derive(Debug, Clone)]
pub struct LiveTelemetrySample {
    pub cpu_percent: f32,
    pub ram_used_mb: u64,
    pub ram_total_mb: u64,
    pub available_ram_mb: u64,
    pub heavy_processes: Vec<HeavyProcessInfo>,
}

/// Persistent telemetry sampler that reuses a single `sysinfo::System` handle across polls,
/// avoiding the CPU and allocation spike of calling `System::new_all()` repeatedly.
/// Full process-list refreshes are throttled to at most once every 10 seconds unless forced.
pub struct TelemetrySampler {
    sys: System,
    last_process_refresh: Option<std::time::Instant>,
    cached_heavy: Vec<HeavyProcessInfo>,
}

/// Default capacity for the bounded live telemetry history ring buffer.
pub const DEFAULT_TELEMETRY_HISTORY_CAPACITY: usize = 120;

/// Single compact telemetry point stored in [`TelemetryHistory`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TelemetryPoint {
    pub cpu_percent: f32,
    pub ram_percent: f32,
    pub ram_used_mb: u64,
    pub timestamp_ms: Option<i64>,
}

/// Fixed-capacity ring buffer storing recent live CPU and RAM samples without unbounded growth.
#[derive(Debug, Clone)]
pub struct TelemetryHistory {
    capacity: usize,
    samples: VecDeque<TelemetryPoint>,
}

impl Default for TelemetryHistory {
    fn default() -> Self {
        Self::new(DEFAULT_TELEMETRY_HISTORY_CAPACITY)
    }
}

impl TelemetryHistory {
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.max(4);
        Self {
            capacity: cap,
            samples: VecDeque::with_capacity(cap),
        }
    }

    pub fn push(&mut self, cpu_percent: f32, ram_used_mb: u64, ram_total_mb: u64) {
        self.push_at(cpu_percent, ram_used_mb, ram_total_mb, None);
    }

    pub fn push_at(
        &mut self,
        cpu_percent: f32,
        ram_used_mb: u64,
        ram_total_mb: u64,
        timestamp_ms: Option<i64>,
    ) {
        if self.samples.len() >= self.capacity {
            self.samples.pop_front();
        }
        let ram_percent = if ram_total_mb > 0 {
            ((ram_used_mb as f64 / ram_total_mb as f64) * 100.0).clamp(0.0, 100.0) as f32
        } else {
            0.0
        };
        self.samples.push_back(TelemetryPoint {
            cpu_percent: cpu_percent.clamp(0.0, 100.0),
            ram_percent,
            ram_used_mb,
            timestamp_ms,
        });
    }

    /// Returns `(oldest_timestamp_ms, newest_timestamp_ms)` from samples that carry timestamps.
    pub fn window_bounds_ms(&self) -> (Option<i64>, Option<i64>) {
        let first = self.samples.iter().find_map(|s| s.timestamp_ms);
        let last = self.samples.iter().rev().find_map(|s| s.timestamp_ms);
        (first, last)
    }

    pub fn samples(&self) -> &VecDeque<TelemetryPoint> {
        &self.samples
    }

    pub fn len(&self) -> usize {
        self.samples.len()
    }

    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn clear(&mut self) {
        self.samples.clear();
    }

    /// Computes aggregate CPU and RAM statistics across stored samples.
    pub fn summarize(&self) -> TelemetrySummary {
        if self.samples.is_empty() {
            return TelemetrySummary::default();
        }
        let mut sum_cpu = 0.0f64;
        let mut peak_cpu = 0.0f32;
        let mut sum_ram = 0u64;
        let mut peak_ram = 0u64;
        for s in &self.samples {
            sum_cpu += s.cpu_percent as f64;
            if s.cpu_percent > peak_cpu {
                peak_cpu = s.cpu_percent;
            }
            sum_ram = sum_ram.saturating_add(s.ram_used_mb);
            if s.ram_used_mb > peak_ram {
                peak_ram = s.ram_used_mb;
            }
        }
        let n = self.samples.len() as u64;
        TelemetrySummary {
            sample_count: n as usize,
            avg_cpu_percent: (sum_cpu / n as f64) as f32,
            peak_cpu_percent: peak_cpu,
            avg_ram_used_mb: sum_ram / n,
            peak_ram_used_mb: peak_ram,
        }
    }
}

/// Summary statistics over a bounded [`TelemetryHistory`] window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelemetrySummary {
    pub sample_count: usize,
    pub avg_cpu_percent: f32,
    pub peak_cpu_percent: f32,
    pub avg_ram_used_mb: u64,
    pub peak_ram_used_mb: u64,
}

/// Queries the current average CPU clock frequency (MHz) via `sysinfo`.
/// Returns `None` if the platform/driver reports `0` (unsupported).
pub fn detect_cpu_frequency_mhz() -> Option<u64> {
    let sys = System::new_with_specifics(RefreshKind::new().with_cpu(CpuRefreshKind::everything()));
    let cpus = sys.cpus();
    if cpus.is_empty() {
        return None;
    }
    let mut sum = 0u64;
    let mut count = 0u64;
    for cpu in cpus {
        let f = cpu.frequency();
        if f > 0 {
            sum = sum.saturating_add(f);
            count += 1;
        }
    }
    (count > 0).then(|| sum / count)
}

const PROCESS_REFRESH_INTERVAL: std::time::Duration = std::time::Duration::from_secs(10);

impl Default for TelemetrySampler {
    fn default() -> Self {
        Self::new()
    }
}

impl TelemetrySampler {
    pub fn new() -> Self {
        let sys = System::new_with_specifics(
            RefreshKind::new()
                .with_cpu(CpuRefreshKind::everything())
                .with_memory(MemoryRefreshKind::everything()),
        );
        Self {
            sys,
            last_process_refresh: None,
            cached_heavy: Vec::new(),
        }
    }

    pub fn sample(&mut self, include_processes: bool) -> LiveTelemetrySample {
        self.sys.refresh_cpu_usage();
        self.sys.refresh_memory();
        let heavy_processes = if include_processes {
            let stale = self
                .last_process_refresh
                .map(|t| t.elapsed() >= PROCESS_REFRESH_INTERVAL)
                .unwrap_or(true);
            if stale {
                self.sys.refresh_processes(ProcessesToUpdate::All, true);
                self.cached_heavy = collect_heavy_processes(&self.sys);
                self.last_process_refresh = Some(std::time::Instant::now());
            }
            self.cached_heavy.clone()
        } else {
            Vec::new()
        };

        let cpu_percent = self.sys.global_cpu_usage();
        let ram_total_mb = self.sys.total_memory() / (1024 * 1024);
        let available_ram_mb = self.sys.available_memory() / (1024 * 1024);
        let ram_used_mb = ram_total_mb.saturating_sub(available_ram_mb);

        LiveTelemetrySample {
            cpu_percent,
            ram_used_mb,
            ram_total_mb,
            available_ram_mb,
            heavy_processes,
        }
    }
}

fn collect_heavy_processes(sys: &System) -> Vec<HeavyProcessInfo> {
    let mut list: Vec<HeavyProcessInfo> = sys
        .processes()
        .iter()
        .filter_map(|(pid, proc_)| {
            let mem_mb = proc_.memory() / (1024 * 1024);
            if mem_mb < 150 {
                return None;
            }
            let name = proc_.name().to_string_lossy().to_string();
            let lower = name.to_ascii_lowercase();
            if lower.contains("javaw") || lower.contains("hg-launcher") || lower.contains("system")
            {
                return None;
            }
            Some(HeavyProcessInfo {
                pid: pid.as_u32(),
                name,
                memory_mb: mem_mb,
                cpu_percent: proc_.cpu_usage(),
            })
        })
        .collect();
    list.sort_by_key(|a| std::cmp::Reverse(a.memory_mb));
    list.truncate(20);
    list
}

/// Fast, non-blocking hardware detection suitable for application startup.
pub fn detect_hardware_specs_fast() -> HardwareSpecs {
    let sys = System::new_with_specifics(
        RefreshKind::new()
            .with_cpu(CpuRefreshKind::new())
            .with_memory(MemoryRefreshKind::everything()),
    );

    let cpu_model = sys
        .cpus()
        .first()
        .map(|c| c.brand().trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Unknown CPU".to_string());
    let cpu_threads = sys.cpus().len().max(1);
    let cpu_cores = sys.physical_core_count().unwrap_or(cpu_threads).max(1);

    let total_ram_mb = sys.total_memory() / (1024 * 1024);
    let available_ram_mb = sys.available_memory() / (1024 * 1024);

    let (gpu_name, gpu_vram_mb) = detect_windows_gpu_registry()
        .unwrap_or_else(|| ("Windows Display Adapter".to_string(), None));
    let (gpu_vendor, is_integrated_gpu) = classify_gpu(&gpu_name);

    let os_name = format!(
        "{} {}",
        System::name().unwrap_or_else(|| "Windows".to_string()),
        System::os_version().unwrap_or_default()
    )
    .trim()
    .to_string();

    HardwareSpecs {
        cpu_model,
        cpu_cores,
        cpu_threads,
        total_ram_mb,
        available_ram_mb,
        gpu_name,
        gpu_vendor,
        gpu_vram_mb,
        is_integrated_gpu,
        storage_type: detect_storage_type_fast(),
        memory_channels: "Dual-Channel / System Managed".to_string(),
        os_name,
    }
}

/// Full hardware probe (may invoke PowerShell/CIM on Windows; run off the UI thread).
pub fn detect_hardware_specs() -> HardwareSpecs {
    let mut specs = detect_hardware_specs_fast();
    let (gpu_name, gpu_vram_mb) = detect_windows_gpu_registry()
        .or_else(|| Some(detect_windows_gpu_cim()))
        .unwrap_or((specs.gpu_name.clone(), specs.gpu_vram_mb));
    let (gpu_vendor, is_integrated_gpu) = classify_gpu(&gpu_name);
    specs.gpu_name = gpu_name;
    specs.gpu_vendor = gpu_vendor;
    specs.is_integrated_gpu = is_integrated_gpu;
    specs.gpu_vram_mb = gpu_vram_mb;
    specs.storage_type = detect_storage_type_cim();
    specs
}

pub fn classify_gpu(name: &str) -> (String, bool) {
    let lower = name.to_ascii_lowercase();
    let vendor = if lower.contains("nvidia")
        || lower.contains("geforce")
        || lower.contains("rtx")
        || lower.contains("gtx")
    {
        "NVIDIA"
    } else if lower.contains("amd") || lower.contains("radeon") || lower.contains("ati") {
        "AMD"
    } else if lower.contains("intel")
        || lower.contains("uhd")
        || lower.contains("iris")
        || lower.contains("arc")
    {
        "Intel"
    } else {
        "Unknown"
    }
    .to_string();

    let is_igpu = lower.contains("radeon(tm) graphics")
        || lower.contains("radeon (tm) graphics")
        || lower.contains("amd radeon graphics")
        || lower.contains("radeon vega")
        || lower.contains("uhd graphics")
        || lower.contains("hd graphics")
        || lower.contains("iris xe")
        || lower.contains("iris plus")
        || lower.contains("apu")
        || lower.contains("integrated")
        || (vendor == "Intel" && !lower.contains("arc a"));

    (vendor, is_igpu)
}

#[cfg(windows)]
fn detect_windows_gpu_registry() -> Option<(String, Option<u64>)> {
    use winreg::enums::HKEY_LOCAL_MACHINE;
    use winreg::RegKey;

    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let class_key = hklm
        .open_subkey(
            r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}",
        )
        .ok()?;

    let mut fallback: Option<(String, Option<u64>)> = None;
    for idx in 0..8 {
        let sub_name = format!("{idx:04}");
        let Ok(sub) = class_key.open_subkey(&sub_name) else {
            continue;
        };
        let Ok(desc) = sub.get_value::<String, _>("DriverDesc") else {
            continue;
        };
        let desc_trim = desc.trim().to_string();
        if desc_trim.is_empty() {
            continue;
        }
        let vram_mb = sub
            .get_value::<u64, _>("HardwareInformation.qwMemorySize")
            .ok()
            .or_else(|| {
                sub.get_value::<u32, _>("HardwareInformation.MemorySize")
                    .ok()
                    .map(|b| b as u64)
            })
            .map(|b| b / (1024 * 1024))
            .filter(|&mb| mb > 0);

        let lower = desc_trim.to_ascii_lowercase();
        if !lower.contains("microsoft basic") && !lower.contains("virtual") {
            let (_vendor, is_igpu) = classify_gpu(&desc_trim);
            if !is_igpu {
                return Some((desc_trim, vram_mb));
            }
            if fallback.is_none() {
                fallback = Some((desc_trim, vram_mb));
            }
        } else if fallback.is_none() {
            fallback = Some((desc_trim, vram_mb));
        }
    }
    fallback
}

#[cfg(not(windows))]
fn detect_windows_gpu_registry() -> Option<(String, Option<u64>)> {
    None
}

#[cfg(windows)]
fn detect_windows_gpu_cim() -> (String, Option<u64>) {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    const CREATE_NO_WINDOW: u32 = 0x08000000;

    let out = Command::new("powershell")
        .creation_flags(CREATE_NO_WINDOW)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Get-CimInstance Win32_VideoController | Select-Object -First 1 Name, AdapterRAM | ConvertTo-Json -Compress",
        ])
        .output();

    if let Ok(output) = out {
        if output.status.success() {
            if let Ok(text) = String::from_utf8(output.stdout) {
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(text.trim()) {
                    let name = val["Name"]
                        .as_str()
                        .unwrap_or("Standard Display Adapter")
                        .trim()
                        .to_string();
                    let vram = val["AdapterRAM"]
                        .as_u64()
                        .map(|b| b / (1024 * 1024))
                        .filter(|&mb| mb > 0);
                    return (name, vram);
                }
            }
        }
    }
    ("Windows Display Adapter".to_string(), None)
}

#[cfg(not(windows))]
fn detect_windows_gpu_cim() -> (String, Option<u64>) {
    ("Generic GPU".to_string(), None)
}

#[cfg(windows)]
fn detect_storage_type_fast() -> String {
    use winreg::enums::HKEY_LOCAL_MACHINE;
    use winreg::RegKey;
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    if let Ok(nvme_enum) = hklm.open_subkey(r"SYSTEM\CurrentControlSet\Services\stornvme\Enum") {
        if let Ok(count) = nvme_enum.get_value::<u32, _>("Count") {
            if count > 0 {
                return "NVMe SSD".to_string();
            }
        }
    }
    "SSD".to_string()
}

#[cfg(not(windows))]
fn detect_storage_type_fast() -> String {
    "SSD".to_string()
}

#[cfg(windows)]
fn detect_storage_type_cim() -> String {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    const CREATE_NO_WINDOW: u32 = 0x08000000;

    let out = Command::new("powershell")
        .creation_flags(CREATE_NO_WINDOW)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "(Get-PhysicalDisk | Select-Object -First 1 BusType, MediaType | ConvertTo-Json -Compress)",
        ])
        .output();
    if let Ok(output) = out {
        if output.status.success() {
            if let Ok(text) = String::from_utf8(output.stdout) {
                let lower = text.to_ascii_lowercase();
                if lower.contains("nvme") || lower.contains("17") {
                    return "NVMe SSD".to_string();
                }
                if lower.contains("ssd") || lower.contains("4") {
                    return "SSD".to_string();
                }
                if lower.contains("hdd") || lower.contains("3") {
                    return "HDD".to_string();
                }
            }
        }
    }
    detect_storage_type_fast()
}

#[cfg(not(windows))]
fn detect_storage_type_cim() -> String {
    "SSD".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_gpu_distinguishes_integrated_and_discrete() {
        assert_eq!(
            classify_gpu("AMD Radeon(TM) Graphics"),
            ("AMD".to_string(), true)
        );
        assert_eq!(
            classify_gpu("NVIDIA GeForce RTX 4060"),
            ("NVIDIA".to_string(), false)
        );
        assert_eq!(
            classify_gpu("Intel(R) UHD Graphics 620"),
            ("Intel".to_string(), true)
        );
        assert_eq!(
            classify_gpu("Intel(R) Arc A750 Graphics"),
            ("Intel".to_string(), false)
        );
    }

    #[test]
    fn telemetry_sampler_reuses_cached_process_snapshot() {
        let mut sampler = TelemetrySampler::new();
        let s1 = sampler.sample(true);
        assert!(s1.ram_total_mb > 0);
        let t_first = sampler.last_process_refresh.expect("refresh timestamp set");
        let _s2 = sampler.sample(true);
        assert_eq!(sampler.last_process_refresh, Some(t_first));
    }

    #[test]
    fn telemetry_history_enforces_capacity_and_clamps_percentages() {
        let mut hist = TelemetryHistory::new(4);
        assert_eq!(hist.capacity(), 4);
        for i in 0..7 {
            hist.push(i as f32 * 25.0, i * 1024, 4096);
        }
        assert_eq!(hist.len(), 4);
        let vals: Vec<f32> = hist.samples().iter().map(|p| p.cpu_percent).collect();
        assert_eq!(vals, vec![75.0, 100.0, 100.0, 100.0]);
        let ram_vals: Vec<f32> = hist.samples().iter().map(|p| p.ram_percent).collect();
        assert_eq!(ram_vals, vec![75.0, 100.0, 100.0, 100.0]);

        hist.push(10.0, 500, 0); // zero total must not divide by zero / NaN
        assert_eq!(hist.samples().back().unwrap().ram_percent, 0.0);

        let summary = hist.summarize();
        assert_eq!(summary.sample_count, 4);
        assert_eq!(summary.peak_cpu_percent, 100.0);
        assert_eq!(summary.peak_ram_used_mb, 6144);

        let mut timed = TelemetryHistory::new(4);
        for i in 1..=5 {
            timed.push_at(10.0, 1024, 4096, Some(i * 1000));
        }
        assert_eq!(timed.window_bounds_ms(), (Some(2000), Some(5000)));
    }
}
