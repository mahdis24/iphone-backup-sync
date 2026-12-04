use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::wpd::stream_file_to_disk;

use super::{
    CopyingLockInfo, ScannedFile, SyncController, SyncProgressPayload, add_skip_entry,
    get_lock_file_path, is_safe_relative_path, remove_part_file,
};

const SESSION_REOPEN_DELAY_MS: u64 = 250;
const MAX_EAGER_SESSION_REOPENS: usize = 3;
const PERIODIC_REOPEN_INTERVAL: usize = 25;

/// Returns `true` when a destination filesystem error indicates out-of-space
/// or a fatal storage condition where retrying remaining files cannot succeed.
pub fn is_fatal_disk_error(err: &str) -> bool {
    let lower = err.to_ascii_lowercase();
    lower.contains("disk full")
        || lower.contains("os error 112")
        || lower.contains("os error 39")
        || lower.contains("not enough space")
}

/// Returns `true` when an error indicates a stream stopped before delivering `expected_size` bytes.
pub fn is_incomplete_transfer_error(err: &str) -> bool {
    err.to_ascii_lowercase().contains("incomplete transfer")
}

/// Appends an actionable iPhone/USB troubleshooting hint to known error classes.
pub fn append_troubleshooting_hint(err: String, consecutive_session_errors: usize) -> String {
    if err.contains("hint:") {
        return err;
    }
    let lower = err.to_ascii_lowercase();
    if is_incomplete_transfer_error(&lower) {
        format!(
            "{} (hint: on iPhone go to Settings > Photos > Transfer to Mac or PC and select 'Keep Originals' to avoid HEIC-to-JPG size mismatches)",
            err
        )
    } else if consecutive_session_errors >= MAX_EAGER_SESSION_REOPENS
        && lower.contains("0x8007065d")
    {
        format!(
            "{} (hint: ensure iCloud 'Download and Keep Originals' is enabled, 'Transfer to Mac or PC' is 'Keep Originals', and try a direct USB port)",
            err
        )
    } else {
        err
    }
}

/// Returns `true` when a WPD/MTP error may stem from a stale object ID,
/// wedged MTP session, or transient device communication fault.
pub fn is_recoverable_wpd_error(err: &str) -> bool {
    let lower = err.to_ascii_lowercase();
    lower.contains("0x8007065d")
        || lower.contains("0x8007001f")
        || lower.contains("0x80070015")
        || lower.contains("0x8007001e")
        || lower.contains("0x800700aa")
        || lower.contains("0x80070490")
        || lower.contains("failed to get device content")
        || lower.contains("failed to get iportabledeviceresources")
        || lower.contains("stream read error")
        || lower.contains("incomplete transfer")
        || lower.contains("device session is unavailable")
}

/// Limits full session reopens when many consecutive files fail identically,
/// recovering immediately for transient glitches without stalling huge queues.
pub fn should_reopen_session(consecutive_errors: usize) -> bool {
    consecutive_errors > 0
        && (consecutive_errors <= MAX_EAGER_SESSION_REOPENS
            || consecutive_errors.is_multiple_of(PERIODIC_REOPEN_INTERVAL))
}

fn interruptible_sleep(duration_ms: u64, controller: &SyncController) {
    let step_ms = 50;
    let mut elapsed = 0;
    while elapsed < duration_ms {
        if controller.abort_or_skip_flag.load(Ordering::Relaxed)
            || controller.cancel_sync_flag.load(Ordering::Relaxed)
        {
            break;
        }
        let chunk = std::cmp::min(step_ms, duration_ms - elapsed);
        std::thread::sleep(std::time::Duration::from_millis(chunk));
        elapsed += chunk;
    }
}

