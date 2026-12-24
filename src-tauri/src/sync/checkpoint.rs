use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::wpd::{DeviceFile, PendingFolder};

use super::normalize_rel_path;

pub const SCAN_CHECKPOINT_VERSION: u32 = 1;
const SCAN_STATE_FILENAME: &str = "scan_state.json";
const SCAN_STATE_TMP_FILENAME: &str = "scan_state.json.tmp";
const SCAN_FILES_FILENAME: &str = "scan_files.jsonl";
const SCAN_BASELINES_FILENAME: &str = "scan_baselines.json";
const SCAN_BASELINES_TMP_FILENAME: &str = "scan_baselines.json.tmp";
const STATE_SAVE_INTERVAL: Duration = Duration::from_secs(1);
const PARTIAL_SCAN_MIN_FILE_BASELINE: usize = 500;
const PARTIAL_SCAN_MIN_FOLDER_BASELINE: usize = 10;
const PARTIAL_SCAN_THRESHOLD_PCT: usize = 80;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScanCheckpointStage {
    InProgress,
    DeviceScanComplete,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScanStateFile {
    pub version: u32,
    pub device_id: String,
    pub device_name: String,
    pub backup_dir: String,
    pub stage: ScanCheckpointStage,
    pub pending_folders: Vec<PendingFolder>,
    pub folders_scanned: usize,
    #[serde(default)]
    pub dcim_subfolders: usize,
    pub skipped_unreadable_objects: usize,
    pub warnings: Vec<String>,
    pub files_count: usize,
    pub updated_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScanCheckpointInfo {
    pub device_id: String,
    pub device_name: String,
    pub backup_dir: String,
    pub stage: ScanCheckpointStage,
    pub files_count: usize,
    pub folders_scanned: usize,
    pub pending_folders_count: usize,
    pub updated_at: u64,
}

#[derive(Debug, Clone)]
pub struct LoadedScanCheckpoint {
    pub state: ScanStateFile,
    pub files: Vec<DeviceFile>,
}

/// Persisted baseline metrics from the latest complete, non-partial scan of a device.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanBaseline {
    pub files_count: usize,
    pub folders_scanned: usize,
    #[serde(default)]
    pub dcim_subfolders: usize,
    pub updated_at: u64,
}

/// Result of comparing a completed scan against prior device and backup counts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PartialScanAssessment {
    pub is_partial: bool,
    pub previous_scan_files: Option<usize>,
    pub previous_scan_folders: Option<usize>,
    pub dropped_below_prev_files: bool,
    pub dropped_below_prev_folders: bool,
    pub dropped_below_backup_files: bool,
}

pub fn get_scan_state_path(storage_dir: &Path) -> PathBuf {
    storage_dir.join(SCAN_STATE_FILENAME)
}

pub fn get_scan_files_path(storage_dir: &Path) -> PathBuf {
    storage_dir.join(SCAN_FILES_FILENAME)
}

fn current_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// Removes any persisted scan state and discovered-files log.
pub fn clear_scan_checkpoint(storage_dir: &Path) -> Result<(), String> {
    for path in [
        get_scan_state_path(storage_dir),
        storage_dir.join(SCAN_STATE_TMP_FILENAME),
        get_scan_files_path(storage_dir),
    ] {
        if path.exists() {
            fs::remove_file(&path).map_err(|e| format!("Failed to remove {:?}: {}", path, e))?;
        }
    }
    Ok(())
}

fn read_scan_state_file(storage_dir: &Path) -> Option<ScanStateFile> {
    let state_path = get_scan_state_path(storage_dir);
    let raw = fs::read_to_string(&state_path).ok()?;
    let parsed: ScanStateFile = serde_json::from_str(&raw).ok()?;
    if parsed.version != SCAN_CHECKPOINT_VERSION || parsed.device_id.trim().is_empty() {
        return None;
    }
    Some(parsed)
}

