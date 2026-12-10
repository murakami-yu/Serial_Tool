using System.ComponentModel;
using System.Globalization;
using System.Net.Sockets;
using System.Text.RegularExpressions;
using Renci.SshNet.Common;

namespace SerialTool.Backends;

/// <summary>
/// 后端异常中文化诊断格式化：将串口、TCP、Telnet、SSH、RTT 底层英文异常统一转换为清晰可读的中文排查提示。
/// 若底层已抛出带具体上下文的中文错误（如超时/指纹被拒/J-Link 探针提示）则直接保留。
/// </summary>
public static partial class BackendErrors
{
    [GeneratedRegex(@"Unknown\s+error\s+0x([0-9A-Fa-f]{1,8})", RegexOptions.IgnoreCase)]
    private static partial Regex UnknownHexErrorRegex();
    /// <summary>将异常格式化为面向中文用户的诊断消息；<paramref name="context"/> 非空时作为前缀。</summary>
    public static string Format(Exception ex, string context = "")
    {
        if (ex is null)
            return string.IsNullOrWhiteSpace(context) ? "未知错误" : $"{context.Trim()}：未知错误";

        var core = Unwrap(ex);
        var detail = FormatCore(core, context);
        if (string.IsNullOrWhiteSpace(context))
            return detail;

        var prefix = context.Trim();
        return detail.StartsWith(prefix, StringComparison.Ordinal)
            ? detail
            : $"{prefix}：{detail}";
    }

    private static Exception Unwrap(Exception ex)
    {
        if (ex is AggregateException agg)
        {
            var flat = agg.Flatten();
            if (flat.InnerExceptions.Count == 1)
                return flat.InnerExceptions[0];
        }
        return ex;
    }

    private static string FormatCore(Exception ex, string context)
    {
        switch (ex)
        {
            case SshAuthenticationException:
                return "SSH 认证失败（请检查用户名、密码或私钥/口令是否正确，以及服务器是否允许该认证方式）";

            case SshOperationTimeoutException:
                return "SSH 连接或操作超时（请检查目标主机网络连通性与 SSH 服务状态）";

            case SshConnectionException sce:
                if (sce.InnerException is SocketException innerSe)
                    return FormatSocket(innerSe);
                return HasChinese(sce.Message)
                    ? sce.Message
                    : $"SSH 连接异常或握手失败（请确认目标 SSH 服务正常且端口正确：{sce.Message}）";

            case SocketException se:
                return FormatSocket(se);

            case TimeoutException te:
                return HasChinese(te.Message)
                    ? te.Message
                    : "连接或读写超时（请检查目标是否在线、端口及防火墙设置）";

            case UnauthorizedAccessException uae:
                return HasChinese(uae.Message)
                    ? uae.Message
                    : "端口已被其他程序占用或访问权限不足（请关闭其他串口调试工具或重新插拔设备）";

            case FileNotFoundException fnf:
                if (HasChinese(fnf.Message)) return fnf.Message;
                if (IsKeyContext(context, fnf.Message))
                    return "找不到指定的私钥文件，请检查路径是否存在";
                return "指定串口或设备不存在（设备可能已拔出或 COM 号变更，请刷新端口列表）";

            case DirectoryNotFoundException dnf:
                return HasChinese(dnf.Message)
                    ? dnf.Message
                    : "目标路径或设备不存在，请检查路径与设备连接";

            case DllNotFoundException dll:
                return HasChinese(dll.Message)
                    ? dll.Message
                    : $"缺少必需的原生动态库：{dll.Message}";

            case IOException ioe:
                if (ioe.InnerException is SocketException ioSe)
                    return FormatSocket(ioSe);
                return FormatIoException(ioe);

            case Win32Exception w32:
                return FormatWin32OrIo(w32.NativeErrorCode, w32.Message ?? string.Empty);

            case ArgumentException ae:
                return HasChinese(ae.Message)
                    ? ae.Message
                    : $"连接参数不被支持或格式无效（{ae.Message}）";

            default:
                if (ex.InnerException is SocketException wrappedSe && !HasChinese(ex.Message))
                    return FormatSocket(wrappedSe);
                if (ex.InnerException is SshAuthenticationException && !HasChinese(ex.Message))
                    return "SSH 认证失败（请检查用户名、密码或私钥/口令是否正确）";
                return string.IsNullOrWhiteSpace(ex.Message) ? ex.GetType().Name : ex.Message;
        }
    }

