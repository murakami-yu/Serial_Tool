using System.Globalization;
using System.IO;
using System.Text;
using System.Text.Json;

namespace SerialTool.App.Services;

/// <summary>
/// 统一 JSON 配置持久化与抗损坏存储：
/// 1. 优先读写 exe 旁 <c>Config/</c>；目录只读时自动回落 <c>%LOCALAPPDATA%\SerialTool\Config</c>；
/// 2. 原子写盘（先写同目录临时文件再 <c>File.Move(..., overwrite: true)</c>），避免断电/崩溃截断配置；
/// 3. 加载遇损坏 JSON 时先备份为 <c>.corrupt.&lt;时间戳&gt;.bak</c> 再交由调用方回退默认值。
/// </summary>
public static class ConfigStorage
{
    private sealed class PendingWriteEntry
    {
        public readonly string FullPath;
        public readonly object WriteGate = new();
        public Action? WriteAction;
        public long ScheduledVersion;
        public long CompletedVersion;
        public Timer? Timer;

        public PendingWriteEntry(string fullPath) => FullPath = fullPath;
    }

    private static readonly object DirGate = new();
    private static readonly object ScheduleGate = new();
    private static readonly Dictionary<string, PendingWriteEntry> PendingWrites = new(StringComparer.OrdinalIgnoreCase);
    private static readonly UTF8Encoding Utf8NoBom = new(encoderShouldEmitUTF8Identifier: false);
    private static string? _configDir;
    private static string? _logsDir;

    public static readonly JsonSerializerOptions IndentedJsonOptions = new()
    {
        WriteIndented = true,
    };

    /// <summary>当前生效的配置目录（优先 exe 旁 Config，不可写时回落 %LOCALAPPDATA%\SerialTool\Config）。</summary>
    public static string ConfigDir => ResolveConfigDir();

    /// <summary>当前生效的会话日志默认目录（优先 exe 旁 Logs，不可写时回落 %LOCALAPPDATA%\SerialTool\Logs）。</summary>
    public static string DefaultLogsDir => ResolveLogsDir();

    /// <summary>返回指定配置文件的完整读写路径。</summary>
    public static string GetPath(string fileName) => Path.Combine(ResolveConfigDir(), fileName);

    /// <summary>返回读取路径：优先主配置目录；若已回落到 LocalAppData 且尚无副本，则尝试从 exe 旁只读目录读取初始配置。</summary>
    public static string ResolveReadPath(string fileName)
    {
        var primary = GetPath(fileName);
        if (File.Exists(primary))
            return primary;

        var baseCandidate = Path.Combine(AppContext.BaseDirectory, "Config", fileName);
        if (!string.Equals(primary, baseCandidate, StringComparison.OrdinalIgnoreCase) && File.Exists(baseCandidate))
            return baseCandidate;

        return primary;
    }

    /// <summary>原子写入 UTF-8（无 BOM）文本文件。</summary>
    public static void WriteAllTextAtomic(string path, string content)
    {
        var fullPath = Path.GetFullPath(path);
        var dir = Path.GetDirectoryName(fullPath);
        if (!string.IsNullOrEmpty(dir))
            Directory.CreateDirectory(dir);

        var tmpPath = $"{fullPath}.{Guid.NewGuid():N}.tmp";
        try
        {
            File.WriteAllText(tmpPath, content, Utf8NoBom);
            File.Move(tmpPath, fullPath, overwrite: true);
        }
        catch
        {
            try
            {
                if (File.Exists(tmpPath))
                    File.Delete(tmpPath);
            }
            catch
            {
                // 清理临时文件失败忽略
            }
            throw;
        }
    }

    /// <summary>原子序列化写入 JSON 配置文件。</summary>
    public static void WriteJsonAtomic<T>(string path, T value, JsonSerializerOptions? options = null)
    {
        var json = JsonSerializer.Serialize(value, options ?? IndentedJsonOptions);
        WriteAllTextAtomic(path, json);
    }

