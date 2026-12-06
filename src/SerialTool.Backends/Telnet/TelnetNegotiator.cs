using System.Buffers;

namespace SerialTool.Backends.Telnet;

/// <summary>
/// Telnet IAC 协商器（RFC 854/855），哑终端 + 服务器回显策略：
/// 接受对端 WILL ECHO(1) / WILL SUPPRESS-GO-AHEAD(3)（回 DO，让服务器负责回显与字符模式——
/// 嵌入式 telnetd 的常规预期），其余 WILL 回 DONT；对端 DO 一律回 WONT（不做 NAWS/TTYPE 等）；
/// 子协商（SB…SE）解析后丢弃；IAC IAC 解为数据 0xFF；NOP/GA 等单字节命令忽略。
/// 有状态：IAC 序列跨包分片安全。纯逻辑可单测。
/// </summary>
public sealed class TelnetNegotiator
{
    private const byte IAC = 255, DONT = 254, DO = 253, WONT = 252, WILL = 251, SB = 250, SE = 240;
    private const byte OptEcho = 1, OptSuppressGoAhead = 3;

    private enum State { Data, Iac, Negotiate, Sub, SubIac }

    private State _state = State.Data;
    private byte _negCmd;

    /// <summary>重置协商状态机（连接重开时清除上一次断线遗留的半截 IAC / 子协商状态）。</summary>
    public void Reset()
    {
        _state = State.Data;
        _negCmd = 0;
    }

    /// <summary>喂入对端字节流：返回 (净数据, 需回写给对端的协商应答字节)。</summary>
    public (byte[] Data, byte[] Replies) Feed(ReadOnlySpan<byte> chunk)
    {
        if (chunk.IsEmpty)
            return (Array.Empty<byte>(), Array.Empty<byte>());

        // 快速路径：常规数据态且整包不含 0xFF(IAC) 时，跳过逐字节状态机与双 List<byte> 分配
        if (_state == State.Data && chunk.IndexOf(IAC) < 0)
            return (chunk.ToArray(), Array.Empty<byte>());

        byte[]? rentedData = null;
        var dataBuf = chunk.Length <= 256
            ? stackalloc byte[256]
            : (rentedData = ArrayPool<byte>.Shared.Rent(chunk.Length));
        List<byte>? replies = null;

        try
        {
            var dataLen = 0;
            foreach (var b in chunk)
            {
                switch (_state)
                {
                    case State.Data:
                        if (b == IAC) _state = State.Iac;
                        else dataBuf[dataLen++] = b;
                        break;

                    case State.Iac:
                        switch (b)
                        {
                            case IAC: // IAC IAC = 数据 0xFF
                                dataBuf[dataLen++] = IAC;
                                _state = State.Data;
                                break;
                            case WILL or WONT or DO or DONT:
                                _negCmd = b;
                                _state = State.Negotiate;
                                break;
                            case SB:
                                _state = State.Sub;
                                break;
                            default: // NOP(241)/GA(249)/DM/BRK/AYT 等：忽略
                                _state = State.Data;
                                break;
                        }
                        break;

                    case State.Negotiate:
                        if (_negCmd == WILL)
                        {
                            var reply = b is OptEcho or OptSuppressGoAhead ? DO : DONT;
                            replies ??= new List<byte>(12);
                            replies.Add(IAC);
                            replies.Add(reply);
                            replies.Add(b);
                        }
                        else if (_negCmd == DO)
                        {
                            // 我们不提供任何客户端选项（含 NAWS：尺寸不上报，v1 取舍）
                            replies ??= new List<byte>(12);
                            replies.Add(IAC);
                            replies.Add(WONT);
                            replies.Add(b);
                        }
                        // WONT/DONT：对端撤销能力，无需应答
                        _state = State.Data;
                        break;

                    case State.Sub:
                        if (b == IAC) _state = State.SubIac;
                        break;

                    case State.SubIac:
                        // IAC SE = 子协商结束；IAC IAC = 子协商内转义 0xFF（一并丢弃）
                        _state = b == SE ? State.Data : State.Sub;
                        break;
                }
            }

            var outData = dataLen == 0 ? Array.Empty<byte>() : dataBuf[..dataLen].ToArray();
            var outReplies = replies is { Count: > 0 } ? replies.ToArray() : Array.Empty<byte>();
            return (outData, outReplies);
        }
        finally
        {
            if (rentedData is not null)
                ArrayPool<byte>.Shared.Return(rentedData);
        }
    }

    /// <summary>本端 → 对端输出转义：数据 0xFF 写作 IAC IAC。</summary>
    public static byte[] Escape(ReadOnlySpan<byte> data)
    {
        if (data.IsEmpty) return Array.Empty<byte>();

        var count = data.Count(IAC);
        if (count == 0) return data.ToArray();

        var result = new byte[data.Length + count];
        var i = 0;
        foreach (var b in data)
        {
            if (b == IAC) result[i++] = IAC;
            result[i++] = b;
        }
        return result;
    }
}
