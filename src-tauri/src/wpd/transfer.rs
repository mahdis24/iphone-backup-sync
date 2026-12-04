use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use windows::Win32::Devices::PortableDevices::*;
use windows::Win32::System::Com::IStream;
use windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY;
use windows::core::PCWSTR;

use super::get_part_path;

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
