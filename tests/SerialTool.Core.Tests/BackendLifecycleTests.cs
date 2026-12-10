using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Net;
using System.Net.Sockets;
using System.Text;
using Renci.SshNet.Common;
using SerialTool.App.Services;
using SerialTool.Backends;
using SerialTool.Backends.Rtt;
using SerialTool.Backends.Ssh;
using SerialTool.Backends.Tcp;
using SerialTool.Backends.Telnet;
using SerialTool.Core.Diagnostics;

namespace SerialTool.Core.Tests;

/// <summary>TCP / Telnet / SSH / RTT 后端生命周期、超时配置与正常 EOF 断线通知回归测试。</summary>
[Collection("ProcessExclusive")]
public class BackendLifecycleTests
{
    [Fact]
    public void TcpConfig_DefaultAndCustomTimeout()
    {
        var def = new TcpConfig("127.0.0.1", 8899);
        Assert.Equal(3000, def.ConnectTimeoutMs);

        var custom = new TcpConfig("127.0.0.1", 8899, 1200);
        Assert.Equal(1200, custom.ConnectTimeoutMs);
    }

    [Fact]
    public async Task TcpBackend_PeerGracefulClose_RaisesErrorOccurredAndCloses()
    {
        var listener = new TcpListener(IPAddress.Loopback, 0);
        listener.Start();
        try
        {
            var port = ((IPEndPoint)listener.LocalEndpoint).Port;

            using var serverDone = new ManualResetEventSlim();
            using var closedEvent = new ManualResetEventSlim();
            using var rxEvent = new ManualResetEventSlim();
            string? errorMsg = null;
            byte[]? received = null;

            var serverTask = Task.Run(() =>
            {
                using var peer = listener.AcceptTcpClient();
                using var stream = peer.GetStream();
                var ping = Encoding.ASCII.GetBytes("PING");
                stream.Write(ping, 0, ping.Length);
                stream.Flush();
                serverDone.Wait(3000);
                // 发送标准 FIN 并等客户端确认关闭，避免提前 Dispose 触发 RST
                peer.Client.Shutdown(SocketShutdown.Send);
                closedEvent.Wait(3000);
            });

            using var backend = new TcpBackend();
            backend.DataReceived += (_, e) =>
            {
                received = e.Bytes;
                rxEvent.Set();
            };
            backend.ErrorOccurred += (_, msg) =>
            {
                errorMsg = msg;
                closedEvent.Set();
            };

            backend.Open(new TcpConfig("127.0.0.1", port, 2000));
            Assert.True(backend.IsOpen);
            Assert.True(rxEvent.Wait(3000));
            Assert.Equal("PING", Encoding.ASCII.GetString(received!));

            // 触发服务端正常关闭（FIN → Read 返回 0）
            serverDone.Set();
            Assert.True(closedEvent.Wait(3000));
            Assert.Equal("对端已关闭连接", errorMsg);
            Assert.False(backend.IsOpen);

            // 幂等关闭不抛异常
            backend.Close();
            backend.Close();
            await serverTask.WaitAsync(TimeSpan.FromSeconds(3));
        }
        finally
        {
            listener.Stop();
        }
    }

    [Fact]
    public async Task TcpBackend_LocalClose_DoesNotRaiseSpuriousError()
    {
        var listener = new TcpListener(IPAddress.Loopback, 0);
        listener.Start();
        try
        {
            var port = ((IPEndPoint)listener.LocalEndpoint).Port;

            using var releaseServer = new ManualResetEventSlim();
            var serverTask = Task.Run(() =>
            {
                using var peer = listener.AcceptTcpClient();
                releaseServer.Wait(3000);
            });

            var errors = new List<string>();
            using var backend = new TcpBackend();
            backend.ErrorOccurred += (_, msg) => errors.Add(msg);

            backend.Open(new TcpConfig("127.0.0.1", port, 2000));
            Assert.True(backend.IsOpen);

            backend.Close();
            Assert.False(backend.IsOpen);
            Assert.Empty(errors);

            releaseServer.Set();
            await serverTask.WaitAsync(TimeSpan.FromSeconds(3));
        }
        finally
        {
            listener.Stop();
        }
    }

