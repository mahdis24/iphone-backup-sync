use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use windows::Win32::Devices::PortableDevices::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IStream};
use windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY;
use windows::core::{HRESULT, PCWSTR};

use super::{
    clean_unicode_markers, get_part_path, is_recoverable_wpd_error, read_object_display_name,
};

const S_FALSE_HR: HRESULT = HRESULT(1);
const PTP_INCOMPLETE_TRANSFER_HR: u32 = 0x8004_2007;

/// Result of checking whether a WPD object ID still matches the expected filename.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ObjectIdentityCheck {
    Matches,
    Unknown,
    Mismatch { actual_name: String },
}

fn format_known_wpd_code_note(hr_code: u32) -> Option<&'static str> {
    match hr_code {
        PTP_INCOMPLETE_TRANSFER_HR => Some("PTP/MTP IncompleteTransfer"),
        _ => None,
    }
}

fn check_object_name_match(actual_name: &str, expected_filename: &str) -> bool {
    let actual_clean = clean_unicode_markers(actual_name);
    let actual_trimmed = actual_clean.trim();
    if actual_trimmed.is_empty() {
        return true;
    }
    let expected_clean = clean_unicode_markers(expected_filename);
    actual_trimmed.eq_ignore_ascii_case(expected_clean.trim())
}

fn check_oversized_during_read(next_bytes: u64, expected_size: u64) -> Result<(), String> {
    if expected_size > 0 && next_bytes > expected_size {
        return Err(format!(
            "Oversized transfer: stream exceeded expected size of {} bytes (stopped after {} bytes)",
            expected_size, next_bytes
        ));
    }
    Ok(())
}

fn validate_transfer_size(bytes_copied: u64, expected_size: u64) -> Result<(), String> {
    if expected_size == 0 || bytes_copied == expected_size {
        return Ok(());
    }
    if bytes_copied > expected_size {
        Err(format!(
            "Oversized transfer: received {} of {} bytes (stream exceeded expected size)",
            bytes_copied, expected_size
        ))
    } else {
        Err(format!(
            "Incomplete transfer: received {} of {} bytes (stream terminated prematurely)",
            bytes_copied, expected_size
        ))
    }
}

unsafe fn create_name_property_keys() -> Option<IPortableDeviceKeyCollection> {
    let keys: IPortableDeviceKeyCollection =
        unsafe { CoCreateInstance(&PortableDeviceKeyCollection, None, CLSCTX_INPROC_SERVER) }
            .ok()?;
    unsafe {
        let _ = keys.Add(&WPD_OBJECT_ORIGINAL_FILE_NAME);
        let _ = keys.Add(&WPD_OBJECT_NAME);
    }
    Some(keys)
}

/// Checks whether `object_id` still refers to `expected_filename` on the device before streaming,
/// catching stale or reassigned WPD IDs without enumerating the entire folder.
pub fn verify_object_matches_filename(
    device: &IPortableDevice,
    object_id: &str,
    expected_filename: &str,
) -> Result<ObjectIdentityCheck, String> {
    if expected_filename.trim().is_empty() {
        return Ok(ObjectIdentityCheck::Unknown);
    }

    unsafe {
        let content = device
            .Content()
            .map_err(|e| format!("Failed to get device content: {}", e))?;
        let properties = content
            .Properties()
            .map_err(|e| format!("Failed to get content properties: {}", e))?;
        let name_keys = create_name_property_keys();

        let obj_u16: Vec<u16> = object_id.encode_utf16().chain(std::iter::once(0)).collect();
        let pc_obj = PCWSTR(obj_u16.as_ptr());

        let values = match properties.GetValues(pc_obj, name_keys.as_ref()) {
            Ok(v) => v,
            Err(e) => {
                let err_str = e.to_string();
                if is_recoverable_wpd_error(&err_str) {
                    return Err(format!(
                        "Failed to verify object '{}' for {}: {}",
                        object_id, expected_filename, err_str
                    ));
                }
                return Ok(ObjectIdentityCheck::Unknown);
            }
        };

        let actual_name = read_object_display_name(&values);
        let actual_trimmed = actual_name.trim();
        if actual_trimmed.is_empty() {
            return Ok(ObjectIdentityCheck::Unknown);
        }
        if check_object_name_match(actual_trimmed, expected_filename) {
            Ok(ObjectIdentityCheck::Matches)
        } else {
            Ok(ObjectIdentityCheck::Mismatch {
                actual_name: actual_trimmed.to_string(),
            })
        }
    }
}

