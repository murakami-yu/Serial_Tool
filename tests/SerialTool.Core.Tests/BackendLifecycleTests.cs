using System.Net;
using System.Net.Sockets;
using System.Text;
using Renci.SshNet.Common;
using SerialTool.Backends;
using SerialTool.Backends.Rtt;
using SerialTool.Backends.Ssh;
using SerialTool.Backends.Tcp;
using SerialTool.Backends.Telnet;

namespace SerialTool.Core.Tests;

/// <summary>TCP / Telnet / SSH / RTT 后端生命周期、超时配置与正常 EOF 断线通知回归测试。</summary>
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
    public void RttBackend_ScanDetailed_ReturnsStructuredDiagnosticWithoutThrowing()
    {
        using var rtt = new RttBackend();
        var res = rtt.ScanDetailed();
        Assert.NotNull(res);
        Assert.NotNull(res.Probes);
        Assert.False(string.IsNullOrWhiteSpace(res.DiagnosticMessage));
    }
}
