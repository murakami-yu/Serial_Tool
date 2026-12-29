//! Unified Chinese diagnostic formatter for Serial, TCP, Telnet, SSH, and RTT backend errors.
//!
//! 1:1 port of `src/SerialTool.Backends/BackendErrors.cs`.

use std::io;

use serialtool_core::hex;

/// Kind of backend failure for structured Chinese diagnostic formatting.
#[derive(Debug, Clone)]
pub enum BackendErrorKind {
    SshAuth(String),
    SshTimeout(String),
    SshConnection(String),
    Socket { code: i32, message: String },
    Timeout(String),
    UnauthorizedAccess(String),
    FileNotFound(String),
    DirectoryNotFound(String),
    DllNotFound(String),
    Io { hresult_or_win32: i32, message: String },
    Win32 { code: i32, message: String },
    InvalidArgument(String),
    Other(String),
}

pub struct BackendErrors;

impl BackendErrors {
    /// Windows may localize e.g. ERROR_ACCESS_DENIED to just “拒绝访问”.
    /// Use the OS code for a serial-specific hint and keep the code for diagnostics.
    pub(crate) fn serial_open(err: &io::Error) -> String {
        if let Some(code) = err.raw_os_error() {
            let detail = serial_io_detail(code, &err.to_string());
            format!("{detail} [Win32 {code}]")
        } else {
            Self::format_io(err, "")
        }
    }

    /// Format a structured backend error into an actionable Chinese user diagnostic.
    #[must_use]
    pub fn format(kind: &BackendErrorKind, context: &str) -> String {
        let detail = Self::format_core(kind, context);
        let prefix = context.trim();
        if prefix.is_empty() {
            return detail;
        }
        if detail.starts_with(prefix) {
            detail
        } else {
            format!("{prefix}：{detail}")
        }
    }

    /// Convenience formatter for `std::io::Error`.
    #[must_use]
    pub fn format_io(err: &io::Error, context: &str) -> String {
        let raw = err.raw_os_error().unwrap_or(0);
        let msg = err.to_string();
        let kind = match err.kind() {
            io::ErrorKind::ConnectionRefused => BackendErrorKind::Socket {
                code: 10061,
                message: msg,
            },
            io::ErrorKind::TimedOut => {
                if raw == 10060 {
                    BackendErrorKind::Socket {
                        code: 10060,
                        message: msg,
                    }
                } else {
                    BackendErrorKind::Timeout(msg)
                }
            }
            io::ErrorKind::ConnectionReset | io::ErrorKind::ConnectionAborted => {
                BackendErrorKind::Socket {
                    code: 10054,
                    message: msg,
                }
            }
            io::ErrorKind::PermissionDenied => BackendErrorKind::UnauthorizedAccess(msg),
            io::ErrorKind::NotFound => BackendErrorKind::FileNotFound(msg),
            _ => BackendErrorKind::Io {
                hresult_or_win32: raw,
                message: msg,
            },
        };
        Self::format(&kind, context)
    }

