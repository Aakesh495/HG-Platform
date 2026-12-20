use chrono::Utc;
use hg_security::redact_secrets;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::{Arc, Mutex};

const MAX_LOG_BYTES: u64 = 5 * 1024 * 1024; // 5 MiB rollover
const DEFAULT_RING_CAPACITY: usize = 1000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogEntry {
    pub timestamp: i64,
    pub level: String,
    pub message: String,
}

#[derive(Clone)]
pub struct MemoryLogStore {
    entries: Arc<Mutex<VecDeque<LogEntry>>>,
    capacity: usize,
}

impl Default for MemoryLogStore {
    fn default() -> Self {
        Self::with_capacity(DEFAULT_RING_CAPACITY)
    }
}

impl MemoryLogStore {
    pub fn with_capacity(capacity: usize) -> Self {
        let cap = capacity.max(1);
        Self {
            entries: Arc::new(Mutex::new(VecDeque::with_capacity(cap.min(1024)))),
            capacity: cap,
        }
    }

    pub fn push(&self, level: &str, msg: &str) {
        let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        if guard.len() >= self.capacity {
            guard.pop_front();
        }
        guard.push_back(LogEntry {
            timestamp: Utc::now().timestamp_millis(),
            level: level.to_string(),
            message: redact_secrets(msg),
        });
    }

    pub fn list(&self) -> Vec<LogEntry> {
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .cloned()
            .collect()
    }

    pub fn clear(&self) {
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }
}

pub fn init_tracing() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .try_init();
}

/// Appends a redacted, timestamped diagnostic line to `<data_dir>/logs/hg-launcher.log`
/// with automatic 5 MiB rollover (`hg-launcher.log.1`).
pub fn append_log_file(data_dir: &Path, level: &str, msg: &str) {
    append_named_log_file(data_dir, "hg-launcher.log", level, msg);
}

/// Appends a redacted, timestamped diagnostic line to `<data_dir>/logs/<file_name>`
/// with automatic 5 MiB rollover (`<file_name>.1`).
pub fn append_named_log_file(data_dir: &Path, file_name: &str, level: &str, msg: &str) {
    static ROTATE_LOCK: Mutex<()> = Mutex::new(());
    let Ok(safe_name) = hg_security::sanitize_file_name(file_name) else {
        return;
    };
    let _guard = ROTATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let log_dir = data_dir.join("logs");
    if fs::create_dir_all(&log_dir).is_err() {
        return;
    }
    let log_path = log_dir.join(&safe_name);
    if let Ok(meta) = fs::metadata(&log_path) {
        if meta.len() >= MAX_LOG_BYTES {
            let rotated = log_dir.join(format!("{safe_name}.1"));
            let _ = fs::rename(&log_path, rotated);
        }
    }
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&log_path) {
        let ts = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let safe = redact_secrets(msg);
        let _ = writeln!(file, "[{ts}] [{level}] {safe}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_log_store_is_bounded_and_redacts() {
        let store = MemoryLogStore::with_capacity(3);
        store.push("INFO", "a");
        store.push("INFO", "b");
        store.push("INFO", "c");
        store.push("INFO", "Bearer supersecret");
        let entries = store.list();
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].message, "b");
        assert!(!entries[2].message.contains("supersecret"));
    }

    #[test]
    fn append_named_log_file_writes_redacted_line() {
        let dir = tempfile::tempdir().expect("tempdir");
        append_named_log_file(dir.path(), "test.log", "INFO", "hello Bearer secret123");
        let content = fs::read_to_string(dir.path().join("logs").join("test.log")).expect("read");
        assert!(content.contains("[INFO] hello Bearer [REDACTED]"));
        assert!(!content.contains("secret123"));
    }
}