/// Returns lightweight metadata for an existing scan checkpoint without loading `scan_files.jsonl`.
pub fn load_scan_checkpoint_info(storage_dir: &Path) -> Option<ScanCheckpointInfo> {
    let state = read_scan_state_file(storage_dir)?;
    if state.stage == ScanCheckpointStage::InProgress
        && state.files_count == 0
        && state.folders_scanned == 0
    {
        return None;
    }
    let files_path = get_scan_files_path(storage_dir);
    if (state.files_count > 0 || state.stage == ScanCheckpointStage::DeviceScanComplete)
        && !files_path.exists()
    {
        return None;
    }
    Some(ScanCheckpointInfo {
        device_id: state.device_id,
        device_name: state.device_name,
        backup_dir: state.backup_dir,
        stage: state.stage,
        files_count: state.files_count,
        folders_scanned: state.folders_scanned,
        pending_folders_count: state.pending_folders.len(),
        updated_at: state.updated_at,
    })
}

/// Loads the full scan state and deduplicated discovered files from disk.
/// Any truncated trailing JSONL line left by an unexpected power loss is ignored safely.
pub fn load_scan_checkpoint_full(
    storage_dir: &Path,
) -> Result<Option<LoadedScanCheckpoint>, String> {
    let Some(mut state) = read_scan_state_file(storage_dir) else {
        return Ok(None);
    };

    let files_path = get_scan_files_path(storage_dir);
    let mut files = Vec::with_capacity(state.files_count);
    let mut seen_paths = HashSet::with_capacity(state.files_count);

    if files_path.exists() {
        let file = File::open(&files_path)
            .map_err(|e| format!("Failed to open scan checkpoint files log: {}", e))?;
        let reader = BufReader::new(file);
        for line_res in reader.lines() {
            let Ok(line) = line_res else {
                break;
            };
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(item) = serde_json::from_str::<DeviceFile>(trimmed) else {
                // Ignore a partially written trailing line after a hard crash.
                continue;
            };
            let key = normalize_rel_path(&item.relative_path).to_lowercase();
            if !key.is_empty() && seen_paths.insert(key) {
                files.push(item);
            }
        }
    } else if state.stage == ScanCheckpointStage::DeviceScanComplete || state.files_count > 0 {
        return Ok(None);
    }

    state.files_count = files.len();
    Ok(Some(LoadedScanCheckpoint { state, files }))
}

fn save_scan_state_atomic(storage_dir: &Path, state: &ScanStateFile) -> Result<(), String> {
    fs::create_dir_all(storage_dir)
        .map_err(|e| format!("Failed to create checkpoint directory: {}", e))?;
    let tmp_path = storage_dir.join(SCAN_STATE_TMP_FILENAME);
    let final_path = get_scan_state_path(storage_dir);
    let json = serde_json::to_string(state).map_err(|e| e.to_string())?;
    fs::write(&tmp_path, json)
        .map_err(|e| format!("Failed to write temporary scan state: {}", e))?;
    fs::rename(&tmp_path, &final_path).map_err(|e| {
        let _ = fs::remove_file(&tmp_path);
        format!("Failed to finalize scan state: {}", e)
    })
}

fn normalize_baseline_key(device_id: &str) -> String {
    device_id.trim().to_ascii_lowercase()
}