    fn format_core(kind: &BackendErrorKind, context: &str) -> String {
        match kind {
            BackendErrorKind::SshAuth(_) => {
                "SSH 认证失败（请检查用户名、密码或私钥/口令是否正确，以及服务器是否允许该认证方式）"
                    .to_string()
            }
            BackendErrorKind::SshTimeout(_) => {
                "SSH 连接或操作超时（请检查目标主机网络连通性与 SSH 服务状态）".to_string()
            }
            BackendErrorKind::SshConnection(msg) => {
                if has_chinese(msg) {
                    msg.clone()
                } else {
                    format!("SSH 连接异常或握手失败（请确认目标 SSH 服务正常且端口正确：{msg}）")
                }
            }
            BackendErrorKind::Socket { code, message } => format_socket(*code, message),
            BackendErrorKind::Timeout(msg) => {
                if has_chinese(msg) {
                    msg.clone()
                } else {
                    "连接或读写超时（请检查目标是否在线、端口及防火墙设置）".to_string()
                }
            }
            BackendErrorKind::UnauthorizedAccess(msg) => {
                if has_chinese(msg) {
                    msg.clone()
                } else {
                    "端口已被其他程序占用或访问权限不足（请关闭其他串口调试工具或重新插拔设备）"
                        .to_string()
                }
            }
            BackendErrorKind::FileNotFound(msg) => {
                if has_chinese(msg) {
                    return msg.clone();
                }
                if is_key_context(context, msg) {
                    "找不到指定的私钥文件，请检查路径是否存在".to_string()
                } else {
                    "指定串口或设备不存在（设备可能已拔出或 COM 号变更，请刷新端口列表）".to_string()
                }
            }
            BackendErrorKind::DirectoryNotFound(msg) => {
                if has_chinese(msg) {
                    msg.clone()
                } else {
                    "目标路径或设备不存在，请检查路径与设备连接".to_string()
                }
            }
            BackendErrorKind::DllNotFound(msg) => {
                if has_chinese(msg) {
                    msg.clone()
                } else {
                    format!("缺少必需的原生动态库：{msg}")
                }
            }
            BackendErrorKind::Io {
                hresult_or_win32,
                message,
            } => {
                if has_chinese(message) {
                    return message.clone();
                }
                let win32 = extract_win32_error_code(*hresult_or_win32, message);
                format_win32_or_io(win32, message)
            }
            BackendErrorKind::Win32 { code, message } => format_win32_or_io(*code, message),
            BackendErrorKind::InvalidArgument(msg) => {
                if has_chinese(msg) {
                    msg.clone()
                } else {
                    format!("连接参数不被支持或格式无效（{msg}）")
                }
            }
            BackendErrorKind::Other(msg) => {
                if msg.trim().is_empty() {
                    "未知错误".to_string()
                } else {
                    msg.clone()
                }
            }
        }
    }
}

/// Format Windows socket error codes (Winsock WSA* values) into Chinese diagnostics.
fn format_socket(code: i32, msg: &str) -> String {
    match code {
        10061 => "目标主机拒绝连接（请确认对端服务已启动且端口号正确）".to_string(),
        10060 => "网络连接超时（请检查目标 IP/端口可达性及防火墙设置）".to_string(),
        11001 | 11002 | 11004 => "无法解析目标主机名（请检查域名拼写或 DNS 配置）".to_string(),
        10051 | 10065 => "网络或目标主机不可达（请检查本机网段、网卡与路由配置）".to_string(),
        10053 | 10054 => "连接被对端重置或网络异常中断".to_string(),
        10047 | 10049 => "目标地址无效或不受支持，请检查 IP 格式".to_string(),
        _ => format!("网络通信失败（{code}：{msg}）"),
    }
}

fn format_win32_or_io(win32: i32, msg: &str) -> String {
    if has_chinese(msg) {
        return msg.to_string();
    }
    serial_io_detail(win32, msg)
}

