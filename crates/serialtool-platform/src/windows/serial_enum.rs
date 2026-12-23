//! Fast Windows serial port enumeration merging registry `HARDWARE\DEVICEMAP\SERIALCOMM`
//! (guarantees virtual COM ports are preserved) with SetupAPI `GUID_DEVCLASS_PORTS`
//! friendly names and USB VID/PID extraction.

use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;

use windows::Win32::Devices::DeviceAndDriverInstallation::{
    DIGCF_PRESENT, DICS_FLAG_GLOBAL, DIREG_DEV, GUID_DEVCLASS_PORTS, SP_DEVINFO_DATA,
    SPDRP_FRIENDLYNAME, SPDRP_HARDWAREID, SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo,
    SetupDiGetClassDevsW, SetupDiGetDeviceRegistryPropertyW, SetupDiOpenDevRegKey,
};
use windows::Win32::Foundation::ERROR_NO_MORE_ITEMS;
use windows::Win32::System::Registry::{
    HKEY, HKEY_LOCAL_MACHINE, KEY_READ, REG_VALUE_TYPE, RegCloseKey, RegEnumValueW, RegOpenKeyExW,
    RegQueryValueExW,
};
use windows::core::PCWSTR;

use crate::EnumeratedPort;

#[derive(Default)]
struct SetupMeta {
    friendly: Option<String>,
    vid: Option<u16>,
    pid: Option<u16>,
}

/// Enumerate Windows COM ports in numeric `COM<n>` order.
#[must_use]
pub fn enumerate_serial_ports() -> Vec<EnumeratedPort> {
    let mut ports: BTreeMap<String, Option<SetupMeta>> = BTreeMap::new();

    // 1. Base COM list from HARDWARE\DEVICEMAP\SERIALCOMM (includes virtual COM bridges like com0com)
    for name in read_serialcomm_ports() {
        ports.entry(name).or_insert(None);
    }

    // 2. Enrich with SetupAPI friendly name + VID/PID (and include any present Ports class COMx)
    for (com, meta) in read_setupapi_ports() {
        ports.insert(com, Some(meta));
    }

    let mut list: Vec<EnumeratedPort> = ports
        .into_iter()
        .map(|(port_name, meta)| {
            let (friendly_desc, usb_vid, usb_pid) = match meta {
                Some(m) => (m.friendly, m.vid, m.pid),
                None => (None, None, None),
            };
            let display_name = match &friendly_desc {
                Some(desc) if !desc.is_empty() => format!("{port_name} · {desc}"),
                _ => port_name.clone(),
            };
            EnumeratedPort {
                port_name,
                display_name,
                friendly_desc,
                usb_vid,
                usb_pid,
            }
        })
        .collect();

    list.sort_by(|a, b| {
        parse_com_order(&a.port_name)
            .cmp(&parse_com_order(&b.port_name))
            .then_with(|| {
                a.port_name
                    .to_ascii_uppercase()
                    .cmp(&b.port_name.to_ascii_uppercase())
            })
    });

    list
}

fn parse_com_order(name: &str) -> u32 {
    if name.len() > 3
        && name[..3].eq_ignore_ascii_case("COM")
        && let Ok(n) = name[3..].parse::<u32>()
    {
        return n;
    }
    u32::MAX
}

fn read_serialcomm_ports() -> Vec<String> {
    let mut out = Vec::new();
    let subkey: Vec<u16> = "HARDWARE\\DEVICEMAP\\SERIALCOMM\0".encode_utf16().collect();
    let mut hkey = HKEY::default();
    let ok = unsafe {
        RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(subkey.as_ptr()),
            Some(0),
            KEY_READ,
            &raw mut hkey,
        )
    };
    if ok.is_err() {
        return out;
    }

    let mut idx = 0u32;
    let mut name_buf = [0u16; 256];
    let mut data_buf = [0u8; 512];
    loop {
        let mut name_len = name_buf.len() as u32;
        let mut data_len = data_buf.len() as u32;
        let mut val_type = 0u32;
        let res = unsafe {
            RegEnumValueW(
                hkey,
                idx,
                Some(windows::core::PWSTR(name_buf.as_mut_ptr())),
                &raw mut name_len,
                None,
                Some(&raw mut val_type),
                Some(data_buf.as_mut_ptr()),
                Some(&raw mut data_len),
            )
        };
        if res == ERROR_NO_MORE_ITEMS || res.is_err() {
            break;
        }
        idx += 1;

        // REG_SZ = 1
        if val_type == 1 && data_len >= 2 {
            let u16_slice: Vec<u16> = data_buf[..data_len as usize]
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .take_while(|&w| w != 0)
                .collect();
            let s = OsString::from_wide(&u16_slice)
                .to_string_lossy()
                .trim()
                .to_string();
            if is_valid_com_name(&s) {
                out.push(s.to_ascii_uppercase());
            }
        }
    }
    unsafe {
        let _ = RegCloseKey(hkey);
    }
    out
}

