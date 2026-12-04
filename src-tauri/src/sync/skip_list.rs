use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use super::normalize_rel_path;

/// Serializes read-modify-write access to `skip_list.json` across concurrent
/// commands and background sync workers.
static SKIP_LIST_LOCK: Mutex<()> = Mutex::new(());

pub fn get_skip_list_path(storage_dir: &Path) -> PathBuf {
    storage_dir.join("skip_list.json")
}

fn load_skip_list_unlocked(storage_dir: &Path) -> HashSet<String> {
    let path = get_skip_list_path(storage_dir);
    let list: Option<Vec<String>> = fs::read_to_string(&path)
        .ok()
        .and_then(|data| serde_json::from_str(&data).ok());

    if let Some(entries) = list {
        entries
            .into_iter()
            .map(|s| normalize_rel_path(&s).to_lowercase())
            .filter(|s| !s.is_empty())
            .collect()
    } else {
        HashSet::new()
    }
}

fn save_skip_list_unlocked(storage_dir: &Path, list: &HashSet<String>) -> Result<(), String> {
    let path = get_skip_list_path(storage_dir);
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let mut vec: Vec<String> = list.iter().cloned().collect();
    vec.sort();
    let json = serde_json::to_string_pretty(&vec).map_err(|e| e.to_string())?;
    fs::write(&path, json).map_err(|e| format!("Failed to write skip_list.json: {}", e))
}

/// Atomically loads the skip list under `SKIP_LIST_LOCK`.
pub fn load_skip_list(storage_dir: &Path) -> HashSet<String> {
    let _guard = SKIP_LIST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    load_skip_list_unlocked(storage_dir)
}

/// Atomically writes the skip list under `SKIP_LIST_LOCK`.
pub fn save_skip_list(storage_dir: &Path, list: &HashSet<String>) -> Result<(), String> {
    let _guard = SKIP_LIST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    save_skip_list_unlocked(storage_dir, list)
}

/// Normalizes and inserts a relative path into `skip_list.json` under `SKIP_LIST_LOCK`.
pub fn add_skip_entry(storage_dir: &Path, relative_path: &str) -> Result<Vec<String>, String> {
    let _guard = SKIP_LIST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut set = load_skip_list_unlocked(storage_dir);
    let norm = normalize_rel_path(relative_path).to_lowercase();
    if !norm.is_empty() {
        set.insert(norm);
        save_skip_list_unlocked(storage_dir, &set)?;
    }
    let mut list: Vec<String> = set.into_iter().collect();
    list.sort();
    Ok(list)
}

/// Normalizes and removes a relative path from `skip_list.json` under `SKIP_LIST_LOCK`.
pub fn remove_skip_entry(storage_dir: &Path, relative_path: &str) -> Result<Vec<String>, String> {
    let _guard = SKIP_LIST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut set = load_skip_list_unlocked(storage_dir);
    let norm = normalize_rel_path(relative_path).to_lowercase();
    set.remove(&norm);
    save_skip_list_unlocked(storage_dir, &set)?;
    let mut list: Vec<String> = set.into_iter().collect();
    list.sort();
    Ok(list)
}

/// Clears all entries in `skip_list.json` under `SKIP_LIST_LOCK`.
pub fn clear_skip_entries(storage_dir: &Path) -> Result<Vec<String>, String> {
    let _guard = SKIP_LIST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    save_skip_list_unlocked(storage_dir, &HashSet::new())?;
    Ok(Vec::new())
}