    [Fact]
    public async Task TelnetBackend_PeerCloseNotifies_AndReopenResetsNegotiator()
    {
        var listener = new TcpListener(IPAddress.Loopback, 0);
        listener.Start();
        try
        {
            var port = ((IPEndPoint)listener.LocalEndpoint).Port;

            using var firstClosed = new ManualResetEventSlim();
            using var secondRx = new ManualResetEventSlim();
            using var secondDone = new ManualResetEventSlim();
            string? firstErr = null;
            byte[]? secondData = null;

            var serverTask = Task.Run(() =>
            {
                // 第 1 次连接：发送未闭合的 IAC SB 子协商后发 FIN 正常关闭
                using (var p1 = listener.AcceptTcpClient())
                {
                    var s1 = p1.GetStream();
                    s1.Write(new byte[] { 255, 250, 24, 0 });
                    s1.Flush();
                    p1.Client.Shutdown(SocketShutdown.Send);
                    firstClosed.Wait(3000);
                }

                // 第 2 次连接：发送纯文本，验证协商器状态已 Reset（未被吞入旧子协商）
                using (var p2 = listener.AcceptTcpClient())
                {
                    var s2 = p2.GetStream();
                    var msg = Encoding.ASCII.GetBytes("HELLO");
                    s2.Write(msg, 0, msg.Length);
                    s2.Flush();
                    secondDone.Wait(3000);
                }
            });

            using var backend = new TelnetBackend();
            backend.ErrorOccurred += (_, msg) =>
            {
                if (firstErr is null)
                {
                    firstErr = msg;
                    firstClosed.Set();
                }
            };
            backend.DataReceived += (_, e) =>
            {
                secondData = e.Bytes;
                secondRx.Set();
            };

            backend.Open(new TelnetConfig("127.0.0.1", port));
            Assert.True(firstClosed.Wait(3000));
            Assert.Equal("对端已关闭连接", firstErr);
            Assert.False(backend.IsOpen);

            // 同一实例重开：_neg.Reset() 后应完整收到 HELLO
            backend.Open(new TelnetConfig("127.0.0.1", port));
            Assert.True(secondRx.Wait(3000));
            Assert.Equal("HELLO", Encoding.ASCII.GetString(secondData!));

            backend.Close();
            secondDone.Set();
            Assert.False(backend.IsOpen);
            await serverTask.WaitAsync(TimeSpan.FromSeconds(3));
        }
        finally
        {
            listener.Stop();
        }
    }

    [Fact]
    public void SshAndRttBackends_ClosedStateOperationsAreSafeAndIdempotent()
    {
        using var ssh = new SshBackend();
        Assert.False(ssh.IsOpen);
        ssh.ResizeTerminal(120, 40); // 未打开/断线态绝不抛异常
        ssh.Close();
        ssh.Close();

        using var rtt = new RttBackend();
        Assert.False(rtt.IsOpen);
        Assert.Throws<InvalidOperationException>(() => rtt.Write(new byte[] { 0x41 }));
        rtt.Close();
        rtt.Close();
    }

    [Fact]
    public void BackendErrors_MapsCommonEnglishExceptionsToChineseDiagnostics()
    {
        var refused = BackendErrors.Format(new SocketException((int)SocketError.ConnectionRefused), "TCP 连接失败");
        Assert.StartsWith("TCP 连接失败：", refused);
        Assert.Contains("拒绝连接", refused);

        var dns = BackendErrors.Format(new SocketException((int)SocketError.HostNotFound));
        Assert.Contains("无法解析", dns);

        var denied = BackendErrors.Format(new UnauthorizedAccessException("Access to the port 'COM3' is denied."));
        Assert.Contains("占用", denied);

        var badParam = BackendErrors.Format(new IOException("The parameter is incorrect.", unchecked((int)0x80070057)));
        Assert.Contains("参数不被", badParam);

        var auth = BackendErrors.Format(new AggregateException(new SshAuthenticationException("Permission denied (password).")));
        Assert.Contains("SSH 认证失败", auth);

        // 已有中文消息保留原文
        var cnTimeout = BackendErrors.Format(new TimeoutException("连接 1.2.3.4:8899 超时（3000ms）"), "TCP");
        Assert.Equal("TCP：连接 1.2.3.4:8899 超时（3000ms）", cnTimeout);
    }

