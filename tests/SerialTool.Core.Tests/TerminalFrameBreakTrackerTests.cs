using System.Collections.Concurrent;
using System.Text;
using SerialTool.Core.Framing;

namespace SerialTool.Core.Tests;

public class TerminalFrameBreakTrackerTests
{
    private static readonly DateTime T0 = new(2026, 12, 6, 16, 0, 0, DateTimeKind.Utc);
    private static readonly byte[] CrLf = "\r\n"u8.ToArray();

    private static void FeedAndRecord(
        TerminalFrameBreakTracker tracker,
        List<byte> terminalStream,
        DateTime ts,
        byte[] payload,
        int timeoutMs,
        bool enabled = true)
    {
        var (breakBefore, breakAfter) = tracker.OnDataReceived(ts, payload, timeoutMs, enabled);
        if (breakBefore)
            terminalStream.AddRange(CrLf);
        terminalStream.AddRange(payload);
        if (breakAfter)
            terminalStream.AddRange(CrLf);
    }

    [Fact]
    public void ContinuousNoNewlineFrames_IdleTimeout_AppendsCrLfPerFrame()
    {
        var tracker = new TerminalFrameBreakTracker();
        var stream = new List<byte>();
        var frame = "aa "u8.ToArray();

        // 第 1 帧到达并经 20ms 空闲冲刷
        FeedAndRecord(tracker, stream, T0, frame, timeoutMs: 20);
        Assert.True(tracker.HasPendingTimeoutBreak);
        Assert.False(tracker.FlushIfDue(T0.AddMilliseconds(19), timeoutMs: 20));
        Assert.True(tracker.FlushIfDue(T0.AddMilliseconds(20), timeoutMs: 20));
        stream.AddRange(CrLf);
        Assert.False(tracker.HasPendingTimeoutBreak);

        // 第 2 帧到达并经 20ms 空闲冲刷
        FeedAndRecord(tracker, stream, T0.AddMilliseconds(50), frame, timeoutMs: 20);
        Assert.True(tracker.FlushIfDue(T0.AddMilliseconds(70), timeoutMs: 20));
        stream.AddRange(CrLf);

        Assert.Equal("aa \r\naa \r\n", Encoding.ASCII.GetString(stream.ToArray()));
    }

    [Fact]
    public void MultiChunkSameFrame_WithinTimeout_DoesNotSplitLineUntilIdle()
    {
        var tracker = new TerminalFrameBreakTracker();
        var stream = new List<byte>();

        // 同一帧被 USB 串口拆成 3 片（间隔 6ms、9ms < 20ms）
        FeedAndRecord(tracker, stream, T0, "aa"u8.ToArray(), timeoutMs: 20);
        FeedAndRecord(tracker, stream, T0.AddMilliseconds(6), " bb"u8.ToArray(), timeoutMs: 20);
        FeedAndRecord(tracker, stream, T0.AddMilliseconds(15), " cc"u8.ToArray(), timeoutMs: 20);

        // 尚未达到距末片 20ms：不拆行
        Assert.Equal("aa bb cc", Encoding.ASCII.GetString(stream.ToArray()));
        Assert.False(tracker.FlushIfDue(T0.AddMilliseconds(34), timeoutMs: 20));

        // 距末片满 20ms：整帧末尾补一次 \r\n
        Assert.True(tracker.FlushIfDue(T0.AddMilliseconds(35), timeoutMs: 20));
        stream.AddRange(CrLf);
        Assert.False(tracker.FlushIfDue(T0.AddMilliseconds(60), timeoutMs: 20));
        Assert.Equal("aa bb cc\r\n", Encoding.ASCII.GetString(stream.ToArray()));
    }

    [Fact]
    public void PacketEndingWithCrLfOrLf_OrSplitCrAndLf_NeverProducesExtraBlankLine()
    {
        var tracker = new TerminalFrameBreakTracker();
        var stream = new List<byte>();

        // 1) 自带 \r\n
        FeedAndRecord(tracker, stream, T0, "hello\r\n"u8.ToArray(), timeoutMs: 20);
        Assert.False(tracker.HasPendingTimeoutBreak);
        Assert.False(tracker.FlushIfDue(T0.AddMilliseconds(25), timeoutMs: 20));

        // 2) 自带裸 \n（嵌入式 printf("world\n")）
        FeedAndRecord(tracker, stream, T0.AddMilliseconds(40), "world\n"u8.ToArray(), timeoutMs: 20);
        Assert.False(tracker.HasPendingTimeoutBreak);
        Assert.False(tracker.FlushIfDue(T0.AddMilliseconds(65), timeoutMs: 20));

        // 3) 同帧内 \r 与 \n 被拆成两片（间隔 4ms < 20ms）
        FeedAndRecord(tracker, stream, T0.AddMilliseconds(80), "split\r"u8.ToArray(), timeoutMs: 20);
        Assert.True(tracker.HasPendingTimeoutBreak);
        FeedAndRecord(tracker, stream, T0.AddMilliseconds(84), "\n"u8.ToArray(), timeoutMs: 20);
        Assert.False(tracker.HasPendingTimeoutBreak);
        Assert.False(tracker.FlushIfDue(T0.AddMilliseconds(110), timeoutMs: 20));

        // 4) 紧跟下一包也不应触发 BreakBefore
        var dec = tracker.OnDataReceived(T0.AddMilliseconds(130), "next"u8.ToArray(), timeoutMs: 20);
        Assert.False(dec.BreakBefore);
        Assert.Equal("hello\r\nworld\nsplit\r\n", Encoding.ASCII.GetString(stream.ToArray()));
    }

