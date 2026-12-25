//! Fast Windows serial port enumeration merging:
//! 1. Registry `HKLM\HARDWARE\DEVICEMAP\SERIALCOMM` (preserves Bluetooth `\Device\BthModem*`,
//!    virtual COM bridges like `com0com`/`VSPD`, and any kernel-registered COM port)
//! 2. SetupAPI `GUID_DEVCLASS_PORTS` (`{4D36E978-E325-11CE-BFC1-08002BE10318}`)
//! 3. SetupAPI `GUID_DEVINTERFACE_COMPORT` (`{86E0D1E0-8089-11D0-9CE4-08003E301F73}`)
//! 4. SetupAPI `GUID_DEVCLASS_MODEM` (`{4D36E96D-E325-11CE-BFC1-08002BE10318}`, COM-backed modems)
//!
//! Resolves `COM<n>` from `Device Parameters\PortName` OR `(COM<n>)` in `SPDRP_FRIENDLYNAME`
//! (matching WPF v1.8.5), falls back to `SPDRP_DEVICEDESC`, deduplicates case-insensitively,
//! merges non-empty metadata without clobbering, and sorts numerically (`COM1..COM10`).

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;

use windows::Win32::Devices::DeviceAndDriverInstallation::{
    DICS_FLAG_GLOBAL, DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, DIREG_DEV, GUID_DEVCLASS_MODEM,
    GUID_DEVCLASS_PORTS, SETUP_DI_GET_CLASS_DEVS_FLAGS, SP_DEVINFO_DATA, SPDRP_DEVICEDESC,
    SPDRP_FRIENDLYNAME, SPDRP_HARDWAREID, SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo,
    SetupDiGetClassDevsW, SetupDiGetDeviceRegistryPropertyW, SetupDiOpenDevRegKey,
};
use windows::Win32::Foundation::{ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS};
use windows::Win32::System::Registry::{
    HKEY, HKEY_LOCAL_MACHINE, KEY_READ, REG_VALUE_TYPE, RegCloseKey, RegEnumValueW, RegOpenKeyExW,
    RegQueryValueExW,
};
use windows::core::{GUID, PCWSTR};

use crate::EnumeratedPort;

/// Standard Windows `GUID_DEVINTERFACE_COMPORT` (`{86E0D1E0-8089-11D0-9CE4-08003E301F73}`).
const GUID_DEVINTERFACE_COMPORT: GUID = GUID::from_u128(0x86E0D1E0_8089_11D0_9CE4_08003E301F73);