    [Fact]
    public void BackendErrors_MapsRjcpRawWin32CodesAndSerialStateErrors()
    {
        // RJCP WinNativeSerial.WinIOError() 将裸 Win32 错误码（0x1F = 31）直接传入 IOException.HResult
        var genFail = BackendErrors.Format(new IOException("Unknown error 0x1F: COM16", 0x1F), "串口 COM16 @ 115200 8N1");
        Assert.StartsWith("串口 COM16 @ 115200 8N1：", genFail);
        Assert.Contains("0x1F", genFail);
        Assert.Contains("重新插拔", genFail);
        Assert.DoesNotContain("Unknown error", genFail);

        // 标准 Windows HRESULT 0x8007001F 与 Win32Exception(31) 也应命中同一提示
        var hrGenFail = BackendErrors.Format(new IOException("A device attached to the system is not functioning.", unchecked((int)0x8007001F)));
        Assert.Contains("0x1F", hrGenFail);
        var w32GenFail = BackendErrors.Format(new Win32Exception(31, "A device attached to the system is not functioning."));
        Assert.Contains("0x1F", w32GenFail);

        // RJCP CommState.SetCommState() 失败时附带裸 Win32 错误码（如 0x1F / 0x57 / 非常见码 / 无码）
        var setStateGenFail = BackendErrors.Format(new IOException("Unable to set the serial port state", 31));
        Assert.Contains("0x1F", setStateGenFail);
        Assert.Contains("重新插拔", setStateGenFail);

        var setStateBadParam = BackendErrors.Format(new IOException("Unable to set the serial port state", 87));
        Assert.Contains("参数不被", setStateBadParam);

        var setStateInvalidFunc = BackendErrors.Format(new IOException("Unable to set the serial port state", 1));
        Assert.Contains("串口参数或控制状态设置失败", setStateInvalidFunc);
        Assert.Contains("0x1", setStateInvalidFunc);

        var setStateNoCode = BackendErrors.Format(new IOException("Unable to set the serial port state"));
        Assert.Contains("串口参数或控制状态设置失败", setStateNoCode);

        // RJCP Port not found (2/3)、Sharing violation (32)、Wrong file type、以及无 HResult 的文本兜底提取
        var notFound = BackendErrors.Format(new IOException("Port not found: COM16", 2));
        Assert.Contains("不存在", notFound);

        var sharing = BackendErrors.Format(new IOException("Sharing violation: COM16", 32));
        Assert.Contains("占用", sharing);

        var wrongType = BackendErrors.Format(new IOException("Wrong file type: COM16"));
        Assert.Contains("不是有效的串口设备", wrongType);

        var regexFallback = BackendErrors.Format(new IOException("Unknown error 0x79: COM16"));
        Assert.Contains("通信异常或已断开", regexFallback);

        // 未列举的裸 Win32 错误码应保留十六进制码，且不重复拼接
        var unmappedWithHex = BackendErrors.Format(new IOException("Unknown error 0x999: COM16", 0x999));
        Assert.Equal("设备 I/O 通信错误：Unknown error 0x999: COM16", unmappedWithHex);

        var unmappedNoHex = BackendErrors.Format(new IOException("Custom native failure", 0x999));
        Assert.Equal("设备 I/O 通信错误（0x999）：Custom native failure", unmappedNoHex);
    }