    [Fact]
    public void PacketEndingWithBareCr_EmitsLineBreakOnTimeout_PreventingOverwrite()
    {
        var tracker = new TerminalFrameBreakTracker();
        var stream = new List<byte>();

        FeedAndRecord(tracker, stream, T0, "progress 50%\r"u8.ToArray(), timeoutMs: 20);
        Assert.True(tracker.HasPendingTimeoutBreak);
        Assert.True(tracker.FlushIfDue(T0.AddMilliseconds(20), timeoutMs: 20));
        stream.AddRange(CrLf);

        FeedAndRecord(tracker, stream, T0.AddMilliseconds(50), "done"u8.ToArray(), timeoutMs: 20);
        Assert.Equal("progress 50%\r\r\ndone", Encoding.ASCII.GetString(stream.ToArray()));
    }

    [Fact]
    public void TwoPacketsAcrossTimeoutGap_BeforeTimerTick_EmitsBreakStrictlyBeforeSecondPacket()
    {
        var tracker = new TerminalFrameBreakTracker();
        var stream = new List<byte>();

        // 第 1 包无换行，UI 定时器尚未轮询时第 2 包在 +25ms（>= 20ms）到达
        FeedAndRecord(tracker, stream, T0, "pkt1"u8.ToArray(), timeoutMs: 20);
        FeedAndRecord(tracker, stream, T0.AddMilliseconds(25), "pkt2\r\n"u8.ToArray(), timeoutMs: 20);

        // 必须先为 pkt1 补 \r\n 再输出 pkt2\r\n，且 pkt2 自带 \r\n 后不再挂起多余换行
        Assert.Equal("pkt1\r\npkt2\r\n", Encoding.ASCII.GetString(stream.ToArray()));
        Assert.False(tracker.HasPendingTimeoutBreak);
        Assert.False(tracker.FlushIfDue(T0.AddMilliseconds(50), timeoutMs: 20));
    }

    [Fact]
    public void ZeroTimeout_SshDisabled_FlushAll_AndReset_BehaveCleanly()
    {
        var tracker = new TerminalFrameBreakTracker();

        // timeoutMs = 0：流式交互模式不注入分帧换行
        Assert.Equal(default, tracker.OnDataReceived(T0, "abc"u8.ToArray(), timeoutMs: 0));
        Assert.False(tracker.HasPendingTimeoutBreak);
        Assert.False(tracker.FlushIfDue(T0.AddMilliseconds(50), timeoutMs: 0));

        // SSH 模式（enabled = false）：永不注入分帧换行
        Assert.Equal(default, tracker.OnDataReceived(T0, "root@host:~# "u8.ToArray(), timeoutMs: 20, enabled: false));
        Assert.False(tracker.HasPendingTimeoutBreak);
        Assert.False(tracker.FlushIfDue(T0.AddMilliseconds(50), timeoutMs: 20, enabled: false));
        Assert.False(tracker.FlushAll(enabled: false));

        // FlushAll：挂起未结帧补发一次换行并清零
        tracker.OnDataReceived(T0, "tail"u8.ToArray(), timeoutMs: 20);
        Assert.True(tracker.FlushAll());
        Assert.False(tracker.FlushAll());

        // Reset：清空接收区时直接丢弃挂起状态，不补发换行
        tracker.OnDataReceived(T0, "discard"u8.ToArray(), timeoutMs: 20);
        tracker.Reset();
        Assert.False(tracker.HasPendingTimeoutBreak);
        Assert.False(tracker.FlushAll());
    }

    [Fact]
    public void MaxBufferSafetyCap_EmitsBreakAfterImmediately_WithoutDoubleFlush()
    {
        var tracker = new TerminalFrameBreakTracker(maxBufferBytes: 8);
        var stream = new List<byte>();

        FeedAndRecord(tracker, stream, T0, "12345"u8.ToArray(), timeoutMs: 100);
        Assert.Equal("12345", Encoding.ASCII.GetString(stream.ToArray()));

        // 累计 9 >= 8：立即触发 BreakAfter 并清零，后续超时轮询不再重复换行
        FeedAndRecord(tracker, stream, T0.AddMilliseconds(2), "6789"u8.ToArray(), timeoutMs: 100);
        Assert.Equal("123456789\r\n", Encoding.ASCII.GetString(stream.ToArray()));
        Assert.False(tracker.HasPendingTimeoutBreak);
        Assert.False(tracker.FlushIfDue(T0.AddMilliseconds(200), timeoutMs: 100));
    }