    private static string FormatSocket(SocketException se) => se.SocketErrorCode switch
    {
        SocketError.ConnectionRefused => "目标主机拒绝连接（请确认对端服务已启动且端口号正确）",
        SocketError.TimedOut => "网络连接超时（请检查目标 IP/端口可达性及防火墙设置）",
        SocketError.HostNotFound or SocketError.TryAgain or SocketError.NoData
            => "无法解析目标主机名（请检查域名拼写或 DNS 配置）",
        SocketError.NetworkUnreachable or SocketError.HostUnreachable
            => "网络或目标主机不可达（请检查本机网段、网卡与路由配置）",
        SocketError.ConnectionReset or SocketError.ConnectionAborted
            => "连接被对端重置或网络异常中断",
        SocketError.AddressNotAvailable or SocketError.AddressFamilyNotSupported
            => "目标地址无效或不受支持，请检查 IP 格式",
        _ => $"网络通信失败（{se.SocketErrorCode}：{se.Message}）",
    };

    private static string FormatIoException(IOException ioe)
    {
        if (HasChinese(ioe.Message))
            return ioe.Message;

        var msg = ioe.Message ?? string.Empty;
        var win32 = ExtractWin32ErrorCode(ioe.HResult, msg);
        return FormatWin32OrIo(win32, msg);
    }

