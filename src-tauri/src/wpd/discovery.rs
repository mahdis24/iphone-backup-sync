use windows::Win32::Devices::PortableDevices::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY;
use windows::core::{PCWSTR, PWSTR};

use super::{ComGuard, DeviceCategory, DeviceInfo, clean_unicode_markers, open_device};

#[derive(Debug, Default, Clone)]
struct RawDeviceMetadata {
    id: String,
    mgr_name: String,
    mgr_manufacturer: String,
    mgr_description: String,
    mgr_device_type: Option<u32>,
    wpd_name: Option<String>,
    wpd_manufacturer: Option<String>,
    wpd_model: Option<String>,
    wpd_protocol: Option<String>,
    wpd_device_type: Option<u32>,
}

/// Returns `true` when the PnP device identifier clearly corresponds to a block/mass-storage
/// volume or disk interface (e.g., external USB HDD/SSD, flash drive, SD card reader) rather
/// than an MTP/PTP portable device.
pub fn is_mass_storage_pnp_id(pnp_id: &str) -> bool {
    let lower = pnp_id.to_ascii_lowercase();
    lower.contains("usbstor")
        || lower.contains("storage#volume")
        || lower.contains("#disk&")
        || lower.contains("sbp2#")
        || lower.contains("wpdbusenumroot")
        || lower.contains("swd#wpdbusenum#_??_")
}

fn is_generic_driver_string(value: &str) -> bool {
    let trimmed = value.trim();
    trimmed.is_empty()
        || (trimmed.starts_with('(') && trimmed.ends_with(')'))
        || trimmed.eq_ignore_ascii_case("microsoft")
}

fn is_mtp_or_ptp_protocol(protocol: &str) -> bool {
    let lower = protocol.to_ascii_lowercase();
    lower.contains("mtp") || lower.contains("ptp")
}

fn contains_apple_vendor_id(pnp_id: &str) -> bool {
    pnp_id.to_ascii_lowercase().contains("vid_05ac")
}