fn serial_io_detail(win32: i32, msg: &str) -> String {
    let lower = msg.to_ascii_lowercase();

    if win32 == 995 {
        return "系统或驱动中止了串口操作，请检查设备连接后重试".to_string();
    }

    // ERROR_INVALID_PARAMETER (0x57 / 87)
    if win32 == 87 || lower.contains("parameter is incorrect") {
        return "串口通信参数不被当前设备驱动支持（请更换常见波特率或校验/停止位组合）".to_string();
    }

    // ERROR_ACCESS_DENIED (5) / ERROR_SHARING_VIOLATION (32) / ERROR_BUSY (170)
    if matches!(win32, 5 | 32 | 170)
        || lower.contains("access is denied")
        || lower.contains("access denied")
        || lower.contains("sharing violation")
    {
        return "端口已被其他程序占用或访问被拒绝（请关闭其他串口调试工具或重新插拔设备）".to_string();
    }

    // ERROR_FILE_NOT_FOUND (2) / ERROR_PATH_NOT_FOUND (3) / ERROR_NO_SUCH_DEVICE (433)
    if matches!(win32, 2 | 3 | 433)
        || lower.contains("cannot find the file")
        || lower.contains("does not exist")
        || lower.contains("port not found")
    {
        return "串口设备不存在（设备可能已拔出或 COM 号变更，请刷新端口列表）".to_string();
    }

    // ERROR_GEN_FAILURE (0x1F / 31)
    if win32 == 31 || lower.contains("not functioning") {
        return "串口设备无响应或驱动异常（0x1F，请重新插拔 USB 或检查供电后重试）".to_string();
    }

    // ERROR_NOT_READY (21) / ERROR_SEM_TIMEOUT (121) / ERROR_IO_DEVICE (1117) / ERROR_DEVICE_NOT_CONNECTED (1167)
    if matches!(win32, 21 | 121 | 1117 | 1167)
        || lower.contains("not connected")
        || lower.contains("semaphore timeout")
    {
        return "串口设备通信异常或已断开（请检查 USB 线缆与设备供电后重试）".to_string();
    }

    if has_chinese(msg) {
        return msg.to_string();
    }

    if lower.contains("wrong file type") {
        return "目标端口不是有效的串口设备（请刷新端口列表并确认 COM 号）".to_string();
    }

    if lower.contains("serial port state")
        || lower.contains("commtimeouts")
        || lower.contains("serial break state")
        || lower.contains("serial port properties")
        || lower.contains("dtr state")
        || lower.contains("rts state")
    {
        return if win32 > 0 {
            format!(
                "串口参数或控制状态设置失败（0x{win32:X}，设备驱动拒绝配置，请重新插拔设备或调整参数）"
            )
        } else {
            "串口参数或控制状态设置失败（设备驱动拒绝配置，请重新插拔设备或调整参数）".to_string()
        };
    }

    if win32 > 0 {
        let hex_tag = format!("0x{win32:x}");
        if !lower.contains(&hex_tag) {
            return format!("设备 I/O 通信错误（0x{win32:X}）：{msg}");
        }
    }

    format!("设备 I/O 通信错误：{msg}")
}

/// Extract Win32 error code from:
/// 1) Standard HRESULT `0x8007xxxx`
/// 2) Raw Win32 code `1..=0xFFFF`
/// 3) Fallback parse `"Unknown error 0x1F: COM16"`
#[must_use]
pub fn extract_win32_error_code(hresult: i32, message: &str) -> i32 {
    let uhr = hresult as u32;
    if (uhr & 0xFFFF_0000) == 0x8007_0000 {
        return (uhr & 0xFFFF) as i32;
    }
    if (1..=0xFFFF).contains(&hresult) {
        return hresult;
    }

    let lower = message.to_ascii_lowercase();
    if let Some(pos) = lower.find("unknown error 0x") {
        let rest = &message[pos + "unknown error 0x".len()..];
        let digits: String = rest
            .chars()
            .take(8)
            .take_while(|c| c.is_ascii_hexdigit())
            .collect();
        if let Ok(parsed) = u32::from_str_radix(&digits, 16)
            && (1..=0xFFFF).contains(&parsed)
        {
            return parsed as i32;
        }
    }
    // Reference `hex` import to keep helper clean if extended
    let _ = hex::try_parse;
    0
}

fn is_key_context(context: &str, message: &str) -> bool {
    let cl = context.to_ascii_lowercase();
    let ml = message.to_ascii_lowercase();
    cl.contains("ssh") || context.contains("私钥") || ml.contains(".pem") || ml.contains(".key")
}

fn has_chinese(text: &str) -> bool {
    text.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c))
}

#[test]
fn serial_open_errors_explain_windows_codes_in_any_locale() {
    for (code, hint) in [
        (5, "占用"),
        (32, "占用"),
        (2, "刷新端口"),
        (87, "波特率"),
        (995, "中止"),
        (1167, "USB"),
    ] {
        let message = BackendErrors::serial_open(&io::Error::from_raw_os_error(code));
        assert!(message.contains(hint), "{message}");
        assert!(message.contains(&format!("Win32 {code}")));
    }
}