#[derive(Debug, Clone, PartialEq, Eq)]
struct SerialCommEntry {
    device_path: String,
    port_name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct SetupPortEntry {
    port_name: String,
    friendly: Option<String>,
    vid: Option<u16>,
    pid: Option<u16>,
}

#[derive(Default)]
struct MergedMeta {
    friendly: Option<String>,
    vid: Option<u16>,
    pid: Option<u16>,
}

impl MergedMeta {
    fn merge_from(&mut self, incoming: &SetupPortEntry) {
        if self.friendly.as_deref().is_none_or(str::is_empty)
            && let Some(ref f) = incoming.friendly
            && !f.trim().is_empty()
        {
            self.friendly = Some(f.trim().to_owned());
        }
        if self.vid.is_none() {
            self.vid = incoming.vid;
        }
        if self.pid.is_none() {
            self.pid = incoming.pid;
        }
    }
}

/// Enumerate Windows COM ports in numeric `COM<n>` order.
#[must_use]
pub fn enumerate_serial_ports() -> Vec<EnumeratedPort> {
    let serialcomm = read_serialcomm_ports();

    let mut setup_entries = Vec::new();
    // 1. Standard Ports class (`GUID_DEVCLASS_PORTS`, covers USB-UART, BTHENUM SPP, legacy COM)
    setup_entries.extend(read_setupapi_entries(&GUID_DEVCLASS_PORTS, DIGCF_PRESENT));
    // 2. COM port device interface (`GUID_DEVINTERFACE_COMPORT`, covers virtual/USB/BT COM interfaces)
    setup_entries.extend(read_setupapi_entries(
        &GUID_DEVINTERFACE_COMPORT,
        DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
    ));
    // 3. Modem class (`GUID_DEVCLASS_MODEM`, covers Bluetooth BthModem / CDC-ACM modems with COMx)
    setup_entries.extend(read_setupapi_entries(&GUID_DEVCLASS_MODEM, DIGCF_PRESENT));

    merge_port_sources(&serialcomm, &setup_entries)
}

/// Pure, unit-testable merge + deduplication + numeric sorting of `SERIALCOMM` and SetupAPI sources.
fn merge_port_sources(
    serialcomm: &[SerialCommEntry],
    setup_entries: &[SetupPortEntry],
) -> Vec<EnumeratedPort> {
    let mut ports: BTreeMap<String, MergedMeta> = BTreeMap::new();
    let mut bth_fallback_ports: BTreeMap<String, bool> = BTreeMap::new();

    // 1. Seed every valid COM port registered in HKLM\HARDWARE\DEVICEMAP\SERIALCOMM
    for entry in serialcomm {
        let port_upper = entry.port_name.trim().to_ascii_uppercase();
        if !is_valid_com_name(&port_upper) {
            continue;
        }
        ports.entry(port_upper.clone()).or_default();
        if is_bluetooth_device_path(&entry.device_path) {
            bth_fallback_ports.insert(port_upper, true);
        }
    }

    // 2. Merge SetupAPI friendly names + VID/PID (preserving non-empty fields across sources)
    for entry in setup_entries {
        let port_upper = entry.port_name.trim().to_ascii_uppercase();
        if !is_valid_com_name(&port_upper) {
            continue;
        }
        ports.entry(port_upper).or_default().merge_from(entry);
    }

    // 3. If a Bluetooth `\Device\BthModem*` entry in SERIALCOMM had no SetupAPI friendly name,
    //    provide a clear Chinese fallback label so users can recognize it immediately.
    for (port_upper, is_bth) in bth_fallback_ports {
        if is_bth
            && let Some(meta) = ports.get_mut(&port_upper)
            && meta.friendly.as_deref().is_none_or(str::is_empty)
        {
            meta.friendly = Some("蓝牙虚拟串口".into());
        }
    }

    let mut list: Vec<EnumeratedPort> = ports
        .into_iter()
        .map(|(port_name, meta)| {
            let friendly_desc = meta.friendly.filter(|s| !s.is_empty());
            let display_name = match &friendly_desc {
                Some(desc) => format!("{port_name} · {desc}"),
                None => port_name.clone(),
            };
            EnumeratedPort {
                port_name,
                display_name,
                friendly_desc,
                usb_vid: meta.vid,
                usb_pid: meta.pid,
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

fn is_bluetooth_device_path(device_path: &str) -> bool {
    let lower = device_path.to_ascii_lowercase();
    lower.contains("bthmodem") || lower.contains("bthenum") || lower.contains("rfcomm")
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

fn read_serialcomm_ports() -> Vec<SerialCommEntry> {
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
    let mut name_buf = [0u16; 1024];
    let mut data_buf = [0u8; 1024];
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
        if res == ERROR_NO_MORE_ITEMS {
            break;
        }
        idx += 1;
        if res == ERROR_MORE_DATA {
            // Skip oversized anomaly without truncating remaining COM entries!
            continue;
        }
        if res.is_err() {
            break;
        }

        // REG_SZ = 1, REG_EXPAND_SZ = 2
        if matches!(val_type, 1 | 2) && data_len >= 2 {
            let dev_name_len = (name_len as usize).min(name_buf.len());
            let device_path = OsString::from_wide(&name_buf[..dev_name_len])
                .to_string_lossy()
                .trim()
                .to_string();

            let data_slice_len = (data_len as usize).min(data_buf.len());
            let u16_slice: Vec<u16> = data_buf[..data_slice_len]
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .take_while(|&w| w != 0)
                .collect();
            let s = OsString::from_wide(&u16_slice)
                .to_string_lossy()
                .trim()
                .to_string();
            if is_valid_com_name(&s) {
                out.push(SerialCommEntry {
                    device_path,
                    port_name: s.to_ascii_uppercase(),
                });
            }
        }
    }
    unsafe {
        let _ = RegCloseKey(hkey);
    }
    out
}

fn read_setupapi_entries(
    guid: &GUID,
    flags: SETUP_DI_GET_CLASS_DEVS_FLAGS,
) -> Vec<SetupPortEntry> {
    let mut entries = Vec::new();
    let hdev = unsafe { SetupDiGetClassDevsW(Some(guid), PCWSTR::null(), None, flags) };
    let Ok(hdev) = hdev else {
        return entries;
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

        let friendly_raw = read_dev_string_prop(hdev, &dev_info, SPDRP_FRIENDLYNAME);
        let desc_raw = read_dev_string_prop(hdev, &dev_info, SPDRP_DEVICEDESC);

        // Prefer `Device Parameters\PortName`; fall back to `(COM<n>)` inside `SPDRP_FRIENDLYNAME`
        // (matching WPF v1.8.5 so Bluetooth/virtual drivers without accessible PortName reg key still resolve!)
        let port_candidate = read_dev_port_name(hdev, &dev_info)
            .filter(|p| is_valid_com_name(p))
            .or_else(|| {
                friendly_raw
                    .as_deref()
                    .and_then(extract_com_from_friendly_name)
            });

        let Some(port_name) = port_candidate else {
            continue;
        };
        let port_upper = port_name.to_ascii_uppercase();

        let friendly = friendly_raw
            .map(|raw| strip_com_suffix(&raw, &port_upper))
            .filter(|s| !s.is_empty())
            .or_else(|| {
                desc_raw
                    .map(|raw| strip_com_suffix(&raw, &port_upper))
                    .filter(|s| !s.is_empty())
            });

        let hw_ids = read_dev_string_prop(hdev, &dev_info, SPDRP_HARDWAREID).unwrap_or_default();
        let (vid, pid) = extract_vid_pid(&hw_ids);

        entries.push(SetupPortEntry {
            port_name: port_upper,
            friendly,
            vid,
            pid,
        });
    }

    unsafe {
        let _ = SetupDiDestroyDeviceInfoList(hdev);
    }
    entries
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
    let slice_len = (len as usize).min(buf.len());
    let words: Vec<u16> = buf[..slice_len]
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
    let t = s.trim();
    t.len() > 3
        && t[..3].eq_ignore_ascii_case("COM")
        && t[3..].bytes().all(|b| b.is_ascii_digit())
}

/// Extract `COM<n>` from a Windows PnP friendly name such as `"蓝牙链接上的标准串行 (COM5)"`
/// or `"Standard Serial over Bluetooth link (COM12)"` (matching WPF v1.8.5 `Regex(@"\((COM\d+)\)")`).
fn extract_com_from_friendly_name(raw: &str) -> Option<String> {
    let mut search = raw;
    while let Some(open_idx) = search.find('(') {
        let after_open = &search[open_idx + 1..];
        let Some(close_idx) = after_open.find(')') else {
            break;
        };
        let inside = after_open[..close_idx].trim();
        if is_valid_com_name(inside) {
            return Some(inside.to_ascii_uppercase());
        }
        search = &after_open[close_idx + 1..];
    }
    None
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
            strip_com_suffix("蓝牙链接上的标准串行 (COM5)", "COM5"),
            "蓝牙链接上的标准串行"
        );
        assert_eq!(
            extract_vid_pid(r"USB\VID_1A86&PID_7523&REV_0264"),
            (Some(0x1A86), Some(0x7523))
        );
    }

    #[test]
    fn extract_com_from_friendly_name_handles_bluetooth_chinese_and_english() {
        assert_eq!(
            extract_com_from_friendly_name("蓝牙链接上的标准串行 (COM5)").as_deref(),
            Some("COM5")
        );
        assert_eq!(
            extract_com_from_friendly_name("Standard Serial over Bluetooth link (com14)").as_deref(),
            Some("COM14")
        );
        assert_eq!(
            extract_com_from_friendly_name("USB-SERIAL CH340 (REV 2) (COM4)").as_deref(),
            Some("COM4")
        );
        assert_eq!(
            extract_com_from_friendly_name("Bluetooth Device (RFCOMM Protocol TDI)"),
            None
        );
    }

    #[test]
    fn merge_port_sources_preserves_bluetooth_virtual_and_usb_ports_with_numeric_sort_and_dedup() {
        let serialcomm = vec![
            SerialCommEntry {
                device_path: r"\Device\Serial2".into(),
                port_name: "COM4".into(),
            },
            SerialCommEntry {
                device_path: r"\Device\BthModem0".into(),
                port_name: "com5".into(),
            },
            SerialCommEntry {
                device_path: r"\Device\BthModem1".into(),
                port_name: "COM10".into(),
            },
            SerialCommEntry {
                device_path: r"\Device\CNCA0".into(),
                port_name: "COM12".into(),
            },
        ];

        let setup = vec![
            // USB CH340 from GUID_DEVCLASS_PORTS
            SetupPortEntry {
                port_name: "COM4".into(),
                friendly: Some("USB-SERIAL CH340".into()),
                vid: Some(0x1A86),
                pid: Some(0x7523),
            },
            // Duplicate COM4 from GUID_DEVINTERFACE_COMPORT with missing metadata must NOT clobber!
            SetupPortEntry {
                port_name: "com4".into(),
                friendly: None,
                vid: None,
                pid: None,
            },
            // Bluetooth SPP incoming/outgoing port with Chinese friendly name
            SetupPortEntry {
                port_name: "COM5".into(),
                friendly: Some(strip_com_suffix("蓝牙链接上的标准串行 (COM5)", "COM5")),
                vid: None,
                pid: None,
            },
            // Bluetooth SPP port present only in SetupAPI (FriendlyName fallback)
            SetupPortEntry {
                port_name: extract_com_from_friendly_name(
                    "Standard Serial over Bluetooth link (COM2)",
                )
                .unwrap(),
                friendly: Some(strip_com_suffix(
                    "Standard Serial over Bluetooth link (COM2)",
                    "COM2",
                )),
                vid: None,
                pid: None,
            },
        ];

        let merged = merge_port_sources(&serialcomm, &setup);
        let names: Vec<&str> = merged.iter().map(|p| p.port_name.as_str()).collect();
        assert_eq!(names, vec!["COM2", "COM4", "COM5", "COM10", "COM12"]);

        // Numeric order + exact v1.8.5 display formatting + non-clobbering merge
        assert_eq!(
            merged[0].display_name,
            "COM2 · Standard Serial over Bluetooth link"
        );
        assert_eq!(merged[1].display_name, "COM4 · USB-SERIAL CH340");
        assert_eq!(merged[1].usb_vid, Some(0x1A86));
        assert_eq!(merged[1].usb_pid, Some(0x7523));
        assert_eq!(merged[2].display_name, "COM5 · 蓝牙链接上的标准串行");
        // SERIALCOMM-only \Device\BthModem1 gets clean Bluetooth fallback label
        assert_eq!(merged[3].display_name, "COM10 · 蓝牙虚拟串口");
        // SERIALCOMM-only com0com virtual bridge keeps clean COM12 label
        assert_eq!(merged[4].display_name, "COM12");
        assert_eq!(merged[4].friendly_desc, None);
    }
}