fn build_device_info(raw: RawDeviceMetadata) -> DeviceInfo {
    let clean_mgr_name = clean_unicode_markers(&raw.mgr_name).trim().to_string();
    let clean_mgr_manuf = clean_unicode_markers(&raw.mgr_manufacturer)
        .trim()
        .to_string();
    let clean_desc = clean_unicode_markers(&raw.mgr_description)
        .trim()
        .to_string();

    let clean_wpd_name = raw
        .wpd_name
        .as_deref()
        .map(|s| clean_unicode_markers(s).trim().to_string())
        .unwrap_or_default();
    let clean_wpd_manuf = raw
        .wpd_manufacturer
        .as_deref()
        .map(|s| clean_unicode_markers(s).trim().to_string())
        .unwrap_or_default();
    let clean_model = raw
        .wpd_model
        .as_deref()
        .map(|s| clean_unicode_markers(s).trim().to_string())
        .unwrap_or_default();
    let clean_protocol = raw
        .wpd_protocol
        .as_deref()
        .map(|s| clean_unicode_markers(s).trim().to_string())
        .unwrap_or_default();

    let device_type = raw.wpd_device_type.or(raw.mgr_device_type);

    // Prefer device-reported WPD manufacturer when PnP reports a generic Windows class driver
    // (such as "(Standard MTP-compliant device)" or localized equivalents).
    let manufacturer = if !clean_wpd_manuf.is_empty()
        && (is_generic_driver_string(&clean_mgr_manuf)
            || clean_wpd_manuf.to_ascii_lowercase().contains("apple"))
    {
        clean_wpd_manuf.clone()
    } else if !clean_mgr_manuf.is_empty() {
        clean_mgr_manuf.clone()
    } else {
        clean_wpd_manuf.clone()
    };

    let pnp_lower = raw.id.to_ascii_lowercase();
    let has_apple_vid = contains_apple_vendor_id(&raw.id);
    let name_lower = clean_mgr_name.to_ascii_lowercase();
    let wpd_name_lower = clean_wpd_name.to_ascii_lowercase();
    let desc_lower = clean_desc.to_ascii_lowercase();
    let model_lower = clean_model.to_ascii_lowercase();
    let manuf_lower = manufacturer.to_ascii_lowercase();
    let wpd_manuf_lower = clean_wpd_manuf.to_ascii_lowercase();

    let has_iphone_model_or_desc = model_lower.contains("iphone") || desc_lower.contains("iphone");
    let has_iphone_name = name_lower.contains("iphone") || wpd_name_lower.contains("iphone");
    let has_ipad_or_ipod = model_lower.contains("ipad")
        || desc_lower.contains("ipad")
        || name_lower.contains("ipad")
        || wpd_name_lower.contains("ipad")
        || model_lower.contains("ipod")
        || desc_lower.contains("ipod")
        || name_lower.contains("ipod")
        || wpd_name_lower.contains("ipod");
    let has_apple_metadata = manuf_lower.contains("apple")
        || wpd_manuf_lower.contains("apple")
        || model_lower.contains("apple")
        || desc_lower.contains("apple");

    let is_mtp_ptp = is_mtp_or_ptp_protocol(&clean_protocol);
    let is_media_or_phone_type = matches!(
        device_type,
        Some(v)
            if v == WPD_DEVICE_TYPE_CAMERA.0 as u32
                || v == WPD_DEVICE_TYPE_MEDIA_PLAYER.0 as u32
                || v == WPD_DEVICE_TYPE_PHONE.0 as u32
                || v == WPD_DEVICE_TYPE_VIDEO.0 as u32
                || v == WPD_DEVICE_TYPE_AUDIO_RECORDER.0 as u32
    );

    // Treat PnP-identified storage volumes and generic WPDBUSENUM volume nodes without
    // Apple/MTP/phone signals as mass storage so external HDDs (even if labeled "iPhone Backup")
    // are never misclassified as an iPhone.
    let is_mass_storage = is_mass_storage_pnp_id(&raw.id)
        || (pnp_lower.contains("wpdbusenum")
            && !has_apple_vid
            && !has_apple_metadata
            && !model_lower.contains("iphone")
            && !is_mtp_ptp
            && !is_media_or_phone_type);

    let is_apple_non_storage = !is_mass_storage
        && (has_apple_vid
            || has_apple_metadata
            || has_iphone_model_or_desc
            || has_iphone_name
            || has_ipad_or_ipod);

    let category = if is_mass_storage {
        DeviceCategory::MassStorage
    } else if has_iphone_model_or_desc
        || has_iphone_name
        || (is_apple_non_storage && !has_ipad_or_ipod)
    {
        DeviceCategory::Iphone
    } else if is_apple_non_storage {
        DeviceCategory::AppleDevice
    } else {
        DeviceCategory::PortableDevice
    };

    let is_iphone = category == DeviceCategory::Iphone;

    let preferred_name = if !clean_mgr_name.is_empty() {
        clean_mgr_name
    } else if !clean_wpd_name.is_empty() {
        clean_wpd_name
    } else {
        String::new()
    };

    let name = if !preferred_name.is_empty() {
        preferred_name
    } else {
        match category {
            DeviceCategory::Iphone => "Apple iPhone".to_string(),
            DeviceCategory::AppleDevice => {
                if !clean_model.is_empty() {
                    clean_model.clone()
                } else if !clean_desc.is_empty() {
                    clean_desc.clone()
                } else {
                    "Apple Device".to_string()
                }
            }
            DeviceCategory::MassStorage => {
                if !clean_desc.is_empty() {
                    clean_desc.clone()
                } else if !manufacturer.is_empty() {
                    manufacturer.clone()
                } else {
                    "USB Storage Drive".to_string()
                }
            }
            DeviceCategory::PortableDevice => {
                if !clean_model.is_empty() {
                    clean_model.clone()
                } else if !clean_desc.is_empty() {
                    clean_desc.clone()
                } else if !manufacturer.is_empty() {
                    manufacturer.clone()
                } else {
                    "Portable Device".to_string()
                }
            }
        }
    };

    DeviceInfo {
        id: raw.id,
        name,
        manufacturer,
        description: clean_desc,
        model: clean_model,
        protocol: clean_protocol,
        device_type,
        category,
        is_iphone,
        is_mass_storage,
    }
}

