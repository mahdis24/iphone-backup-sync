use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use windows::Win32::Devices::PortableDevices::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY;
use windows::core::{PCWSTR, PWSTR};

/// Information identifying an enumerated Windows Portable Device.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceInfo {
    /// Plug and Play device identifier.
    pub id: String,
    /// Friendly name of the device (e.g., "Apple iPhone").
    pub name: String,
    /// Manufacturer name string reported by WPD.
    pub manufacturer: String,
    /// Description of the device reported by WPD.
    pub description: String,
    /// Whether this device was identified as an iOS / iPhone device.
    pub is_iphone: bool,
}

/// Metadata representation of a file scanned on a portable device.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceFile {
    /// Internal WPD object ID used for streaming.
    pub object_id: String,
    /// Normalized relative path under the device's storage root.
    pub relative_path: String,
    /// Clean file name without directional Unicode markers.
    pub filename: String,
    /// Exact file size in bytes.
    pub size: u64,
}

/// Strip invisible Unicode directional markers (e.g. \u{200E}, \u{200F}, \u{202A}..=\u{202E})
pub fn clean_unicode_markers(input: &str) -> String {
    input
        .chars()
        .filter(|&c| !matches!(c, '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}'))
        .collect()
}

/// Compute standard path with .part extension
pub fn get_part_path(dest_path: &Path) -> std::path::PathBuf {
    let mut s = dest_path.as_os_str().to_os_string();
    s.push(".part");
    std::path::PathBuf::from(s)
}

/// RAII guard ensuring COM library is initialized for the calling thread and uninitialized on drop.
pub struct ComGuard {
    initialized: bool,
}

impl ComGuard {
    /// Initializes COM multithreaded runtime for the current thread.
    pub fn new() -> Self {
        // S_OK (0x0): we initialized COM on this thread.
        // S_FALSE (0x1): COM was already initialized by another caller on this thread.
        // Only call CoUninitialize on drop if WE initialized it (S_OK); calling it
        // when S_FALSE was returned would decrement the ref-count prematurely.
        let initialized =
            unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) } == windows::core::HRESULT(0);
        ComGuard { initialized }
    }
}

impl Default for ComGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.initialized {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

/// Discovers connected Windows Portable Devices and identifies any connected iPhones.
pub fn get_connected_devices() -> Result<Vec<DeviceInfo>, String> {
    let _com = ComGuard::new();
    unsafe {
        let manager: IPortableDeviceManager =
            CoCreateInstance(&PortableDeviceManager, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| format!("Failed to create IPortableDeviceManager: {}", e))?;

        let mut count: u32 = 0;
        manager
            .GetDevices(std::ptr::null_mut(), &mut count)
            .map_err(|e| format!("Failed to get device count: {}", e))?;

        if count == 0 {
            return Ok(Vec::new());
        }

        let mut device_ids = vec![PWSTR::null(); count as usize];
        if let Err(e) = manager.GetDevices(device_ids.as_mut_ptr(), &mut count) {
            // Free any entries WPD may have partially filled before the call failed.
            for pw in &device_ids {
                if !pw.is_null() {
                    CoTaskMemFree(Some(pw.as_ptr() as *const _));
                }
            }
            return Err(format!("Failed to enumerate device IDs: {}", e));
        }

        // Convert all PnP ID strings to Rust strings up front, freeing COM memory
        // immediately. This guarantees memory is released even if subsequent property
        // reads fail or return early.
        let pnp_string_ids: Vec<String> = device_ids
            .into_iter()
            .filter_map(|pw| {
                if pw.is_null() {
                    return None;
                }
                let s = pw.to_string().unwrap_or_default();
                CoTaskMemFree(Some(pw.as_ptr() as *const _));
                if s.is_empty() { None } else { Some(s) }
            })
            .collect();

        let mut result = Vec::new();

        for id_str in pnp_string_ids {
            let id_u16: Vec<u16> = id_str.encode_utf16().chain(std::iter::once(0)).collect();
            let pc_id = PCWSTR(id_u16.as_ptr());

            let name =
                read_string_property(|buf, len| manager.GetDeviceFriendlyName(pc_id, buf, len));
            let manufacturer =
                read_string_property(|buf, len| manager.GetDeviceManufacturer(pc_id, buf, len));
            let description =
                read_string_property(|buf, len| manager.GetDeviceDescription(pc_id, buf, len));

            let clean_name = clean_unicode_markers(&name);
            let clean_manuf = clean_unicode_markers(&manufacturer);
            let clean_desc = clean_unicode_markers(&description);

            let is_iphone = clean_name.to_lowercase().contains("iphone")
                || clean_desc.to_lowercase().contains("iphone")
                || clean_manuf.to_lowercase().contains("apple");

            result.push(DeviceInfo {
                id: id_str,
                name: if clean_name.is_empty() {
                    "Apple iPhone".to_string()
                } else {
                    clean_name
                },
                manufacturer: clean_manuf,
                description: clean_desc,
                is_iphone,
            });
        }

        Ok(result)
    }
}

pub struct WpdDeviceGuard {
    device: IPortableDevice,
}

impl WpdDeviceGuard {
    pub fn new(device: IPortableDevice) -> Self {
        Self { device }
    }

