using System.Net.Sockets;
using Renci.SshNet.Common;

namespace SerialTool.Backends;

/// <summary>
/// 后端异常中文化诊断格式化：将串口、TCP、Telnet、SSH、RTT 底层英文异常统一转换为清晰可读的中文排查提示。
/// 若底层已抛出带具体上下文的中文错误（如超时/指纹被拒/J-Link 探针提示）则直接保留。
/// </summary>
public static class BackendErrors
{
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

        var hr = ioe.HResult;
        var msg = ioe.Message ?? string.Empty;

        // ERROR_INVALID_PARAMETER (0x80070057) — 常见于驱动不支持自定义波特率/数据位/校验位
        if (hr == unchecked((int)0x80070057) ||
            msg.Contains("parameter is incorrect", StringComparison.OrdinalIgnoreCase))
            return "串口通信参数不被当前设备驱动支持（请更换常见波特率或校验/停止位组合）";

        // ERROR_ACCESS_DENIED (0x80070005)
        if (hr == unchecked((int)0x80070005) ||
            msg.Contains("access is denied", StringComparison.OrdinalIgnoreCase))
            return "端口已被其他程序占用或访问被拒绝";

        // ERROR_FILE_NOT_FOUND / ERROR_PATH_NOT_FOUND
        if (hr == unchecked((int)0x80070002) || hr == unchecked((int)0x80070003) ||
            msg.Contains("cannot find the file", StringComparison.OrdinalIgnoreCase) ||
            msg.Contains("does not exist", StringComparison.OrdinalIgnoreCase))
            return "串口设备不存在（设备可能已拔出，请刷新端口列表）";

        // ERROR_GEN_FAILURE (0x8007001F) / ERROR_DEVICE_NOT_CONNECTED (0x8007048F) / ERROR_SEM_TIMEOUT (0x80070079)
        if (hr == unchecked((int)0x8007001F) || hr == unchecked((int)0x8007048F) || hr == unchecked((int)0x80070079) ||
            msg.Contains("not functioning", StringComparison.OrdinalIgnoreCase) ||
            msg.Contains("not connected", StringComparison.OrdinalIgnoreCase) ||
            msg.Contains("semaphore timeout", StringComparison.OrdinalIgnoreCase))
            return "串口设备通信异常或已断开（请检查 USB 线缆与设备供电后重试）";

        return $"设备 I/O 通信错误：{msg}";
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
