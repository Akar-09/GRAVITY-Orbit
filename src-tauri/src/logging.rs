use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use chrono::{SecondsFormat, Utc};

const MAX_LOG_BYTES: u64 = 1_048_576; // 1 MiB per log file (max 2 files = 2 MiB bounded cap)

#[derive(Debug)]
pub struct BoundedLogger {
    log_dir: PathBuf,
    active_file: PathBuf,
    rotated_file: PathBuf,
    lock: Mutex<()>,
}

impl BoundedLogger {
    pub fn new(log_dir: PathBuf) -> std::io::Result<Self> {
        fs::create_dir_all(&log_dir)?;
        let active_file = log_dir.join("gravity.log");
        let rotated_file = log_dir.join("gravity.log.1");
        Ok(Self {
            log_dir,
            active_file,
            rotated_file,
            lock: Mutex::new(()),
        })
    }

    pub fn log_dir(&self) -> &Path {
        &self.log_dir
    }

    pub fn info(&self, scope: &str, message: &str) {
        self.write_entry("INFO", scope, message);
    }

    pub fn warn(&self, scope: &str, message: &str) {
        self.write_entry("WARN", scope, message);
    }

    pub fn error(&self, scope: &str, message: &str) {
        self.write_entry("ERROR", scope, message);
    }

    fn write_entry(&self, level: &str, scope: &str, message: &str) {
        let Ok(_guard) = self.lock.lock() else {
            return;
        };

        let timestamp = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
        let sanitized = message.replace(['\r', '\n'], " ");
        let line = format!("[{timestamp}] [{level}] [{scope}] {sanitized}\n");

        if let Ok(meta) = fs::metadata(&self.active_file) {
            if meta.len().saturating_add(line.len() as u64) > MAX_LOG_BYTES {
                let _ = fs::remove_file(&self.rotated_file);
                let _ = fs::rename(&self.active_file, &self.rotated_file);
            }
        }

        if let Ok(mut file) = self.open_append() {
            let _ = file.write_all(line.as_bytes());
        }
    }

    fn open_append(&self) -> std::io::Result<File> {
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.active_file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotates_log_when_exceeding_bound() {
        let dir = tempfile::tempdir().expect("tempdir");
        let logger = BoundedLogger::new(dir.path().to_path_buf()).expect("logger");
        let chunk = "x".repeat(128 * 1024);
        for _ in 0..12 {
            logger.info("test", &chunk);
        }

        let active_len = fs::metadata(dir.path().join("gravity.log"))
            .map(|m| m.len())
            .unwrap_or(0);
        let rotated_exists = dir.path().join("gravity.log.1").exists();
        assert!(active_len <= MAX_LOG_BYTES);
        assert!(rotated_exists);
    }
}
