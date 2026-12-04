use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use walkdir::WalkDir;

use crate::wpd::DeviceFile;

use super::{
    BackupFileInfo, CopyingLockInfo, FileClassification, ScanResult, ScanSummary, ScannedFile,
    get_new_variant_rel_path, load_skip_list, normalize_rel_path, remove_part_file,
};

pub fn get_lock_file_path(storage_dir: &Path) -> PathBuf {
    storage_dir.join("current_copying.tmp")
}

pub fn handle_crash_recovery(storage_dir: &Path) -> Option<String> {
    let lock_path = get_lock_file_path(storage_dir);
    if let Ok(content) = fs::read_to_string(&lock_path) {
        if let Ok(info) = serde_json::from_str::<CopyingLockInfo>(&content) {
            let norm_path = normalize_rel_path(&info.relative_path);

            // Clean up any incomplete partial file
            let target = PathBuf::from(&info.target_path);
            remove_part_file(&target);

            // Remove the lock file
            let _ = fs::remove_file(&lock_path);

            // Note: DO NOT add to skip_list! An interrupted transfer should NOT
            // blacklist the user's photo from future syncs.
            return Some(norm_path);
        }
        let _ = fs::remove_file(&lock_path);
    }
    None
}

pub fn index_backup_directory<F>(
    backup_dir: &Path,
    cancel_flag: &AtomicBool,
    mut on_progress: F,
) -> Result<HashMap<String, BackupFileInfo>, String>
where
    F: FnMut(usize),
{
    let mut map = HashMap::new();
    if !backup_dir.exists() {
        return Ok(map);
    }

    let mut count = 0;
    for entry in WalkDir::new(backup_dir).into_iter().filter_map(|e| e.ok()) {
        if cancel_flag.load(Ordering::Relaxed) {
            return Err("Scan cancelled by user".to_string());
        }
        if !entry.file_type().is_file() {
            continue;
        }
        if let (Ok(rel), Ok(meta)) = (entry.path().strip_prefix(backup_dir), entry.metadata()) {
            let norm = normalize_rel_path(&rel.to_string_lossy());
            // Ignore incomplete .part fragments
            if norm.to_ascii_lowercase().ends_with(".part") {
                continue;
            }
            let lower = norm.to_lowercase();
            map.insert(
                lower,
                BackupFileInfo {
                    actual_relative_path: norm,
                    size: meta.len(),
                },
            );
            count += 1;
            if count % 200 == 0 {
                on_progress(count);
            }
        }
    }
    on_progress(count);

    Ok(map)
}

pub fn diff_and_classify_files<F>(
    iphone_files: &[DeviceFile],
    backup_index: &HashMap<String, BackupFileInfo>,
    storage_dir: &Path,
    cancel_flag: &AtomicBool,
    mut on_progress: F,
) -> Result<ScanResult, String>
where
    F: FnMut(usize, usize),
{
    // Check crash recovery first; collect any path that was cleaned up for user feedback.
    let mut recovered_files = Vec::new();
    if let Some(recovered) = handle_crash_recovery(storage_dir) {
        recovered_files.push(recovered);
    }

    let skip_set = load_skip_list(storage_dir);

    let mut scanned_files = Vec::with_capacity(iphone_files.len());
    let mut summary = ScanSummary {
        total_iphone_files: iphone_files.len(),
        total_backup_files: backup_index.len(),
        ..Default::default()
    };

    let total = iphone_files.len();

    for (idx, item) in iphone_files.iter().enumerate() {
        if cancel_flag.load(Ordering::Relaxed) {
            return Err("Scan cancelled by user".to_string());
        }

        if (idx + 1) % 100 == 0 || idx + 1 == total {
            on_progress(idx + 1, total);
        }

        let norm_rel = normalize_rel_path(&item.relative_path);
        let in_skip = skip_set.contains(&norm_rel.to_lowercase());

        let lower_rel = norm_rel.to_lowercase();
        let existing_entry = backup_index.get(&lower_rel);
        let existing_size = existing_entry.map(|e| e.size);

        let (status, target_rel_path) = match existing_entry {
            None => {
                // Case 1: Relative path does not exist in backup -> NEW
                if in_skip {
                    summary.skipped_count += 1;
                    (FileClassification::Skipped, norm_rel.clone())
                } else {
                    summary.new_count += 1;
                    (FileClassification::New, norm_rel.clone())
                }
            }
            Some(existing) => {
                if existing.size == item.size {
                    // Exact same size already exists in backup (case-insensitive match)
                    summary.verified_ignored_count += 1;
                    (
                        FileClassification::VerifiedIgnored,
                        existing.actual_relative_path.clone(),
                    )
                } else {
                    // Size differs.
                    // Check if a `_new` variant (e.g. IMG_1234_new.HEIC)
                    // already exists in the same backup folder with the EXACT same byte size as the iPhone file.
                    let new_variant_rel = get_new_variant_rel_path(&norm_rel);
                    let lower_variant = new_variant_rel.to_lowercase();
                    let variant_entry = backup_index.get(&lower_variant);

                    if let Some(v_info) = variant_entry
                        && v_info.size == item.size
                    {
                        // Verified _new variant already exists with exact same size -> ignore/skip completely
                        summary.verified_ignored_count += 1;
                        (
                            FileClassification::VerifiedIgnored,
                            v_info.actual_relative_path.clone(),
                        )
                    } else if in_skip {
                        summary.skipped_count += 1;
                        (FileClassification::Skipped, new_variant_rel)
                    } else {
                        summary.mismatch_count += 1;
                        (FileClassification::Mismatch, new_variant_rel)
                    }
                }
            }
        };

        scanned_files.push(ScannedFile {
            object_id: item.object_id.clone(),
            relative_path: norm_rel,
            filename: item.filename.clone(),
            size: item.size,
            status,
            target_relative_path: target_rel_path,
            existing_size,
        });
    }

    let mut skip_list: Vec<String> = skip_set.into_iter().collect();
    skip_list.sort();

    Ok(ScanResult {
        files: scanned_files,
        summary,
        skip_list,
        recovered_files,
    })
}

