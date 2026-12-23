//! SEGGER J-Link native DLL (`JLink_x64.dll` / `JLinkARM.dll`) dynamic wrapper:
//! - Process-wide `OnceLock<JLinkNative>` — loaded once and NEVER unloaded (`std::mem::forget`)
//!   because J-Link DLL spawns internal worker threads/TLS that crash if `FreeLibrary` is called.
//! - 4-level discovery chain: exe dir -> HKLM/HKCU Registry (Default + 32-bit view) ->
//!   `SEGGER_JLINK_ROOT_PATH` -> Program Files / Program Files (x86) / `%LOCALAPPDATA%\Programs` `SEGGER\JLink*`.
//! - Compile-time asserted 264-byte `#[repr(C)] JLinkEmuConnectInfo` matching SEGGER / pylink ABI.
//! - All `extern "C"` callbacks wrapped in `std::panic::catch_unwind`; `on_unsecure_dialog` returns `2` (`DLG_BUTTON_NO`).
//! - Global `Mutex<()>` serializing every J-Link API call.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use libloading::Library;

const DLL_NAME_X64: &str = "JLink_x64.dll";
const DLL_NAME_ALT: &str = "JLinkARM.dll";

const CMD_START: c_int = 0;
const CMD_STOP: c_int = 1;
const HOST_IF_USB: c_int = 1;
const DLG_BUTTON_NO: c_int = 2;
const TIF_JTAG: c_int = 0;
const TIF_SWD: c_int = 1;

/// Exact 264-byte `JLINK_EMU_CONNECT_INFO` layout (verified against SEGGER DLL & pylink).
/// `serial_number` resides at byte offset 0. Passing a smaller buffer causes native heap corruption!
#[repr(C)]
#[derive(Clone, Copy)]
pub struct JLinkEmuConnectInfo {
    pub serial_number: u32,
    pub _reserved: [u8; 260],
}

const _: () = assert!(std::mem::size_of::<JLinkEmuConnectInfo>() == 264);
const _: () = assert!(std::mem::offset_of!(JLinkEmuConnectInfo, serial_number) == 0);

#[repr(C)]
struct JLinkRttStartConfig {
    config_block_address: u32,
    reserved: [u32; 3],
}

const _: () = assert!(std::mem::size_of::<JLinkRttStartConfig>() == 16);

type LogHandler = Box<dyn Fn(&str) + Send + Sync>;
static LOG_HOOK: OnceLock<Mutex<Option<LogHandler>>> = OnceLock::new();

fn emit_jlink_log(msg: &str) {
    if let Some(lock) = LOG_HOOK.get()
        && let Ok(guard) = lock.lock()
        && let Some(ref cb) = *guard
    {
        cb(msg);
    }
}

/// Register a process-wide log callback receiving J-Link DLL messages and suppressed dialog text.
pub fn set_jlink_log_callback(cb: impl Fn(&str) + Send + Sync + 'static) {
    let lock = LOG_HOOK.get_or_init(|| Mutex::new(None));
    if let Ok(mut guard) = lock.lock() {
        *guard = Some(Box::new(cb));
    }
}

unsafe extern "C" fn on_unsecure_dialog(
    title_ptr: *const c_char,
    msg_ptr: *const c_char,
    _flags: u32,
) -> c_int {
    let _ = std::panic::catch_unwind(|| {
        let title = if title_ptr.is_null() {
            String::new()
        } else {
            unsafe { CStr::from_ptr(title_ptr) }
                .to_string_lossy()
                .into_owned()
        };
        let msg = if msg_ptr.is_null() {
            String::new()
        } else {
            unsafe { CStr::from_ptr(msg_ptr) }
                .to_string_lossy()
                .into_owned()
        };
        if !title.is_empty() || !msg.is_empty() {
            emit_jlink_log(&format!("DLL 弹窗裁决（回答=否）：[{title}] {msg}"));
        }
    });
    DLG_BUTTON_NO
}