fn device_sort_key(dev: &DeviceInfo) -> (u8, String, String) {
    let phone_type = WPD_DEVICE_TYPE_PHONE.0 as u32;
    let camera_type = WPD_DEVICE_TYPE_CAMERA.0 as u32;
    let has_explicit_iphone_text = dev.name.to_ascii_lowercase().contains("iphone")
        || dev.model.to_ascii_lowercase().contains("iphone")
        || dev.description.to_ascii_lowercase().contains("iphone");

    let tier = match dev.category {
        DeviceCategory::Iphone => {
            if has_explicit_iphone_text || dev.device_type == Some(phone_type) {
                0
            } else {
                1
            }
        }
        DeviceCategory::AppleDevice => 2,
        DeviceCategory::PortableDevice => {
            if dev.device_type == Some(phone_type)
                || dev.device_type == Some(camera_type)
                || is_mtp_or_ptp_protocol(&dev.protocol)
            {
                3
            } else {
                4
            }
        }
        DeviceCategory::MassStorage => 5,
    };

    (
        tier,
        dev.name.to_ascii_lowercase(),
        dev.id.to_ascii_lowercase(),
    )
}

fn sort_devices(devices: &mut [DeviceInfo]) {
    devices.sort_by_cached_key(device_sort_key);
}

unsafe fn create_device_property_keys() -> Option<IPortableDeviceKeyCollection> {
    let keys: IPortableDeviceKeyCollection =
        unsafe { CoCreateInstance(&PortableDeviceKeyCollection, None, CLSCTX_INPROC_SERVER) }
            .ok()?;
    unsafe {
        let _ = keys.Add(&WPD_DEVICE_FRIENDLY_NAME);
        let _ = keys.Add(&WPD_DEVICE_MANUFACTURER);
        let _ = keys.Add(&WPD_DEVICE_MODEL);
        let _ = keys.Add(&WPD_DEVICE_PROTOCOL);
        let _ = keys.Add(&WPD_DEVICE_TYPE);
    }
    Some(keys)
}

unsafe fn read_values_string(values: &IPortableDeviceValues, key: &PROPERTYKEY) -> Option<String> {
    let pwstr = unsafe { values.GetStringValue(key) }.ok()?;
    if pwstr.is_null() {
        return None;
    }
    let s = unsafe { pwstr.to_string() }.unwrap_or_default();
    unsafe { CoTaskMemFree(Some(pwstr.as_ptr() as *const _)) };
    let cleaned = clean_unicode_markers(&s).trim().to_string();
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned)
    }
}

unsafe fn read_manager_device_type(manager: &IPortableDeviceManager, pc_id: PCWSTR) -> Option<u32> {
    let prop_name = windows::core::w!("PortableDeviceType");
    let mut data_type: u32 = 0;
    let mut data_size: u32 = 0;
    let _ = unsafe {
        manager.GetDeviceProperty(
            pc_id,
            prop_name,
            std::ptr::null_mut(),
            &mut data_size,
            &mut data_type,
        )
    };
    if !(4..=64).contains(&data_size) {
        return None;
    }
    let mut buf = vec![0u8; data_size as usize];
    if unsafe {
        manager.GetDeviceProperty(
            pc_id,
            prop_name,
            buf.as_mut_ptr(),
            &mut data_size,
            &mut data_type,
        )
    }
    .is_ok()
        && data_size >= 4
        && data_type == 4
    {
        return Some(u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]));
    }
    None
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

#[derive(Debug, Default)]
struct WpdObjectDeviceProps {
    friendly_name: Option<String>,
    manufacturer: Option<String>,
    model: Option<String>,
    protocol: Option<String>,
    device_type: Option<u32>,
}

