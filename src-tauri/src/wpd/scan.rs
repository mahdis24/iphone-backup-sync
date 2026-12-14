use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use windows::Win32::Devices::PortableDevices::*;
use windows::Win32::System::Com::*;
use windows::core::{GUID, PCWSTR, PWSTR};

use super::{
    DeviceFile, WpdDeviceGuard, clean_unicode_markers, collect_and_free_pwstrs,
    is_recoverable_wpd_error, open_device, read_object_display_name, sleep_interruptible,
};

const MAX_TRANSPARENT_ROOT_HOPS: usize = 4;
const MAX_SCAN_SESSION_REOPENS: usize = 6;
const MAX_FOLDER_ENUM_ATTEMPTS: usize = 3;
const MAX_OBJECT_PROP_ATTEMPTS: usize = 3;
const SCAN_RETRY_DELAY_MS: u64 = 200;
const MAX_RECORDED_WARNINGS: usize = 10;
const CHECKPOINT_FILE_BATCH_SIZE: usize = 100;

/// Result of scanning files on an open WPD device, including diagnostics for partial-scan warnings.
#[derive(Debug, Clone, Default)]
pub struct ScanFilesOutcome {
    pub files: Vec<DeviceFile>,
    pub folders_scanned: usize,
    pub dcim_subfolders: usize,
    pub skipped_unreadable_objects: usize,
    pub warnings: Vec<String>,
}

struct ActiveWpdHandles {
    // Release property/content COM interfaces before closing the device session on drop.
    properties: IPortableDeviceProperties,
    content: IPortableDeviceContent,
    device: WpdDeviceGuard,
}

struct ScanSession<'a> {
    device_pnp_id: &'a str,
    handles: Option<ActiveWpdHandles>,
    scan_keys: Option<IPortableDeviceKeyCollection>,
    reopens_used: usize,
}

impl<'a> ScanSession<'a> {
    unsafe fn new(
        device_pnp_id: &'a str,
        device: WpdDeviceGuard,
        scan_keys: Option<IPortableDeviceKeyCollection>,
    ) -> Result<Self, String> {
        let content = unsafe { device.Content() }
            .map_err(|e| format!("Failed to get device content: {}", e))?;
        let properties = unsafe { content.Properties() }
            .map_err(|e| format!("Failed to get content properties: {}", e))?;

        Ok(Self {
            device_pnp_id,
            handles: Some(ActiveWpdHandles {
                properties,
                content,
                device,
            }),
            scan_keys,
            reopens_used: 0,
        })
    }

    fn handles(&self) -> Result<&ActiveWpdHandles, String> {
        self.handles
            .as_ref()
            .ok_or_else(|| "Device session is unavailable".to_string())
    }

    fn can_reopen(&self) -> bool {
        self.reopens_used < MAX_SCAN_SESSION_REOPENS
    }

    fn reopen(&mut self, cancel_flag: &AtomicBool) -> Result<bool, String> {
        if cancel_flag.load(Ordering::Relaxed) {
            return Err("Scan cancelled by user".to_string());
        }
        if !self.can_reopen() {
            return Ok(false);
        }
        self.reopens_used += 1;

        // Close the existing WPD session cleanly before reopening.
        self.handles.take();
        sleep_interruptible(SCAN_RETRY_DELAY_MS, cancel_flag, None);
        if cancel_flag.load(Ordering::Relaxed) {
            return Err("Scan cancelled by user".to_string());
        }

        let device = open_device(self.device_pnp_id)?;
        let content = unsafe { device.Content() }
            .map_err(|e| format!("Failed to get device content: {}", e))?;
        let properties = unsafe { content.Properties() }
            .map_err(|e| format!("Failed to get content properties: {}", e))?;

        self.handles = Some(ActiveWpdHandles {
            properties,
            content,
            device,
        });
        Ok(true)
    }
}

/// Serializable DFS stack entry representing a folder queued for WPD enumeration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingFolder {
    pub object_id: String,
    pub rel_path: String,
    #[serde(default)]
    pub raw_path: Vec<String>,
    pub is_device_root: bool,
    #[serde(skip)]
    pub needs_id_refresh: bool,
}

/// Previously saved scan state passed into `scan_files_resumable` to continue an interrupted scan.
#[derive(Debug, Clone, Default)]
pub struct ScanResumeSeed {
    pub files: Vec<DeviceFile>,
    pub pending_folders: Vec<PendingFolder>,
    pub folders_scanned: usize,
    pub dcim_subfolders: usize,
    pub skipped_unreadable_objects: usize,
    pub warnings: Vec<String>,
}

/// Incremental checkpoint payload emitted during `scan_files_resumable`.
pub struct ScanCheckpointUpdate<'a> {
    pub new_files: &'a [DeviceFile],
    pub pending_folders: &'a [PendingFolder],
    pub folders_scanned: usize,
    pub dcim_subfolders: usize,
    pub skipped_unreadable_objects: usize,
    pub warnings: &'a [String],
    pub force_save: bool,
}

enum EnumChildError {
    Cancelled,
    Wpd(String),
}

enum PropReadOutcome {
    Values {
        values: IPortableDeviceValues,
        reopened: bool,
    },
    StaleAfterReopen,
    NonFatalUnreadable(String),
}

pub(crate) fn build_child_rel_path(
    parent_is_device_root: bool,
    current_rel_path: &str,
    clean_name: &str,
    is_functional_object: bool,
) -> (String, bool) {
    // Do not prepend the device functional/storage root (e.g. "Internal Storage",
    // localized names like "Almacenamiento interno", or top-level containers under "DEVICE").
    let is_storage_root = parent_is_device_root
        || is_functional_object
        || clean_name.eq_ignore_ascii_case("Internal Storage");

    let next_rel_path = if is_storage_root {
        current_rel_path.to_string()
    } else if current_rel_path.is_empty() {
        clean_name.to_string()
    } else {
        format!("{}/{}", current_rel_path, clean_name)
    };

    (next_rel_path, is_storage_root)
}