    pub fn device(&self) -> &IPortableDevice {
        &self.device
    }
}

impl std::ops::Deref for WpdDeviceGuard {
    type Target = IPortableDevice;
    fn deref(&self) -> &Self::Target {
        &self.device
    }
}

impl Drop for WpdDeviceGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = self.device.Close();
        }
    }
}

pub fn open_device(pnp_id: &str) -> Result<WpdDeviceGuard, String> {
    unsafe {
        let device: IPortableDevice =
            match CoCreateInstance(&PortableDeviceFTM, None, CLSCTX_INPROC_SERVER) {
                Ok(d) => d,
                Err(_) => CoCreateInstance(&PortableDevice, None, CLSCTX_INPROC_SERVER)
                    .map_err(|e| format!("Failed to create IPortableDevice: {}", e))?,
            };

        let client_info: IPortableDeviceValues =
            CoCreateInstance(&PortableDeviceValues, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| format!("Failed to create IPortableDeviceValues: {}", e))?;

        const GENERIC_READ_ACCESS: u32 = 0x8000_0000;
        let app_name: Vec<u16> = "iPhone Backup Sync\0".encode_utf16().collect();
        let _ = client_info.SetStringValue(&WPD_CLIENT_NAME, PCWSTR(app_name.as_ptr()));
        let _ = client_info.SetUnsignedIntegerValue(&WPD_CLIENT_MAJOR_VERSION, 1);
        let _ = client_info.SetUnsignedIntegerValue(&WPD_CLIENT_MINOR_VERSION, 0);
        let _ = client_info.SetUnsignedIntegerValue(&WPD_CLIENT_REVISION, 0);
        let _ =
            client_info.SetUnsignedIntegerValue(&WPD_CLIENT_DESIRED_ACCESS, GENERIC_READ_ACCESS);

        let pnp_id_u16: Vec<u16> = pnp_id.encode_utf16().chain(std::iter::once(0)).collect();
        device
            .Open(PCWSTR(pnp_id_u16.as_ptr()), &client_info)
            .map_err(|e| format!("Failed to open WPD device: {}. Please ensure your iPhone is unlocked and trusted.", e))?;

        Ok(WpdDeviceGuard::new(device))
    }
}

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