unsafe extern "C" fn on_dll_log(msg_ptr: *const c_char) {
    let _ = std::panic::catch_unwind(|| {
        if !msg_ptr.is_null() {
            let msg = unsafe { CStr::from_ptr(msg_ptr) }.to_string_lossy();
            if !msg.is_empty() {
                emit_jlink_log(&format!("DLL: {msg}"));
            }
        }
    });
}

unsafe extern "C" fn on_dll_error(msg_ptr: *const c_char) {
    let _ = std::panic::catch_unwind(|| {
        if !msg_ptr.is_null() {
            let msg = unsafe { CStr::from_ptr(msg_ptr) }.to_string_lossy();
            if !msg.is_empty() {
                emit_jlink_log(&format!("DLL错误: {msg}"));
            }
        }
    });
}

type FnGetDllVersion = unsafe extern "C" fn() -> c_int;
type FnExecCommand = unsafe extern "C" fn(*const c_char, c_int, c_int) -> c_int;
type FnSelectUsb = unsafe extern "C" fn(c_int) -> c_int;
type FnSelectByUsbSn = unsafe extern "C" fn(u32) -> c_int;
type FnOpenEx =
    unsafe extern "C" fn(unsafe extern "C" fn(*const c_char), unsafe extern "C" fn(*const c_char)) -> *const c_char;
type FnClose = unsafe extern "C" fn();
type FnTifSelect = unsafe extern "C" fn(c_int) -> c_int;
type FnSetSpeed = unsafe extern "C" fn(c_int);
type FnConnect = unsafe extern "C" fn() -> c_int;
type FnIsConnected = unsafe extern "C" fn() -> c_int;
type FnRttControl = unsafe extern "C" fn(c_int, *const c_void) -> c_int;
type FnRttRead = unsafe extern "C" fn(c_int, *mut u8, c_int) -> c_int;
type FnRttWrite = unsafe extern "C" fn(c_int, *const u8, c_int) -> c_int;
type FnEmuGetList = unsafe extern "C" fn(c_int, *mut JLinkEmuConnectInfo, c_int) -> c_int;
type FnSetHookUnsecureDialog =
    unsafe extern "C" fn(unsafe extern "C" fn(*const c_char, *const c_char, u32) -> c_int) -> c_int;
type FnSetOutHandler = unsafe extern "C" fn(unsafe extern "C" fn(*const c_char));
type FnDeviceGetIndex = unsafe extern "C" fn(*const c_char) -> c_int;
type FnSetResetDelay = unsafe extern "C" fn(c_int);
type FnReset = unsafe extern "C" fn() -> c_int;
type FnGo = unsafe extern "C" fn();

static INSTANCE: OnceLock<JLinkNative> = OnceLock::new();
static LOAD_GATE: Mutex<()> = Mutex::new(());

/// Resident J-Link DLL bindings (`OnceLock`, never unloaded once successfully initialized).
pub struct JLinkNative {
    pub gate: Mutex<()>,
    pub dll_path: PathBuf,
    pub version: i32,

    get_dll_version: FnGetDllVersion,
    exec_command: FnExecCommand,
    select_usb: FnSelectUsb,
    select_by_usb_sn: FnSelectByUsbSn,
    open_ex: FnOpenEx,
    close: FnClose,
    tif_select: FnTifSelect,
    set_speed: FnSetSpeed,
    connect: FnConnect,
    is_connected: FnIsConnected,
    rtt_control: FnRttControl,
    rtt_read: FnRttRead,
    rtt_write: FnRttWrite,
    emu_get_list: FnEmuGetList,

    set_hook: Option<FnSetHookUnsecureDialog>,
    set_err_out: Option<FnSetOutHandler>,
    set_warn_out: Option<FnSetOutHandler>,
    device_get_index: Option<FnDeviceGetIndex>,
    set_reset_delay: Option<FnSetResetDelay>,
    reset: Option<FnReset>,
    go: Option<FnGo>,
}

