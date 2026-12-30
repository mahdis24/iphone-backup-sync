//! Windows Portable Devices (WPD) / MTP device discovery, traversal, and streaming.

mod discovery;
mod scan;
mod transfer;

use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Devices::PortableDevices::*;
use windows::Win32::System::Com::*;
use windows::core::{PCWSTR, PWSTR};

pub use discovery::{get_connected_devices, is_mass_storage_pnp_id};
pub use scan::{
    PendingFolder, ScanCheckpointUpdate, ScanFilesOutcome, ScanResumeSeed, find_object_id_by_path,
    list_folder_object_ids, scan_files, scan_files_resumable,
};
pub use transfer::{ObjectIdentityCheck, stream_file_to_disk, verify_object_matches_filename};

/// High-level classification of a Windows Portable Device for sorting and selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceCategory {
    /// Confirmed iPhone (or Apple iOS device not explicitly identified as iPad/iPod).
    Iphone,
    /// Other Apple portable device (e.g. iPad, iPod).
    AppleDevice,
    /// Non-Apple MTP/PTP portable device (e.g. Android phone, digital camera).
    PortableDevice,
    /// Block/mass-storage volume surfaced through WPD (e.g. external HDD, USB flash drive).
    MassStorage,
}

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
    /// Device model reported via WPD device properties (e.g., "Apple iPhone").
    pub model: String,
    /// Device protocol reported via WPD device properties (e.g., "MTP: 1.00").
    pub protocol: String,
    /// Numeric `WPD_DEVICE_TYPE` value if available (e.g., 3 = Phone, 1 = Camera).
    pub device_type: Option<u32>,
    /// Classified device category for prioritization and UI grouping.
    pub category: DeviceCategory,
    /// Whether this device was identified as an iOS / iPhone device.
    pub is_iphone: bool,
    /// Whether this device is a block/mass-storage volume (e.g., external HDD, USB drive).
    pub is_mass_storage: bool,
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

/// RAII guard ensuring `IPortableDevice::Close` is called when the session handle is dropped.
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

/// Opens a read-only WPD session (`GENERIC_READ`) for the specified PnP device identifier.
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

pub(super) unsafe fn collect_and_free_pwstrs(ids: &mut [PWSTR], count: usize) -> Vec<String> {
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

/// Reads an object's display name (`WPD_OBJECT_ORIGINAL_FILE_NAME` falling back to
/// `WPD_OBJECT_NAME`) and strips invisible directional Unicode markers.
pub(super) unsafe fn read_object_display_name(values: &IPortableDeviceValues) -> String {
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

/// Returns `true` when a WPD/MTP error may stem from a stale object ID,
/// wedged MTP session, USB disconnect, or transient device communication fault.
pub fn is_recoverable_wpd_error(err: &str) -> bool {
    let lower = err.to_ascii_lowercase();
    lower.contains("0x8007065d")
        || lower.contains("0x8007001f")
        || lower.contains("0x80070015")
        || lower.contains("0x8007001e")
        || lower.contains("0x800700aa")
        || lower.contains("0x80070079")
        || lower.contains("0x80070490")
        || lower.contains("0x8007048f")
        || lower.contains("0x80070037")
        || lower.contains("0x80070016")
        || lower.contains("0x800703e3")
        || lower.contains("0x80042007")
        || lower.contains("0x802a0001")
        || lower.contains("failed to get device content")
        || lower.contains("failed to get iportabledeviceresources")
        || lower.contains("stream read error")
        || lower.contains("incomplete transfer")
        || lower.contains("device session is unavailable")
}

/// Sleeps up to `duration_ms` in small chunks, waking early if any provided atomic flag is set.
pub fn sleep_interruptible(duration_ms: u64, stop_a: &AtomicBool, stop_b: Option<&AtomicBool>) {
    const STEP_MS: u64 = 50;
    let mut elapsed = 0;
    while elapsed < duration_ms {
        if stop_a.load(Ordering::Relaxed) || stop_b.is_some_and(|flag| flag.load(Ordering::Relaxed))
        {
            break;
        }
        let chunk = std::cmp::min(STEP_MS, duration_ms - elapsed);
        std::thread::sleep(std::time::Duration::from_millis(chunk));
        elapsed += chunk;
    }
}