#[allow(clippy::too_many_arguments)]
fn stream_with_progress<F>(
    device: &crate::wpd::WpdDeviceGuard,
    object_id: &str,
    dest_path: &Path,
    file_item: &ScannedFile,
    index: usize,
    total_files: usize,
    abort_flag: &AtomicBool,
    last_copy_emit: &mut Option<std::time::Instant>,
    on_progress: &mut F,
) -> Result<(), String>
where
    F: FnMut(SyncProgressPayload),
{
    stream_file_to_disk(
        device,
        object_id,
        dest_path,
        file_item.size,
        abort_flag,
        |copied, total, speed| {
            *last_copy_emit = Some(std::time::Instant::now());
            on_progress(SyncProgressPayload {
                current_file_index: index + 1,
                total_files,
                filename: file_item.filename.clone(),
                relative_path: file_item.relative_path.clone(),
                bytes_copied: copied,
                total_bytes: total,
                status: "copying".to_string(),
                speed_bytes_sec: speed,
                error: None,
            });
            Ok(())
        },
    )
}

pub fn execute_sync<F>(
    device_pnp_id: &str,
    backup_dir: &Path,
    storage_dir: &Path,
    files_to_sync: &[ScannedFile],
    controller: &SyncController,
    mut on_progress: F,
) -> Result<(), String>
where
    F: FnMut(SyncProgressPayload),
{
    // Connect to device
    let mut device: Option<crate::wpd::WpdDeviceGuard> =
        Some(crate::wpd::open_device(device_pnp_id)?);

    let total_files = files_to_sync.len();
    let lock_path = get_lock_file_path(storage_dir);
    let mut was_cancelled = false;
    let mut fatal_abort_error: Option<String> = None;
    let mut consecutive_session_errors: usize = 0;
    let mut repeated_incomplete_mismatches: usize = 0;
    let mut last_copy_emit: Option<std::time::Instant> = None;

    for (index, file_item) in files_to_sync.iter().enumerate() {
        if controller.cancel_sync_flag.load(Ordering::Relaxed) {
            was_cancelled = true;
            break;
        }

        // Reset the per-file skip flag
        controller
            .abort_or_skip_flag
            .store(false, Ordering::Relaxed);

        if !is_safe_relative_path(&file_item.target_relative_path) {
            on_progress(SyncProgressPayload {
                current_file_index: index + 1,
                total_files,
                filename: file_item.filename.clone(),
                relative_path: file_item.relative_path.clone(),
                bytes_copied: 0,
                total_bytes: file_item.size,
                status: "error".to_string(),
                speed_bytes_sec: 0.0,
                error: Some(format!(
                    "Unsafe target relative path rejected: {}",
                    file_item.target_relative_path
                )),
            });
            continue;
        }

        let dest_path = backup_dir.join(&file_item.target_relative_path);

        // Write current_copying.tmp lock file
        let lock_info = CopyingLockInfo {
            relative_path: file_item.relative_path.clone(),
            target_path: dest_path.to_string_lossy().to_string(),
            timestamp: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
        };

        if let Ok(lock_json) = serde_json::to_string(&lock_info) {
            let _ = fs::write(&lock_path, lock_json);
        }

        // Throttle initial "copying" events across rapid small files so IPC queues never back up
        if last_copy_emit.is_none_or(|t| t.elapsed().as_millis() >= 100) {
            last_copy_emit = Some(std::time::Instant::now());
            on_progress(SyncProgressPayload {
                current_file_index: index + 1,
                total_files,
                filename: file_item.filename.clone(),
                relative_path: file_item.relative_path.clone(),
                bytes_copied: 0,
                total_bytes: file_item.size,
                status: "copying".to_string(),
                speed_bytes_sec: 0.0,
                error: None,
            });
        }

        let mut active_obj_id = file_item.object_id.clone();
        let mut stream_res = match device.as_ref() {
            Some(dev) => stream_with_progress(
                dev,
                &active_obj_id,
                &dest_path,
                file_item,
                index,
                total_files,
                &controller.abort_or_skip_flag,
                &mut last_copy_emit,
                &mut on_progress,
            ),
            None => Err("Device session is unavailable".to_string()),
        };

        // If transfer failed due to a recoverable WPD/MTP error, reset the WPD session
        // (closing the old handle first) and/or resolve a fresh object ID before retrying.
        // Skip redundant session reopens/re-downloads once repeated "Incomplete transfer"
        // retries are confirmed deterministic (e.g. iOS HEIC-to-JPG transcoding size mismatch).
        let is_incomplete = stream_res
            .as_ref()
            .err()
            .is_some_and(|e| is_incomplete_transfer_error(e));
        let skip_deterministic_retry =
            is_incomplete && repeated_incomplete_mismatches >= MAX_EAGER_SESSION_REOPENS;

        if !skip_deterministic_retry
            && let Err(ref err) = stream_res
            && !controller.abort_or_skip_flag.load(Ordering::Relaxed)
            && !controller.cancel_sync_flag.load(Ordering::Relaxed)
            && is_recoverable_wpd_error(err)
        {
            let initial_err = err.clone();
            consecutive_session_errors += 1;
            let mut reopened = false;

            if should_reopen_session(consecutive_session_errors) {
                drop(device.take());
                interruptible_sleep(SESSION_REOPEN_DELAY_MS, controller);

                if !controller.abort_or_skip_flag.load(Ordering::Relaxed)
                    && !controller.cancel_sync_flag.load(Ordering::Relaxed)
                    && let Ok(new_dev) = crate::wpd::open_device(device_pnp_id)
                {
                    device = Some(new_dev);
                    reopened = true;
                }
            }

            if let Some(ref dev) = device
                && !controller.abort_or_skip_flag.load(Ordering::Relaxed)
                && !controller.cancel_sync_flag.load(Ordering::Relaxed)
            {
                let mut resolved_new_id = false;
                if (reopened || consecutive_session_errors <= MAX_EAGER_SESSION_REOPENS)
                    && let Ok(Some(fresh_id)) = crate::wpd::find_object_id_by_path(
                        dev,
                        &file_item.relative_path,
                        &controller.abort_or_skip_flag,
                    )
                    && fresh_id != active_obj_id
                {
                    active_obj_id = fresh_id;
                    resolved_new_id = true;
                }

                if reopened || resolved_new_id {
                    stream_res = stream_with_progress(
                        dev,
                        &active_obj_id,
                        &dest_path,
                        file_item,
                        index,
                        total_files,
                        &controller.abort_or_skip_flag,
                        &mut last_copy_emit,
                        &mut on_progress,
                    );
                    if is_incomplete
                        && !controller.abort_or_skip_flag.load(Ordering::Relaxed)
                        && !controller.cancel_sync_flag.load(Ordering::Relaxed)
                    {
                        if let Err(ref retry_err) = stream_res
                            && *retry_err == initial_err
                        {
                            repeated_incomplete_mismatches += 1;
                        } else {
                            repeated_incomplete_mismatches = 0;
                        }
                    }
                }
            }
        }

        // Always clean up lock file after file finishes, fails, or cancels
        let _ = fs::remove_file(&lock_path);

        match stream_res {
            Ok(()) => {
                consecutive_session_errors = 0;
                on_progress(SyncProgressPayload {
                    current_file_index: index + 1,
                    total_files,
                    filename: file_item.filename.clone(),
                    relative_path: file_item.relative_path.clone(),
                    bytes_copied: file_item.size,
                    total_bytes: file_item.size,
                    status: "completed".to_string(),
                    speed_bytes_sec: 0.0,
                    error: None,
                });
                // If user cancelled while the final rename was completing, report the
                // completed file first and then stop before starting the next file.
                if controller.cancel_sync_flag.load(Ordering::Relaxed) {
                    was_cancelled = true;
                    break;
                }
            }
            Err(err) => {
                remove_part_file(&dest_path);

                // Check if user requested cancellation of the whole sync
                if controller.cancel_sync_flag.load(Ordering::Relaxed) {
                    was_cancelled = true;
                    // DO NOT add to skip list! This was a stop/cancel, not a skip.
                    break;
                }

                let is_skipped = err.contains("Aborted")
                    || controller.abort_or_skip_flag.load(Ordering::Relaxed);
                if is_skipped {
                    // User explicitly skipped this file (via shortcut or Skip Current button)
                    let _ = add_skip_entry(storage_dir, &file_item.relative_path);

                    on_progress(SyncProgressPayload {
                        current_file_index: index + 1,
                        total_files,
                        filename: file_item.filename.clone(),
                        relative_path: file_item.relative_path.clone(),
                        bytes_copied: 0,
                        total_bytes: file_item.size,
                        status: "skipped".to_string(),
                        speed_bytes_sec: 0.0,
                        error: Some("Skipped by user".to_string()),
                    });
                } else {
                    let is_disk_full = is_fatal_disk_error(&err);
                    let final_err = append_troubleshooting_hint(err, consecutive_session_errors);

                    on_progress(SyncProgressPayload {
                        current_file_index: index + 1,
                        total_files,
                        filename: file_item.filename.clone(),
                        relative_path: file_item.relative_path.clone(),
                        bytes_copied: 0,
                        total_bytes: file_item.size,
                        status: "error".to_string(),
                        speed_bytes_sec: 0.0,
                        error: Some(final_err.clone()),
                    });

                    if is_disk_full {
                        fatal_abort_error = Some(format!(
                            "{} (Sync stopped automatically because the destination disk is full)",
                            final_err
                        ));
                        break;
                    }
                }
            }
        }
    }

    // Always emit a terminal batch event so the frontend knows the process has definitely finished
    let (terminal_status, terminal_error) = if let Some(fatal_err) = fatal_abort_error {
        ("aborted".to_string(), Some(fatal_err))
    } else if was_cancelled {
        (
            "aborted".to_string(),
            Some("Sync stopped by user".to_string()),
        )
    } else {
        ("finished".to_string(), None)
    };

    on_progress(SyncProgressPayload {
        current_file_index: total_files,
        total_files,
        filename: String::new(),
        relative_path: String::new(),
        bytes_copied: 0,
        total_bytes: 0,
        status: terminal_status,
        speed_bytes_sec: 0.0,
        error: terminal_error,
    });

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_recoverable_wpd_error() {
        assert!(is_recoverable_wpd_error(
            "Failed to get file stream for o54CA: Die angegebenen Daten haben den falschen Typ. (0x8007065D)"
        ));
        assert!(is_recoverable_wpd_error("some error 0x8007065d"));
        assert!(is_recoverable_wpd_error("Device fault 0x8007001F"));
        assert!(is_recoverable_wpd_error("Not ready 0x80070015"));
        assert!(is_recoverable_wpd_error("Stream read error: E_FAIL"));
        assert!(is_recoverable_wpd_error(
            "Incomplete transfer: received 10 of 20 bytes"
        ));

        assert!(!is_recoverable_wpd_error("Disk write error: Access denied"));
        assert!(!is_recoverable_wpd_error("Aborted by user"));
    }

    #[test]
    fn test_is_fatal_disk_error() {
        assert!(is_fatal_disk_error(
            "Disk full (Disk write error): There is not enough space on the disk. (os error 112)"
        ));
        assert!(is_fatal_disk_error("Write failed (os error 39)"));
        assert!(is_fatal_disk_error(
            "Disk write error: There is not enough space on the disk."
        ));
        assert!(!is_fatal_disk_error("Stream read error: 0x8007065D"));
        assert!(!is_fatal_disk_error("Aborted by user"));
    }

    #[test]
    fn test_should_reopen_session_backoff_schedule() {
        assert!(!should_reopen_session(0));
        assert!(should_reopen_session(1));
        assert!(should_reopen_session(2));
        assert!(should_reopen_session(3));
        assert!(!should_reopen_session(4));
        assert!(!should_reopen_session(24));
        assert!(should_reopen_session(25));
        assert!(!should_reopen_session(26));
        assert!(should_reopen_session(50));
    }

    #[test]
    fn test_append_troubleshooting_hint() {
        let incomplete = append_troubleshooting_hint(
            "Incomplete transfer: received 2221739 of 2477009 bytes (stream terminated prematurely)"
                .to_string(),
            0,
        );
        assert!(incomplete.contains("Keep Originals"));
        assert!(incomplete.contains("hint:"));

        let wpd_err = append_troubleshooting_hint(
            "Failed to get file stream for o1: (0x8007065D)".to_string(),
            MAX_EAGER_SESSION_REOPENS,
        );
        assert!(wpd_err.contains("Download and Keep Originals"));

        let disk_err =
            append_troubleshooting_hint("Disk write error: Access denied".to_string(), 5);
        assert_eq!(disk_err, "Disk write error: Access denied");
    }
}