    /// <summary>
    /// 防抖异步写盘调度器：在调用线程立即调用 <paramref name="snapshotFactory"/> 轻量捕获不可变 DTO 快照，
    /// 合并 <paramref name="debounceMs"/> 窗口内的重复变更后，在后台线程执行 JSON 序列化与原子落盘。
    /// </summary>
    public static void ScheduleWriteJson<T>(string path, Func<T> snapshotFactory, int debounceMs = 300)
    {
        ArgumentNullException.ThrowIfNull(path);
        ArgumentNullException.ThrowIfNull(snapshotFactory);

        var snapshot = snapshotFactory();
        var fullPath = Path.GetFullPath(path);
        var delay = Math.Max(0, debounceMs);

        lock (ScheduleGate)
        {
            if (!PendingWrites.TryGetValue(fullPath, out var entry))
            {
                entry = new PendingWriteEntry(fullPath);
                PendingWrites[fullPath] = entry;
            }

            entry.ScheduledVersion++;
            entry.WriteAction = () => WriteJsonAtomic(fullPath, snapshot, IndentedJsonOptions);

            if (entry.Timer is null)
            {
                entry.Timer = new Timer(static state => ExecutePendingEntry((PendingWriteEntry)state!), entry, delay, Timeout.Infinite);
            }
            else
            {
                entry.Timer.Change(delay, Timeout.Infinite);
            }
        }
    }

    /// <summary>同步排空并落盘全部挂起的防抖配置写入（主窗关闭与进程退出时调用，确保配置零丢失）。</summary>
    public static void FlushAllPending()
    {
        PendingWriteEntry[] entries;
        lock (ScheduleGate)
        {
            if (PendingWrites.Count == 0)
                return;
            entries = new PendingWriteEntry[PendingWrites.Count];
            var idx = 0;
            foreach (var kv in PendingWrites)
            {
                kv.Value.Timer?.Change(Timeout.Infinite, Timeout.Infinite);
                entries[idx++] = kv.Value;
            }
        }

        foreach (var entry in entries)
            ExecutePendingEntry(entry);
    }

    private static void ExecutePendingEntry(PendingWriteEntry entry)
    {
        lock (entry.WriteGate)
        {
            Action? action;
            long ver;
            lock (ScheduleGate)
            {
                ver = entry.ScheduledVersion;
                if (ver <= entry.CompletedVersion || entry.WriteAction is null)
                    return;
                action = entry.WriteAction;
            }

            try
            {
                action();
            }
            catch (Exception ex)
            {
                AppLog.Warn($"配置异步保存失败：{entry.FullPath}", ex);
            }

            lock (ScheduleGate)
            {
                if (ver > entry.CompletedVersion)
                    entry.CompletedVersion = ver;
                if (entry.CompletedVersion >= entry.ScheduledVersion)
                    entry.WriteAction = null;
            }
        }
    }

    /// <summary>将损坏配置文件备份为 <c>&lt;原路径&gt;.corrupt.&lt;yyyyMMdd_HHmmss&gt;.bak</c> 并返回备份路径。</summary>
    public static string? BackupCorrupt(string path)
    {
        try
        {
            if (!File.Exists(path))
                return null;

            var fullPath = Path.GetFullPath(path);
            var stamp = DateTime.Now.ToString("yyyyMMdd_HHmmss", CultureInfo.InvariantCulture);
            var bakPath = $"{fullPath}.corrupt.{stamp}.bak";
            if (File.Exists(bakPath))
                bakPath = $"{fullPath}.corrupt.{stamp}_{DateTime.Now:fff}.bak";

            try
            {
                File.Move(fullPath, bakPath, overwrite: true);
            }
            catch
            {
                File.Copy(fullPath, bakPath, overwrite: true);
            }
            return bakPath;
        }
        catch
        {
            return null;
        }
    }

    private static string ResolveConfigDir()
    {
        lock (DirGate)
        {
            if (_configDir is not null)
                return _configDir;

            var primary = Path.Combine(AppContext.BaseDirectory, "Config");
            if (TryEnsureWritable(primary))
            {
                _configDir = primary;
                return _configDir;
            }

            var fallback = Path.Combine(
                Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
                "SerialTool", "Config");
            try { Directory.CreateDirectory(fallback); } catch { /* 写入时由上层处理 */ }
            _configDir = fallback;
            return _configDir;
        }
    }

    private static string ResolveLogsDir()
    {
        lock (DirGate)
        {
            if (_logsDir is not null)
                return _logsDir;

            var primary = Path.Combine(AppContext.BaseDirectory, "Logs");
            if (TryEnsureWritable(primary))
            {
                _logsDir = primary;
                return _logsDir;
            }

            var fallback = Path.Combine(
                Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
                "SerialTool", "Logs");
            try { Directory.CreateDirectory(fallback); } catch { /* 写入时由上层处理 */ }
            _logsDir = fallback;
            return _logsDir;
        }
    }

    private static bool TryEnsureWritable(string dir)
    {
        try
        {
            Directory.CreateDirectory(dir);
            var probe = Path.Combine(dir, $".probe_{Environment.ProcessId}_{Guid.NewGuid():N}");
            File.WriteAllText(probe, string.Empty, Utf8NoBom);
            File.Delete(probe);
            return true;
        }
        catch
        {
            return false;
        }
    }
}
