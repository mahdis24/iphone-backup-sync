use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};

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

/// Result of scanning files on an open WPD device, including diagnostics for partial-scan warnings.
#[derive(Debug, Clone, Default)]
pub struct ScanFilesOutcome {
    pub files: Vec<DeviceFile>,
    pub folders_scanned: usize,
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

struct PendingFolder {
    object_id: String,
    rel_path: String,
    is_device_root: bool,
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
                    && !folder.rel_path.is_empty()
                    && let Ok(Some(fresh_id)) = find_object_id_by_path(
                        &session.handles()?.device,
                        &folder.rel_path,
                        cancel_flag,
                    )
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

/// Recursively enumerates all files on a WPD device starting from `"DEVICE"`,
/// closing each folder's enumerator before descending and recovering transient session faults.
pub fn scan_files<F>(
    device_pnp_id: &str,
    device: WpdDeviceGuard,
    cancel_flag: &AtomicBool,
    mut on_progress: F,
) -> Result<ScanFilesOutcome, String>
where
    F: FnMut(&str, Option<&DeviceFile>),
{
    unsafe {
        let scan_keys = create_scan_property_keys();
        let mut session = ScanSession::new(device_pnp_id, device, scan_keys)?;

        let mut outcome = ScanFilesOutcome::default();
        let mut enumerated_any = false;
        let mut first_root_err: Option<String> = None;

        let mut stack = vec![PendingFolder {
            object_id: "DEVICE".to_string(),
            rel_path: String::new(),
            is_device_root: true,
        }];

        while let Some(mut folder) = stack.pop() {
            if cancel_flag.load(Ordering::Relaxed) {
                return Err("Scan cancelled by user".to_string());
            }

            let folder_label = if folder.rel_path.is_empty() {
                folder.object_id.clone()
            } else {
                folder.rel_path.clone()
            };

            let mut child_ids = match enumerate_folder_children_with_retry(
                &mut session,
                &mut folder,
                cancel_flag,
            ) {
                Ok(ids) => ids,
                Err(err) => {
                    if folder.is_device_root || !folder.rel_path.is_empty() {
                        return Err(err);
                    }
                    // Top-level functional objects under DEVICE (e.g. non-storage service nodes)
                    // may reject EnumObjects; keep checking remaining root containers.
                    if first_root_err.is_none() {
                        first_root_err = Some(err.clone());
                    }
                    if is_recoverable_wpd_error(&err) {
                        push_capped_warning(&mut outcome.warnings, err);
                    }
                    continue;
                }
            };

            if !folder.is_device_root {
                enumerated_any = true;
            }

            let mut child_folders: Vec<PendingFolder> = Vec::new();
            let mut seen_names_after_reopen: Option<HashSet<String>> = None;
            let mut re_enumerated_for_stale = false;
            let mut idx = 0;

            while idx < child_ids.len() {
                if cancel_flag.load(Ordering::Relaxed) {
                    return Err("Scan cancelled by user".to_string());
                }

                let obj_id = child_ids[idx].clone();
                idx += 1;

                let values = match read_child_properties_with_retry(
                    &mut session,
                    &folder_label,
                    &obj_id,
                    cancel_flag,
                )? {
                    PropReadOutcome::Values { values, reopened } => {
                        if reopened && seen_names_after_reopen.is_none() {
                            seen_names_after_reopen = Some(HashSet::new());
                        }
                        values
                    }
                    PropReadOutcome::StaleAfterReopen => {
                        if !re_enumerated_for_stale && !folder.rel_path.is_empty() {
                            re_enumerated_for_stale = true;
                            if let Ok(Some(fresh_folder_id)) = find_object_id_by_path(
                                &session.handles()?.device,
                                &folder.rel_path,
                                cancel_flag,
                            ) {
                                folder.object_id = fresh_folder_id;
                            }
                            child_ids = enumerate_folder_children_with_retry(
                                &mut session,
                                &mut folder,
                                cancel_flag,
                            )?;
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

                    child_folders.push(PendingFolder {
                        object_id: obj_id,
                        rel_path: next_rel_path,
                        is_device_root: false,
                    });
                } else {
                    enumerated_any = true;
                    let file_size: u64 = size_res.unwrap_or(0);
                    let rel_path = if folder.rel_path.is_empty() {
                        clean_name.clone()
                    } else {
                        format!("{}/{}", folder.rel_path, clean_name)
                    };

                    let item = DeviceFile {
                        object_id: obj_id,
                        relative_path: rel_path.clone(),
                        filename: clean_name,
                        size: file_size,
                    };
                    on_progress(&rel_path, Some(&item));
                    outcome.files.push(item);
                }
            }

            // Push subfolders in reverse order so DFS pops them in natural enumeration order.
            for sub in child_folders.into_iter().rev() {
                stack.push(sub);
            }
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
}
