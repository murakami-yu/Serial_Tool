using System.Runtime.InteropServices;
using System.Text.Json;
using System.Text.Json.Serialization;

namespace SerialTool.Core.Updating;

/// <summary>
/// 在线更新下载源策略：允许用户按网络环境自由选择官方镜像源、GitHub Releases 或自动优选回退。
/// </summary>
[JsonConverter(typeof(JsonStringEnumConverter))]
public enum UpdateSourceMode
{
    /// <summary>自动模式：优先官方镜像源 (app.cor2m4tes.com)，不可用时自动回退 GitHub Releases。</summary>
    Auto = 0,

    /// <summary>仅使用官方镜像源 (https://app.cor2m4tes.com/serial-tool/manifest.json)。</summary>
    OfficialMirror = 1,

    /// <summary>仅使用 GitHub Releases (murakami-yu/Serial_Tool)。</summary>
    GitHub = 2,
}

public static class UpdateSourceEndpoints
{
    public const string DefaultMirrorManifestUrl = "https://app.cor2m4tes.com/serial-tool/manifest.json";
    public const string DefaultMirrorHost = "app.cor2m4tes.com";
    public const string MirrorSourceName = "官方镜像";
    public const string GitHubSourceName = "GitHub Releases";

    public static string GetDisplayName(UpdateSourceMode mode) => mode switch
    {
        UpdateSourceMode.OfficialMirror => "官方镜像 (app.cor2m4tes.com)",
        UpdateSourceMode.GitHub => "GitHub Releases",
        _ => "自动（优先官方镜像）",
    };

    public static string GetShortDisplayName(UpdateSourceMode mode) => mode switch
    {
        UpdateSourceMode.OfficialMirror => "官方镜像",
        UpdateSourceMode.GitHub => "GitHub",
        _ => "自动（优先镜像）",
    };
}

public sealed class MirrorManifestDto
{
    [JsonPropertyName("schemaVersion")]
    public int SchemaVersion { get; set; }

    [JsonPropertyName("appName")]
    public string? AppName { get; set; }

    [JsonPropertyName("version")]
    public string? Version { get; set; }

    [JsonPropertyName("tagName")]
    public string? TagName { get; set; }

    [JsonPropertyName("title")]
    public string? Title { get; set; }

    [JsonPropertyName("channel")]
    public string? Channel { get; set; }

    [JsonPropertyName("prerelease")]
    public bool Prerelease { get; set; }

    [JsonPropertyName("publishedAt")]
    public DateTimeOffset? PublishedAt { get; set; }

    [JsonPropertyName("releaseNotes")]
    public string? ReleaseNotes { get; set; }

    [JsonPropertyName("htmlUrl")]
    public string? HtmlUrl { get; set; }

    [JsonPropertyName("packages")]
    public List<MirrorPackageDto>? Packages { get; set; }
}

public sealed class MirrorPackageDto
{
    [JsonPropertyName("rid")]
    public string? Rid { get; set; }

    [JsonPropertyName("assetName")]
    public string? AssetName { get; set; }

    [JsonPropertyName("url")]
    public string? Url { get; set; }

    [JsonPropertyName("sha256")]
    public string? Sha256 { get; set; }

    [JsonPropertyName("sizeBytes")]
    public long SizeBytes { get; set; }

    [JsonPropertyName("selfContained")]
    public bool SelfContained { get; set; }
}

/// <summary>
/// 解析官方镜像站（app.cor2m4tes.com）发布的 <c>manifest.json</c>，生成与 GitHub Releases 完全一致的
/// <see cref="ReleaseCandidate"/> 供更新状态机复用 SHA-256 + PE64 三重校验与原位替换逻辑。
/// </summary>
public static class MirrorManifestParser
{
    private static readonly JsonSerializerOptions JsonOpts = new()
    {
        PropertyNameCaseInsensitive = true,
    };