pub(crate) fn is_stale_object_id_error(err: &str) -> bool {
    err.to_ascii_lowercase().contains("0x80070490")
}

pub(crate) fn push_capped_warning(warnings: &mut Vec<String>, message: String) {
    if warnings.len() < MAX_RECORDED_WARNINGS {
        warnings.push(message);
    }
}

unsafe fn create_lookup_property_keys() -> Option<IPortableDeviceKeyCollection> {
    let keys: IPortableDeviceKeyCollection =
        unsafe { CoCreateInstance(&PortableDeviceKeyCollection, None, CLSCTX_INPROC_SERVER) }
            .ok()?;
    unsafe {
        let _ = keys.Add(&WPD_OBJECT_ORIGINAL_FILE_NAME);
        let _ = keys.Add(&WPD_OBJECT_NAME);
        let _ = keys.Add(&WPD_OBJECT_CONTENT_TYPE);
    }
    Some(keys)
}

unsafe fn create_scan_property_keys() -> Option<IPortableDeviceKeyCollection> {
    let keys = unsafe { create_lookup_property_keys() }?;
    unsafe {
        let _ = keys.Add(&WPD_OBJECT_SIZE);
    }
    Some(keys)
}

/// Enumerates all direct child object IDs of `parent_id` and releases `IEnumPortableDeviceObjectIDs`
/// before returning so outer enumerators are never held open across recursive folder traversals.
unsafe fn enumerate_direct_children(
    content: &IPortableDeviceContent,
    parent_id: &str,
    rel_path: &str,
    cancel_flag: &AtomicBool,
) -> Result<Vec<String>, EnumChildError> {
    if cancel_flag.load(Ordering::Relaxed) {
        return Err(EnumChildError::Cancelled);
    }

    let parent_id_u16: Vec<u16> = parent_id.encode_utf16().chain(std::iter::once(0)).collect();
    let label = if rel_path.is_empty() {
        parent_id
    } else {
        rel_path
    };

    let enum_objects: IEnumPortableDeviceObjectIDs =
        match unsafe { content.EnumObjects(0, PCWSTR(parent_id_u16.as_ptr()), None) } {
            Ok(e) => e,
            Err(e) => {
                return Err(EnumChildError::Wpd(format!(
                    "Failed to enumerate folder '{}': {}",
                    label, e
                )));
            }
        };

    let mut children = Vec::new();

    loop {
        if cancel_flag.load(Ordering::Relaxed) {
            return Err(EnumChildError::Cancelled);
        }

        let mut object_ids: [PWSTR; 32] = [PWSTR::null(); 32];
        let mut fetched: u32 = 0;
        let hr = unsafe { enum_objects.Next(&mut object_ids, &mut fetched) };
        let batch_ids = unsafe { collect_and_free_pwstrs(&mut object_ids, fetched as usize) };
        if hr.is_err() {
            return Err(EnumChildError::Wpd(format!(
                "Device enumeration interrupted in '{}': {:?}",
                label, hr
            )));
        }
        if fetched == 0 {
            break;
        }
        children.extend(batch_ids);

        if hr == windows::core::HRESULT(1) {
            // S_FALSE indicates end of enumeration
            break;
        }
    }

    Ok(children)
}

unsafe fn enumerate_folder_children_with_retry(
    session: &mut ScanSession<'_>,
    folder: &mut PendingFolder,
    cancel_flag: &AtomicBool,
) -> Result<Vec<String>, String> {
    let mut last_err = String::new();

    for attempt in 0..MAX_FOLDER_ENUM_ATTEMPTS {
        let handles = session.handles()?;
        match unsafe {
            enumerate_direct_children(
                &handles.content,
                &folder.object_id,
                &folder.rel_path,
                cancel_flag,
            )
        } {
            Ok(ids) => return Ok(ids),
            Err(EnumChildError::Cancelled) => return Err("Scan cancelled by user".to_string()),
            Err(EnumChildError::Wpd(err)) => {
                let recoverable = is_recoverable_wpd_error(&err);
                last_err = err;

                // Top-level non-storage functional objects under DEVICE may reject EnumObjects
                // (e.g. E_NOTIMPL); avoid pointless session reopens for non-recoverable errors.
                if !folder.is_device_root && folder.rel_path.is_empty() && !recoverable {
                    break;
                }

                if attempt + 1 >= MAX_FOLDER_ENUM_ATTEMPTS || !recoverable {
                    break;
                }

                if session.reopen(cancel_flag)?
                    && let Some(fresh_id) =
                        unsafe { resolve_folder_id_with_session(session, folder, cancel_flag)? }
                {
                    folder.object_id = fresh_id;
                }
            }
        }
    }

    Err(last_err)
}

unsafe fn read_object_values_once(
    properties: &IPortableDeviceProperties,
    pc_obj: PCWSTR,
    scan_keys: Option<&IPortableDeviceKeyCollection>,
) -> windows::core::Result<IPortableDeviceValues> {
    match unsafe { properties.GetValues(pc_obj, scan_keys) } {
        Ok(v) => Ok(v),
        Err(err) => {
            if scan_keys.is_some() {
                unsafe { properties.GetValues(pc_obj, None) }
            } else {
                Err(err)
            }
        }
    }
}

unsafe fn read_object_values_with_fallback(
    properties: &IPortableDeviceProperties,
    pc_obj: PCWSTR,
    lookup_keys: Option<&IPortableDeviceKeyCollection>,
) -> windows::core::Result<IPortableDeviceValues> {
    let values = unsafe { read_object_values_once(properties, pc_obj, lookup_keys) }?;
    if lookup_keys.is_some() {
        let missing_type = unsafe { values.GetGuidValue(&WPD_OBJECT_CONTENT_TYPE) }.is_err();
        let missing_name = unsafe { read_object_display_name(&values) }.is_empty();
        if (missing_type || missing_name)
            && let Ok(full_values) = unsafe { properties.GetValues(pc_obj, None) }
        {
            return Ok(full_values);
        }
    }
    Ok(values)
}

