using System.IO;
using System.Text.Json;
using System.Text.Json.Serialization;
using SerialTool.Core.Updating;

namespace SerialTool.App.Services;

/// <summary>
/// 在线自更新偏好设置（含下载源选择）与 HTTP 条件请求（ETag / 304）本地元数据缓存。
/// 经 <see cref="ConfigStorage"/> 原子持久化至 <c>Config/update_settings.json</c>。
/// </summary>
public sealed class UpdateSettingsData
{
    public bool AutoCheckOnStartup { get; set; } = true;
    public bool AutoDownloadInBackground { get; set; } = false;
    public bool IncludePrerelease { get; set; } = false;
    [JsonConverter(typeof(JsonStringEnumConverter))]
    public UpdateSourceMode SourceMode { get; set; } = UpdateSourceMode.Auto;
    public string SkippedVersion { get; set; } = string.Empty;
    public DateTimeOffset? LastCheckedUtc { get; set; }
    public string StableETag { get; set; } = string.Empty;
    public string PreviewETag { get; set; } = string.Empty;
    public string CachedStableJson { get; set; } = string.Empty;
    public string CachedPreviewJson { get; set; } = string.Empty;
    public string MirrorETag { get; set; } = string.Empty;
    public string CachedMirrorJson { get; set; } = string.Empty;
}

public sealed class UpdateSettingsStore
{
    private const string FileName = "update_settings.json";
    private readonly object _gate = new();
    private UpdateSettingsData _data;

    public UpdateSettingsStore()
    {
        _data = Load();
    }

    public bool AutoCheckOnStartup
    {
        get { lock (_gate) return _data.AutoCheckOnStartup; }
        set
        {
            lock (_gate)
            {
                if (_data.AutoCheckOnStartup == value) return;
                _data.AutoCheckOnStartup = value;
            }
            AppLog.Info($"[更新设置] 启动自动检查 = {value}");
            ScheduleSave();
        }
    }

    public bool AutoDownloadInBackground
    {
        get { lock (_gate) return _data.AutoDownloadInBackground; }
        set
        {
            lock (_gate)
            {
                if (_data.AutoDownloadInBackground == value) return;
                _data.AutoDownloadInBackground = value;
            }
            AppLog.Info($"[更新设置] 后台自动下载 = {value}");
            ScheduleSave();
        }
    }

    public bool IncludePrerelease
    {
        get { lock (_gate) return _data.IncludePrerelease; }
        set
        {
            lock (_gate)
            {
                if (_data.IncludePrerelease == value) return;
                _data.IncludePrerelease = value;
            }
            AppLog.Info($"[更新设置] 包含预览版通道 = {value}");
            ScheduleSave();
        }
    }

    public UpdateSourceMode SourceMode
    {
        get { lock (_gate) return _data.SourceMode; }
        set
        {
            var normalized = Enum.IsDefined(value) ? value : UpdateSourceMode.Auto;
            lock (_gate)
            {
                if (_data.SourceMode == normalized) return;
                _data.SourceMode = normalized;
            }
            AppLog.Info($"[更新设置] 更新下载源 = {UpdateSourceEndpoints.GetDisplayName(normalized)} ({normalized})");
            ScheduleSave();
        }
    }

    public string SkippedVersion
    {
        get { lock (_gate) return _data.SkippedVersion; }
        set
        {
            var clean = value?.Trim() ?? string.Empty;
            lock (_gate)
            {
                if (string.Equals(_data.SkippedVersion, clean, StringComparison.OrdinalIgnoreCase)) return;
                _data.SkippedVersion = clean;
            }
            AppLog.Info(string.IsNullOrEmpty(clean) ? "[更新设置] 清除跳过版本标记" : $"[更新设置] 跳过版本 = {clean}");
            ScheduleSave();
        }
    }

    public DateTimeOffset? LastCheckedUtc
    {
        get { lock (_gate) return _data.LastCheckedUtc; }
    }

