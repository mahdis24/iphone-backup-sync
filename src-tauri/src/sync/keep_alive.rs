use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const KEEPALIVE_FILENAME: &str = ".iphone-backup-sync.keepalive";
const KEEPALIVE_INTERVAL_MS: u64 = 45_000;
const KEEPALIVE_POLL_STEP_MS: u64 = 250;

pub fn is_keepalive_file_name(name: &str) -> bool {
    name.eq_ignore_ascii_case(KEEPALIVE_FILENAME)
}

/// Prevents Windows from entering idle system sleep while long-running scan or sync tasks are active.
pub struct WakeLockGuard {
    active: bool,
}

impl WakeLockGuard {
    pub fn acquire(enabled: bool) -> Self {
        if !enabled {
            return Self { active: false };
        }
        #[cfg(windows)]
        {
            use windows::Win32::System::Power::{
                ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
            };
            unsafe {
                SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED);
            }
            Self { active: true }
        }
        #[cfg(not(windows))]
        {
            Self { active: false }
        }
    }
}

impl Drop for WakeLockGuard {
    fn drop(&mut self) {
        if self.active {
            #[cfg(windows)]
            {
                use windows::Win32::System::Power::{ES_CONTINUOUS, SetThreadExecutionState};
                unsafe {
                    SetThreadExecutionState(ES_CONTINUOUS);
                }
            }
        }
    }
}

/// Flushes a tiny hidden heartbeat marker inside `backup_dir` (only when `backup_dir` already exists)
/// to reset external USB HDD idle spin-down timers without altering user files.
pub fn ping_backup_drive(backup_dir: &Path) -> bool {
    if !backup_dir.is_dir() {
        return false;
    }
    let marker = backup_dir.join(KEEPALIVE_FILENAME);
    let Ok(mut file) = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&marker)
    else {
        return false;
    };
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    if writeln!(file, "{}", ts).is_err() {
        return false;
    }
    file.sync_all().is_ok()
}

/// RAII guard running a periodic heartbeat thread against `backup_dir` during scans and syncs.
pub struct DriveKeepAliveGuard {
    backup_dir: PathBuf,
    stop_flag: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
    enabled: bool,
}

impl DriveKeepAliveGuard {
    pub fn start(backup_dir: PathBuf, enabled: bool) -> Self {
        let stop_flag = Arc::new(AtomicBool::new(false));
        if !enabled {
            return Self {
                backup_dir,
                stop_flag,
                handle: None,
                enabled: false,
            };
        }

        // Issue one initial heartbeat immediately if the directory already exists.
        let _ = ping_backup_drive(&backup_dir);

        let thread_dir = backup_dir.clone();
        let thread_stop = stop_flag.clone();
        let handle = std::thread::Builder::new()
            .name("backup-drive-keepalive".to_string())
            .spawn(move || {
                while !thread_stop.load(Ordering::Relaxed) {
                    let mut waited_ms = 0u64;
                    while waited_ms < KEEPALIVE_INTERVAL_MS {
                        if thread_stop.load(Ordering::Relaxed) {
                            return;
                        }
                        let chunk = std::cmp::min(
                            KEEPALIVE_POLL_STEP_MS,
                            KEEPALIVE_INTERVAL_MS - waited_ms,
                        );
                        std::thread::sleep(Duration::from_millis(chunk));
                        waited_ms += chunk;
                    }
                    if thread_stop.load(Ordering::Relaxed) {
                        return;
                    }
                    let _ = ping_backup_drive(&thread_dir);
                }
            })
            .ok();

        Self {
            backup_dir,
            stop_flag,
            handle,
            enabled: true,
        }
    }
}

impl Drop for DriveKeepAliveGuard {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Release);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
        if self.enabled {
            let marker = self.backup_dir.join(KEEPALIVE_FILENAME);
            if marker.exists() {
                let _ = fs::remove_file(&marker);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_keepalive_does_not_create_missing_dir_and_cleans_up() {
        let base = std::env::temp_dir().join(format!(
            "iphone_backup_sync_keepalive_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base);

        let missing = base.join("missing");
        assert!(!ping_backup_drive(&missing));
        assert!(!missing.exists());

        fs::create_dir_all(&base).unwrap();
        {
            let _guard = DriveKeepAliveGuard::start(base.clone(), true);
            assert!(base.join(KEEPALIVE_FILENAME).exists());
        }
        assert!(!base.join(KEEPALIVE_FILENAME).exists());
        assert!(is_keepalive_file_name(".IPHONE-BACKUP-SYNC.KEEPALIVE"));

        let _ = fs::remove_dir_all(&base);
    }
}
