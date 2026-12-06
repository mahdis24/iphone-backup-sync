use std::collections::HashSet;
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
const STATE_SAVE_INTERVAL: Duration = Duration::from_secs(1);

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
        skipped_unreadable_objects: usize,
        warnings: &[String],
    ) -> Result<(), String> {
        self.files_writer
            .flush()
            .map_err(|e| format!("Failed to flush scan checkpoint log: {}", e))?;

        self.state.stage = ScanCheckpointStage::DeviceScanComplete;
        self.state.pending_folders.clear();
        self.state.folders_scanned = folders_scanned;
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
                .commit_progress(&remaining, 3, 1, &["warn".to_string()], true)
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
                .mark_device_scan_complete(4, 1, &["warn".to_string()])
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
}