unsafe fn read_child_properties_with_retry(
    session: &mut ScanSession<'_>,
    folder_label: &str,
    obj_id: &str,
    cancel_flag: &AtomicBool,
) -> Result<PropReadOutcome, String> {
    let obj_u16: Vec<u16> = obj_id.encode_utf16().chain(std::iter::once(0)).collect();
    let pc_obj = PCWSTR(obj_u16.as_ptr());

    let mut reopened = false;
    let mut last_err = String::new();

    for attempt in 0..MAX_OBJECT_PROP_ATTEMPTS {
        if cancel_flag.load(Ordering::Relaxed) {
            return Err("Scan cancelled by user".to_string());
        }

        let handles = session.handles()?;
        match unsafe {
            read_object_values_once(&handles.properties, pc_obj, session.scan_keys.as_ref())
        } {
            Ok(values) => {
                return Ok(PropReadOutcome::Values { values, reopened });
            }
            Err(err) => {
                let err_str = err.to_string();
                let recoverable = is_recoverable_wpd_error(&err_str);
                last_err = err_str;

                if reopened && is_stale_object_id_error(&last_err) {
                    return Ok(PropReadOutcome::StaleAfterReopen);
                }

                if attempt + 1 >= MAX_OBJECT_PROP_ATTEMPTS || !recoverable {
                    break;
                }

                if session.can_reopen() {
                    reopened |= session.reopen(cancel_flag)?;
                } else {
                    sleep_interruptible(SCAN_RETRY_DELAY_MS, cancel_flag, None);
                }
            }
        }
    }

    if is_recoverable_wpd_error(&last_err) {
        return Err(format!(
            "Device communication interrupted while reading object '{}' in '{}': {}",
            obj_id, folder_label, last_err
        ));
    }

    Ok(PropReadOutcome::NonFatalUnreadable(last_err))
}

fn normalize_scan_key(rel_path: &str) -> String {
    rel_path
        .replace('\\', "/")
        .trim_start_matches('/')
        .to_lowercase()
}

fn mark_stack_needs_refresh(stack: &mut [PendingFolder]) {
    for pending in stack {
        if !pending.is_device_root {
            pending.needs_id_refresh = true;
        }
    }
}

fn stack_with_current(stack: &[PendingFolder], current: &PendingFolder) -> Vec<PendingFolder> {
    let mut combined = Vec::with_capacity(stack.len() + 1);
    combined.extend_from_slice(stack);
    combined.push(current.clone());
    combined
}

