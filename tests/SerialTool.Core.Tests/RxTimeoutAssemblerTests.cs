using SerialTool.Core.Framing;

namespace SerialTool.Core.Tests;

public class RxTimeoutAssemblerTests
{
    private static readonly DateTime T0 = new(2026, 12, 5, 12, 0, 0, DateTimeKind.Utc);

    [Fact]
    public void ZeroTimeout_PassesThroughImmediately()
    {
        var asm = new RxTimeoutAssembler();
        var p1 = asm.Feed(T0, new byte[] { 0x01, 0x02 }, timeoutMs: 0);
        var p2 = asm.Feed(T0.AddMilliseconds(5), new byte[] { 0x03 }, timeoutMs: -1);

        Assert.NotNull(p1);
        Assert.Equal(T0, p1!.Timestamp);
        Assert.Equal(new byte[] { 0x01, 0x02 }, p1.Bytes);

        Assert.NotNull(p2);
        Assert.Equal(T0.AddMilliseconds(5), p2!.Timestamp);
        Assert.Equal(new byte[] { 0x03 }, p2.Bytes);
        Assert.False(asm.HasPending);
    }

    [Fact]
    public void RapidChunks_MergeAndFlushAfterIdleTimeout_PreservingFirstTimestamp()
    {
        var asm = new RxTimeoutAssembler();

        // 连续 3 个分片在 20ms 内到达，均应缓冲合并
        Assert.Null(asm.Feed(T0, new byte[] { 0xAA, 0x55 }, timeoutMs: 20));
        Assert.Null(asm.Feed(T0.AddMilliseconds(8), new byte[] { 0x01, 0x02 }, timeoutMs: 20));
        Assert.Null(asm.Feed(T0.AddMilliseconds(18), new byte[] { 0x03 }, timeoutMs: 20));
        Assert.True(asm.HasPending);
        Assert.Equal(5, asm.PendingBytes);

        // 距末片仅 19ms → 尚未超时
        Assert.Null(asm.FlushIfDue(T0.AddMilliseconds(37), timeoutMs: 20));
        Assert.True(asm.HasPending);

        // 距末片满 20ms → 合并刷出，时间戳保持首片 T0
        var pkt = asm.FlushIfDue(T0.AddMilliseconds(38), timeoutMs: 20);
        Assert.NotNull(pkt);
        Assert.Equal(T0, pkt!.Timestamp);
        Assert.Equal(new byte[] { 0xAA, 0x55, 0x01, 0x02, 0x03 }, pkt.Bytes);
        Assert.False(asm.HasPending);
        Assert.Equal(0, asm.PendingBytes);
    }

    [Fact]
    public void Feed_AfterIdleGap_FlushesPreviousPacketAndBuffersNewOne()
    {
        var asm = new RxTimeoutAssembler();
        Assert.Null(asm.Feed(T0, new byte[] { 0x11, 0x22 }, timeoutMs: 20));

        // 50ms 后新分片到达（轮询尚未运行）→ 立即吐出前包，新包进入缓冲
        var emitted = asm.Feed(T0.AddMilliseconds(50), new byte[] { 0x33, 0x44 }, timeoutMs: 20);
        Assert.NotNull(emitted);
        Assert.Equal(T0, emitted!.Timestamp);
        Assert.Equal(new byte[] { 0x11, 0x22 }, emitted.Bytes);
        Assert.Equal(2, asm.PendingBytes);

        // FlushAll 刷出第二包（时间戳为第二包首片时间）
        var second = asm.FlushAll();
        Assert.NotNull(second);
        Assert.Equal(T0.AddMilliseconds(50), second!.Timestamp);
        Assert.Equal(new byte[] { 0x33, 0x44 }, second.Bytes);
        Assert.Null(asm.FlushAll());
    }

    [Fact]
    public void BufferExceedingSafetyLimit_FlushesImmediately()
    {
        var asm = new RxTimeoutAssembler(maxBufferBytes: 10);
        Assert.Null(asm.Feed(T0, new byte[6], timeoutMs: 100));
        var pkt = asm.Feed(T0.AddMilliseconds(2), new byte[5], timeoutMs: 100); // 累计 11 >= 10

        Assert.NotNull(pkt);
        Assert.Equal(T0, pkt!.Timestamp);
        Assert.Equal(11, pkt.Bytes.Length);
        Assert.False(asm.HasPending);
    }

    [Fact]
    public void SwitchingToZeroTimeout_FlushesPendingWithIncomingBytes()
    {
        var asm = new RxTimeoutAssembler();
        Assert.Null(asm.Feed(T0, new byte[] { 0x01, 0x02 }, timeoutMs: 20));

        // 用户切为 0ms 关闭分帧，下一包到达时不丢弃历史残片
        var pkt = asm.Feed(T0.AddMilliseconds(5), new byte[] { 0x03 }, timeoutMs: 0);
        Assert.NotNull(pkt);
        Assert.Equal(T0, pkt!.Timestamp);
        Assert.Equal(new byte[] { 0x01, 0x02, 0x03 }, pkt.Bytes);
        Assert.False(asm.HasPending);
    }

    [Fact]
    public void Clear_DiscardsPendingWithoutEmitting()
    {
        var asm = new RxTimeoutAssembler();
        Assert.Null(asm.Feed(T0, new byte[] { 0xAA }, timeoutMs: 20));
        asm.Clear();
        Assert.False(asm.HasPending);
        Assert.Null(asm.FlushAll());
    }
}