#[cfg(test)]
mod tests {
    use super::super::{add_skip_entry, remove_skip_entry};
    use super::*;

    #[test]
    fn test_diff_and_classify_files() {
        let temp_dir =
            std::env::temp_dir().join(format!("iphone_backup_sync_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp_dir);
        fs::create_dir_all(&temp_dir).unwrap();

        let iphone_files = vec![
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
            DeviceFile {
                object_id: "o3".to_string(),
                relative_path: "DCIM/100APPLE/IMG_0003.JPG".to_string(),
                filename: "IMG_0003.JPG".to_string(),
                size: 300,
            },
        ];

        let mut backup_index = HashMap::new();
        backup_index.insert(
            "dcim/100apple/img_0001.jpg".to_string(),
            BackupFileInfo {
                actual_relative_path: "DCIM/100APPLE/IMG_0001.JPG".to_string(),
                size: 100,
            },
        );
        backup_index.insert(
            "dcim/100apple/img_0002.jpg".to_string(),
            BackupFileInfo {
                actual_relative_path: "DCIM/100APPLE/IMG_0002.JPG".to_string(),
                size: 150,
            },
        );

        let cancel = AtomicBool::new(false);
        let result =
            diff_and_classify_files(&iphone_files, &backup_index, &temp_dir, &cancel, |_, _| {})
                .unwrap();

        assert_eq!(result.summary.verified_ignored_count, 1);
        assert_eq!(result.summary.mismatch_count, 1);
        assert_eq!(result.summary.new_count, 1);
        assert_eq!(
            result.files[1].target_relative_path,
            "DCIM/100APPLE/IMG_0002_new.JPG"
        );
        assert!(result.recovered_files.is_empty());

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_skip_list_case_insensitive_and_crash_recovery() {
        let temp_dir = std::env::temp_dir().join(format!(
            "iphone_backup_sync_skip_recovery_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&temp_dir);
        fs::create_dir_all(&temp_dir).unwrap();

        // Add mixed-case path and confirm case-insensitive lookup & removal
        let added = add_skip_entry(&temp_dir, "\\DCIM\\100APPLE\\IMG_SKIP.JPG").unwrap();
        assert_eq!(added, vec!["dcim/100apple/img_skip.jpg".to_string()]);

        // Simulate crash recovery lock + .part file
        let target_file = temp_dir.join("DCIM/100APPLE/IMG_CRASH.JPG");
        fs::create_dir_all(target_file.parent().unwrap()).unwrap();
        let part_file = crate::wpd::get_part_path(&target_file);
        fs::write(&part_file, b"partial").unwrap();
        let lock_info = CopyingLockInfo {
            relative_path: "DCIM/100APPLE/IMG_CRASH.JPG".to_string(),
            target_path: target_file.to_string_lossy().to_string(),
            timestamp: 12345,
        };
        fs::write(
            get_lock_file_path(&temp_dir),
            serde_json::to_string(&lock_info).unwrap(),
        )
        .unwrap();

        let iphone_files = vec![
            DeviceFile {
                object_id: "o1".to_string(),
                relative_path: "DCIM/100APPLE/IMG_SKIP.JPG".to_string(),
                filename: "IMG_SKIP.JPG".to_string(),
                size: 100,
            },
            DeviceFile {
                object_id: "o2".to_string(),
                relative_path: "DCIM/100APPLE/IMG_CRASH.JPG".to_string(),
                filename: "IMG_CRASH.JPG".to_string(),
                size: 200,
            },
        ];

        let backup_index = HashMap::new();
        let cancel = AtomicBool::new(false);
        let result =
            diff_and_classify_files(&iphone_files, &backup_index, &temp_dir, &cancel, |_, _| {})
                .unwrap();

        assert!(!part_file.exists());
        assert_eq!(
            result.recovered_files,
            vec!["DCIM/100APPLE/IMG_CRASH.JPG".to_string()]
        );
        assert_eq!(result.files[0].status, FileClassification::Skipped);
        assert_eq!(result.files[1].status, FileClassification::New);

        let after_remove = remove_skip_entry(&temp_dir, "DCIM/100APPLE/IMG_SKIP.JPG").unwrap();
        assert!(after_remove.is_empty());

        let _ = fs::remove_dir_all(&temp_dir);
    }
}
