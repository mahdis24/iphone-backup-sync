pub mod sync;
pub mod wpd;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::sync::{
    DriveKeepAliveGuard, FileClassification, ScanBaseline, ScanCheckpointInfo, ScanCheckpointStage,
    ScanCheckpointWriter, ScanProgressPayload, ScanResult, ScannedFile, SyncController,
    SyncProgressPayload, WakeLockGuard, assess_partial_scan, clear_scan_checkpoint,
    expected_min_dcim_subfolders, load_scan_baseline, load_scan_checkpoint_full,
    load_scan_checkpoint_info, save_scan_baseline,
};
use crate::wpd::{DeviceInfo, ScanFilesOutcome, ScanResumeSeed};

/// Shared application state managed by Tauri.
pub struct AppState {
    /// Controller holding thread-safe flags for skipping or cancelling transfers.
    pub controller: SyncController,
    /// Mutex serializing state transitions between scan and sync startup checks.
    pub op_lock: Mutex<()>,
    /// Atomic flag indicating whether a synchronization batch is currently active.
    pub is_syncing: Arc<AtomicBool>,
    /// Atomic flag indicating whether an MTP device scan is currently in progress.
    pub is_scanning: Arc<AtomicBool>,
    /// Atomic flag to request cancellation of the current device scan.
    pub cancel_scan_flag: Arc<AtomicBool>,
}

/// RAII guard for background scan tasks ensuring `is_scanning` is always cleared.
struct ScanTaskGuard {
    is_scanning: Arc<AtomicBool>,
}

impl Drop for ScanTaskGuard {
    fn drop(&mut self) {
        self.is_scanning.store(false, Ordering::Release);
    }
}

/// RAII guard for background sync tasks ensuring `is_syncing` is always cleared
/// and an `aborted` event is emitted if the task exits abnormally (e.g. panic).
struct SyncTaskGuard {
    app_handle: AppHandle,
    is_syncing: Arc<AtomicBool>,
    total_files: usize,
    finished: bool,
}

impl SyncTaskGuard {
    fn mark_finished(&mut self) {
        self.finished = true;
    }
}

impl Drop for SyncTaskGuard {
    fn drop(&mut self) {
        if !self.finished {
            let _ = self.app_handle.emit(
                "sync-progress",
                SyncProgressPayload {
                    current_file_index: 0,
                    total_files: self.total_files,
                    filename: String::new(),
                    relative_path: String::new(),
                    bytes_copied: 0,
                    total_bytes: 0,
                    status: "aborted".to_string(),
                    speed_bytes_sec: 0.0,
                    error: Some("Synchronization stopped due to an unexpected error.".to_string()),
                },
            );
        }
        self.is_syncing.store(false, Ordering::Release);
    }
}