    public static bool TryParseManifestJson(
        string json,
        Uri manifestUri,
        Architecture osArch,
        out ReleaseCandidate? candidate,
        bool allowLoopback = false)
    {
        candidate = null;
        if (string.IsNullOrWhiteSpace(json) || manifestUri is null || !manifestUri.IsAbsoluteUri)
            return false;

        MirrorManifestDto? dto;
        try
        {
            dto = JsonSerializer.Deserialize<MirrorManifestDto>(json, JsonOpts);
        }
        catch
        {
            return false;
        }

        if (dto is null || dto.SchemaVersion != 1)
            return false;

        var rawVersion = !string.IsNullOrWhiteSpace(dto.Version) ? dto.Version.Trim() : dto.TagName?.Trim();
        if (string.IsNullOrWhiteSpace(rawVersion) || !AppSemVer.TryParse(rawVersion, out var ver))
            return false;

        var pkg = SelectBestPackage(dto.Packages, osArch);
        if (pkg is null || string.IsNullOrWhiteSpace(pkg.Url))
            return false;

        if (!TryResolveDownloadUri(pkg.Url.Trim(), manifestUri, allowLoopback, out var downloadUri) || downloadUri is null)
            return false;

        string? sha256 = null;
        if (!string.IsNullOrWhiteSpace(pkg.Sha256))
        {
            if (!GitHubReleaseParser.TryExtractSha256Hex(pkg.Sha256, out var hex))
                return false;
            sha256 = hex;
        }

        var assetName = !string.IsNullOrWhiteSpace(pkg.AssetName)
            ? pkg.AssetName.Trim()
            : ExtractFileName(downloadUri);
        if (string.IsNullOrWhiteSpace(assetName) || !assetName.EndsWith(".exe", StringComparison.OrdinalIgnoreCase))
            return false;

        var tagName = !string.IsNullOrWhiteSpace(dto.TagName)
            ? dto.TagName.Trim()
            : ver.ToTagString();

        var isPrerelease = dto.Prerelease
            || ver.IsPrerelease
            || string.Equals(dto.Channel?.Trim(), "preview", StringComparison.OrdinalIgnoreCase);

        var htmlUrl = !string.IsNullOrWhiteSpace(dto.HtmlUrl) && IsSafeReleasePageUrl(dto.HtmlUrl)
            ? dto.HtmlUrl.Trim()
            : $"https://github.com/murakami-yu/Serial_Tool/releases/tag/{Uri.EscapeDataString(tagName)}";

        candidate = new ReleaseCandidate
        {
            Version = ver,
            TagName = tagName,
            Title = string.IsNullOrWhiteSpace(dto.Title) ? $"Serial Tool {ver.ToTagString()}" : dto.Title.Trim(),
            ReleaseNotes = dto.ReleaseNotes?.Trim() ?? string.Empty,
            IsPrerelease = isPrerelease,
            PublishedAt = dto.PublishedAt,
            HtmlUrl = htmlUrl,
            AssetName = assetName,
            AssetSize = Math.Max(0, pkg.SizeBytes),
            DownloadUrl = downloadUri.AbsoluteUri,
            Sha256Hex = sha256,
            IsFallbackRedirect = false,
            SourceName = UpdateSourceEndpoints.MirrorSourceName,
        };
        return true;
    }

