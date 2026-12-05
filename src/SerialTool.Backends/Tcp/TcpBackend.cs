using System.Net.Sockets;

namespace SerialTool.Backends.Tcp;

/// <summary>TCP 连接参数（串口服务器 / TCP 透传设备）。</summary>
public sealed record TcpConfig(string Host, int Port, int ConnectTimeoutMs = 3000);

/// <summary>TCP 后端接口。</summary>
public interface ITcpBackend : IBusBackend
{
    void Open(TcpConfig cfg);
}

/// <summary>
/// TCP 透传后端：连接串口服务器（USR-TCP232、ESP8266 透传、ser2net 等）。
/// 与串口后端同构的事件流，收发/日志/多帧等上层功能全部复用。
/// </summary>
public sealed class TcpBackend : ITcpBackend
{
    private readonly object _sync = new();
    private readonly object _writeLock = new();
    private volatile TcpClient? _client;
    private volatile NetworkStream? _stream;
    private Thread? _readThread;
    private volatile bool _running;

    private const int DefaultConnectTimeoutMs = 3000;
    private const int WriteTimeoutMs = 3000;

    public string Name => "TCP";
    public bool IsOpen => _running;

    public event EventHandler<TimedData>? DataReceived;
    public event EventHandler<string>? ErrorOccurred;

    /// <summary>TCP 无本地设备可枚举。</summary>
    public IReadOnlyList<DeviceInfo> Scan() => Array.Empty<DeviceInfo>();

    public void Open(TcpConfig cfg)
    {
        ArgumentNullException.ThrowIfNull(cfg);
        Close();

        var timeoutMs = cfg.ConnectTimeoutMs > 0 ? cfg.ConnectTimeoutMs : DefaultConnectTimeoutMs;
        var client = new TcpClient();
        try
        {
            using var cts = new CancellationTokenSource(timeoutMs);
            try
            {
                client.ConnectAsync(cfg.Host, cfg.Port, cts.Token).AsTask().GetAwaiter().GetResult();
            }
            catch (OperationCanceledException) when (cts.IsCancellationRequested)
            {
                throw new TimeoutException($"连接 {cfg.Host}:{cfg.Port} 超时（{timeoutMs}ms）");
            }
        }
        catch
        {
            try { client.Dispose(); } catch { /* ignore */ }
            throw;
        }

        client.NoDelay = true;
        client.SendTimeout = WriteTimeoutMs;
        EnableKeepAlive(client.Client);

        var stream = client.GetStream();
        stream.WriteTimeout = WriteTimeoutMs;

        Thread readThread;
        lock (_sync)
        {
            _client = client;
            _stream = stream;
            _running = true;
            readThread = new Thread(() => ReadLoop(client, stream))
            {
                IsBackground = true,
                Name = $"TcpRead:{cfg.Host}",
            };
            _readThread = readThread;
        }
        readThread.Start();
    }

    public void Write(ReadOnlySpan<byte> data)
    {
        var stream = _stream;
        if (!_running || stream is null)
            throw new InvalidOperationException("TCP 连接未打开");
        var buf = data.ToArray();
        lock (_writeLock)
        {
            if (!_running || !ReferenceEquals(_stream, stream))
                throw new InvalidOperationException("TCP 连接未打开");
            stream.Write(buf, 0, buf.Length);
        }
    }

    public void Close() => CloseCore(expected: null);

    public void Dispose() => Close();

    private void CloseCore(TcpClient? expected)
    {
        TcpClient? client;
        Thread? readThread;
        lock (_sync)
        {
            if (expected is not null && !ReferenceEquals(_client, expected))
                return;
            _running = false;
            client = _client;
            readThread = _readThread;
            _client = null;
            _stream = null;
            _readThread = null;
        }

        if (client is not null)
        {
            try { client.Close(); } catch { /* 关闭异常不影响状态复位 */ }
            try { client.Dispose(); } catch { /* ignore */ }
        }
        if (readThread is not null && !ReferenceEquals(readThread, Thread.CurrentThread))
            readThread.Join(500);
    }

    private void ReadLoop(TcpClient client, NetworkStream stream)
    {
        var buf = new byte[8192];
        string? closeReason = null;
        while (_running)
        {
            try
            {
                var n = stream.Read(buf, 0, buf.Length);
                if (n <= 0)
                {
                    if (_running && ReferenceEquals(_client, client))
                        closeReason = "对端已关闭连接";
                    break;
                }
                var data = new byte[n];
                Array.Copy(buf, data, n);
                DataReceived?.Invoke(this, new TimedData(DateTime.Now, data));
            }
            catch (Exception)
            {
                if (_running && ReferenceEquals(_client, client))
                    closeReason = "TCP 连接断开（对端关闭或网络中断）";
                break;
            }
        }

        CloseCore(client);
        if (closeReason is not null)
            ErrorOccurred?.Invoke(this, closeReason);
    }

    private static void EnableKeepAlive(Socket socket)
    {
        try
        {
            socket.SetSocketOption(SocketOptionLevel.Socket, SocketOptionName.KeepAlive, true);
            socket.SetSocketOption(SocketOptionLevel.Tcp, SocketOptionName.TcpKeepAliveTime, 20);
            socket.SetSocketOption(SocketOptionLevel.Tcp, SocketOptionName.TcpKeepAliveInterval, 5);
            socket.SetSocketOption(SocketOptionLevel.Tcp, SocketOptionName.TcpKeepAliveRetryCount, 3);
        }
        catch
        {
            // 部分平台/回环套接字可能不支持细粒度 KeepAlive 参数，忽略不阻断连接
        }
    }
}