fn flush_checkpoint_batch<C>(
    pending_batch: &mut Vec<DeviceFile>,
    pending_folders: &[PendingFolder],
    outcome: &ScanFilesOutcome,
    force_save: bool,
    on_checkpoint: &mut C,
) -> Result<(), String>
where
    C: FnMut(ScanCheckpointUpdate<'_>) -> Result<(), String>,
{
    if pending_batch.is_empty() && !force_save {
        return Ok(());
    }
    on_checkpoint(ScanCheckpointUpdate {
        new_files: pending_batch.as_slice(),
        pending_folders,
        folders_scanned: outcome.folders_scanned,
        dcim_subfolders: outcome.dcim_subfolders,
        skipped_unreadable_objects: outcome.skipped_unreadable_objects,
        warnings: outcome.warnings.as_slice(),
        force_save,
    })?;
    pending_batch.clear();
    Ok(())
}

pub(crate) fn should_retry_dcim_enumeration(
    rel_path: &str,
    child_count: usize,
    expected_min_children: Option<usize>,
    can_reopen: bool,
) -> bool {
    can_reopen
        && rel_path.eq_ignore_ascii_case("DCIM")
        && expected_min_children.is_some_and(|min| child_count < min)
}

unsafe fn resolve_folder_id_with_session(
    session: &mut ScanSession<'_>,
    folder: &PendingFolder,
    cancel_flag: &AtomicBool,
) -> Result<Option<String>, String> {
    if folder.is_device_root {
        return Ok(Some("DEVICE".to_string()));
    }
    let device = &session.handles()?.device;
    if !folder.raw_path.is_empty() {
        resolve_exact_raw_path(device, &folder.raw_path, cancel_flag)
    } else if !folder.rel_path.is_empty() {
        find_object_id_by_path(device, &folder.rel_path, cancel_flag)
    } else {
        Ok(Some(folder.object_id.clone()))
    }
}

unsafe fn resolve_pending_folder_with_retry(
    session: &mut ScanSession<'_>,
    folder: &PendingFolder,
    cancel_flag: &AtomicBool,
) -> Result<Option<String>, String> {
    let mut last_err = String::new();
    for attempt in 0..MAX_FOLDER_ENUM_ATTEMPTS {
        if cancel_flag.load(Ordering::Relaxed) {
            return Err("Scan cancelled by user".to_string());
        }
        match unsafe { resolve_folder_id_with_session(session, folder, cancel_flag) } {
            Ok(id) => return Ok(id),
            Err(err) => {
                let recoverable = is_recoverable_wpd_error(&err);
                last_err = err;
                if attempt + 1 >= MAX_FOLDER_ENUM_ATTEMPTS || !recoverable {
                    break;
                }
                session.reopen(cancel_flag)?;
            }
        }
    }
    Err(last_err)
}

/// Recursively enumerates all files on a WPD device starting from `"DEVICE"` or from a
/// saved `ScanResumeSeed`, persisting folder-level checkpoints and recovering transient faults.
pub fn scan_files_resumable<F, C>(
    device_pnp_id: &str,
    device: WpdDeviceGuard,
    cancel_flag: &AtomicBool,
    seed: Option<ScanResumeSeed>,
    expected_min_dcim_subfolders: Option<usize>,
    mut on_progress: F,
    mut on_checkpoint: C,
) -> Result<ScanFilesOutcome, String>
where
    F: FnMut(&str, Option<&DeviceFile>),
    C: FnMut(ScanCheckpointUpdate<'_>) -> Result<(), String>,
{
    unsafe {
        let scan_keys = create_scan_property_keys();
        let mut session = ScanSession::new(device_pnp_id, device, scan_keys)?;

        let mut outcome = ScanFilesOutcome::default();
        let mut index_by_rel_path: HashMap<String, usize> = HashMap::new();
        let mut stack: Vec<PendingFolder>;
        let mut enumerated_any = false;
        let mut first_root_err: Option<String> = None;

        if let Some(seed_state) = seed {
            for item in seed_state.files {
                let key = normalize_scan_key(&item.relative_path);
                if !key.is_empty() && !index_by_rel_path.contains_key(&key) {
                    index_by_rel_path.insert(key, outcome.files.len());
                    outcome.files.push(item);
                }
            }
            outcome.folders_scanned = seed_state.folders_scanned;
            outcome.dcim_subfolders = seed_state.dcim_subfolders;
            outcome.skipped_unreadable_objects = seed_state.skipped_unreadable_objects;
            outcome.warnings = seed_state.warnings;
            stack = seed_state.pending_folders;
            mark_stack_needs_refresh(&mut stack);
            enumerated_any = !outcome.files.is_empty() || outcome.folders_scanned > 0;
        } else {
            stack = vec![PendingFolder {
                object_id: "DEVICE".to_string(),
                rel_path: String::new(),
                raw_path: Vec::new(),
                is_device_root: true,
                needs_id_refresh: false,
            }];
        }

        while let Some(mut folder) = stack.pop() {
            let mut pending_batch: Vec<DeviceFile> = Vec::new();

            if cancel_flag.load(Ordering::Relaxed) {
                let remaining = stack_with_current(&stack, &folder);
                let _ = flush_checkpoint_batch(
                    &mut pending_batch,
                    &remaining,
                    &outcome,
                    true,
                    &mut on_checkpoint,
                );
                return Err("Scan cancelled by user".to_string());
            }

            if folder.needs_id_refresh {
                let reopens_before = session.reopens_used;
                let resolved =
                    match resolve_pending_folder_with_retry(&mut session, &folder, cancel_flag) {
                        Ok(opt_id) => opt_id,
                        Err(err) => {
                            let remaining = stack_with_current(&stack, &folder);
                            let _ = flush_checkpoint_batch(
                                &mut pending_batch,
                                &remaining,
                                &outcome,
                                true,
                                &mut on_checkpoint,
                            );
                            return Err(err);
                        }
                    };
                if session.reopens_used > reopens_before {
                    mark_stack_needs_refresh(&mut stack);
                }
                match resolved {
                    Some(fresh_id) => {
                        folder.object_id = fresh_id;
                        folder.needs_id_refresh = false;
                    }
                    None => {
                        let label = if folder.rel_path.is_empty() {
                            folder.raw_path.join("/")
                        } else {
                            folder.rel_path.clone()
                        };
                        push_capped_warning(
                            &mut outcome.warnings,
                            format!(
                                "Skipped previously queued folder '{}' (no longer present on device).",
                                label
                            ),
                        );
                        let _ = flush_checkpoint_batch(
                            &mut pending_batch,
                            &stack,
                            &outcome,
                            false,
                            &mut on_checkpoint,
                        );
                        continue;
                    }
                }
            }

            let folder_label = if folder.rel_path.is_empty() {
                folder.object_id.clone()
            } else {
                folder.rel_path.clone()
            };

            let reopens_before_enum = session.reopens_used;
            let mut child_ids = match enumerate_folder_children_with_retry(
                &mut session,
                &mut folder,
                cancel_flag,
            ) {
                Ok(ids) => {
                    if session.reopens_used > reopens_before_enum {
                        mark_stack_needs_refresh(&mut stack);
                    }
                    ids
                }
                Err(err) => {
                    if session.reopens_used > reopens_before_enum {
                        mark_stack_needs_refresh(&mut stack);
                    }
                    if folder.is_device_root
                        || !folder.rel_path.is_empty()
                        || is_recoverable_wpd_error(&err)
                    {
                        let remaining = stack_with_current(&stack, &folder);
                        let _ = flush_checkpoint_batch(
                            &mut pending_batch,
                            &remaining,
                            &outcome,
                            true,
                            &mut on_checkpoint,
                        );
                        return Err(err);
                    }
                    // Top-level functional objects under DEVICE (e.g. non-storage service nodes)
                    // may reject EnumObjects with non-recoverable codes (e.g. E_NOTIMPL);
                    // keep checking remaining root containers.
                    if first_root_err.is_none() {
                        first_root_err = Some(err.clone());
                    }
                    continue;
                }
            };

            if !folder.is_device_root {
                enumerated_any = true;
            }

            // If DCIM returned far fewer entries than the prior baseline, immediately reopen
            // the WPD session once and re-enumerate DCIM before spending minutes walking a partial tree.
            if should_retry_dcim_enumeration(
                &folder.rel_path,
                child_ids.len(),
                expected_min_dcim_subfolders,
                session.can_reopen(),
            ) && session.reopen(cancel_flag)?
            {
                mark_stack_needs_refresh(&mut stack);
                if let Ok(Some(fresh_dcim_id)) =
                    resolve_folder_id_with_session(&mut session, &folder, cancel_flag)
                {
                    folder.object_id = fresh_dcim_id;
                }
                if cancel_flag.load(Ordering::Relaxed) {
                    let remaining = stack_with_current(&stack, &folder);
                    let _ = flush_checkpoint_batch(
                        &mut pending_batch,
                        &remaining,
                        &outcome,
                        true,
                        &mut on_checkpoint,
                    );
                    return Err("Scan cancelled by user".to_string());
                }
                match enumerate_folder_children_with_retry(&mut session, &mut folder, cancel_flag) {
                    Ok(fresh_ids) if fresh_ids.len() > child_ids.len() => {
                        child_ids = fresh_ids;
                    }
                    Ok(_) => {}
                    Err(_) if cancel_flag.load(Ordering::Relaxed) => {
                        let remaining = stack_with_current(&stack, &folder);
                        let _ = flush_checkpoint_batch(
                            &mut pending_batch,
                            &remaining,
                            &outcome,
                            true,
                            &mut on_checkpoint,
                        );
                        return Err("Scan cancelled by user".to_string());
                    }
                    Err(_) => {}
                }
            }

            let mut child_folders: Vec<PendingFolder> = Vec::new();
            let mut seen_names_after_reopen: Option<HashSet<String>> = None;
            let mut re_enumerated_for_stale = false;
            let mut idx = 0;

            while idx < child_ids.len() {
                if cancel_flag.load(Ordering::Relaxed) {
                    let remaining = stack_with_current(&stack, &folder);
                    let _ = flush_checkpoint_batch(
                        &mut pending_batch,
                        &remaining,
                        &outcome,
                        true,
                        &mut on_checkpoint,
                    );
                    return Err("Scan cancelled by user".to_string());
                }

                let obj_id = child_ids[idx].clone();
                idx += 1;

                let reopens_before_prop = session.reopens_used;
                let prop_outcome = match read_child_properties_with_retry(
                    &mut session,
                    &folder_label,
                    &obj_id,
                    cancel_flag,
                ) {
                    Ok(o) => {
                        if session.reopens_used > reopens_before_prop {
                            mark_stack_needs_refresh(&mut stack);
                        }
                        o
                    }
                    Err(err) => {
                        if session.reopens_used > reopens_before_prop {
                            mark_stack_needs_refresh(&mut stack);
                        }
                        let remaining = stack_with_current(&stack, &folder);
                        let _ = flush_checkpoint_batch(
                            &mut pending_batch,
                            &remaining,
                            &outcome,
                            true,
                            &mut on_checkpoint,
                        );
                        return Err(err);
                    }
                };

                let values = match prop_outcome {
                    PropReadOutcome::Values { values, reopened } => {
                        if reopened && seen_names_after_reopen.is_none() {
                            seen_names_after_reopen = Some(HashSet::new());
                        }
                        values
                    }
                    PropReadOutcome::StaleAfterReopen => {
                        if !re_enumerated_for_stale && !folder.rel_path.is_empty() {
                            re_enumerated_for_stale = true;
                            if let Ok(Some(fresh_folder_id)) =
                                resolve_folder_id_with_session(&mut session, &folder, cancel_flag)
                            {
                                folder.object_id = fresh_folder_id;
                            }
                            child_ids = match enumerate_folder_children_with_retry(
                                &mut session,
                                &mut folder,
                                cancel_flag,
                            ) {
                                Ok(ids) => ids,
                                Err(err) => {
                                    let remaining = stack_with_current(&stack, &folder);
                                    let _ = flush_checkpoint_batch(
                                        &mut pending_batch,
                                        &remaining,
                                        &outcome,
                                        true,
                                        &mut on_checkpoint,
                                    );
                                    return Err(err);
                                }
                            };
                            idx = 0;
                            continue;
                        }
                        outcome.skipped_unreadable_objects += 1;
                        push_capped_warning(
                            &mut outcome.warnings,
                            format!(
                                "Skipped unreadable object '{}' in '{}' after session reset.",
                                obj_id, folder_label
                            ),
                        );
                        continue;
                    }
                    PropReadOutcome::NonFatalUnreadable(err) => {
                        outcome.skipped_unreadable_objects += 1;
                        push_capped_warning(
                            &mut outcome.warnings,
                            format!(
                                "Skipped unreadable object '{}' in '{}': {}",
                                obj_id, folder_label, err
                            ),
                        );
                        continue;
                    }
                };

                let obj_u16: Vec<u16> = obj_id.encode_utf16().chain(std::iter::once(0)).collect();
                let pc_obj = PCWSTR(obj_u16.as_ptr());

                let mut content_type_res = values.GetGuidValue(&WPD_OBJECT_CONTENT_TYPE);
                let mut clean_name = read_object_display_name(&values);
                let mut size_res = values.GetUnsignedLargeIntegerValue(&WPD_OBJECT_SIZE);

                // If selective scan_keys omitted content type or name, re-query full properties once.
                if (content_type_res.is_err() || clean_name.is_empty())
                    && session.scan_keys.is_some()
                    && let Ok(full_values) = session.handles()?.properties.GetValues(pc_obj, None)
                {
                    if content_type_res.is_err() {
                        content_type_res = full_values.GetGuidValue(&WPD_OBJECT_CONTENT_TYPE);
                    }
                    if clean_name.is_empty() {
                        clean_name = read_object_display_name(&full_values);
                    }
                    if size_res.is_err() {
                        size_res = full_values.GetUnsignedLargeIntegerValue(&WPD_OBJECT_SIZE);
                    }
                }

                if clean_name.is_empty() {
                    if !folder.rel_path.is_empty() {
                        outcome.skipped_unreadable_objects += 1;
                        push_capped_warning(
                            &mut outcome.warnings,
                            format!("Skipped unnamed object '{}' in '{}'.", obj_id, folder_label),
                        );
                    }
                    continue;
                }

                if let Some(seen) = seen_names_after_reopen.as_mut()
                    && !seen.insert(clean_name.to_ascii_lowercase())
                {
                    continue;
                }

                let missing_type_and_size = content_type_res.is_err() && size_res.is_err();
                let mut content_type: GUID = content_type_res.unwrap_or_default();
                let mut is_folder = content_type == WPD_CONTENT_TYPE_FOLDER
                    || content_type == WPD_CONTENT_TYPE_FUNCTIONAL_OBJECT;

                if missing_type_and_size {
                    // Fallback check: see if WPD allows enumerating children when content type is absent.
                    if session
                        .handles()?
                        .content
                        .EnumObjects(0, pc_obj, None)
                        .is_ok()
                    {
                        is_folder = true;
                        content_type = WPD_CONTENT_TYPE_FOLDER;
                    } else {
                        outcome.skipped_unreadable_objects += 1;
                        push_capped_warning(
                            &mut outcome.warnings,
                            format!(
                                "Skipped object '{}' in '{}' with missing type and size metadata.",
                                clean_name, folder_label
                            ),
                        );
                        continue;
                    }
                }

                if is_folder {
                    let (next_rel_path, is_storage_root) = build_child_rel_path(
                        folder.is_device_root,
                        &folder.rel_path,
                        &clean_name,
                        content_type == WPD_CONTENT_TYPE_FUNCTIONAL_OBJECT,
                    );

                    if !is_storage_root && !next_rel_path.is_empty() {
                        outcome.folders_scanned += 1;
                    }
                    if !next_rel_path.is_empty() {
                        on_progress(&next_rel_path, None);
                    }

                    let mut next_raw_path = folder.raw_path.clone();
                    next_raw_path.push(clean_name);

                    child_folders.push(PendingFolder {
                        object_id: obj_id,
                        rel_path: next_rel_path,
                        raw_path: next_raw_path,
                        is_device_root: false,
                        needs_id_refresh: false,
                    });
                } else {
                    enumerated_any = true;
                    let file_size: u64 = size_res.unwrap_or(0);
                    let rel_path = if folder.rel_path.is_empty() {
                        clean_name.clone()
                    } else {
                        format!("{}/{}", folder.rel_path, clean_name)
                    };

                    let key = normalize_scan_key(&rel_path);
                    if let Some(&existing_idx) = index_by_rel_path.get(&key) {
                        outcome.files[existing_idx].object_id = obj_id;
                        outcome.files[existing_idx].size = file_size;
                    } else {
                        let item = DeviceFile {
                            object_id: obj_id,
                            relative_path: rel_path.clone(),
                            filename: clean_name,
                            size: file_size,
                        };
                        on_progress(&rel_path, Some(&item));
                        pending_batch.push(item.clone());
                        index_by_rel_path.insert(key, outcome.files.len());
                        outcome.files.push(item);

                        if pending_batch.len() >= CHECKPOINT_FILE_BATCH_SIZE {
                            let remaining = stack_with_current(&stack, &folder);
                            flush_checkpoint_batch(
                                &mut pending_batch,
                                &remaining,
                                &outcome,
                                false,
                                &mut on_checkpoint,
                            )?;
                        }
                    }
                }
            }

            if folder.rel_path.eq_ignore_ascii_case("DCIM") {
                outcome.dcim_subfolders = child_folders.len();
            }

            // Push subfolders in reverse order so DFS pops them in natural enumeration order.
            for sub in child_folders.into_iter().rev() {
                stack.push(sub);
            }

            let force_top_level = folder.is_device_root
                || folder.rel_path.is_empty()
                || folder.rel_path.eq_ignore_ascii_case("DCIM")
                || stack.is_empty();
            flush_checkpoint_batch(
                &mut pending_batch,
                &stack,
                &outcome,
                force_top_level,
                &mut on_checkpoint,
            )?;
        }

        if outcome.skipped_unreadable_objects > MAX_RECORDED_WARNINGS {
            outcome.warnings.push(format!(
                "...and {} additional unreadable object(s) were skipped.",
                outcome.skipped_unreadable_objects - MAX_RECORDED_WARNINGS
            ));
        }

        if !enumerated_any && outcome.files.is_empty() {
            let detail = first_root_err
                .map(|e| format!(" ({})", e))
                .unwrap_or_default();
            return Err(format!(
                "No accessible storage containers were found on the device{}. Please ensure your iPhone is unlocked and trusted.",
                detail
            ));
        }

        Ok(outcome)
    }
}

/// Recursively enumerates all files on a WPD device starting from `"DEVICE"`,
/// closing each folder's enumerator before descending and recovering transient session faults.
pub fn scan_files<F>(
    device_pnp_id: &str,
    device: WpdDeviceGuard,
    cancel_flag: &AtomicBool,
    on_progress: F,
) -> Result<ScanFilesOutcome, String>
where
    F: FnMut(&str, Option<&DeviceFile>),
{
    scan_files_resumable(
        device_pnp_id,
        device,
        cancel_flag,
        None,
        None,
        on_progress,
        |_| Ok(()),
    )
}

unsafe fn resolve_path_from_parent(
    content: &IPortableDeviceContent,
    properties: &IPortableDeviceProperties,
    lookup_keys: Option<&IPortableDeviceKeyCollection>,
    root_parent_id: &str,
    parts: &[&str],
    cancel_flag: &AtomicBool,
    transparent_hops_remaining: usize,
) -> Option<String> {
    let mut current_parent = root_parent_id.to_string();

    for (i, &segment) in parts.iter().enumerate() {
        if cancel_flag.load(Ordering::Relaxed) {
            return None;
        }
        let is_last = i == parts.len() - 1;
        let current_parent_u16: Vec<u16> = current_parent
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();

        let enum_sub: IEnumPortableDeviceObjectIDs =
            match unsafe { content.EnumObjects(0, PCWSTR(current_parent_u16.as_ptr()), None) } {
                Ok(e) => e,
                Err(_) => return None,
            };

        let mut matched_child: Option<(String, bool)> = None;
        let mut transparent_roots: Vec<String> = Vec::new();

        loop {
            if cancel_flag.load(Ordering::Relaxed) {
                return None;
            }
            let mut sub_ids: [PWSTR; 32] = [PWSTR::null(); 32];
            let mut sub_fetched: u32 = 0;
            let sub_hr = unsafe { enum_sub.Next(&mut sub_ids, &mut sub_fetched) };
            let batch_ids = unsafe { collect_and_free_pwstrs(&mut sub_ids, sub_fetched as usize) };
            if sub_hr.is_err() || sub_fetched == 0 {
                break;
            }

            for child_id in batch_ids {
                if cancel_flag.load(Ordering::Relaxed) || matched_child.is_some() {
                    break;
                }

                let child_u16: Vec<u16> =
                    child_id.encode_utf16().chain(std::iter::once(0)).collect();
                let pc_child = PCWSTR(child_u16.as_ptr());

                if let Ok(values) = unsafe { properties.GetValues(pc_child, lookup_keys) } {
                    let clean_child_name = unsafe { read_object_display_name(&values) };
                    let content_type = unsafe { values.GetGuidValue(&WPD_OBJECT_CONTENT_TYPE) }
                        .unwrap_or_default();
                    let is_folder = content_type == WPD_CONTENT_TYPE_FOLDER
                        || content_type == WPD_CONTENT_TYPE_FUNCTIONAL_OBJECT;

                    if clean_child_name.eq_ignore_ascii_case(segment) {
                        matched_child = Some((child_id, is_folder));
                    } else if is_folder
                        && (content_type == WPD_CONTENT_TYPE_FUNCTIONAL_OBJECT
                            || clean_child_name.eq_ignore_ascii_case("Internal Storage"))
                    {
                        transparent_roots.push(child_id);
                    }
                }
            }

            if matched_child.is_some() || sub_hr == windows::core::HRESULT(1) {
                break;
            }
        }

        match matched_child {
            Some((child_id, is_folder)) => {
                if is_last {
                    return Some(child_id);
                }
                if !is_folder {
                    return None;
                }
                current_parent = child_id;
            }
            None => {
                // Mirror traverse_object's storage-root skipping when matching path segments.
                if transparent_hops_remaining > 0 {
                    for root_id in transparent_roots {
                        if let Some(found) = unsafe {
                            resolve_path_from_parent(
                                content,
                                properties,
                                lookup_keys,
                                &root_id,
                                &parts[i..],
                                cancel_flag,
                                transparent_hops_remaining - 1,
                            )
                        } {
                            return Some(found);
                        }
                    }
                }
                return None;
            }
        }
    }

    None
}

/// Look up an object's current WPD object ID by its relative path (e.g. "DCIM/100APPLE/IMG_1234.JPG").
/// This acts as a reliable fallback if cached object IDs become stale between scan and transfer sessions.
pub fn find_object_id_by_path(
    device: &IPortableDevice,
    rel_path: &str,
    cancel_flag: &AtomicBool,
) -> Result<Option<String>, String> {
    if cancel_flag.load(Ordering::Relaxed) {
        return Err("Aborted by user".to_string());
    }

    let clean_rel = clean_unicode_markers(rel_path).replace('\\', "/");
    let parts: Vec<&str> = clean_rel
        .split('/')
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();

    if parts.is_empty() {
        return Ok(None);
    }

    unsafe {
        let content = device
            .Content()
            .map_err(|e| format!("Failed to get device content: {}", e))?;
        let properties = content
            .Properties()
            .map_err(|e| format!("Failed to get content properties: {}", e))?;
        let lookup_keys = create_lookup_property_keys();

        // 1. Enumerate all top-level storage containers under "DEVICE"
        let parent_id_u16: Vec<u16> = "DEVICE".encode_utf16().chain(std::iter::once(0)).collect();
        let enum_objects: IEnumPortableDeviceObjectIDs = content
            .EnumObjects(0, PCWSTR(parent_id_u16.as_ptr()), None)
            .map_err(|e| format!("Failed to enumerate DEVICE objects: {}", e))?;

        let mut storage_ids: Vec<String> = Vec::new();
        loop {
            if cancel_flag.load(Ordering::Relaxed) {
                return Err("Aborted by user".to_string());
            }
            let mut object_ids: [PWSTR; 16] = [PWSTR::null(); 16];
            let mut fetched: u32 = 0;
            let hr = enum_objects.Next(&mut object_ids, &mut fetched);
            let batch = collect_and_free_pwstrs(&mut object_ids, fetched as usize);
            if hr.is_err() || fetched == 0 {
                break;
            }
            storage_ids.extend(batch);
            if hr == windows::core::HRESULT(1) {
                break;
            }
        }

        // 2. Traverse down through path segments under each storage container
        for storage_id in storage_ids {
            if cancel_flag.load(Ordering::Relaxed) {
                return Err("Aborted by user".to_string());
            }
            if let Some(found) = resolve_path_from_parent(
                &content,
                &properties,
                lookup_keys.as_ref(),
                &storage_id,
                &parts,
                cancel_flag,
                MAX_TRANSPARENT_ROOT_HOPS,
            ) {
                return Ok(Some(found));
            }
        }

        Ok(None)
    }
}

/// Resolves an exact raw WPD display-name path starting from `"DEVICE"` (including storage roots
/// such as `["Internal Storage", "DCIM", "100APPLE"]`). Distinguishes a genuinely missing folder
/// (`Ok(None)`) from WPD/USB communication errors (`Err`).
pub fn resolve_exact_raw_path(
    device: &IPortableDevice,
    raw_path: &[String],
    cancel_flag: &AtomicBool,
) -> Result<Option<String>, String> {
    if raw_path.is_empty() {
        return Ok(Some("DEVICE".to_string()));
    }

    unsafe {
        let content = device
            .Content()
            .map_err(|e| format!("Failed to get device content: {}", e))?;
        let properties = content
            .Properties()
            .map_err(|e| format!("Failed to get content properties: {}", e))?;
        let lookup_keys = create_lookup_property_keys();

        let mut current_id = "DEVICE".to_string();
        for segment in raw_path {
            if cancel_flag.load(Ordering::Relaxed) {
                return Err("Scan cancelled by user".to_string());
            }
            let child_ids =
                match enumerate_direct_children(&content, &current_id, segment, cancel_flag) {
                    Ok(ids) => ids,
                    Err(EnumChildError::Cancelled) => {
                        return Err("Scan cancelled by user".to_string());
                    }
                    Err(EnumChildError::Wpd(err)) => return Err(err),
                };

            let mut matched: Option<String> = None;
            let mut fallback_match: Option<String> = None;

            for child_id in child_ids {
                if cancel_flag.load(Ordering::Relaxed) {
                    return Err("Scan cancelled by user".to_string());
                }
                let child_u16: Vec<u16> =
                    child_id.encode_utf16().chain(std::iter::once(0)).collect();
                let pc_child = PCWSTR(child_u16.as_ptr());

                if let Ok(values) =
                    read_object_values_with_fallback(&properties, pc_child, lookup_keys.as_ref())
                {
                    let clean_name = read_object_display_name(&values);
                    if clean_name.eq_ignore_ascii_case(segment) {
                        let content_type = values
                            .GetGuidValue(&WPD_OBJECT_CONTENT_TYPE)
                            .unwrap_or_default();
                        let is_folder = content_type == WPD_CONTENT_TYPE_FOLDER
                            || content_type == WPD_CONTENT_TYPE_FUNCTIONAL_OBJECT;
                        if is_folder {
                            matched = Some(child_id);
                            break;
                        } else if fallback_match.is_none() {
                            fallback_match = Some(child_id);
                        }
                    }
                }
            }

            match matched.or(fallback_match) {
                Some(next_id) => current_id = next_id,
                None => return Ok(None),
            }
        }

        Ok(Some(current_id))
    }
}

unsafe fn collect_folder_child_object_ids(
    content: &IPortableDeviceContent,
    properties: &IPortableDeviceProperties,
    lookup_keys: Option<&IPortableDeviceKeyCollection>,
    folder_id: &str,
    label: &str,
    cancel_flag: &AtomicBool,
) -> Result<HashMap<String, String>, String> {
    let child_ids =
        match unsafe { enumerate_direct_children(content, folder_id, label, cancel_flag) } {
            Ok(ids) => ids,
            Err(EnumChildError::Cancelled) => return Err("Aborted by user".to_string()),
            Err(EnumChildError::Wpd(err)) => return Err(err),
        };

    let mut map = HashMap::with_capacity(child_ids.len());
    for child_id in child_ids {
        if cancel_flag.load(Ordering::Relaxed) {
            return Err("Aborted by user".to_string());
        }
        let child_u16: Vec<u16> = child_id.encode_utf16().chain(std::iter::once(0)).collect();
        let pc_child = PCWSTR(child_u16.as_ptr());
        if let Ok(values) =
            unsafe { read_object_values_with_fallback(properties, pc_child, lookup_keys) }
        {
            let content_type =
                unsafe { values.GetGuidValue(&WPD_OBJECT_CONTENT_TYPE) }.unwrap_or_default();
            let is_folder = content_type == WPD_CONTENT_TYPE_FOLDER
                || content_type == WPD_CONTENT_TYPE_FUNCTIONAL_OBJECT;
            if is_folder {
                continue;
            }
            let clean_name = unsafe { read_object_display_name(&values) };
            if !clean_name.is_empty() {
                map.entry(clean_name.to_lowercase()).or_insert(child_id);
            }
        }
    }
    Ok(map)
}

/// Enumerates all direct file entries inside `folder_rel_path` (e.g. `"DCIM/100APPLE"`)
/// returning a `lowercase_filename -> object_id` map so resumed transfers resolve stale IDs
/// per folder in one pass rather than walking from `"DEVICE"` on every file.
pub fn list_folder_object_ids(
    device: &IPortableDevice,
    folder_rel_path: &str,
    cancel_flag: &AtomicBool,
) -> Result<Option<HashMap<String, String>>, String> {
    if cancel_flag.load(Ordering::Relaxed) {
        return Err("Aborted by user".to_string());
    }

    let trimmed = folder_rel_path
        .replace('\\', "/")
        .trim_matches('/')
        .to_string();

    if trimmed.is_empty() {
        return Ok(None);
    }

    let Some(folder_id) = find_object_id_by_path(device, &trimmed, cancel_flag)? else {
        return Ok(None);
    };

    unsafe {
        let content = device
            .Content()
            .map_err(|e| format!("Failed to get device content: {}", e))?;
        let properties = content
            .Properties()
            .map_err(|e| format!("Failed to get content properties: {}", e))?;
        let lookup_keys = create_lookup_property_keys();
        let map = collect_folder_child_object_ids(
            &content,
            &properties,
            lookup_keys.as_ref(),
            &folder_id,
            &trimmed,
            cancel_flag,
        )?;
        Ok(Some(map))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_build_child_rel_path_strips_storage_roots() {
        assert_eq!(
            build_child_rel_path(true, "", "Internal Storage", true),
            ("".to_string(), true)
        );
        assert_eq!(
            build_child_rel_path(true, "", "Almacenamiento interno", true),
            ("".to_string(), true)
        );
        assert_eq!(
            build_child_rel_path(false, "", "Internal Storage", false),
            ("".to_string(), true)
        );
        assert_eq!(
            build_child_rel_path(false, "", "DCIM", false),
            ("DCIM".to_string(), false)
        );
        assert_eq!(
            build_child_rel_path(false, "DCIM", "100APPLE", false),
            ("DCIM/100APPLE".to_string(), false)
        );
    }

    #[test]
    fn test_scan_warning_capping_and_stale_error_detection() {
        let mut warnings = Vec::new();
        for i in 0..15 {
            push_capped_warning(&mut warnings, format!("warning {}", i));
        }
        assert_eq!(warnings.len(), MAX_RECORDED_WARNINGS);

        assert!(is_stale_object_id_error(
            "Failed to read object: Element not found (0x80070490)"
        ));
        assert!(!is_stale_object_id_error("Access denied (0x80070005)"));
        assert!(is_recoverable_wpd_error("0x802A0001 device not open"));
        assert!(is_recoverable_wpd_error("0x80070079 semaphore timeout"));
    }

    #[test]
    fn test_should_retry_dcim_enumeration_only_on_truncated_dcim_with_reopen_budget() {
        assert!(should_retry_dcim_enumeration("DCIM", 48, Some(96), true));
        assert!(should_retry_dcim_enumeration("dcim", 48, Some(96), true));
        assert!(!should_retry_dcim_enumeration("DCIM", 120, Some(96), true));
        assert!(!should_retry_dcim_enumeration("DCIM", 48, Some(96), false));
        assert!(!should_retry_dcim_enumeration("DCIM", 48, None, true));
        assert!(!should_retry_dcim_enumeration(
            "DCIM/100APPLE",
            48,
            Some(96),
            true
        ));
    }
}