fn get_storage_dir(app: &AppHandle) -> PathBuf {
    let dir = app
        .path()
        .app_data_dir()
        .unwrap_or_else(|_| PathBuf::from("."));
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// Enumerates connected Windows Portable Devices (WPD), classifies each device,
/// and prioritizes Apple / iPhone devices ahead of external storage volumes.
#[tauri::command]
async fn get_devices() -> Result<Vec<DeviceInfo>, String> {
    tokio::task::spawn_blocking(wpd::get_connected_devices)
        .await
        .map_err(|e| format!("Task join error: {}", e))?
}

#[allow(clippy::too_many_arguments)]
fn run_device_scan_phase(
    app_handle: &AppHandle,
    storage_dir: &Path,
    device_id: &str,
    cancel_scan_flag: &AtomicBool,
    seed: Option<ScanResumeSeed>,
    baseline: Option<&ScanBaseline>,
    mut writer: ScanCheckpointWriter,
) -> Result<ScanFilesOutcome, String> {
    let initial_count = seed.as_ref().map_or(0, |s| s.files.len());
    let connect_msg = if initial_count > 0 {
        format!(
            "Reopening session with device (resuming from {} files)...",
            initial_count
        )
    } else {
        "Opening session with device...".to_string()
    };

    let _ = app_handle.emit(
        "scan-progress",
        ScanProgressPayload {
            stage: "connecting".to_string(),
            message: connect_msg,
            current: initial_count,
            total: 0,
            percent: 5,
        },
    );

    let device_guard = wpd::open_device(device_id)?;

    if cancel_scan_flag.load(Ordering::Relaxed) {
        return Err("Scan cancelled by user".to_string());
    }

    let _ = app_handle.emit(
        "scan-progress",
        ScanProgressPayload {
            stage: "enumerating".to_string(),
            message: if initial_count > 0 {
                format!(
                    "Resuming device media scan ({} files already saved)...",
                    initial_count
                )
            } else {
                "Scanning device media storage...".to_string()
            },
            current: initial_count,
            total: 0,
            percent: 10,
        },
    );

    let mut count = initial_count;
    let mut last_emit = std::time::Instant::now();

    let scan_outcome = wpd::scan_files_resumable(
        device_id,
        device_guard,
        cancel_scan_flag,
        seed,
        expected_min_dcim_subfolders(baseline),
        |folder_or_path, maybe_file| {
            if maybe_file.is_some() {
                count += 1;
            }
            if last_emit.elapsed().as_millis() >= 60 || count.is_multiple_of(20) {
                last_emit = std::time::Instant::now();
                let msg = match maybe_file {
                    Some(_) => format!("Scanning device media... ({} files found)", count),
                    None => format!(
                        "Scanning folder: {} ({} files found)",
                        folder_or_path, count
                    ),
                };
                let pct = 10u8
                    .saturating_add(std::cmp::min(25, (count as f64 / 150.0).round() as u8))
                    .min(35);
                let _ = app_handle.emit(
                    "scan-progress",
                    ScanProgressPayload {
                        stage: "enumerating".to_string(),
                        message: msg,
                        current: count,
                        total: 0,
                        percent: pct,
                    },
                );
            }
        },
        |update| {
            if !update.new_files.is_empty() {
                writer.append_files(update.new_files)?;
            }
            writer.commit_progress(
                update.pending_folders,
                update.folders_scanned,
                update.dcim_subfolders,
                update.skipped_unreadable_objects,
                update.warnings,
                update.force_save,
            )
        },
    )?;

    let pre_backup_assessment = assess_partial_scan(
        scan_outcome.files.len(),
        scan_outcome.folders_scanned,
        0,
        baseline,
    );
    if pre_backup_assessment.is_partial {
        // Close scan_files.jsonl before removing checkpoint files on Windows.
        drop(writer);
        let _ = clear_scan_checkpoint(storage_dir);
    } else {
        writer.mark_device_scan_complete(
            scan_outcome.folders_scanned,
            scan_outcome.dcim_subfolders,
            scan_outcome.skipped_unreadable_objects,
            &scan_outcome.warnings,
        )?;
    }

    Ok(scan_outcome)
}

/// Returns metadata for an existing scan checkpoint if one is present on disk.
#[tauri::command]
fn get_scan_checkpoint(app: AppHandle) -> Result<Option<ScanCheckpointInfo>, String> {
    let storage_dir = get_storage_dir(&app);
    Ok(load_scan_checkpoint_info(&storage_dir))
}

/// Clears any persisted scan checkpoint from disk.
#[tauri::command]
fn discard_scan_checkpoint(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    if state.is_scanning.load(Ordering::Acquire) {
        return Err("Cannot discard scan checkpoint while a scan is in progress".to_string());
    }
    let storage_dir = get_storage_dir(&app);
    clear_scan_checkpoint(&storage_dir)
}

/// Persists user-confirmed scan counts as the device baseline so subsequent scans
/// compare against this library size instead of the cumulative backup total.
#[tauri::command]
fn confirm_scan_baseline(
    app: AppHandle,
    state: State<'_, AppState>,
    device_id: String,
    files_count: usize,
    folders_scanned: usize,
    dcim_subfolders: usize,
) -> Result<(), String> {
    if device_id.trim().is_empty() {
        return Err("No device selected".to_string());
    }
    if files_count == 0 {
        return Err("Cannot save a scan baseline with 0 files".to_string());
    }
    if state.is_scanning.load(Ordering::Acquire) {
        return Err("Cannot save scan baseline while a scan is in progress".to_string());
    }
    let storage_dir = get_storage_dir(&app);
    save_scan_baseline(
        &storage_dir,
        &device_id,
        files_count,
        folders_scanned,
        dcim_subfolders,
    )
}

/// Scans the selected device recursively (or resumes a saved checkpoint) and computes diff
/// classification against the backup folder.
#[tauri::command]
async fn scan_device(
    app: AppHandle,
    state: State<'_, AppState>,
    device_id: String,
    device_name: Option<String>,
    backup_dir: String,
    resume: Option<bool>,
    keep_drive_awake: Option<bool>,
) -> Result<ScanResult, String> {
    if device_id.trim().is_empty() {
        return Err("No device selected".to_string());
    }
    if backup_dir.trim().is_empty() {
        return Err("Backup directory path cannot be empty".to_string());
    }

    {
        let _guard = state
            .op_lock
            .lock()
            .map_err(|_| "Internal state lock poisoned".to_string())?;
        if state.is_scanning.load(Ordering::Acquire) {
            return Err("A scan is already in progress".to_string());
        }
        if state.is_syncing.load(Ordering::Acquire) {
            return Err("Cannot start a scan while synchronization is in progress".to_string());
        }
        state.is_scanning.store(true, Ordering::Release);
        state.cancel_scan_flag.store(false, Ordering::Release);
    }

    let scan_guard = ScanTaskGuard {
        is_scanning: state.is_scanning.clone(),
    };
    let cancel_scan_flag = state.cancel_scan_flag.clone();
    let storage_dir = get_storage_dir(&app);
    let trimmed_backup_dir = backup_dir.trim().to_string();
    let backup_path = PathBuf::from(&trimmed_backup_dir);
    let dev_name = device_name.unwrap_or_default();
    let resume_mode = resume.unwrap_or(false);
    let keep_awake = keep_drive_awake.unwrap_or(true);
    let app_handle = app.clone();

    let res = tokio::task::spawn_blocking(move || {
        let _scan_guard = scan_guard;
        let _com = wpd::ComGuard::new();
        let _wake_lock = WakeLockGuard::acquire(keep_awake);
        let _drive_keepalive = DriveKeepAliveGuard::start(backup_path.clone(), keep_awake);
        let baseline = load_scan_baseline(&storage_dir, &device_id);

        let scan_outcome = if resume_mode {
            match load_scan_checkpoint_full(&storage_dir)? {
                Some(loaded) => {
                    if loaded.state.device_id != device_id {
                        return Err(format!(
                            "Saved scan checkpoint belongs to \"{}\" rather than the selected device. Start a fresh scan or select the original device.",
                            if loaded.state.device_name.is_empty() {
                                &loaded.state.device_id
                            } else {
                                &loaded.state.device_name
                            }
                        ));
                    }
                    if loaded.state.stage == ScanCheckpointStage::DeviceScanComplete {
                        ScanFilesOutcome {
                            files: loaded.files,
                            folders_scanned: loaded.state.folders_scanned,
                            dcim_subfolders: loaded.state.dcim_subfolders,
                            skipped_unreadable_objects: loaded.state.skipped_unreadable_objects,
                            warnings: loaded.state.warnings,
                        }
                    } else {
                        let seed = ScanResumeSeed {
                            files: loaded.files.clone(),
                            pending_folders: loaded.state.pending_folders.clone(),
                            folders_scanned: loaded.state.folders_scanned,
                            dcim_subfolders: loaded.state.dcim_subfolders,
                            skipped_unreadable_objects: loaded.state.skipped_unreadable_objects,
                            warnings: loaded.state.warnings.clone(),
                        };
                        let writer = ScanCheckpointWriter::from_loaded(
                            &storage_dir,
                            loaded,
                            &dev_name,
                            &trimmed_backup_dir,
                        )?;
                        run_device_scan_phase(
                            &app_handle,
                            &storage_dir,
                            &device_id,
                            &cancel_scan_flag,
                            Some(seed),
                            baseline.as_ref(),
                            writer,
                        )?
                    }
                }
                None => {
                    let writer = ScanCheckpointWriter::new_fresh(
                        &storage_dir,
                        &device_id,
                        &dev_name,
                        &trimmed_backup_dir,
                    )?;
                    run_device_scan_phase(
                        &app_handle,
                        &storage_dir,
                        &device_id,
                        &cancel_scan_flag,
                        None,
                        baseline.as_ref(),
                        writer,
                    )?
                }
            }
        } else {
            let writer = ScanCheckpointWriter::new_fresh(
                &storage_dir,
                &device_id,
                &dev_name,
                &trimmed_backup_dir,
            )?;
            run_device_scan_phase(
                &app_handle,
                &storage_dir,
                &device_id,
                &cancel_scan_flag,
                None,
                baseline.as_ref(),
                writer,
            )?
        };

        if cancel_scan_flag.load(Ordering::Relaxed) {
            return Err("Scan cancelled by user".to_string());
        }

        let _ = app_handle.emit(
            "scan-progress",
            ScanProgressPayload {
                stage: "indexing".to_string(),
                message: "Indexing local backup directory...".to_string(),
                current: 0,
                total: 0,
                percent: 35,
            },
        );

        let mut last_idx_emit = std::time::Instant::now();
        let backup_index =
            sync::index_backup_directory(&backup_path, &cancel_scan_flag, |idx_count| {
                if last_idx_emit.elapsed().as_millis() >= 60 {
                    last_idx_emit = std::time::Instant::now();
                    let pct = 35u8
                        .saturating_add(std::cmp::min(28, (idx_count as f64 / 800.0).round() as u8))
                        .min(63);
                    let _ = app_handle.emit(
                        "scan-progress",
                        ScanProgressPayload {
                            stage: "indexing".to_string(),
                            message: format!(
                                "Indexing local backup directory ({} files scanned)...",
                                idx_count
                            ),
                            current: idx_count,
                            total: 0,
                            percent: pct,
                        },
                    );
                }
            })?;

        if cancel_scan_flag.load(Ordering::Relaxed) {
            return Err("Scan cancelled by user".to_string());
        }

        let total_iphone = scan_outcome.files.len();
        let _ = app_handle.emit(
            "scan-progress",
            ScanProgressPayload {
                stage: "classifying".to_string(),
                message: format!("Comparing {} device files with backup...", total_iphone),
                current: 0,
                total: total_iphone,
                percent: 65,
            },
        );

        let mut last_cls_emit = std::time::Instant::now();
        let mut scan_result = sync::diff_and_classify_files(
            &scan_outcome.files,
            &backup_index.entries,
            &storage_dir,
            &cancel_scan_flag,
            |curr, tot| {
                if last_cls_emit.elapsed().as_millis() >= 60 || curr == tot {
                    last_cls_emit = std::time::Instant::now();
                    let pct = if tot > 0 {
                        65u8.saturating_add(((curr as f64 / tot as f64) * 33.0).round() as u8)
                            .min(98)
                    } else {
                        98
                    };
                    let _ = app_handle.emit(
                        "scan-progress",
                        ScanProgressPayload {
                            stage: "classifying".to_string(),
                            message: format!("Comparing files: {} / {} ({}%)", curr, tot, pct),
                            current: curr,
                            total: tot,
                            percent: pct,
                        },
                    );
                }
            },
        )?;

        let assessment = assess_partial_scan(
            scan_outcome.files.len(),
            scan_outcome.folders_scanned,
            backup_index.entries.len(),
            baseline.as_ref(),
        );

        if assessment.is_partial {
            let _ = clear_scan_checkpoint(&storage_dir);
        } else if !scan_outcome.files.is_empty() {
            let _ = save_scan_baseline(
                &storage_dir,
                &device_id,
                scan_outcome.files.len(),
                scan_outcome.folders_scanned,
                scan_outcome.dcim_subfolders,
            );
        }

        scan_result.backup_dir_exists = backup_index.dir_exists;
        scan_result.backup_read_errors = backup_index.read_errors;
        scan_result.folders_scanned = scan_outcome.folders_scanned;
        scan_result.dcim_subfolders = scan_outcome.dcim_subfolders;
        scan_result.scan_warnings = scan_outcome.warnings;
        scan_result.is_partial_scan = assessment.is_partial;
        scan_result.previous_scan_files = assessment.previous_scan_files;
        scan_result.previous_scan_folders = assessment.previous_scan_folders;

        let (progress_stage, progress_message) = if assessment.is_partial {
            (
                "incomplete",
                format!(
                    "Scan incomplete: only {} files discovered.",
                    scan_outcome.files.len()
                ),
            )
        } else {
            (
                "completed",
                format!(
                    "Scan complete: {} files discovered.",
                    scan_outcome.files.len()
                ),
            )
        };

        let _ = app_handle.emit(
            "scan-progress",
            ScanProgressPayload {
                stage: progress_stage.to_string(),
                message: progress_message,
                current: scan_outcome.files.len(),
                total: scan_outcome.files.len(),
                percent: 100,
            },
        );

        Ok(scan_result)
    })
    .await;

    match res {
        Ok(inner_res) => inner_res,
        Err(e) => Err(format!("Scan task failed: {}", e)),
    }
}

/// Starts background synchronization for the pending files.
#[tauri::command]
async fn start_sync(
    app: AppHandle,
    state: State<'_, AppState>,
    device_id: String,
    backup_dir: String,
    files: Vec<ScannedFile>,
    keep_drive_awake: Option<bool>,
) -> Result<(), String> {
    if device_id.trim().is_empty() {
        return Err("No device selected".to_string());
    }
    if backup_dir.trim().is_empty() {
        return Err("Backup directory path cannot be empty".to_string());
    }

    // Filter before acquiring the lock so an empty queue fails fast cleanly.
    let pending_files: Vec<ScannedFile> = files
        .into_iter()
        .filter(|f| {
            f.status == FileClassification::New
                || f.status == FileClassification::Mismatch
                || f.status == FileClassification::Error
        })
        .collect();

    if pending_files.is_empty() {
        return Err("No pending files to sync".to_string());
    }

    {
        let _guard = state
            .op_lock
            .lock()
            .map_err(|_| "Internal state lock poisoned".to_string())?;
        if state.is_syncing.load(Ordering::Acquire) {
            return Err("Sync is already running".to_string());
        }
        if state.is_scanning.load(Ordering::Acquire) {
            return Err("Cannot start synchronization while a scan is in progress".to_string());
        }
        state.is_syncing.store(true, Ordering::Release);
        state
            .controller
            .cancel_sync_flag
            .store(false, Ordering::Release);
        state
            .controller
            .abort_or_skip_flag
            .store(false, Ordering::Release);
    }

    let controller = SyncController {
        abort_or_skip_flag: state.controller.abort_or_skip_flag.clone(),
        cancel_sync_flag: state.controller.cancel_sync_flag.clone(),
    };
    let storage_dir = get_storage_dir(&app);
    let backup_path = PathBuf::from(backup_dir.trim());
    let keep_awake = keep_drive_awake.unwrap_or(true);
    let app_handle = app.clone();
    let total_files = pending_files.len();
    let sync_guard = SyncTaskGuard {
        app_handle: app.clone(),
        is_syncing: state.is_syncing.clone(),
        total_files,
        finished: false,
    };

    tokio::task::spawn_blocking(move || {
        let mut sync_guard = sync_guard;
        let _com = wpd::ComGuard::new();
        let _wake_lock = WakeLockGuard::acquire(keep_awake);
        let _drive_keepalive = DriveKeepAliveGuard::start(backup_path.clone(), keep_awake);
        let result = sync::execute_sync(
            &device_id,
            &backup_path,
            &storage_dir,
            &pending_files,
            &controller,
            |progress| {
                let _ = app_handle.emit("sync-progress", progress);
            },
        );
        // If execute_sync returned Err (e.g. the initial device open failed before the
        // main transfer loop, so no terminal event was emitted), emit an aborted event
        // now so the frontend can reset its UI state correctly.
        if let Err(err) = result {
            let _ = app_handle.emit(
                "sync-progress",
                SyncProgressPayload {
                    current_file_index: 0,
                    total_files,
                    filename: String::new(),
                    relative_path: String::new(),
                    bytes_copied: 0,
                    total_bytes: 0,
                    status: "aborted".to_string(),
                    speed_bytes_sec: 0.0,
                    error: Some(err),
                },
            );
        }
        sync_guard.mark_finished();
    });

    Ok(())
}

/// Signals the active transfer loop to immediately skip the current file.
#[tauri::command]
fn skip_current_file(state: State<'_, AppState>) -> Result<(), String> {
    state
        .controller
        .abort_or_skip_flag
        .store(true, Ordering::Relaxed);
    Ok(())
}

/// Cancels the entire synchronization process.
#[tauri::command]
fn cancel_sync(state: State<'_, AppState>) -> Result<(), String> {
    state
        .controller
        .cancel_sync_flag
        .store(true, Ordering::Relaxed);
    state
        .controller
        .abort_or_skip_flag
        .store(true, Ordering::Relaxed);
    Ok(())
}

/// Retrieves the persisted blacklist/skip list.
#[tauri::command]
fn get_skip_list(app: AppHandle) -> Result<Vec<String>, String> {
    let storage_dir = get_storage_dir(&app);
    let set = sync::load_skip_list(&storage_dir);
    let mut list: Vec<String> = set.into_iter().collect();
    list.sort();
    Ok(list)
}

/// Adds a specific relative path to the blacklist/skip list.
#[tauri::command]
fn add_to_skip_list(app: AppHandle, relative_path: String) -> Result<Vec<String>, String> {
    let storage_dir = get_storage_dir(&app);
    sync::add_skip_entry(&storage_dir, &relative_path)
}

/// Removes a specific relative path from the blacklist/skip list.
#[tauri::command]
fn remove_from_skip_list(app: AppHandle, relative_path: String) -> Result<Vec<String>, String> {
    let storage_dir = get_storage_dir(&app);
    sync::remove_skip_entry(&storage_dir, &relative_path)
}

/// Clears all entries from the blacklist/skip list.
#[tauri::command]
fn clear_skip_list(app: AppHandle) -> Result<Vec<String>, String> {
    let storage_dir = get_storage_dir(&app);
    sync::clear_skip_entries(&storage_dir)
}

/// Signals the active scan task to immediately cancel.
#[tauri::command]
fn cancel_scan(state: State<'_, AppState>) -> Result<(), String> {
    state.cancel_scan_flag.store(true, Ordering::Relaxed);
    Ok(())
}

/// Application entry point configuring Tauri plugins, state, and handlers.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app_state = AppState {
        controller: SyncController::new(),
        op_lock: Mutex::new(()),
        is_syncing: Arc::new(AtomicBool::new(false)),
        is_scanning: Arc::new(AtomicBool::new(false)),
        cancel_scan_flag: Arc::new(AtomicBool::new(false)),
    };

    tauri::Builder::default()
        .manage(app_state)
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            get_devices,
            get_scan_checkpoint,
            discard_scan_checkpoint,
            confirm_scan_baseline,
            scan_device,
            cancel_scan,
            start_sync,
            skip_current_file,
            cancel_sync,
            get_skip_list,
            add_to_skip_list,
            remove_from_skip_list,
            clear_skip_list,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