    private static string FormatWin32OrIo(int win32, string msg)
    {
        if (HasChinese(msg))
            return msg;

        // ERROR_INVALID_PARAMETER (0x57 / 87) — 常见于驱动不支持自定义波特率/数据位/校验位
        if (win32 == 87 ||
            msg.Contains("parameter is incorrect", StringComparison.OrdinalIgnoreCase))
            return "串口通信参数不被当前设备驱动支持（请更换常见波特率或校验/停止位组合）";

        // ERROR_ACCESS_DENIED (0x05) / ERROR_SHARING_VIOLATION (0x20 / 32) / ERROR_BUSY (0xAA / 170)
        if (win32 is 5 or 32 or 170 ||
            msg.Contains("access is denied", StringComparison.OrdinalIgnoreCase) ||
            msg.Contains("access denied", StringComparison.OrdinalIgnoreCase) ||
            msg.Contains("sharing violation", StringComparison.OrdinalIgnoreCase))
            return "端口已被其他程序占用或访问被拒绝（请关闭其他串口调试工具或重新插拔设备）";

        // ERROR_FILE_NOT_FOUND (0x02) / ERROR_PATH_NOT_FOUND (0x03) / ERROR_NO_SUCH_DEVICE (0x1B1 / 433)
        if (win32 is 2 or 3 or 433 ||
            msg.Contains("cannot find the file", StringComparison.OrdinalIgnoreCase) ||
            msg.Contains("does not exist", StringComparison.OrdinalIgnoreCase) ||
            msg.Contains("port not found", StringComparison.OrdinalIgnoreCase))
            return "串口设备不存在（设备可能已拔出或 COM 号变更，请刷新端口列表）";

        // ERROR_GEN_FAILURE (0x1F / 31) — 常见于 USB CDC（如 J-Link VCOM）端点假死、休眠唤醒异常或供电不稳
        if (win32 == 31 ||
            msg.Contains("not functioning", StringComparison.OrdinalIgnoreCase))
            return "串口设备无响应或驱动异常（0x1F，请重新插拔 USB 或检查供电后重试）";

        // ERROR_NOT_READY (0x15) / ERROR_SEM_TIMEOUT (0x79) / ERROR_IO_DEVICE (0x45D) / ERROR_DEVICE_NOT_CONNECTED (0x48F)
        if (win32 is 21 or 121 or 1117 or 1167 ||
            msg.Contains("not connected", StringComparison.OrdinalIgnoreCase) ||
            msg.Contains("semaphore timeout", StringComparison.OrdinalIgnoreCase))
            return "串口设备通信异常或已断开（请检查 USB 线缆与设备供电后重试）";

        // RJCP: 非字符设备句柄（目标不是有效串口）
        if (msg.Contains("wrong file type", StringComparison.OrdinalIgnoreCase))
            return "目标端口不是有效的串口设备（请刷新端口列表并确认 COM 号）";

        // RJCP: SetCommState / GetCommState / SetCommTimeouts / 调制解调器控制引脚失败（兜底非常见错误码或无错误码）
        if (msg.Contains("serial port state", StringComparison.OrdinalIgnoreCase) ||
            msg.Contains("commtimeouts", StringComparison.OrdinalIgnoreCase) ||
            msg.Contains("serial break state", StringComparison.OrdinalIgnoreCase) ||
            msg.Contains("serial port properties", StringComparison.OrdinalIgnoreCase) ||
            msg.Contains("dtr state", StringComparison.OrdinalIgnoreCase) ||
            msg.Contains("rts state", StringComparison.OrdinalIgnoreCase))
        {
            return win32 > 0
                ? $"串口参数或控制状态设置失败（0x{win32:X}，设备驱动拒绝配置，请重新插拔设备或调整参数）"
                : "串口参数或控制状态设置失败（设备驱动拒绝配置，请重新插拔设备或调整参数）";
        }

        if (win32 > 0 && !msg.Contains($"0x{win32:X}", StringComparison.OrdinalIgnoreCase))
            return $"设备 I/O 通信错误（0x{win32:X}）：{msg}";

        return $"设备 I/O 通信错误：{msg}";
    }

    /// <summary>
    /// 提取 Win32 错误码：
    /// 1) 标准 Windows HRESULT（FACILITY_WIN32 = 0x8007xxxx，如 System.IO.Ports / Marshal.GetHRForLastWin32Error）；
    /// 2) RJCP.SerialPortStream 直接传入 IOException(msg, lastWin32Error) 的裸 Win32 错误码（1..0xFFFF）；
    /// 3) 兜底解析 "Unknown error 0x1F: COM16" 中的十六进制码。
    /// </summary>
    private static int ExtractWin32ErrorCode(int hresult, string message)
    {
        if ((unchecked((uint)hresult) & 0xFFFF0000u) == 0x80070000u)
            return hresult & 0xFFFF;

        if (hresult is > 0 and <= 0xFFFF)
            return hresult;

        if (!string.IsNullOrEmpty(message))
        {
            var m = UnknownHexErrorRegex().Match(message);
            if (m.Success &&
                int.TryParse(m.Groups[1].Value, NumberStyles.HexNumber, CultureInfo.InvariantCulture, out var parsed) &&
                parsed is > 0 and <= 0xFFFF)
            {
                return parsed;
            }
        }

        return 0;
    }

    private static bool IsKeyContext(string context, string message)
        => context.Contains("SSH", StringComparison.OrdinalIgnoreCase)
           || context.Contains("私钥", StringComparison.Ordinal)
           || message.Contains(".pem", StringComparison.OrdinalIgnoreCase)
           || message.Contains(".key", StringComparison.OrdinalIgnoreCase);

    private static bool HasChinese(string? text)
    {
        if (string.IsNullOrEmpty(text)) return false;
        foreach (var c in text)
        {
            if (c is >= '\u4E00' and <= '\u9FFF')
                return true;
        }
        return false;
    }
}
