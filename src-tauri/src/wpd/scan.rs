use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Devices::PortableDevices::*;
use windows::Win32::System::Com::*;
use windows::core::{PCWSTR, PWSTR};

use super::{DeviceFile, clean_unicode_markers, collect_and_free_pwstrs, read_object_display_name};

const MAX_TRANSPARENT_ROOT_HOPS: usize = 4;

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

/// Recursively enumerates all files on an open WPD device starting from `"DEVICE"`.
pub fn scan_files<F>(
    device: &IPortableDevice,
    cancel_flag: &AtomicBool,
    mut on_progress: F,
) -> Result<Vec<DeviceFile>, String>
where
    F: FnMut(&str, Option<&DeviceFile>),
{
    unsafe {
        let content = device
            .Content()
            .map_err(|e| format!("Failed to get device content: {}", e))?;
        let properties = content
            .Properties()
            .map_err(|e| format!("Failed to get content properties: {}", e))?;

        let scan_keys = create_scan_property_keys();
        let mut all_files = Vec::new();
        let mut first_root_err: Option<String> = None;
        // Traverse starting from root "DEVICE"
        let enumerated_any = traverse_object(
            &content,
            &properties,
            scan_keys.as_ref(),
            "DEVICE",
            "",
            &mut all_files,
            cancel_flag,
            &mut first_root_err,
            &mut on_progress,
        )?;

        if !enumerated_any && all_files.is_empty() {
            let detail = first_root_err
                .map(|e| format!(" ({})", e))
                .unwrap_or_default();
            return Err(format!(
                "No accessible storage containers were found on the device{}. Please ensure your iPhone is unlocked and trusted.",
                detail
            ));
        }

        Ok(all_files)
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn traverse_object<F>(
    content: &IPortableDeviceContent,
    properties: &IPortableDeviceProperties,
    scan_keys: Option<&IPortableDeviceKeyCollection>,
    parent_id: &str,
    current_rel_path: &str,
    collected: &mut Vec<DeviceFile>,
    cancel_flag: &AtomicBool,
    first_root_err: &mut Option<String>,
    on_progress: &mut F,
) -> Result<bool, String>
where
    F: FnMut(&str, Option<&DeviceFile>),
{
    if cancel_flag.load(Ordering::Relaxed) {
        return Err("Scan cancelled by user".to_string());
    }

    unsafe {
        let parent_id_u16: Vec<u16> = parent_id.encode_utf16().chain(std::iter::once(0)).collect();
        let enum_objects: IEnumPortableDeviceObjectIDs =
            match content.EnumObjects(0, PCWSTR(parent_id_u16.as_ptr()), None) {
                Ok(e) => e,
                Err(e) => {
                    // Top-level non-storage functional objects under DEVICE may not support enumeration,
                    // but failing on DEVICE itself or inside a media folder must surface an error rather than
                    // silently returning a truncated scan. For top-level functional containers directly under
                    // DEVICE (e.g. localized "Internal Storage"), returning Ok(false) allows the parent
                    // DEVICE loop to detect if no storage container succeeded and surface the underlying error.
                    if parent_id == "DEVICE" || !current_rel_path.is_empty() {
                        let label = if current_rel_path.is_empty() {
                            parent_id
                        } else {
                            current_rel_path
                        };
                        return Err(format!("Failed to enumerate folder '{}': {}", label, e));
                    }
                    if first_root_err.is_none() {
                        *first_root_err = Some(e.to_string());
                    }
                    return Ok(false);
                }
            };

        let mut enumerated_any_child = parent_id != "DEVICE";

        loop {
            if cancel_flag.load(Ordering::Relaxed) {
                return Err("Scan cancelled by user".to_string());
            }

            let mut object_ids: [PWSTR; 32] = [PWSTR::null(); 32];
            let mut fetched: u32 = 0;
            let hr = enum_objects.Next(&mut object_ids, &mut fetched);
            let batch_ids = collect_and_free_pwstrs(&mut object_ids, fetched as usize);
            if hr.is_err() {
                let label = if current_rel_path.is_empty() {
                    parent_id
                } else {
                    current_rel_path
                };
                return Err(format!(
                    "Device enumeration interrupted in '{}': {:?}",
                    label, hr
                ));
            }
            if fetched == 0 {
                break;
            }

            for obj_id in batch_ids {
                if cancel_flag.load(Ordering::Relaxed) {
                    return Err("Scan cancelled by user".to_string());
                }

                let obj_u16: Vec<u16> = obj_id.encode_utf16().chain(std::iter::once(0)).collect();
                let pc_obj = PCWSTR(obj_u16.as_ptr());

                let values = match properties.GetValues(pc_obj, scan_keys) {
                    Ok(v) => v,
                    Err(_) => continue,
                };

                let content_type = values
                    .GetGuidValue(&WPD_OBJECT_CONTENT_TYPE)
                    .unwrap_or_default();

                let clean_name = read_object_display_name(&values);
                if clean_name.is_empty() {
                    continue;
                }

                let is_folder = content_type == WPD_CONTENT_TYPE_FOLDER
                    || content_type == WPD_CONTENT_TYPE_FUNCTIONAL_OBJECT;

                if is_folder {
                    // Do not prepend the device functional/storage root (e.g. "Internal Storage",
                    // localized names like "Almacenamiento interno", or top-level containers under "DEVICE")
                    let is_storage_root = parent_id == "DEVICE"
                        || content_type == WPD_CONTENT_TYPE_FUNCTIONAL_OBJECT
                        || clean_name.eq_ignore_ascii_case("Internal Storage");

                    let next_rel_path = if is_storage_root {
                        current_rel_path.to_string()
                    } else if current_rel_path.is_empty() {
                        clean_name.clone()
                    } else {
                        format!("{}/{}", current_rel_path, clean_name)
                    };

                    if !next_rel_path.is_empty() {
                        on_progress(&next_rel_path, None);
                    }

                    if traverse_object(
                        content,
                        properties,
                        scan_keys,
                        &obj_id,
                        &next_rel_path,
                        collected,
                        cancel_flag,
                        first_root_err,
                        on_progress,
                    )? {
                        enumerated_any_child = true;
                    }
                } else {
                    enumerated_any_child = true;
                    let file_size: u64 = values
                        .GetUnsignedLargeIntegerValue(&WPD_OBJECT_SIZE)
                        .unwrap_or(0);
                    let rel_path = if current_rel_path.is_empty() {
                        clean_name.clone()
                    } else {
                        format!("{}/{}", current_rel_path, clean_name)
                    };

                    let item = DeviceFile {
                        object_id: obj_id,
                        relative_path: rel_path.clone(),
                        filename: clean_name,
                        size: file_size,
                    };
                    on_progress(&rel_path, Some(&item));
                    collected.push(item);
                }
            }

            if hr == windows::core::HRESULT(1) {
                // S_FALSE indicates end of enumeration
                break;
            }
        }

        Ok(enumerated_any_child)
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