// SAFETY: All FFI calls through `JLinkNative` are serialized by `self.gate`, and the underlying DLL
// is intentionally leaked (`std::mem::forget`) so function pointers remain valid for `'static`.
unsafe impl Send for JLinkNative {}
unsafe impl Sync for JLinkNative {}

impl JLinkNative {
    /// Locate and load `JLink_x64.dll` / `JLinkARM.dll` once for the lifetime of the process.
    pub fn ensure_loaded() -> Result<&'static Self, String> {
        if let Some(inst) = INSTANCE.get() {
            return Ok(inst);
        }
        let _guard = LOAD_GATE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(inst) = INSTANCE.get() {
            return Ok(inst);
        }

        let candidates = locate_dll_candidates();
        let mut failures = Vec::new();
        for path in candidates {
            match Self::try_load_from_path(path.clone()) {
                Ok(native) => {
                    let _ = INSTANCE.set(native);
                    return Ok(INSTANCE.get().expect("JLinkNative OnceLock set"));
                }
                Err(reason) => failures.push(format!("{}：{}", path.display(), reason)),
            }
        }

        let fail_detail = if failures.is_empty() {
            String::new()
        } else {
            format!("候选失败原因：{}。", failures.join("；"))
        };
        Err(format!(
            "未找到可用的 SEGGER J-Link DLL（JLink_x64.dll）。已尝试：本程序目录、注册表 HKLM/HKCU\\SOFTWARE\\SEGGER\\J-Link、环境变量 SEGGER_JLINK_ROOT_PATH、Program Files\\SEGGER\\JLink*。{fail_detail}解决办法：安装 SEGGER J-Link 软件，或把 64 位的 JLink_x64.dll 复制到本程序目录（注意：RTT-T 工具自带的 JLinkARM.dll 是 32 位的，本程序用不了）。"
        ))
    }

    fn try_load_from_path(dll_path: PathBuf) -> Result<Self, String> {
        // SAFETY: Dynamic loading of SEGGER J-Link DLL verified by required symbol table below.
        let lib = unsafe { Library::new(&dll_path) }.map_err(|e| {
            let msg = e.to_string();
            if msg.contains("193") || msg.to_ascii_lowercase().contains("valid win32") {
                "32 位 DLL 与本 64 位程序不兼容（需 JLink_x64.dll）".to_string()
            } else {
                msg
            }
        })?;

        unsafe fn load_sym<T: Copy>(lib: &Library, name: &[u8]) -> Result<T, String> {
            // SAFETY: Caller ensures signature `T` matches the exported C symbol.
            let sym: libloading::Symbol<'_, T> = unsafe { lib.get(name) }
                .map_err(|e| format!("缺少导出 {}: {e}", String::from_utf8_lossy(name)))?;
            Ok(*sym)
        }
        unsafe fn try_sym<T: Copy>(lib: &Library, name: &[u8]) -> Option<T> {
            unsafe { lib.get::<T>(name) }.ok().map(|s| *s)
        }

        let native = unsafe {
            let get_dll_version: FnGetDllVersion = load_sym(&lib, b"JLINKARM_GetDLLVersion\0")?;
            let exec_command: FnExecCommand = load_sym(&lib, b"JLINKARM_ExecCommand\0")?;
            let select_usb: FnSelectUsb = load_sym(&lib, b"JLINKARM_SelectUSB\0")?;
            let select_by_usb_sn: FnSelectByUsbSn =
                load_sym(&lib, b"JLINKARM_EMU_SelectByUSBSN\0")?;
            let open_ex: FnOpenEx = load_sym(&lib, b"JLINKARM_OpenEx\0")?;
            let close: FnClose = load_sym(&lib, b"JLINKARM_Close\0")?;
            let tif_select: FnTifSelect = load_sym(&lib, b"JLINKARM_TIF_Select\0")?;
            let set_speed: FnSetSpeed = load_sym(&lib, b"JLINKARM_SetSpeed\0")?;
            let connect: FnConnect = load_sym(&lib, b"JLINKARM_Connect\0")?;
            let is_connected: FnIsConnected = load_sym(&lib, b"JLINKARM_IsConnected\0")?;
            let rtt_control: FnRttControl = load_sym(&lib, b"JLINK_RTTERMINAL_Control\0")?;
            let rtt_read: FnRttRead = load_sym(&lib, b"JLINK_RTTERMINAL_Read\0")?;
            let rtt_write: FnRttWrite = load_sym(&lib, b"JLINK_RTTERMINAL_Write\0")?;
            let emu_get_list: FnEmuGetList = load_sym(&lib, b"JLINKARM_EMU_GetList\0")?;

            let set_hook = try_sym(&lib, b"JLINK_SetHookUnsecureDialog\0")
                .or_else(|| try_sym(&lib, b"JLINKARM_SetHookUnsecureDialog\0"));
            let set_err_out = try_sym(&lib, b"JLINKARM_SetErrorOutHandler\0");
            let set_warn_out = try_sym(&lib, b"JLINKARM_SetWarnOutHandler\0");
            let device_get_index = try_sym(&lib, b"JLINKARM_DEVICE_GetIndex\0");
            let set_reset_delay = try_sym(&lib, b"JLINKARM_SetResetDelay\0");
            let reset = try_sym(&lib, b"JLINKARM_Reset\0");
            let go = try_sym(&lib, b"JLINKARM_Go\0");

            let version = get_dll_version();

            // CRITICAL: Leak `Library` intentionally so the DLL is NEVER unloaded (`FreeLibrary`).
            std::mem::forget(lib);

            Self {
                gate: Mutex::new(()),
                dll_path,
                version,
                get_dll_version,
                exec_command,
                select_usb,
                select_by_usb_sn,
                open_ex,
                close,
                tif_select,
                set_speed,
                connect,
                is_connected,
                rtt_control,
                rtt_read,
                rtt_write,
                emu_get_list,
                set_hook,
                set_err_out,
                set_warn_out,
                device_get_index,
                set_reset_delay,
                reset,
                go,
            }
        };

        let _ = native.get_dll_version;
        Ok(native)
    }

    #[must_use]
    pub fn version_string(&self) -> String {
        let major = self.version / 10000;
        let minor = (self.version % 10000) / 100;
        let patch = self.version % 100;
        let letter = if (1..=26).contains(&patch) {
            ((b'a' + (patch as u8) - 1) as char).to_string()
        } else {
            format!(".{patch}")
        };
        format!("v{major}.{minor:02}{letter}")
    }

    /// Two-step USB probe enumeration (`JLINKARM_EMU_GetList`) using exact 264-byte structs.
    /// Caller MUST hold `self.gate`.
    #[must_use]
    pub fn enum_usb_serial_numbers(&self, max_items: usize) -> Vec<u32> {
        let count = unsafe { (self.emu_get_list)(HOST_IF_USB, std::ptr::null_mut(), 0) };
        if count <= 0 {
            return Vec::new();
        }
        let n = (count as usize).min(max_items);
        let mut buf = vec![
            JLinkEmuConnectInfo {
                serial_number: 0,
                _reserved: [0u8; 260],
            };
            n
        ];
        let got = unsafe { (self.emu_get_list)(HOST_IF_USB, buf.as_mut_ptr(), n as c_int) };
        if got <= 0 {
            return Vec::new();
        }
        let actual = (got as usize).min(n);
        buf[..actual].iter().map(|info| info.serial_number).collect()
    }

    /// Open probe (registering error/warn callbacks BEFORE `OpenEx`, and unsecure dialog hook AFTER).
    /// Caller MUST hold `self.gate` and MUST have pre-checked `enum_usb_serial_numbers()`!
    pub fn open_probe(&self, serial_number: Option<u32>) -> Result<(), String> {
        unsafe {
            if let Some(f) = self.set_err_out {
                f(on_dll_error);
            }
            if let Some(f) = self.set_warn_out {
                f(on_dll_error);
            }
        }

        if let Some(sn) = serial_number {
            if unsafe { (self.select_by_usb_sn)(sn) } < 0 {
                return Err(format!(
                    "未找到 S/N {sn} 的 J-Link 探针（未连接或已被其他程序占用）"
                ));
            }
        } else if unsafe { (self.select_usb)(0) } != 0 {
            return Err("未找到 USB 上的 J-Link 探针（请检查探针连接）".into());
        }

        let err_ptr = unsafe { (self.open_ex)(on_dll_log, on_dll_error) };
        if !err_ptr.is_null() {
            let msg = unsafe { CStr::from_ptr(err_ptr) }.to_string_lossy();
            let trimmed = msg.trim();
            return Err(if trimmed.is_empty() {
                "打开 J-Link 探针失败".into()
            } else {
                format!(
                    "打开 J-Link 探针失败：{trimmed}（探针可能被 J-Link RTT Viewer 等其他程序占用）"
                )
            });
        }

        if let Some(set_hook) = self.set_hook {
            unsafe {
                let _ = set_hook(on_unsecure_dialog);
            }
        }
        Ok(())
    }

    #[must_use]
    pub fn tif_select(&self, jtag: bool) -> bool {
        unsafe { (self.tif_select)(if jtag { TIF_JTAG } else { TIF_SWD }) == 0 }
    }

    pub fn set_speed(&self, khz: i32) {
        unsafe { (self.set_speed)(khz) };
    }

    #[must_use]
    pub fn device_supported(&self, device: &str) -> Option<bool> {
        let func = self.device_get_index?;
        let c = CString::new(device).ok()?;
        Some(unsafe { func(c.as_ptr()) > 0 })
    }

    pub fn exec_command(&self, cmd: &str) -> i32 {
        let Ok(c) = CString::new(cmd) else {
            return -1;
        };
        unsafe { (self.exec_command)(c.as_ptr(), 0, 0) }
    }

    #[must_use]
    pub fn is_connected(&self) -> bool {
        unsafe { (self.is_connected)() != 0 }
    }

    pub fn connect(&self) -> i32 {
        unsafe { (self.connect)() }
    }

    pub fn reset_and_run(&self, delay_ms: i32) -> Result<(), i32> {
        let (Some(set_delay), Some(reset), Some(go)) = (self.set_reset_delay, self.reset, self.go)
        else {
            emit_jlink_log("DLL 缺少复位导出（JLINKARM_SetResetDelay/Reset/Go），跳过目标复位");
            return Ok(());
        };
        unsafe {
            set_delay(delay_ms);
            let ret = reset();
            if ret < 0 {
                return Err(ret);
            }
            go();
        }
        Ok(())
    }

    pub fn rtt_start(&self, config_block_addr: Option<u32>) -> i32 {
        unsafe {
            match config_block_addr {
                None => (self.rtt_control)(CMD_START, std::ptr::null()),
                Some(addr) => {
                    let cfg = JLinkRttStartConfig {
                        config_block_address: addr,
                        reserved: [0; 3],
                    };
                    (self.rtt_control)(CMD_START, (&raw const cfg).cast::<c_void>())
                }
            }
        }
    }

    pub fn rtt_stop(&self) -> i32 {
        unsafe { (self.rtt_control)(CMD_STOP, std::ptr::null()) }
    }

    pub fn rtt_read(&self, channel: i32, buf: &mut [u8]) -> i32 {
        unsafe { (self.rtt_read)(channel, buf.as_mut_ptr(), buf.len() as c_int) }
    }

    pub fn rtt_write(&self, channel: i32, data: &[u8]) -> i32 {
        unsafe { (self.rtt_write)(channel, data.as_ptr(), data.len() as c_int) }
    }

    pub fn close_dll(&self) {
        let _ = std::panic::catch_unwind(|| unsafe { (self.close)() });
    }
}