fn format_disk_io_error(context: &str, err: &std::io::Error) -> String {
    if matches!(err.raw_os_error(), Some(39 | 112)) {
        format!("Disk full ({}): {}", context, err)
    } else {
        format!("{}: {}", context, err)
    }
}

fn property_key_eq(a: &PROPERTYKEY, b: &PROPERTYKEY) -> bool {
    a.fmtid == b.fmtid && a.pid == b.pid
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

    let mut diag_notes: Vec<String> = Vec::new();
    if let Some(code_note) = format_known_wpd_code_note(primary_err.code().0 as u32) {
        diag_notes.push(code_note.to_string());
    }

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
            diag_notes.push(format!(
                "default data stream unavailable ({} supported resource(s) on object)",
                resource_count
            ));
        } else if has_default
            && let Ok(attrs) =
                unsafe { resources.GetResourceAttributes(pc_obj, &WPD_RESOURCE_DEFAULT) }
            && let Ok(can_read) = unsafe { attrs.GetBoolValue(&WPD_RESOURCE_ATTRIBUTE_CAN_READ) }
            && !can_read.as_bool()
        {
            diag_notes.push("default resource reports CAN_READ=false".to_string());
        }
    }

    let base_msg = format!(
        "Failed to get file stream for {}: {}",
        object_id, primary_err
    );
    if diag_notes.is_empty() {
        Err(base_msg)
    } else {
        Err(format!("{} [{}]", base_msg, diag_notes.join("; ")))
    }
}

/// Streams a WPD object into a temporary `.part` file, verifies exact byte length,
/// and atomically renames it to `dest_path`.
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

            let next_bytes = bytes_copied.saturating_add(bytes_read as u64);
            if let Err(err) = check_oversized_during_read(next_bytes, expected_size) {
                drop(file);
                let _ = std::fs::remove_file(&part_path);
                return Err(err);
            }

            if let Err(e) = file.write_all(&buffer[..bytes_read as usize]) {
                drop(file);
                let _ = std::fs::remove_file(&part_path);
                return Err(format_disk_io_error("Disk write error", &e));
            }

            bytes_copied = next_bytes;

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

            // Per COM ISequentialStream / WPD GetStream contract, S_FALSE marks EOF after final bytes.
            if hr == S_FALSE_HR {
                break;
            }
        }

        if let Err(e) = file.flush() {
            drop(file);
            let _ = std::fs::remove_file(&part_path);
            return Err(format_disk_io_error("Failed to flush file", &e));
        }
        drop(file);

        // Crucial validation: ensure complete file transfer!
        if let Err(err) = validate_transfer_size(bytes_copied, expected_size) {
            let _ = std::fs::remove_file(&part_path);
            return Err(err);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_known_wpd_code_note() {
        assert_eq!(
            format_known_wpd_code_note(0x8004_2007),
            Some("PTP/MTP IncompleteTransfer")
        );
        assert_eq!(format_known_wpd_code_note(0x8007_001E), None);
    }

    #[test]
    fn test_check_object_name_match() {
        assert!(check_object_name_match("IMG_2915.MOV", "img_2915.mov"));
        assert!(check_object_name_match(
            "\u{200E}IMG_2915.MOV",
            "IMG_2915.MOV"
        ));
        assert!(check_object_name_match("", "IMG_2915.MOV"));
        assert!(!check_object_name_match("IMG_9999.MOV", "IMG_2915.MOV"));
    }

    #[test]
    fn test_transfer_size_guards() {
        assert!(check_oversized_during_read(100, 100).is_ok());
        assert!(check_oversized_during_read(500, 0).is_ok());
        assert!(
            check_oversized_during_read(101, 100)
                .unwrap_err()
                .contains("Oversized transfer")
        );

        assert!(validate_transfer_size(100, 100).is_ok());
        assert!(validate_transfer_size(500, 0).is_ok());
        assert!(
            validate_transfer_size(90, 100)
                .unwrap_err()
                .contains("Incomplete transfer")
        );
        let over_err = validate_transfer_size(120, 100).unwrap_err();
        assert!(over_err.contains("Oversized transfer"));
        assert!(!over_err.contains("prematurely"));
    }
}