    [Fact]
    public void ProtocolParserMode_ZeroRxTimeout_SynchronizesWithStreamingAndLfTemplates()
    {
        var binTpl = new FrameTemplate
        {
            Name = "BinFixed",
            Enabled = true,
            Header = "AA 55",
            FramingMode = "fixed",
            Checksum = "none",
            Fields = new List<FrameField>
            {
                new() { Label = "Data", Kind = "data", DataFixedSize = 2 },
            },
        };
        var asciiTpl = new FrameTemplate
        {
            Name = "AsciiFooter",
            Enabled = true,
            Header = "24", // '$'
            Footer = "0D 0A", // "\r\n"
            FramingMode = "footer",
            Checksum = "none",
            Fields = new List<FrameField>
            {
                new() { Label = "Body", Kind = "data", ScanToFooter = true },
            },
        };

        var tracker = new TerminalFrameBreakTracker();
        var termBreaks = 0;
        var parser = new MultiFrameParser(new[] { binTpl, asciiTpl });
        parser.FrameEmitted += f =>
        {
            if (tracker.OnFrameEmitted(f.Raw, enabled: true))
                termBreaks++;
        };

        // 1) 半包分两次到达完成一帧二进制报文（无 \n）→ 仅在成帧时补 1 次换行
        var part1 = new byte[] { 0xAA, 0x55 };
        tracker.OnRawBytesForParser(part1);
        parser.Feed(part1, T0);
        Assert.Equal(0, termBreaks);

        var part2 = new byte[] { 0x01, 0x02 };
        tracker.OnRawBytesForParser(part2);
        parser.Feed(part2, T0.AddMilliseconds(30));
        Assert.Equal(1, termBreaks);

        // 2) 单次读取粘包到达两帧二进制报文 → 最多补 1 次行尾换行，不产生多余空行
        var glued = new byte[] { 0xAA, 0x55, 0x03, 0x04, 0xAA, 0x55, 0x05, 0x06 };
        tracker.OnRawBytesForParser(glued);
        parser.Feed(glued, T0.AddMilliseconds(60));
        Assert.Equal(2, termBreaks);

        // 3) 自带 \r\n 帧尾的协议报文 → 不额外补换行
        var asciiFrame = "$OK\r\n"u8.ToArray();
        tracker.OnRawBytesForParser(asciiFrame);
        parser.Feed(asciiFrame, T0.AddMilliseconds(90));
        Assert.Equal(2, termBreaks);
    }

    [Fact]
    public async Task ConcurrentReadAndFlushThreads_UnderSerializingLock_StrictlyPreserveByteOrder()
    {
        var gate = new object();
        var tracker = new TerminalFrameBreakTracker();
        var inbox = new ConcurrentQueue<byte[]>();
        using var cts = new CancellationTokenSource();

        // 模拟 UI 定时冲刷线程与后台串口读线程高强度并发竞争
        var flusher = Task.Run(() =>
        {
            while (!cts.IsCancellationRequested)
            {
                lock (gate)
                {
                    if (tracker.FlushIfDue(DateTime.UtcNow, timeoutMs: 1))
                        inbox.Enqueue(CrLf);
                }
                Thread.SpinWait(64);
            }
        });

        const int frameCount = 300;
        for (var i = 0; i < frameCount; i++)
        {
            var bytes = Encoding.ASCII.GetBytes($"F{i:D4}");
            var ts = DateTime.UtcNow;
            lock (gate)
            {
                var (breakBefore, breakAfter) = tracker.OnDataReceived(ts, bytes, timeoutMs: 1);
                if (breakBefore)
                    inbox.Enqueue(CrLf);
                inbox.Enqueue(bytes);
                if (breakAfter)
                    inbox.Enqueue(CrLf);
            }
            if (i % 3 == 0)
                await Task.Delay(2);
        }

        lock (gate)
        {
            if (tracker.FlushAll())
                inbox.Enqueue(CrLf);
        }
        cts.Cancel();
        await flusher;

        var combined = new List<byte>();
        while (inbox.TryDequeue(out var chunk))
            combined.AddRange(chunk);

        var text = Encoding.ASCII.GetString(combined.ToArray());
        Assert.DoesNotContain("\r\n\r\n", text); // 绝无双倍空行
        Assert.EndsWith("\r\n", text);

        // 还原所有 F0000..F0299 顺序且换行只出现在帧边界（绝无 F0001\r\n 插错到 F0002 中间或颠倒顺序）
        var stripped = text.Replace("\r\n", string.Empty);
        var expectedConcat = string.Concat(Enumerable.Range(0, frameCount).Select(i => $"F{i:D4}"));
        Assert.Equal(expectedConcat, stripped);
        foreach (var line in text.Split("\r\n", StringSplitOptions.RemoveEmptyEntries))
        {
            Assert.Equal(0, line.Length % 5);
            Assert.StartsWith("F", line);
        }
    }
}