/// 4-level SEGGER J-Link DLL discovery chain matching `JLinkNative.cs`.
#[must_use]
pub fn locate_dll_candidates() -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    let mut push_if_file = |p: PathBuf| {
        if p.is_file() && !candidates.iter().any(|existing: &PathBuf| existing == &p) {
            candidates.push(p);
        }
    };

    // Level 0: executable directory
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        push_if_file(dir.join(DLL_NAME_X64));
        push_if_file(dir.join(DLL_NAME_ALT));
    }

    // Level 1: Windows Registry HKLM / HKCU (Default & WOW64 32-bit view)
    #[cfg(windows)]
    {
        for dir in read_jlink_registry_install_paths() {
            push_if_file(dir.join(DLL_NAME_X64));
            push_if_file(dir.join(DLL_NAME_ALT));
        }
    }

    // Level 2: SEGGER_JLINK_ROOT_PATH environment variable
    if let Some(env_dir) = std::env::var_os("SEGGER_JLINK_ROOT_PATH") {
        let dir = PathBuf::from(env_dir);
        push_if_file(dir.join(DLL_NAME_X64));
        push_if_file(dir.join(DLL_NAME_ALT));
    }

    // Level 3: Program Files / Program Files (x86) / %LOCALAPPDATA%\Programs \ SEGGER \ JLink* (newest first)
    let mut roots = Vec::new();
    if let Some(pf) = std::env::var_os("ProgramFiles") {
        roots.push(PathBuf::from(pf));
    }
    if let Some(pf86) = std::env::var_os("ProgramFiles(x86)") {
        roots.push(PathBuf::from(pf86));
    }
    if let Some(lad) = std::env::var_os("LOCALAPPDATA") {
        roots.push(PathBuf::from(lad).join("Programs"));
    }

    for root in roots {
        let segger = root.join("SEGGER");
        let Ok(entries) = std::fs::read_dir(&segger) else {
            continue;
        };
        let mut dirs: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_dir()
                    && p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.to_ascii_lowercase().starts_with("jlink"))
            })
            .collect();
        dirs.sort_by(|a, b| b.to_string_lossy().to_ascii_lowercase().cmp(&a.to_string_lossy().to_ascii_lowercase()));
        for d in dirs {
            push_if_file(d.join(DLL_NAME_X64));
            push_if_file(d.join(DLL_NAME_ALT));
        }
    }

    candidates
}