unsafe fn collect_and_free_pwstrs(ids: &mut [PWSTR], count: usize) -> Vec<String> {
    let mut out = Vec::with_capacity(count);
    for pwstr in ids.iter_mut().take(count) {
        if !pwstr.is_null() {
            let s = unsafe { pwstr.to_string() }.unwrap_or_default();
            unsafe { CoTaskMemFree(Some(pwstr.as_ptr() as *const _)) };
            *pwstr = PWSTR::null();
            if !s.is_empty() {
                out.push(s);
            }
        }
    }
    out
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

                // Get content type
                let content_type = values
                    .GetGuidValue(&WPD_OBJECT_CONTENT_TYPE)
                    .unwrap_or_default();

                // Get name: try ORIGINAL_FILE_NAME first, then fallback to OBJECT_NAME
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
                    // It is a file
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

fn format_disk_io_error(context: &str, err: &std::io::Error) -> String {
    if matches!(err.raw_os_error(), Some(39 | 112)) {
        format!("Disk full ({}): {}", context, err)
    } else {
        format!("{}: {}", context, err)
    }
}

pub fn stream_file_to_disk<F>(
    device: &IPortableDevice,
    object_id: &str,
    dest_path: &Path,
    expected_size: u64,
    abort_flag: &AtomicBool,
    mut progress_cb: F,
) -> Result<(), String>
where
    F: FnMut(u64, u64, f64) -> Result<(), String>,
{
    use std::fs::File;
    use std::io::Write;

    unsafe {
        let content = device
            .Content()
            .map_err(|e| format!("Failed to get device content: {}", e))?;
        let resources = content
            .Transfer()
            .map_err(|e| format!("Failed to get IPortableDeviceResources: {}", e))?;

        let (stream, optimal_buffer_size) = open_object_stream(&resources, object_id)?;

        // Create parent folder if not present
        if let Some(parent) = dest_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| {
                format_disk_io_error(&format!("Failed to create directory {:?}", parent), &e)
            })?;
        }

        // Write to temporary .part file first to protect against incomplete files
        let part_path = get_part_path(dest_path);

        let mut file = File::create(&part_path).map_err(|e| {
            format_disk_io_error(
                &format!("Failed to create temporary file {:?}", part_path),
                &e,
            )
        })?;

        let buf_size = (optimal_buffer_size as usize).clamp(64 * 1024, 256 * 1024);
        let mut buffer = vec![0u8; buf_size];

        let mut bytes_copied: u64 = 0;
        let start_time = Instant::now();
        let mut last_progress_time = Instant::now();

        loop {
            if abort_flag.load(Ordering::Relaxed) {
                drop(file);
                let _ = std::fs::remove_file(&part_path);
                return Err("Aborted by user".to_string());
            }

            let mut bytes_read: u32 = 0;
            let hr = stream.Read(
                buffer.as_mut_ptr() as *mut _,
                buf_size as u32,
                Some(&mut bytes_read),
            );

            if hr.is_err() {
                drop(file);
                let _ = std::fs::remove_file(&part_path);
                return Err(format!("Stream read error: {:?}", hr));
            }

            if bytes_read == 0 {
                break;
            }

            if let Err(e) = file.write_all(&buffer[..bytes_read as usize]) {
                drop(file);
                let _ = std::fs::remove_file(&part_path);
                return Err(format_disk_io_error("Disk write error", &e));
            }

            bytes_copied += bytes_read as u64;

            let now = Instant::now();
            let elapsed_since_last = now.duration_since(last_progress_time).as_secs_f64();
            if elapsed_since_last >= 0.12 {
                let total_elapsed = now.duration_since(start_time).as_secs_f64();
                let speed_bps = if total_elapsed > 0.0 {
                    bytes_copied as f64 / total_elapsed
                } else {
                    0.0
                };
                last_progress_time = now;
                if let Err(e) = progress_cb(bytes_copied, expected_size, speed_bps) {
                    drop(file);
                    let _ = std::fs::remove_file(&part_path);
                    return Err(e);
                }
            }
        }

        if let Err(e) = file.flush() {
            drop(file);
            let _ = std::fs::remove_file(&part_path);
            return Err(format_disk_io_error("Failed to flush file", &e));
        }
        drop(file);

        // Crucial validation: ensure complete file transfer!
        if expected_size > 0 && bytes_copied != expected_size {
            let _ = std::fs::remove_file(&part_path);
            return Err(format!(
                "Incomplete transfer: received {} of {} bytes (stream terminated prematurely)",
                bytes_copied, expected_size
            ));
        }

        // Rename .part to final destination.
        // On NTFS, rename() atomically replaces the target if it already exists, so the
        // exists()/remove_file() pre-check is unnecessary and introduces a TOCTOU race.
        std::fs::rename(&part_path, dest_path).map_err(|e| {
            let _ = std::fs::remove_file(&part_path);
            format_disk_io_error(
                &format!("Failed to rename {:?} to {:?}", part_path, dest_path),
                &e,
            )
        })?;

        Ok(())
    }
}

fn property_key_eq(a: &PROPERTYKEY, b: &PROPERTYKEY) -> bool {
    a.fmtid == b.fmtid && a.pid == b.pid
}