    public static MirrorPackageDto? SelectBestPackage(
        IReadOnlyList<MirrorPackageDto>? packages,
        Architecture osArch)
    {
        if (packages is null || packages.Count == 0)
            return null;

        MirrorPackageDto? exact = null;
        MirrorPackageDto? x64FallbackForArm = null;
        MirrorPackageDto? generic = null;

        foreach (var pkg in packages)
        {
            if (string.IsNullOrWhiteSpace(pkg.Url))
                continue;

            var rid = pkg.Rid?.Trim() ?? string.Empty;
            var name = pkg.AssetName?.Trim() ?? pkg.Url.Trim();
            if (!name.EndsWith(".exe", StringComparison.OrdinalIgnoreCase))
                continue;

            var isArm64 = rid.Equals("win-arm64", StringComparison.OrdinalIgnoreCase)
                || name.Contains("arm64", StringComparison.OrdinalIgnoreCase);
            var isX64 = rid.Equals("win-x64", StringComparison.OrdinalIgnoreCase)
                || name.Contains("x64", StringComparison.OrdinalIgnoreCase);
            var isX86 = rid.Equals("win-x86", StringComparison.OrdinalIgnoreCase)
                || name.Contains("x86", StringComparison.OrdinalIgnoreCase)
                || name.Contains("win32", StringComparison.OrdinalIgnoreCase);

            switch (osArch)
            {
                case Architecture.Arm64:
                    if (isArm64) exact ??= pkg;
                    else if (isX64) x64FallbackForArm ??= pkg;
                    else if (!isX86) generic ??= pkg;
                    break;

                case Architecture.X86:
                    if (isX86) exact ??= pkg;
                    else if (!isX64 && !isArm64) generic ??= pkg;
                    break;

                default:
                    if (isX64 && !isArm64) exact ??= pkg;
                    else if (!isArm64 && !isX86) generic ??= pkg;
                    break;
            }
        }

        return exact ?? x64FallbackForArm ?? generic;
    }

    public static bool TryResolveDownloadUri(
        string rawUrl,
        Uri manifestUri,
        bool allowLoopback,
        out Uri? resolved)
    {
        resolved = null;
        if (string.IsNullOrWhiteSpace(rawUrl))
            return false;

        Uri candidate;
        if (Uri.TryCreate(rawUrl, UriKind.Absolute, out var abs))
        {
            candidate = abs;
        }
        else if (!Uri.TryCreate(manifestUri, rawUrl, out candidate!))
        {
            return false;
        }

        if (!IsSafeMirrorDownloadUri(candidate, manifestUri, allowLoopback))
            return false;

        resolved = candidate;
        return true;
    }

    public static bool IsSafeMirrorDownloadUri(Uri? uri, Uri? manifestUri, bool allowLoopback = false)
    {
        if (uri is null || !uri.IsAbsoluteUri)
            return false;

        if (allowLoopback && uri.IsLoopback && manifestUri is not null && manifestUri.IsLoopback)
        {
            return string.Equals(uri.Scheme, Uri.UriSchemeHttp, StringComparison.OrdinalIgnoreCase)
                || string.Equals(uri.Scheme, Uri.UriSchemeHttps, StringComparison.OrdinalIgnoreCase);
        }

        if (!string.Equals(uri.Scheme, Uri.UriSchemeHttps, StringComparison.OrdinalIgnoreCase))
            return false;

        var host = uri.Host;
        return host.Equals(UpdateSourceEndpoints.DefaultMirrorHost, StringComparison.OrdinalIgnoreCase)
            || host.EndsWith(".cor2m4tes.com", StringComparison.OrdinalIgnoreCase);
    }

    public static bool IsSafeReleasePageUrl(string? url)
    {
        if (GitHubReleaseParser.IsSafeHttpsGitHubUrl(url))
            return true;

        if (!Uri.TryCreate(url, UriKind.Absolute, out var uri))
            return false;

        if (!string.Equals(uri.Scheme, Uri.UriSchemeHttps, StringComparison.OrdinalIgnoreCase))
            return false;

        return uri.Host.Equals(UpdateSourceEndpoints.DefaultMirrorHost, StringComparison.OrdinalIgnoreCase)
            || uri.Host.EndsWith(".cor2m4tes.com", StringComparison.OrdinalIgnoreCase);
    }

    private static string ExtractFileName(Uri uri)
    {
        var path = uri.AbsolutePath;
        var idx = path.LastIndexOf('/');
        return idx >= 0 ? Uri.UnescapeDataString(path[(idx + 1)..]) : path;
    }
}