#[cfg(windows)]
fn read_jlink_registry_install_paths() -> Vec<PathBuf> {
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY,
        REG_SZ, RegCloseKey, RegOpenKeyExW, RegQueryValueExW,
    };
    use windows::core::PCWSTR;

    let subkey: Vec<u16> = "SOFTWARE\\SEGGER\\J-Link"
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let val_name: Vec<u16> = "InstallPath".encode_utf16().chain(Some(0)).collect();

    let mut dirs = Vec::new();
    for hive in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
        for view in [KEY_WOW64_64KEY, KEY_WOW64_32KEY] {
            let mut hkey = HKEY::default();
            let opened = unsafe {
                RegOpenKeyExW(
                    hive,
                    PCWSTR(subkey.as_ptr()),
                    Some(0),
                    KEY_READ | view,
                    &raw mut hkey,
                )
            };
            if opened.is_err() {
                continue;
            }
            let mut reg_type = REG_SZ;
            let mut buf = vec![0u16; 512];
            let mut byte_len = (buf.len() * 2) as u32;
            let q = unsafe {
                RegQueryValueExW(
                    hkey,
                    PCWSTR(val_name.as_ptr()),
                    None,
                    Some(&raw mut reg_type),
                    Some(buf.as_mut_ptr().cast::<u8>()),
                    Some(&raw mut byte_len),
                )
            };
            unsafe {
                let _ = RegCloseKey(hkey);
            }
            if q.is_ok() && byte_len >= 2 {
                let chars = (byte_len as usize) / 2;
                let s = String::from_utf16_lossy(&buf[..chars])
                    .trim_end_matches('\0')
                    .trim()
                    .to_string();
                if !s.is_empty() {
                    dirs.push(PathBuf::from(s));
                }
            }
        }
    }
    dirs
}
