using System.IO;
using System.Text.Json;

namespace SerialTool.App.Services;

/// <summary>
/// 日志提交与意见反馈偏好配置（已确认的崩溃日志时间戳、默认隐私脱敏开关、自定义直传服务器地址与可选密钥）。
/// 经 <see cref="ConfigStorage"/> 原子持久化至 <c>Config/feedback_settings.json</c>。
/// </summary>
public sealed class FeedbackSettingsData
{
    public DateTime? LastAcknowledgedCrashUtc { get; set; }
    public bool PreferRedactPrivacy { get; set; } = true;
    public string? SubmissionEndpointUrl { get; set; }
    public string? SubmissionAppKey { get; set; }
}

public sealed class FeedbackSettingsStore
{
    public const string FileName = "feedback_settings.json";

    private readonly object _gate = new();
    private FeedbackSettingsData? _cached;

    public FeedbackSettingsData Load()
    {
        lock (_gate)
        {
            if (_cached is not null)
                return Clone(_cached);

            var loaded = LoadFromDisk();
            _cached = loaded;
            return Clone(loaded);
        }
    }

    public void Save(FeedbackSettingsData data)
    {
        ArgumentNullException.ThrowIfNull(data);

        var normalized = Normalize(data);
        lock (_gate)
        {
            _cached = Clone(normalized);
            try
            {
                var path = ConfigStorage.GetPath(FileName);
                ConfigStorage.WriteJsonAtomic(path, normalized);
            }
            catch (Exception ex)
            {
                AppLog.Warn($"保存 {FileName} 失败", ex);
            }
        }
    }

    private static FeedbackSettingsData LoadFromDisk()
    {
        var path = ConfigStorage.ResolveReadPath(FileName);
        if (!File.Exists(path))
            return new FeedbackSettingsData();

        try
        {
            var json = File.ReadAllText(path);
            var loaded = JsonSerializer.Deserialize<FeedbackSettingsData>(json);
            return loaded is null ? new FeedbackSettingsData() : Normalize(loaded);
        }
        catch (Exception ex)
        {
            var bak = ConfigStorage.BackupCorrupt(path);
            AppLog.Warn($"读取 {FileName} 失败，已备份至 {bak ?? "(无)"} 并回退默认配置", ex);
            return new FeedbackSettingsData();
        }
    }

    private static FeedbackSettingsData Normalize(FeedbackSettingsData data)
    {
        DateTime? ackUtc = data.LastAcknowledgedCrashUtc is { } dt
            ? dt.Kind switch
            {
                DateTimeKind.Utc => dt,
                DateTimeKind.Local => dt.ToUniversalTime(),
                _ => DateTime.SpecifyKind(dt, DateTimeKind.Utc),
            }
            : null;

        return new FeedbackSettingsData
        {
            LastAcknowledgedCrashUtc = ackUtc,
            PreferRedactPrivacy = data.PreferRedactPrivacy,
            SubmissionEndpointUrl = string.IsNullOrWhiteSpace(data.SubmissionEndpointUrl)
                ? null
                : data.SubmissionEndpointUrl.Trim(),
            SubmissionAppKey = string.IsNullOrWhiteSpace(data.SubmissionAppKey)
                ? null
                : data.SubmissionAppKey.Trim(),
        };
    }

    private static FeedbackSettingsData Clone(FeedbackSettingsData data) => new()
    {
        LastAcknowledgedCrashUtc = data.LastAcknowledgedCrashUtc,
        PreferRedactPrivacy = data.PreferRedactPrivacy,
        SubmissionEndpointUrl = data.SubmissionEndpointUrl,
        SubmissionAppKey = data.SubmissionAppKey,
    };
}