/// Reads an object's display name (`WPD_OBJECT_ORIGINAL_FILE_NAME` falling back to
/// `WPD_OBJECT_NAME`) and strips invisible directional Unicode markers.
unsafe fn read_object_display_name(values: &IPortableDeviceValues) -> String {
    let raw_name = unsafe {
        match values.GetStringValue(&WPD_OBJECT_ORIGINAL_FILE_NAME) {
            Ok(name_pwstr) => {
                let s = name_pwstr.to_string().unwrap_or_default();
                CoTaskMemFree(Some(name_pwstr.as_ptr() as *const _));
                s
            }
            Err(_) => match values.GetStringValue(&WPD_OBJECT_NAME) {
                Ok(name_pwstr) => {
                    let s = name_pwstr.to_string().unwrap_or_default();
                    CoTaskMemFree(Some(name_pwstr.as_ptr() as *const _));
                    s
                }
                Err(_) => String::new(),
            },
        }
    };
    clean_unicode_markers(&raw_name)
}

/// Opens a read-only `IStream` for a WPD object, checking `GetSupportedResources`
/// and falling back to `WPD_RESOURCE_GENERIC` only when `WPD_RESOURCE_DEFAULT` is absent.
unsafe fn open_object_stream(
    resources: &IPortableDeviceResources,
    object_id: &str,
) -> Result<(IStream, u32), String> {
    let obj_u16: Vec<u16> = object_id.encode_utf16().chain(std::iter::once(0)).collect();
    let pc_obj = PCWSTR(obj_u16.as_ptr());

    let mut optimal_buffer_size: u32 = 0;
    let mut stream: Option<IStream> = None;

    let primary_err = match unsafe {
        resources.GetStream(
            pc_obj,
            &WPD_RESOURCE_DEFAULT,
            0, // STGM_READ
            &mut optimal_buffer_size,
            &mut stream,
        )
    } {
        Ok(()) => {
            let s = stream.ok_or_else(|| "GetStream returned null stream".to_string())?;
            return Ok((s, optimal_buffer_size));
        }
        Err(e) => e,
    };

    let mut diag_note: Option<String> = None;

    if let Ok(keys) = unsafe { resources.GetSupportedResources(pc_obj) } {
        let mut resource_count: u32 = 0;
        let _ = unsafe { keys.GetCount((&raw mut resource_count).cast_const()) };

        let mut has_default = false;
        let mut has_generic = false;
        for idx in 0..resource_count {
            let mut key = PROPERTYKEY::default();
            if unsafe { keys.GetAt(idx, (&raw mut key).cast_const()) }.is_ok() {
                if property_key_eq(&key, &WPD_RESOURCE_DEFAULT) {
                    has_default = true;
                } else if property_key_eq(&key, &WPD_RESOURCE_GENERIC) {
                    has_generic = true;
                }
            }
        }

        if !has_default && has_generic {
            let mut gen_buf_size: u32 = 0;
            let mut gen_stream: Option<IStream> = None;
            if unsafe {
                resources.GetStream(
                    pc_obj,
                    &WPD_RESOURCE_GENERIC,
                    0, // STGM_READ
                    &mut gen_buf_size,
                    &mut gen_stream,
                )
            }
            .is_ok()
                && let Some(s) = gen_stream
            {
                return Ok((s, gen_buf_size));
            }
        }

        if !has_default && !has_generic {
            diag_note = Some(format!(
                "default data stream unavailable ({} supported resource(s) on object)",
                resource_count
            ));
        } else if has_default
            && let Ok(attrs) =
                unsafe { resources.GetResourceAttributes(pc_obj, &WPD_RESOURCE_DEFAULT) }
            && let Ok(can_read) = unsafe { attrs.GetBoolValue(&WPD_RESOURCE_ATTRIBUTE_CAN_READ) }
            && !can_read.as_bool()
        {
            diag_note = Some("default resource reports CAN_READ=false".to_string());
        }
    }

    let base_msg = format!(
        "Failed to get file stream for {}: {}",
        object_id, primary_err
    );
    match diag_note {
        Some(note) => Err(format!("{} [{}]", base_msg, note)),
        None => Err(base_msg),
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

const MAX_TRANSPARENT_ROOT_HOPS: usize = 4;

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

unsafe fn read_string_property<F>(mut fetch: F) -> String
where
    F: FnMut(PWSTR, *mut u32) -> windows::core::Result<()>,
{
    let mut len: u32 = 0;
    if fetch(PWSTR::null(), &mut len).is_ok() && len > 0 {
        let mut buf = vec![0u16; len as usize];
        if fetch(PWSTR(buf.as_mut_ptr()), &mut len).is_ok() {
            let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            return String::from_utf16_lossy(&buf[..end]);
        }
    }
    String::new()
}