    [Fact]
    public void AppLog_FormatExceptionForLog_IncludesWin32AndSocketDiagnosticCodes()
    {
        var rjcpRaw = AppLog.FormatExceptionForLog(new IOException("Unable to set the serial port state", 0x1F));
        Assert.Equal("IOException: Unable to set the serial port state [HResult=0x0000001F, Win32=0x1F/31]", rjcpRaw);

        var win32Hr = AppLog.FormatExceptionForLog(new IOException("The parameter is incorrect.", unchecked((int)0x80070057)));
        Assert.Equal("IOException: The parameter is incorrect. [HResult=0x80070057, Win32=0x57/87]", win32Hr);

        var w32 = AppLog.FormatExceptionForLog(new Win32Exception(31, "Device failure"));
        Assert.Contains("Win32=0x1F/31", w32);
        Assert.Contains("HResult=0x", w32);

        var sock = AppLog.FormatExceptionForLog(new SocketException((int)SocketError.ConnectionRefused));
        Assert.Contains("SocketError=ConnectionRefused(", sock);

        var wrapped = AppLog.FormatExceptionForLog(new AggregateException(new IOException("Unknown error 0x1F: COM16", 0x1F)));
        Assert.Contains(" -> IOException: Unknown error 0x1F: COM16 [HResult=0x0000001F, Win32=0x1F/31]", wrapped);

        // 普通托管异常保持简洁，不附带无关 Win32 标签
        var managed = AppLog.FormatExceptionForLog(new InvalidOperationException("端口未打开"));
        Assert.Equal("InvalidOperationException: 端口未打开", managed);
    }

    [Fact]
    public void PrivacyRedactor_PreservesFormattedWin32CodesAndFriendlySerialScanLogs()
    {
        var errLine = "[2026-12-10 16:49:05.067] [WARN] [T2] 连接失败：串口 COM16 @ 115200 8N1 | " +
                      AppLog.FormatExceptionForLog(new IOException("Unknown error 0x1F: COM16", 0x1F));
        var scanLine = "[2026-12-10 16:48:57.763] [INFO] [T2] 热插拔刷新：当前 3 个串口（COM3 · Communications Port；COM11 · USB-SERIAL CH340；COM16 · JLink CDC UART Port）";

        var r1 = PrivacyRedactor.RedactWithStats(errLine, new PrivacyRedactionOptions("WORK-PC", "Alice", @"C:\Users\Alice\App"));
        var r2 = PrivacyRedactor.RedactWithStats(scanLine, new PrivacyRedactionOptions("WORK-PC", "Alice", @"C:\Users\Alice\App"));

        Assert.Equal(0, r1.ReplacementCount);
        Assert.Equal(errLine, r1.Text);
        Assert.Equal(0, r2.ReplacementCount);
        Assert.Equal(scanLine, r2.Text);
    }

    [Fact]
    public void RttBackend_ScanDetailed_ReturnsStructuredDiagnosticWithoutThrowing()
    {
        using var rtt = new RttBackend();
        var res = rtt.ScanDetailed();
        Assert.NotNull(res);
        Assert.NotNull(res.Probes);
        Assert.False(string.IsNullOrWhiteSpace(res.DiagnosticMessage));
    }

    [Fact]
    public void SshAndRttBackends_NullConfigThrows_AndFailedRttOpenReleasesActiveSlot()
    {
        using var ssh = new SshBackend();
        Assert.Throws<ArgumentNullException>(() => ssh.Open(null!));

        using var rtt1 = new RttBackend();
        Assert.Throws<ArgumentNullException>(() => rtt1.Open(null!));

        // 不存在的探针 S/N 或未装驱动：Open 抛异常后必须干净释放静态 _active 槽位，不阻塞后续新实例尝试
        var ex1 = Record.Exception(() => rtt1.Open(new RttConfig("Cortex-M4", SerialNumber: 999_999_999u)));
        Assert.NotNull(ex1);

        using var rtt2 = new RttBackend();
        var ex2 = Record.Exception(() => rtt2.Open(new RttConfig("Cortex-M4", SerialNumber: 999_999_998u)));
        Assert.NotNull(ex2);
        Assert.DoesNotContain("同一进程同时只支持一个 J-Link 连接", ex2.Message);
    }

