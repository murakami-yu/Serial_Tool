using SerialTool.Backends.Serial;

namespace SerialTool.Core.Tests;

public class SerialBackendTests
{
    [Fact]
    public void SerialParity_EnumValues_AreBackwardCompatibleWithMarkAndSpaceAdded()
    {
        Assert.Equal(0, (int)SerialParity.None);
        Assert.Equal(1, (int)SerialParity.Even);
        Assert.Equal(2, (int)SerialParity.Odd);
        Assert.Equal(3, (int)SerialParity.Mark);
        Assert.Equal(4, (int)SerialParity.Space);
    }

    [Fact]
    public void ClosedBackend_SafeDefaultsAndIdempotentOperations()
    {
        using var backend = new SerialBackend();

        Assert.False(backend.IsOpen);
        Assert.Null(backend.CurrentConfig);
        Assert.False(backend.RtsEnabled);
        Assert.False(backend.DtrEnabled);
        Assert.Equal((false, false), backend.Signals);

        // 未打开时 UpdateParameters 与 Close 静默安全
        backend.UpdateParameters(115200, 8, SerialParity.Mark, SerialStopBits.One);
        Assert.Null(backend.CurrentConfig);
        backend.Close();

        // 未打开时 Write 抛 InvalidOperationException
        Assert.Throws<InvalidOperationException>(() => backend.Write(new byte[] { 0x01 }));

        // 未打开时重复写控制引脚与多次 Close/Dispose 均幂等安全
        backend.RtsEnabled = true;
        backend.DtrEnabled = true;
        Assert.False(backend.RtsEnabled);
        Assert.False(backend.DtrEnabled);
        backend.Close();
        backend.Dispose();
        backend.Close();
    }

    [Fact]
    public void SwitchPort_InvalidPort_ThrowsWithoutRaisingErrorOccurredOrCorruptingState()
    {
        using var backend = new SerialBackend();
        var errors = new List<string>();
        backend.ErrorOccurred += (_, msg) => errors.Add(msg);

        var badCfg = new SerialPortConfig("COM_NONEXISTENT_999", 115200, 8, SerialParity.Space, SerialStopBits.One);
        Assert.ThrowsAny<Exception>(() => backend.SwitchPort(badCfg));

        Assert.False(backend.IsOpen);
        Assert.Null(backend.CurrentConfig);
        Assert.Empty(errors);
    }

    [Fact]
    public void Open_InvalidPort_ThrowsWithoutMutatingCurrentConfig()
    {
        using var backend = new SerialBackend();
        var errors = new List<string>();
        backend.ErrorOccurred += (_, msg) => errors.Add(msg);

        var badCfg = new SerialPortConfig("COM_NONEXISTENT_998", 9600, 8, SerialParity.Mark, SerialStopBits.Two);
        Assert.ThrowsAny<Exception>(() => backend.Open(badCfg));

        Assert.False(backend.IsOpen);
        Assert.Null(backend.CurrentConfig);
        Assert.Empty(errors);
    }
}