    public (string ETag, string CachedJson) GetHttpCache(bool isPreviewChannel)
    {
        lock (_gate)
        {
            return isPreviewChannel
                ? (_data.PreviewETag, _data.CachedPreviewJson)
                : (_data.StableETag, _data.CachedStableJson);
        }
    }

    public void UpdateCheckResult(bool isPreviewChannel, DateTimeOffset checkedUtc, string? newETag = null, string? newRawJson = null)
    {
        lock (_gate)
        {
            _data.LastCheckedUtc = checkedUtc;
            if (newETag is not null)
            {
                if (isPreviewChannel) _data.PreviewETag = newETag;
                else _data.StableETag = newETag;
            }
            if (newRawJson is not null)
            {
                // 限制缓存 JSON 体积上限（256 KB）以防异常超大响应膨胀配置文件
                var safeJson = newRawJson.Length <= 262_144 ? newRawJson : string.Empty;
                if (isPreviewChannel) _data.CachedPreviewJson = safeJson;
                else _data.CachedStableJson = safeJson;
            }
        }
        ScheduleSave();
    }

    public (string ETag, string CachedJson) GetMirrorHttpCache()
    {
        lock (_gate)
        {
            return (_data.MirrorETag, _data.CachedMirrorJson);
        }
    }

    public void UpdateMirrorCheckResult(DateTimeOffset checkedUtc, string? newETag = null, string? newRawJson = null)
    {
        lock (_gate)
        {
            _data.LastCheckedUtc = checkedUtc;
            if (newETag is not null)
                _data.MirrorETag = newETag;
            if (newRawJson is not null)
                _data.CachedMirrorJson = newRawJson.Length <= 262_144 ? newRawJson : string.Empty;
        }
        ScheduleSave();
    }

    private void ScheduleSave()
    {
        var path = ConfigStorage.GetPath(FileName);
        ConfigStorage.ScheduleWriteJson(path, Snapshot);
    }

    private UpdateSettingsData Snapshot()
    {
        lock (_gate)
        {
            return new UpdateSettingsData
            {
                AutoCheckOnStartup = _data.AutoCheckOnStartup,
                AutoDownloadInBackground = _data.AutoDownloadInBackground,
                IncludePrerelease = _data.IncludePrerelease,
                SourceMode = _data.SourceMode,
                SkippedVersion = _data.SkippedVersion,
                LastCheckedUtc = _data.LastCheckedUtc,
                StableETag = _data.StableETag,
                PreviewETag = _data.PreviewETag,
                CachedStableJson = _data.CachedStableJson,
                CachedPreviewJson = _data.CachedPreviewJson,
                MirrorETag = _data.MirrorETag,
                CachedMirrorJson = _data.CachedMirrorJson,
            };
        }
    }

    private static UpdateSettingsData Load()
    {
        var path = ConfigStorage.ResolveReadPath(FileName);
        if (!File.Exists(path))
            return new UpdateSettingsData();

        try
        {
            var json = File.ReadAllText(path);
            var loaded = JsonSerializer.Deserialize<UpdateSettingsData>(json);
            if (loaded is null)
                return new UpdateSettingsData();

            if (!Enum.IsDefined(loaded.SourceMode))
                loaded.SourceMode = UpdateSourceMode.Auto;
            loaded.SkippedVersion ??= string.Empty;
            loaded.StableETag ??= string.Empty;
            loaded.PreviewETag ??= string.Empty;
            loaded.CachedStableJson ??= string.Empty;
            loaded.CachedPreviewJson ??= string.Empty;
            loaded.MirrorETag ??= string.Empty;
            loaded.CachedMirrorJson ??= string.Empty;
            return loaded;
        }
        catch (Exception ex)
        {
            var bak = ConfigStorage.BackupCorrupt(path);
            AppLog.Warn($"读取 {FileName} 失败，已备份至 {bak ?? "(无)"} 并回退默认配置", ex);
            return new UpdateSettingsData();
        }
    }
}