fn read_scan_baselines_map(storage_dir: &Path) -> HashMap<String, ScanBaseline> {
    let path = storage_dir.join(SCAN_BASELINES_FILENAME);
    let Ok(raw) = fs::read_to_string(&path) else {
        return HashMap::new();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

/// Loads the last known non-partial scan baseline for `device_id`, if any exists.
pub fn load_scan_baseline(storage_dir: &Path, device_id: &str) -> Option<ScanBaseline> {
    let key = normalize_baseline_key(device_id);
    if key.is_empty() {
        return None;
    }
    read_scan_baselines_map(storage_dir).remove(&key)
}

/// Persists a non-partial scan baseline for `device_id` atomically on disk.
pub fn save_scan_baseline(
    storage_dir: &Path,
    device_id: &str,
    files_count: usize,
    folders_scanned: usize,
    dcim_subfolders: usize,
) -> Result<(), String> {
    let key = normalize_baseline_key(device_id);
    if key.is_empty() || files_count == 0 {
        return Ok(());
    }
    fs::create_dir_all(storage_dir)
        .map_err(|e| format!("Failed to create baseline directory: {}", e))?;
    let mut map = read_scan_baselines_map(storage_dir);
    map.insert(
        key,
        ScanBaseline {
            files_count,
            folders_scanned,
            dcim_subfolders,
            updated_at: current_epoch_secs(),
        },
    );
    let tmp_path = storage_dir.join(SCAN_BASELINES_TMP_FILENAME);
    let final_path = storage_dir.join(SCAN_BASELINES_FILENAME);
    let json = serde_json::to_string(&map).map_err(|e| e.to_string())?;
    fs::write(&tmp_path, json)
        .map_err(|e| format!("Failed to write temporary scan baseline: {}", e))?;
    fs::rename(&tmp_path, &final_path).map_err(|e| {
        let _ = fs::remove_file(&tmp_path);
        format!("Failed to finalize scan baseline: {}", e)
    })
}

/// Returns the minimum expected `DCIM` child count (80% of baseline) when a large library
/// was previously scanned cleanly.
pub fn expected_min_dcim_subfolders(baseline: Option<&ScanBaseline>) -> Option<usize> {
    baseline
        .filter(|b| b.dcim_subfolders >= PARTIAL_SCAN_MIN_FOLDER_BASELINE)
        .map(|b| b.dcim_subfolders.saturating_mul(PARTIAL_SCAN_THRESHOLD_PCT) / 100)
}

/// Compares discovered file and folder counts against prior baselines and backup totals
/// to flag suspected iOS MTP / Windows WPD partial scans.
pub fn assess_partial_scan(
    files_count: usize,
    folders_scanned: usize,
    total_backup_files: usize,
    baseline: Option<&ScanBaseline>,
) -> PartialScanAssessment {
    let previous_scan_files = baseline.map(|b| b.files_count).filter(|&c| c > 0);
    let previous_scan_folders = baseline.map(|b| b.folders_scanned).filter(|&c| c > 0);
    let has_baseline = previous_scan_files.is_some();

    let dropped_below_prev_files = previous_scan_files.is_some_and(|prev| {
        prev >= PARTIAL_SCAN_MIN_FILE_BASELINE
            && files_count.saturating_mul(100) < prev.saturating_mul(PARTIAL_SCAN_THRESHOLD_PCT)
    });
    let dropped_below_prev_folders = previous_scan_folders.is_some_and(|prev| {
        prev >= PARTIAL_SCAN_MIN_FOLDER_BASELINE
            && folders_scanned > 0
            && folders_scanned.saturating_mul(100) < prev.saturating_mul(PARTIAL_SCAN_THRESHOLD_PCT)
    });
    // Only compare against total backup size when the device does not yet have an
    // established scan baseline; users who delete backed-up photos from their iPhone
    // legitimately drop below the cumulative backup count.
    let dropped_below_backup_files = !has_baseline
        && total_backup_files >= PARTIAL_SCAN_MIN_FILE_BASELINE
        && files_count.saturating_mul(100)
            < total_backup_files.saturating_mul(PARTIAL_SCAN_THRESHOLD_PCT);

    PartialScanAssessment {
        is_partial: dropped_below_prev_files
            || dropped_below_prev_folders
            || dropped_below_backup_files,
        previous_scan_files,
        previous_scan_folders,
        dropped_below_prev_files,
        dropped_below_prev_folders,
        dropped_below_backup_files,
    }
}

/// Incrementally persists discovered device files and DFS folder checkpoints during scanning.
pub struct ScanCheckpointWriter {
    storage_dir: PathBuf,
    files_writer: BufWriter<File>,
    state: ScanStateFile,
    seen_paths: HashSet<String>,
    last_state_save: Instant,
}

impl ScanCheckpointWriter {
    pub fn new_fresh(
        storage_dir: &Path,
        device_id: &str,
        device_name: &str,
        backup_dir: &str,
    ) -> Result<Self, String> {
        fs::create_dir_all(storage_dir)
            .map_err(|e| format!("Failed to create checkpoint directory: {}", e))?;
        clear_scan_checkpoint(storage_dir)?;

        let files_file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(get_scan_files_path(storage_dir))
            .map_err(|e| format!("Failed to create scan checkpoint log: {}", e))?;

        let state = ScanStateFile {
            version: SCAN_CHECKPOINT_VERSION,
            device_id: device_id.to_string(),
            device_name: device_name.to_string(),
            backup_dir: backup_dir.to_string(),
            stage: ScanCheckpointStage::InProgress,
            pending_folders: vec![PendingFolder {
                object_id: "DEVICE".to_string(),
                rel_path: String::new(),
                raw_path: Vec::new(),
                is_device_root: true,
                needs_id_refresh: false,
            }],
            folders_scanned: 0,
            dcim_subfolders: 0,
            skipped_unreadable_objects: 0,
            warnings: Vec::new(),
            files_count: 0,
            updated_at: current_epoch_secs(),
        };
        save_scan_state_atomic(storage_dir, &state)?;

        Ok(Self {
            storage_dir: storage_dir.to_path_buf(),
            files_writer: BufWriter::new(files_file),
            state,
            seen_paths: HashSet::new(),
            last_state_save: Instant::now(),
        })
    }

    pub fn from_loaded(
        storage_dir: &Path,
        mut loaded: LoadedScanCheckpoint,
        device_name: &str,
        backup_dir: &str,
    ) -> Result<Self, String> {
        fs::create_dir_all(storage_dir)
            .map_err(|e| format!("Failed to create checkpoint directory: {}", e))?;

        let files_file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(get_scan_files_path(storage_dir))
            .map_err(|e| format!("Failed to open scan checkpoint log for append: {}", e))?;

        let mut seen_paths = HashSet::with_capacity(loaded.files.len());
        for f in &loaded.files {
            let key = normalize_rel_path(&f.relative_path).to_lowercase();
            if !key.is_empty() {
                seen_paths.insert(key);
            }
        }

        if !device_name.trim().is_empty() {
            loaded.state.device_name = device_name.to_string();
        }
        loaded.state.backup_dir = backup_dir.to_string();
        loaded.state.stage = ScanCheckpointStage::InProgress;
        loaded.state.files_count = loaded.files.len();
        loaded.state.updated_at = current_epoch_secs();
        save_scan_state_atomic(storage_dir, &loaded.state)?;

        Ok(Self {
            storage_dir: storage_dir.to_path_buf(),
            files_writer: BufWriter::new(files_file),
            state: loaded.state,
            seen_paths,
            last_state_save: Instant::now(),
        })
    }

    pub fn append_files(&mut self, files: &[DeviceFile]) -> Result<usize, String> {
        let mut added = 0usize;
        for item in files {
            let key = normalize_rel_path(&item.relative_path).to_lowercase();
            if key.is_empty() || !self.seen_paths.insert(key) {
                continue;
            }
            let line = serde_json::to_string(item).map_err(|e| e.to_string())?;
            writeln!(self.files_writer, "{}", line)
                .map_err(|e| format!("Failed to append to scan checkpoint log: {}", e))?;
            added += 1;
        }
        if added > 0 {
            self.files_writer
                .flush()
                .map_err(|e| format!("Failed to flush scan checkpoint log: {}", e))?;
            self.state.files_count = self.seen_paths.len();
        }
        Ok(added)
    }

    pub fn commit_progress(
        &mut self,
        pending_folders: &[PendingFolder],
        folders_scanned: usize,
        dcim_subfolders: usize,
        skipped_unreadable_objects: usize,
        warnings: &[String],
        force: bool,
    ) -> Result<(), String> {
        self.files_writer
            .flush()
            .map_err(|e| format!("Failed to flush scan checkpoint log: {}", e))?;

        if !force && self.last_state_save.elapsed() < STATE_SAVE_INTERVAL {
            return Ok(());
        }

        self.state.stage = ScanCheckpointStage::InProgress;
        self.state.pending_folders = pending_folders.to_vec();
        self.state.folders_scanned = folders_scanned;
        self.state.dcim_subfolders = dcim_subfolders;
        self.state.skipped_unreadable_objects = skipped_unreadable_objects;
        self.state.warnings = warnings.to_vec();
        self.state.files_count = self.seen_paths.len();
        self.state.updated_at = current_epoch_secs();

        save_scan_state_atomic(&self.storage_dir, &self.state)?;
        self.last_state_save = Instant::now();
        Ok(())
    }

    pub fn mark_device_scan_complete(
        &mut self,
        folders_scanned: usize,
        dcim_subfolders: usize,
        skipped_unreadable_objects: usize,
        warnings: &[String],
    ) -> Result<(), String> {
        self.files_writer
            .flush()
            .map_err(|e| format!("Failed to flush scan checkpoint log: {}", e))?;

        self.state.stage = ScanCheckpointStage::DeviceScanComplete;
        self.state.pending_folders.clear();
        self.state.folders_scanned = folders_scanned;
        self.state.dcim_subfolders = dcim_subfolders;
        self.state.skipped_unreadable_objects = skipped_unreadable_objects;
        self.state.warnings = warnings.to_vec();
        self.state.files_count = self.seen_paths.len();
        self.state.updated_at = current_epoch_secs();

        save_scan_state_atomic(&self.storage_dir, &self.state)?;
        self.last_state_save = Instant::now();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "iphone_backup_sync_{}_{}",
            name,
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn test_checkpoint_append_resume_dedup_and_truncated_line_recovery() {
        let dir = test_temp_dir("checkpoint_resume");

        {
            let mut writer =
                ScanCheckpointWriter::new_fresh(&dir, "dev-1", "My iPhone", "E:\\Backup").unwrap();
            // Empty initial checkpoint with 0 files and 0 folders is not treated as resumable yet.
            assert!(load_scan_checkpoint_info(&dir).is_none());

            let batch1 = vec![
                DeviceFile {
                    object_id: "o1".to_string(),
                    relative_path: "DCIM/100APPLE/IMG_0001.JPG".to_string(),
                    filename: "IMG_0001.JPG".to_string(),
                    size: 100,
                },
                DeviceFile {
                    object_id: "o2".to_string(),
                    relative_path: "DCIM/100APPLE/IMG_0002.JPG".to_string(),
                    filename: "IMG_0002.JPG".to_string(),
                    size: 200,
                },
            ];
            assert_eq!(writer.append_files(&batch1).unwrap(), 2);
            // Duplicate path in batch is ignored
            assert_eq!(writer.append_files(&batch1[..1]).unwrap(), 0);

            let remaining = vec![PendingFolder {
                object_id: "f2".to_string(),
                rel_path: "DCIM/101APPLE".to_string(),
                raw_path: vec![
                    "Internal Storage".to_string(),
                    "DCIM".to_string(),
                    "101APPLE".to_string(),
                ],
                is_device_root: false,
                needs_id_refresh: false,
            }];
            writer
                .commit_progress(&remaining, 3, 2, 1, &["warn".to_string()], true)
                .unwrap();
        }

        // Simulate a partial trailing write from crash
        let mut raw_file = OpenOptions::new()
            .append(true)
            .open(get_scan_files_path(&dir))
            .unwrap();
        writeln!(raw_file, "{{\"object_id\":\"corrupt\"").unwrap();

        let info = load_scan_checkpoint_info(&dir).unwrap();
        assert_eq!(info.stage, ScanCheckpointStage::InProgress);
        assert_eq!(info.files_count, 2);
        assert_eq!(info.pending_folders_count, 1);

        let loaded = load_scan_checkpoint_full(&dir).unwrap().unwrap();
        assert_eq!(loaded.files.len(), 2);
        assert_eq!(loaded.state.pending_folders.len(), 1);
        assert_eq!(loaded.state.folders_scanned, 3);

        {
            let mut writer =
                ScanCheckpointWriter::from_loaded(&dir, loaded, "My iPhone", "E:\\Backup").unwrap();
            let batch2 = vec![
                // Duplicate from interrupted folder should be ignored
                DeviceFile {
                    object_id: "o2_new".to_string(),
                    relative_path: "dcim/100apple/img_0002.jpg".to_string(),
                    filename: "IMG_0002.JPG".to_string(),
                    size: 200,
                },
                DeviceFile {
                    object_id: "o3".to_string(),
                    relative_path: "DCIM/101APPLE/IMG_0003.JPG".to_string(),
                    filename: "IMG_0003.JPG".to_string(),
                    size: 300,
                },
            ];
            assert_eq!(writer.append_files(&batch2).unwrap(), 1);
            writer
                .mark_device_scan_complete(4, 2, 1, &["warn".to_string()])
                .unwrap();
        }

        let complete_info = load_scan_checkpoint_info(&dir).unwrap();
        assert_eq!(complete_info.stage, ScanCheckpointStage::DeviceScanComplete);
        assert_eq!(complete_info.files_count, 3);
        assert_eq!(complete_info.pending_folders_count, 0);

        clear_scan_checkpoint(&dir).unwrap();
        assert!(load_scan_checkpoint_info(&dir).is_none());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_scan_baseline_persistence_and_partial_assessment() {
        let dir = test_temp_dir("scan_baseline");

        save_scan_baseline(&dir, "USB\\VID_05AC&PID_12A8\\123", 119_563, 145, 144).unwrap();
        let loaded = load_scan_baseline(&dir, "usb\\vid_05ac&pid_12a8\\123").unwrap();
        assert_eq!(loaded.files_count, 119_563);
        assert_eq!(loaded.folders_scanned, 145);
        assert_eq!(loaded.dcim_subfolders, 144);
        assert_eq!(expected_min_dcim_subfolders(Some(&loaded)), Some(115));

        // Matches the reported partial scan (~30,219 files / 49 folders vs ~119.5k / 145)
        let partial = assess_partial_scan(30_219, 49, 119_580, Some(&loaded));
        assert!(partial.is_partial);
        assert!(partial.dropped_below_prev_files);
        assert!(partial.dropped_below_prev_folders);
        assert!(!partial.dropped_below_backup_files);
        assert_eq!(partial.previous_scan_files, Some(119_563));
        assert_eq!(partial.previous_scan_folders, Some(145));

        // Backup-only mismatch (e.g. first scan on a different USB port / fresh PC)
        let backup_only_partial = assess_partial_scan(30_219, 49, 119_580, None);
        assert!(backup_only_partial.is_partial);
        assert!(!backup_only_partial.dropped_below_prev_files);
        assert!(backup_only_partial.dropped_below_backup_files);

        // User-confirmed baseline overrides cumulative backup file count after deletions on phone
        save_scan_baseline(&dir, "USB\\VID_05AC&PID_12A8\\123", 6_202, 45, 44).unwrap();
        let confirmed = load_scan_baseline(&dir, "usb\\vid_05ac&pid_12a8\\123").unwrap();
        let post_delete_scan = assess_partial_scan(6_202, 45, 23_743, Some(&confirmed));
        assert!(!post_delete_scan.is_partial);
        assert!(!post_delete_scan.dropped_below_backup_files);

        // Subsequent MTP truncation still triggers against the confirmed lower baseline
        let truncated_after_confirm = assess_partial_scan(2_000, 15, 23_743, Some(&confirmed));
        assert!(truncated_after_confirm.is_partial);
        assert!(truncated_after_confirm.dropped_below_prev_files);
        assert!(truncated_after_confirm.dropped_below_prev_folders);
        assert!(!truncated_after_confirm.dropped_below_backup_files);

        // Normal full scan with newly added files passes cleanly
        let complete = assess_partial_scan(119_620, 146, 119_580, Some(&loaded));
        assert!(!complete.is_partial);

        // Small library below minimum baseline thresholds does not false-trigger
        let small_baseline = ScanBaseline {
            files_count: 200,
            folders_scanned: 4,
            dcim_subfolders: 3,
            updated_at: 1,
        };
        assert_eq!(expected_min_dcim_subfolders(Some(&small_baseline)), None);
        assert!(!assess_partial_scan(100, 2, 200, Some(&small_baseline)).is_partial);

        let _ = fs::remove_dir_all(&dir);
    }
}
