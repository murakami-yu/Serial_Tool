using System.Net.Sockets;

namespace SerialTool.Backends.Telnet;

/// <summary>Telnet 连接参数。</summary>
public sealed record TelnetConfig(string Host, int Port);

/// <summary>Telnet 后端接口。</summary>
public interface ITelnetBackend : IBusBackend
{
    void Open(TelnetConfig cfg);
}

/// <summary>
/// Telnet 后端（TCP + RFC 854 IAC 协商）：接收方向剥离协商序列产出净数据，
/// 按协商器策略自动回写应答（接受服务器 ECHO/SGA，其余拒绝）；发送方向 0xFF 转义。
/// 与串口/TCP/SSH 后端同构的事件流。
/// </summary>
public sealed class TelnetBackend : ITelnetBackend
{
    private readonly object _sync = new();
    private readonly object _writeLock = new();
    private volatile TcpClient? _client;
    private volatile NetworkStream? _stream;
    private Thread? _readThread;
    private volatile bool _running;
    private readonly TelnetNegotiator _neg = new();

    private const int ConnectTimeoutMs = 5000;
    private const int WriteTimeoutMs = 3000;

    public string Name => "Telnet";
    public bool IsOpen => _running;

    public event EventHandler<TimedData>? DataReceived;
    public event EventHandler<string>? ErrorOccurred;

    /// <summary>Telnet 无本地设备可枚举。</summary>
    public IReadOnlyList<DeviceInfo> Scan() => Array.Empty<DeviceInfo>();

    public void Open(TelnetConfig cfg)
    {
        ArgumentNullException.ThrowIfNull(cfg);
        Close();

        var client = new TcpClient();
        try
        {
            using var cts = new CancellationTokenSource(ConnectTimeoutMs);
            try
            {
                client.ConnectAsync(cfg.Host, cfg.Port, cts.Token).AsTask().GetAwaiter().GetResult();
            }
            catch (OperationCanceledException) when (cts.IsCancellationRequested)
            {
                throw new TimeoutException($"连接 {cfg.Host}:{cfg.Port} 超时（{ConnectTimeoutMs}ms）");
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

        _neg.Reset();

        Thread readThread;
        lock (_sync)
        {
            _client = client;
            _stream = stream;
            _running = true;
            readThread = new Thread(() => ReadLoop(client, stream))
            {
                IsBackground = true,
                Name = $"TelnetRead:{cfg.Host}",
            };
            _readThread = readThread;
        }
        readThread.Start();
    }

    public void Write(ReadOnlySpan<byte> data)
    {
        var stream = _stream;
        if (!_running || stream is null)
            throw new InvalidOperationException("Telnet 连接未打开");

        if (data.IndexOf((byte)0xFF) < 0)
        {
            lock (_writeLock)
            {
                if (!_running || !ReferenceEquals(_stream, stream))
                    throw new InvalidOperationException("Telnet 连接未打开");
                if (!data.IsEmpty)
                    stream.Write(data);
            }
            return;
        }

        var escaped = TelnetNegotiator.Escape(data);
        lock (_writeLock)
        {
            if (!_running || !ReferenceEquals(_stream, stream))
                throw new InvalidOperationException("Telnet 连接未打开");
            stream.Write(escaped);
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
                var (data, replies) = _neg.Feed(buf.AsSpan(0, n));
                if (replies.Length > 0)
                {
                    lock (_writeLock)
                    {
                        if (_running && ReferenceEquals(_stream, stream))
                            stream.Write(replies, 0, replies.Length); // 协商应答与上层 Write 互斥串行，防止字节交错
                    }
                }
                if (data.Length > 0)
                    DataReceived?.Invoke(this, new TimedData(DateTime.Now, data));
            }
            catch (Exception)
            {
                if (_running && ReferenceEquals(_client, client))
                    closeReason = "Telnet 连接断开（对端关闭或网络中断）";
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
