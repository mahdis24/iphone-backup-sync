//! Backup indexing, file classification, skip-list persistence, and resilient transfer execution.

mod checkpoint;
mod keep_alive;
mod scanner;
mod skip_list;
mod transfer;

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Component, Path};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

pub use checkpoint::{
    LoadedScanCheckpoint, PartialScanAssessment, ScanBaseline, ScanCheckpointInfo,
    ScanCheckpointStage, ScanCheckpointWriter, ScanStateFile, assess_partial_scan,
    clear_scan_checkpoint, expected_min_dcim_subfolders, load_scan_baseline,
    load_scan_checkpoint_full, load_scan_checkpoint_info, save_scan_baseline,
};
pub use keep_alive::{
    DriveKeepAliveGuard, KEEPALIVE_FILENAME, WakeLockGuard, is_keepalive_file_name,
    ping_backup_drive,
};
pub use scanner::{
    BackupIndex, diff_and_classify_files, get_lock_file_path, handle_crash_recovery,
    index_backup_directory,
};
pub use skip_list::{
    add_skip_entry, clear_skip_entries, get_skip_list_path, load_skip_list, remove_skip_entry,
    save_skip_list,
};
pub use transfer::{
    append_troubleshooting_hint, execute_sync, is_destination_unavailable_error,
    is_fatal_disk_error, is_incomplete_transfer_error, is_recoverable_wpd_error,
    should_reopen_session,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FileClassification {
    #[serde(rename = "NEW")]
    New,
    #[serde(rename = "MISMATCH")]
    Mismatch,
    #[serde(rename = "VERIFIED_IGNORED")]
    VerifiedIgnored,
    #[serde(rename = "SKIPPED")]
    Skipped,
    #[serde(rename = "ERROR")]
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScannedFile {
    pub object_id: String,
    pub relative_path: String,
    pub filename: String,
    pub size: u64,
    pub status: FileClassification,
    pub target_relative_path: String,
    pub existing_size: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ScanSummary {
    pub total_iphone_files: usize,
    pub total_backup_files: usize,
    pub new_count: usize,
    pub mismatch_count: usize,
    pub verified_ignored_count: usize,
    pub skipped_count: usize,
    #[serde(default)]
    pub error_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScanProgressPayload {
    pub stage: String,
    pub message: String,
    pub current: usize,
    pub total: usize,
    pub percent: u8,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScanResult {
    pub files: Vec<ScannedFile>,
    pub summary: ScanSummary,
    pub skip_list: Vec<String>,
    /// Relative paths of files whose incomplete transfers were cleaned up on startup
    /// (crash recovery). These files will appear as NEW in the scan and can be re-synced.
    pub recovered_files: Vec<String>,
    /// Whether the configured backup directory existed on disk during indexing.
    #[serde(default = "default_true")]
    pub backup_dir_exists: bool,
    /// Number of entries inside the backup directory that could not be read during indexing.
    #[serde(default)]
    pub backup_read_errors: usize,
    /// Number of non-root media folders traversed on the device.
    #[serde(default)]
    pub folders_scanned: usize,
    /// Number of direct child folders discovered inside `DCIM`.
    #[serde(default)]
    pub dcim_subfolders: usize,
    /// Non-fatal warnings encountered during device scanning or backup indexing.
    #[serde(default)]
    pub scan_warnings: Vec<String>,
    /// True when discovered files or folders dropped far below expected baselines.
    #[serde(default)]
    pub is_partial_scan: bool,
    /// Previous non-partial file count recorded for this device, if any.
    #[serde(default)]
    pub previous_scan_files: Option<usize>,
    /// Previous non-partial folder count recorded for this device, if any.
    #[serde(default)]
    pub previous_scan_folders: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncProgressPayload {
    pub current_file_index: usize,
    pub total_files: usize,
    pub filename: String,
    pub relative_path: String,
    pub bytes_copied: u64,
    pub total_bytes: u64,
    pub status: String, // "copying", "completed", "skipped", "error", "aborted"
    pub speed_bytes_sec: f64,
    pub error: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct CopyingLockInfo {
    pub relative_path: String,
    pub target_path: String,
    pub timestamp: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupFileInfo {
    pub actual_relative_path: String,
    pub size: u64,
}

pub struct SyncController {
    pub abort_or_skip_flag: Arc<AtomicBool>,
    pub cancel_sync_flag: Arc<AtomicBool>,
}

impl SyncController {
    pub fn new() -> Self {
        Self {
            abort_or_skip_flag: Arc::new(AtomicBool::new(false)),
            cancel_sync_flag: Arc::new(AtomicBool::new(false)),
        }
    }
}

impl Default for SyncController {
    fn default() -> Self {
        Self::new()
    }
}

pub fn normalize_rel_path(p: &str) -> String {
    p.replace('\\', "/").trim_start_matches('/').to_string()
}

/// Validates that a relative destination path contains only normal path segments
/// and cannot traverse outside the backup root directory.
pub fn is_safe_relative_path(rel_path: &str) -> bool {
    let trimmed = rel_path.trim();
    if trimmed.is_empty() {
        return false;
    }
    let mut has_component = false;
    for comp in Path::new(trimmed).components() {
        match comp {
            Component::Normal(_) => has_component = true,
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return false,
        }
    }
    has_component
}

pub fn remove_part_file(target_path: &Path) {
    let part = crate::wpd::get_part_path(target_path);
    if part.exists() {
        let _ = fs::remove_file(&part);
    }
    let legacy_part = target_path.with_extension(format!(
        "{}.part",
        target_path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
    ));
    if legacy_part != part && legacy_part.exists() {
        let _ = fs::remove_file(&legacy_part);
    }
}

/// Compute `_new` variant for a relative path, e.g.:
/// "DCIM/100APPLE/IMG_1234.HEIC" -> "DCIM/100APPLE/IMG_1234_new.HEIC"
pub fn get_new_variant_rel_path(rel_path: &str) -> String {
    let path = Path::new(rel_path);
    let parent = path.parent().unwrap_or_else(|| Path::new(""));
    let file_stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    let extension = path.extension().and_then(|s| s.to_str());

    let new_filename = match extension {
        Some(ext) => format!("{}_new.{}", file_stem, ext),
        None => format!("{}_new", file_stem),
    };

    if parent.as_os_str().is_empty() {
        new_filename
    } else {
        format!(
            "{}/{}",
            normalize_rel_path(&parent.to_string_lossy()),
            new_filename
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_new_variant_and_normalization() {
        assert_eq!(
            normalize_rel_path("\\DCIM\\100APPLE\\IMG_1234.HEIC"),
            "DCIM/100APPLE/IMG_1234.HEIC"
        );
        assert_eq!(
            get_new_variant_rel_path("DCIM/100APPLE/IMG_1234.HEIC"),
            "DCIM/100APPLE/IMG_1234_new.HEIC"
        );
    }

    #[test]
    fn test_is_safe_relative_path() {
        assert!(is_safe_relative_path("DCIM/100APPLE/IMG_0001.JPG"));
        assert!(is_safe_relative_path("IMG_0001.JPG"));
        assert!(!is_safe_relative_path(""));
        assert!(!is_safe_relative_path("   "));
        assert!(!is_safe_relative_path("../secret.txt"));
        assert!(!is_safe_relative_path("DCIM/../../secret.txt"));
        assert!(!is_safe_relative_path("/abs/path.jpg"));
        assert!(!is_safe_relative_path("C:\\Windows\\System32\\cmd.exe"));
    }
}