    [Fact]
    public void ConPtySession_InvalidCommand_ReleasesPseudoConsoleAndHandles()
    {
        Assert.Throws<ArgumentException>(() => new ConPtySession("   ", 80, 24));

        var beforeConhosts = GetConhostPidSet();

        // 预热一次：剔除首次调用 CreatePseudoConsole / GetFolderPath 时系统 DLL 一次性初始化句柄（约 27 个）
        Assert.Throws<InvalidOperationException>(
            () => new ConPtySession("__nonexistent_conpty_shell_binary_warmup__.exe", 80, 24));

        GC.Collect();
        GC.WaitForPendingFinalizers();
        using var self = Process.GetCurrentProcess();
        self.Refresh();
        var handlesBefore = self.HandleCount;

        const int iterations = 12;
        for (int i = 0; i < iterations; i++)
        {
            Assert.Throws<InvalidOperationException>(
                () => new ConPtySession("__nonexistent_conpty_shell_binary_test__.exe", 80, 24));
        }

        Thread.Sleep(150);
        GC.Collect();
        GC.WaitForPendingFinalizers();
        self.Refresh();
        var handlesAfter = self.HandleCount;
        var leakedConhosts = GetConhostPidSet();
        leakedConhosts.ExceptWith(beforeConhosts);

        Assert.Empty(leakedConhosts);
        // 若每次失败泄漏 _hInWrite + _hPC（3~4 句柄/次），12 次必递增 >= 36；修复后稳态增量为 0（留余量兼容并行单测瞬态线程句柄）
        Assert.True(handlesAfter - handlesBefore < 16,
            $"Expected no steady-state handle leak across {iterations} failed ConPtySession creations, delta={handlesAfter - handlesBefore}");
    }

    [Fact]
    public async Task ConPtySession_DefaultWorkingDir_AndDisposeForExitAsync_ExitsFast()
    {
        var output = new StringBuilder();
        using var gotDir = new ManualResetEventSlim();
        var expectedDir = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);

        var session = new ConPtySession("cmd.exe /Q", 100, 28);
        var childPid = session.ProcessId;
        Assert.True(session.IsOpen);
        Assert.True(childPid > 0);

        session.DataReceived += (_, e) =>
        {
            var chunk = Encoding.UTF8.GetString(e.Bytes);
            lock (output)
            {
                output.Append(chunk);
                if (!string.IsNullOrEmpty(expectedDir) &&
                    output.ToString().Contains(expectedDir, StringComparison.OrdinalIgnoreCase))
                {
                    gotDir.Set();
                }
            }
        };

        session.Write(Encoding.ASCII.GetBytes("cd\r\n"));
        Assert.True(gotDir.Wait(4000), $"Expected ConPTY default working directory '{expectedDir}', got: {output}");

        var sw = Stopwatch.StartNew();
        await session.DisposeForExitAsync().WaitAsync(TimeSpan.FromMilliseconds(1500));
        sw.Stop();

        Assert.False(session.IsOpen);
        Assert.True(sw.ElapsedMilliseconds < 1200, $"DisposeForExitAsync took too long: {sw.ElapsedMilliseconds}ms");

        try
        {
            using var proc = Process.GetProcessById(childPid);
            Assert.True(proc.WaitForExit(500));
        }
        catch (ArgumentException)
        {
            // 进程已彻底退出回收
        }
    }

    private static HashSet<int> GetConhostPidSet()
    {
        var set = new HashSet<int>();
        foreach (var p in Process.GetProcessesByName("conhost"))
        {
            try { set.Add(p.Id); }
            catch { }
            finally { p.Dispose(); }
        }
        return set;
    }
}