fn read_setupapi_ports() -> HashMap<String, SetupMeta> {
    let mut map = HashMap::new();
    let hdev = unsafe {
        SetupDiGetClassDevsW(Some(&GUID_DEVCLASS_PORTS), PCWSTR::null(), None, DIGCF_PRESENT)
    };
    let Ok(hdev) = hdev else {
        return map;
    };

    let mut idx = 0u32;
    loop {
        let mut dev_info = SP_DEVINFO_DATA {
            cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32,
            ..Default::default()
        };
        let ok = unsafe { SetupDiEnumDeviceInfo(hdev, idx, &raw mut dev_info) };
        if ok.is_err() {
            break;
        }
        idx += 1;

        let Some(port_name) = read_dev_port_name(hdev, &dev_info) else {
            continue;
        };
        if !is_valid_com_name(&port_name) {
            continue;
        }
        let port_upper = port_name.to_ascii_uppercase();

        let friendly_raw = read_dev_string_prop(hdev, &dev_info, SPDRP_FRIENDLYNAME);
        let friendly = friendly_raw.map(|raw| strip_com_suffix(&raw, &port_upper));

        let hw_ids = read_dev_string_prop(hdev, &dev_info, SPDRP_HARDWAREID).unwrap_or_default();
        let (vid, pid) = extract_vid_pid(&hw_ids);

        map.insert(
            port_upper,
            SetupMeta {
                friendly,
                vid,
                pid,
            },
        );
    }

    unsafe {
        let _ = SetupDiDestroyDeviceInfoList(hdev);
    }
    map
}

fn read_dev_port_name(
    hdev: windows::Win32::Devices::DeviceAndDriverInstallation::HDEVINFO,
    dev_info: &SP_DEVINFO_DATA,
) -> Option<String> {
    let hkey = unsafe {
        SetupDiOpenDevRegKey(
            hdev,
            dev_info,
            DICS_FLAG_GLOBAL.0,
            0,
            DIREG_DEV,
            KEY_READ.0,
        )
    }
    .ok()?;

    let val_name: Vec<u16> = "PortName\0".encode_utf16().collect();
    let mut buf = [0u8; 256];
    let mut len = buf.len() as u32;
    let mut ty = REG_VALUE_TYPE::default();
    let res = unsafe {
        RegQueryValueExW(
            hkey,
            PCWSTR(val_name.as_ptr()),
            None,
            Some(&raw mut ty),
            Some(buf.as_mut_ptr()),
            Some(&raw mut len),
        )
    };
    unsafe {
        let _ = RegCloseKey(hkey);
    }
    if res.is_err() || len < 2 {
        return None;
    }
    let words: Vec<u16> = buf[..len as usize]
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|&w| w != 0)
        .collect();
    Some(OsString::from_wide(&words).to_string_lossy().trim().to_string())
}

fn read_dev_string_prop(
    hdev: windows::Win32::Devices::DeviceAndDriverInstallation::HDEVINFO,
    dev_info: &SP_DEVINFO_DATA,
    prop: windows::Win32::Devices::DeviceAndDriverInstallation::SETUP_DI_REGISTRY_PROPERTY,
) -> Option<String> {
    let mut buf = [0u8; 1024];
    let mut req_len = 0u32;
    let res = unsafe {
        SetupDiGetDeviceRegistryPropertyW(
            hdev,
            dev_info,
            prop,
            None,
            Some(&mut buf),
            Some(&raw mut req_len),
        )
    };
    if res.is_err() || req_len < 2 {
        return None;
    }
    let slice_len = (req_len as usize).min(buf.len());
    let words: Vec<u16> = buf[..slice_len]
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    // Replace embedded NULs in MULTI_SZ with spaces so VID/PID scanning sees all hardware IDs.
    let s: String = OsString::from_wide(&words)
        .to_string_lossy()
        .replace('\0', " ");
    let trimmed = s.trim().to_string();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

fn is_valid_com_name(s: &str) -> bool {
    s.len() > 3
        && s[..3].eq_ignore_ascii_case("COM")
        && s[3..].bytes().all(|b| b.is_ascii_digit())
}

fn strip_com_suffix(raw: &str, com_upper: &str) -> String {
    let needle = format!("({com_upper})");
    if let Some(pos) = raw.to_ascii_uppercase().find(&needle) {
        let mut s = String::with_capacity(raw.len());
        s.push_str(&raw[..pos]);
        s.push_str(&raw[pos + needle.len()..]);
        let trimmed = s.trim().to_string();
        if !trimmed.is_empty() {
            return trimmed;
        }
    }
    raw.trim().to_string()
}

fn extract_vid_pid(hw_ids: &str) -> (Option<u16>, Option<u16>) {
    let upper = hw_ids.to_ascii_uppercase();
    let vid = find_hex4_after(&upper, "VID_");
    let pid = find_hex4_after(&upper, "PID_");
    (vid, pid)
}

fn find_hex4_after(haystack: &str, prefix: &str) -> Option<u16> {
    let pos = haystack.find(prefix)?;
    let start = pos + prefix.len();
    let slice = haystack.get(start..start + 4)?;
    u16::from_str_radix(slice, 16).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_com_and_extract_vid_pid_work() {
        assert_eq!(
            strip_com_suffix("USB-SERIAL CH340 (COM12)", "COM12"),
            "USB-SERIAL CH340"
        );
        assert_eq!(
            extract_vid_pid(r"USB\VID_1A86&PID_7523&REV_0264"),
            (Some(0x1A86), Some(0x7523))
        );
    }
}