fn probe_wpd_device_properties(pnp_id: &str) -> Option<WpdObjectDeviceProps> {
    let device = open_device(pnp_id).ok()?;
    unsafe {
        let content = device.Content().ok()?;
        let properties = content.Properties().ok()?;
        let keys = create_device_property_keys();
        let values = properties
            .GetValues(WPD_DEVICE_OBJECT_ID, keys.as_ref())
            .or_else(|_| properties.GetValues(WPD_DEVICE_OBJECT_ID, None))
            .ok()?;

        Some(WpdObjectDeviceProps {
            friendly_name: read_values_string(&values, &WPD_DEVICE_FRIENDLY_NAME),
            manufacturer: read_values_string(&values, &WPD_DEVICE_MANUFACTURER),
            model: read_values_string(&values, &WPD_DEVICE_MODEL),
            protocol: read_values_string(&values, &WPD_DEVICE_PROTOCOL),
            device_type: values.GetUnsignedIntegerValue(&WPD_DEVICE_TYPE).ok(),
        })
    }
}

/// Discovers connected Windows Portable Devices, classifies them via PnP and WPD
/// device properties, and sorts preferred Apple / iPhone devices ahead of mass storage.
pub fn get_connected_devices() -> Result<Vec<DeviceInfo>, String> {
    let _com = ComGuard::new();
    unsafe {
        let manager: IPortableDeviceManager =
            CoCreateInstance(&PortableDeviceManager, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| format!("Failed to create IPortableDeviceManager: {}", e))?;

        let _ = manager.RefreshDeviceList();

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

        let mut seen_ids = std::collections::HashSet::new();
        let mut result = Vec::new();

        for id_str in pnp_string_ids {
            if !seen_ids.insert(id_str.to_ascii_lowercase()) {
                continue;
            }

            let id_u16: Vec<u16> = id_str.encode_utf16().chain(std::iter::once(0)).collect();
            let pc_id = PCWSTR(id_u16.as_ptr());

            let mgr_name =
                read_string_property(|buf, len| manager.GetDeviceFriendlyName(pc_id, buf, len));
            let mgr_manufacturer =
                read_string_property(|buf, len| manager.GetDeviceManufacturer(pc_id, buf, len));
            let mgr_description =
                read_string_property(|buf, len| manager.GetDeviceDescription(pc_id, buf, len));
            let mgr_device_type = read_manager_device_type(&manager, pc_id);

            // Avoid opening block/mass-storage volumes during enumeration so sleeping
            // external HDDs are never spun up unnecessarily.
            let wpd_props = if is_mass_storage_pnp_id(&id_str) {
                None
            } else {
                probe_wpd_device_properties(&id_str)
            };

            let (wpd_name, wpd_manufacturer, wpd_model, wpd_protocol, wpd_device_type) =
                match wpd_props {
                    Some(props) => (
                        props.friendly_name,
                        props.manufacturer,
                        props.model,
                        props.protocol,
                        props.device_type,
                    ),
                    None => (None, None, None, None, None),
                };

            result.push(build_device_info(RawDeviceMetadata {
                id: id_str,
                mgr_name,
                mgr_manufacturer,
                mgr_description,
                mgr_device_type,
                wpd_name,
                wpd_manufacturer,
                wpd_model,
                wpd_protocol,
                wpd_device_type,
            }));
        }

        sort_devices(&mut result);

        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_mass_storage_pnp_id_detection() {
        assert!(is_mass_storage_pnp_id(
            r"\\?\wpdbusenumroot#umb#2&37c186b&0&storage#volume#_??_usbstor#disk&ven_wd&prod_elements_2621&rev_1019#5758#{6ac27878-a6fa-4155-ba85-f98f491d4f33}"
        ));
        assert!(is_mass_storage_pnp_id(
            r"\\?\swd#wpdbusenum#_??_usbstor#disk&ven_sandisk&prod_ultra#1234#{6ac27878-a6fa-4155-ba85-f98f491d4f33}"
        ));
        assert!(is_mass_storage_pnp_id(
            r"\\?\swd#wpdbusenum#_??_scsi#disk&ven_samsung&prod_portable_ssd_t7#5678#{6ac27878-a6fa-4155-ba85-f98f491d4f33}"
        ));
        assert!(is_mass_storage_pnp_id(
            r"\\?\swd#wpdbusenum#_??_storage#volume#{abcd}#{6ac27878-a6fa-4155-ba85-f98f491d4f33}"
        ));

        assert!(!is_mass_storage_pnp_id(
            r"\\?\usb#vid_05ac&pid_12a8&mi_00#7&12345&0&0000#{6ac27878-a6fa-4155-ba85-f98f491d4f33}"
        ));
        assert!(!is_mass_storage_pnp_id(
            r"\\?\usb#vid_04e8&pid_6860#123456#{6ac27878-a6fa-4155-ba85-f98f491d4f33}"
        ));
    }

    #[test]
    fn test_external_hdd_labeled_iphone_backup_is_not_classified_as_iphone() {
        let usbstor_hdd = build_device_info(RawDeviceMetadata {
            id: r"\\?\swd#wpdbusenum#_??_usbstor#disk&ven_wd&prod_my_passport#123#{6ac27878-a6fa-4155-ba85-f98f491d4f33}".to_string(),
            mgr_name: "iPhone Backup".to_string(),
            mgr_manufacturer: "(Standard disk drives)".to_string(),
            mgr_description: "My Passport".to_string(),
            ..Default::default()
        });
        assert_eq!(usbstor_hdd.category, DeviceCategory::MassStorage);
        assert!(usbstor_hdd.is_mass_storage);
        assert!(!usbstor_hdd.is_iphone);

        let generic_volume = build_device_info(RawDeviceMetadata {
            id: r"\\?\swd#wpdbusenum#{11111111-2222-3333-4444-555555555555}#0000000000100000#{6ac27878-a6fa-4155-ba85-f98f491d4f33}".to_string(),
            mgr_name: "iPhone Backup".to_string(),
            mgr_manufacturer: "Microsoft".to_string(),
            mgr_description: "External Drive".to_string(),
            wpd_device_type: Some(WPD_DEVICE_TYPE_GENERIC.0 as u32),
            ..Default::default()
        });
        assert_eq!(generic_volume.category, DeviceCategory::MassStorage);
        assert!(generic_volume.is_mass_storage);
        assert!(!generic_volume.is_iphone);
    }

    #[test]
    fn test_unnamed_external_drive_never_defaults_to_apple_iphone_name() {
        let drive = build_device_info(RawDeviceMetadata {
            id: r"\\?\wpdbusenumroot#umb#2&37c186b&0&storage#volume#_??_usbstor#disk&ven_wd#1#{6ac27878-a6fa-4155-ba85-f98f491d4f33}".to_string(),
            mgr_name: String::new(),
            mgr_manufacturer: "(Standard disk drives)".to_string(),
            mgr_description: String::new(),
            ..Default::default()
        });
        assert!(!drive.is_iphone);
        assert!(drive.is_mass_storage);
        assert_ne!(drive.name, "Apple iPhone");
        assert_eq!(drive.name, "(Standard disk drives)");
    }

    #[test]
    fn test_renamed_iphone_detected_via_vid_05ac_and_wpd_properties() {
        // Renamed iPhone under localized Windows generic MTP driver without WPD session props (e.g. locked)
        let locked_german_iphone = build_device_info(RawDeviceMetadata {
            id: r"\\?\usb#vid_05ac&pid_12a8&mi_00#7&12345&0&0000#{6ac27878-a6fa-4155-ba85-f98f491d4f33}".to_string(),
            mgr_name: "Uwes Handy".to_string(),
            mgr_manufacturer: "(Standardmaessiges MTP-Geraet)".to_string(),
            mgr_description: "MTP-USB-Geraet".to_string(),
            ..Default::default()
        });
        assert_eq!(locked_german_iphone.category, DeviceCategory::Iphone);
        assert!(locked_german_iphone.is_iphone);
        assert!(!locked_german_iphone.is_mass_storage);
        assert_eq!(locked_german_iphone.name, "Uwes Handy");

        // Non-VID PnP ID identified via WPD object properties on DEVICE
        let wpd_identified_iphone = build_device_info(RawDeviceMetadata {
            id: r"\\?\custom#mtp#device1".to_string(),
            mgr_name: "My Phone".to_string(),
            mgr_manufacturer: "(Standard MTP-compliant device)".to_string(),
            mgr_description: "MTP USB Device".to_string(),
            wpd_manufacturer: Some("Apple Inc.".to_string()),
            wpd_model: Some("iPhone 15 Pro".to_string()),
            wpd_protocol: Some("MTP: 1.00".to_string()),
            wpd_device_type: Some(WPD_DEVICE_TYPE_PHONE.0 as u32),
            ..Default::default()
        });
        assert_eq!(wpd_identified_iphone.category, DeviceCategory::Iphone);
        assert!(wpd_identified_iphone.is_iphone);
        assert_eq!(wpd_identified_iphone.manufacturer, "Apple Inc.");
        assert_eq!(wpd_identified_iphone.model, "iPhone 15 Pro");
        assert_eq!(wpd_identified_iphone.protocol, "MTP: 1.00");
    }

    #[test]
    fn test_sort_devices_prioritizes_iphone_over_external_hdds_and_other_devices() {
        let mut devices = vec![
            build_device_info(RawDeviceMetadata {
                id: r"\\?\swd#wpdbusenum#_??_usbstor#disk&ven_wd#1".to_string(),
                mgr_name: "Elements".to_string(),
                mgr_manufacturer: "Western Digital".to_string(),
                mgr_description: "Elements".to_string(),
                ..Default::default()
            }),
            build_device_info(RawDeviceMetadata {
                id: r"\\?\swd#wpdbusenum#_??_scsi#disk&ven_samsung#2".to_string(),
                mgr_name: "iPhone Backup".to_string(),
                mgr_manufacturer: "Samsung".to_string(),
                mgr_description: "Portable SSD T7".to_string(),
                ..Default::default()
            }),
            build_device_info(RawDeviceMetadata {
                id: r"\\?\usb#vid_18d1&pid_4ee1#3".to_string(),
                mgr_name: "Pixel 8".to_string(),
                mgr_manufacturer: "Google".to_string(),
                mgr_description: "MTP Device".to_string(),
                wpd_protocol: Some("MTP: 1.00".to_string()),
                wpd_device_type: Some(WPD_DEVICE_TYPE_PHONE.0 as u32),
                ..Default::default()
            }),
            build_device_info(RawDeviceMetadata {
                id: r"\\?\usb#vid_05ac&pid_12ab#4".to_string(),
                mgr_name: "Work iPad".to_string(),
                mgr_manufacturer: "Apple Inc.".to_string(),
                mgr_description: "Apple iPad".to_string(),
                wpd_model: Some("iPad Pro".to_string()),
                ..Default::default()
            }),
            build_device_info(RawDeviceMetadata {
                id: r"\\?\usb#vid_05ac&pid_12a8&mi_00#5".to_string(),
                mgr_name: "Uwes Handy".to_string(),
                mgr_manufacturer: "(Standard MTP)".to_string(),
                mgr_description: "MTP Device".to_string(),
                wpd_model: Some("iPhone".to_string()),
                wpd_device_type: Some(WPD_DEVICE_TYPE_PHONE.0 as u32),
                ..Default::default()
            }),
        ];

        sort_devices(&mut devices);

        assert_eq!(devices[0].name, "Uwes Handy");
        assert_eq!(devices[0].category, DeviceCategory::Iphone);
        assert_eq!(devices[1].name, "Work iPad");
        assert_eq!(devices[1].category, DeviceCategory::AppleDevice);
        assert_eq!(devices[2].name, "Pixel 8");
        assert_eq!(devices[2].category, DeviceCategory::PortableDevice);
        assert_eq!(devices[3].category, DeviceCategory::MassStorage);
        assert_eq!(devices[4].category, DeviceCategory::MassStorage);
    }
}
