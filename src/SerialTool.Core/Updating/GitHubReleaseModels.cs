using System.Runtime.InteropServices;
using System.Text.Json;
using System.Text.Json.Serialization;

namespace SerialTool.Core.Updating;

public sealed class GitHubReleaseDto
{
    [JsonPropertyName("tag_name")]
    public string? TagName { get; set; }

    [JsonPropertyName("name")]
    public string? Name { get; set; }

    [JsonPropertyName("body")]
    public string? Body { get; set; }

    [JsonPropertyName("draft")]
    public bool Draft { get; set; }

    [JsonPropertyName("prerelease")]
    public bool Prerelease { get; set; }

    [JsonPropertyName("html_url")]
    public string? HtmlUrl { get; set; }

    [JsonPropertyName("published_at")]
    public DateTimeOffset? PublishedAt { get; set; }

    [JsonPropertyName("assets")]
    public List<GitHubReleaseAssetDto>? Assets { get; set; }
}

public sealed class GitHubReleaseAssetDto
{
    [JsonPropertyName("name")]
    public string? Name { get; set; }

    [JsonPropertyName("size")]
    public long Size { get; set; }

    [JsonPropertyName("browser_download_url")]
    public string? BrowserDownloadUrl { get; set; }

    [JsonPropertyName("content_type")]
    public string? ContentType { get; set; }

    [JsonPropertyName("digest")]
    public string? Digest { get; set; }
}

/// <summary>归一化后的可安装远端版本候选信息（支持序列化到本地缓存快照配合 ETag 304 复用）。</summary>
public sealed record ReleaseCandidate
{
    public required AppSemVer Version { get; init; }
    public required string TagName { get; init; }
    public required string Title { get; init; }
    public required string ReleaseNotes { get; init; }
    public required bool IsPrerelease { get; init; }
    public DateTimeOffset? PublishedAt { get; init; }
    public required string HtmlUrl { get; init; }
    public required string AssetName { get; init; }
    public long AssetSize { get; init; }
    public required string DownloadUrl { get; init; }
    public string? Sha256Hex { get; init; }
    public bool IsFallbackRedirect { get; init; }
    public string SourceName { get; init; } = string.Empty;
}

public static class GitHubReleaseParser
{
    /// <summary>官方单文件发布包固定资产名（v1.7.1 起统一为无版本号固定名，避免 GitHub Releases 空格转点并保住原位覆盖/快捷方式）。</summary>
    public const string DefaultReleaseAssetName = "SerialTool.exe";

    private static readonly JsonSerializerOptions JsonOpts = new()
    {
        PropertyNameCaseInsensitive = true,
    };

    /// <summary>从 GitHub Asset 的 digest 字段（格式 "sha256:64位十六进制"）提取小写 SHA-256 十六进制串。</summary>
    public static bool TryExtractSha256Hex(string? digest, out string sha256Hex)
    {
        sha256Hex = string.Empty;
        if (string.IsNullOrWhiteSpace(digest))
            return false;

        var span = digest.AsSpan().Trim();
        const string prefix = "sha256:";
        if (span.StartsWith(prefix, StringComparison.OrdinalIgnoreCase))
            span = span[prefix.Length..].Trim();

        if (span.Length != 64)
            return false;

        for (var i = 0; i < span.Length; i++)
        {
            if (!Uri.IsHexDigit(span[i]))
                return false;
        }

        sha256Hex = span.ToString().ToLowerInvariant();
        return true;
    }

    /// <summary>解析单条 GitHub Release JSON（对应 /releases/latest 返回体）。</summary>
    public static bool TryParseSingleReleaseJson(
        string json,
        Architecture osArch,
        out ReleaseCandidate? candidate)
    {
        candidate = null;
        if (string.IsNullOrWhiteSpace(json))
            return false;

        try
        {
            var dto = JsonSerializer.Deserialize<GitHubReleaseDto>(json, JsonOpts);
            return dto is not null && TryConvertRelease(dto, osArch, out candidate);
        }
        catch
        {
            return false;
        }
    }

    /// <summary>解析多条 GitHub Releases 列表 JSON（对应 /releases?per_page=N 返回体）。</summary>
    public static IReadOnlyList<ReleaseCandidate> ParseReleaseListJson(
        string json,
        Architecture osArch)
    {
        if (string.IsNullOrWhiteSpace(json))
            return Array.Empty<ReleaseCandidate>();

        try
        {
            var list = JsonSerializer.Deserialize<List<GitHubReleaseDto>>(json, JsonOpts);
            if (list is null || list.Count == 0)
                return Array.Empty<ReleaseCandidate>();

            var results = new List<ReleaseCandidate>(list.Count);
            foreach (var dto in list)
            {
                if (TryConvertRelease(dto, osArch, out var candidate) && candidate is not null)
                    results.Add(candidate);
            }
            return results;
        }
        catch
        {
            return Array.Empty<ReleaseCandidate>();
        }
    }

    public static bool TryConvertRelease(
        GitHubReleaseDto dto,
        Architecture osArch,
        out ReleaseCandidate? candidate)
    {
        candidate = null;
        if (dto.Draft || string.IsNullOrWhiteSpace(dto.TagName))
            return false;

        var tag = dto.TagName.Trim();
        if (!AppSemVer.TryParse(tag, out var ver))
            return false;

        var asset = SelectBestExeAsset(dto.Assets, osArch);
        if (asset is null || string.IsNullOrWhiteSpace(asset.Name) || string.IsNullOrWhiteSpace(asset.BrowserDownloadUrl))
            return false;

        if (!IsSafeHttpsGitHubUrl(asset.BrowserDownloadUrl))
            return false;

        var sha256 = TryExtractSha256Hex(asset.Digest, out var hex) ? hex : null;
        var htmlUrl = !string.IsNullOrWhiteSpace(dto.HtmlUrl) && IsSafeHttpsGitHubUrl(dto.HtmlUrl)
            ? dto.HtmlUrl.Trim()
            : $"https://github.com/murakami-yu/Serial_Tool/releases/tag/{Uri.EscapeDataString(tag)}";

        candidate = new ReleaseCandidate
        {
            Version = ver,
            TagName = tag,
            Title = string.IsNullOrWhiteSpace(dto.Name) ? $"Serial Tool {ver.ToTagString()}" : dto.Name.Trim(),
            ReleaseNotes = dto.Body?.Trim() ?? string.Empty,
            IsPrerelease = dto.Prerelease || ver.IsPrerelease,
            PublishedAt = dto.PublishedAt,
            HtmlUrl = htmlUrl,
            AssetName = asset.Name.Trim(),
            AssetSize = Math.Max(0, asset.Size),
            DownloadUrl = asset.BrowserDownloadUrl.Trim(),
            Sha256Hex = sha256,
            IsFallbackRedirect = false,
            SourceName = UpdateSourceEndpoints.GitHubSourceName,
        };
        return true;
    }

    /// <summary>按当前操作系统架构优选 Release 附件中的单文件 .exe。</summary>
    public static GitHubReleaseAssetDto? SelectBestExeAsset(
        IReadOnlyList<GitHubReleaseAssetDto>? assets,
        Architecture osArch)
    {
        if (assets is null || assets.Count == 0)
            return null;

        GitHubReleaseAssetDto? exactMatch = null;
        GitHubReleaseAssetDto? x64FallbackForArm = null;
        GitHubReleaseAssetDto? genericExe = null;

        foreach (var a in assets)
        {
            if (string.IsNullOrWhiteSpace(a.Name) || string.IsNullOrWhiteSpace(a.BrowserDownloadUrl))
                continue;

            var name = a.Name.Trim();
            if (!name.EndsWith(".exe", StringComparison.OrdinalIgnoreCase))
                continue;

            var hasArm64 = name.Contains("arm64", StringComparison.OrdinalIgnoreCase);
            var hasX64 = name.Contains("x64", StringComparison.OrdinalIgnoreCase);
            var hasX86 = name.Contains("x86", StringComparison.OrdinalIgnoreCase)
                      || name.Contains("win32", StringComparison.OrdinalIgnoreCase);

            switch (osArch)
            {
                case Architecture.Arm64:
                    if (hasArm64) exactMatch ??= a;
                    else if (hasX64) x64FallbackForArm ??= a;
                    else if (!hasX86) genericExe ??= a;
                    break;

                case Architecture.X86:
                    if (hasX86) exactMatch ??= a;
                    else if (!hasX64 && !hasArm64) genericExe ??= a;
                    break;

                default: // X64 为主目标平台
                    if (hasX64 && !hasArm64) exactMatch ??= a;
                    else if (!hasArm64 && !hasX86) genericExe ??= a;
                    break;
            }
        }

        return exactMatch ?? x64FallbackForArm ?? genericExe;
    }

    /// <summary>
    /// 当 api.github.com 返回 403/429 触发公网 IP 限流时，基于 https://github.com/{owner}/{repo}/releases/latest
    /// 的 302 Location 响应头（.../releases/tag/vX.Y.Z）无配额推导正式版下载候选。
    /// </summary>
    public static bool TryCreateFromLatestRedirectLocation(
        Uri? locationUri,
        string repoOwner,
        string repoName,
        Architecture osArch,
        out ReleaseCandidate? candidate)
    {
        candidate = null;
        if (locationUri is null || string.IsNullOrWhiteSpace(repoOwner) || string.IsNullOrWhiteSpace(repoName))
            return false;

        var path = locationUri.IsAbsoluteUri ? locationUri.AbsolutePath : locationUri.OriginalString;
        const string marker = "/releases/tag/";
        var idx = path.IndexOf(marker, StringComparison.OrdinalIgnoreCase);
        if (idx < 0)
            return false;

        var rawTag = path[(idx + marker.Length)..].Trim('/');
        var qIdx = rawTag.IndexOfAny(['?', '#']);
        if (qIdx >= 0)
            rawTag = rawTag[..qIdx];

        rawTag = Uri.UnescapeDataString(rawTag).Trim();
        if (string.IsNullOrEmpty(rawTag) || !AppSemVer.TryParse(rawTag, out var ver) || ver.IsPrerelease)
            return false;

        _ = osArch; // 本仓库当前标准产物统一为 win-x64 固定包名（ARM64 亦兼容运行）
        const string assetName = DefaultReleaseAssetName;
        var escapedTag = Uri.EscapeDataString(rawTag);

        candidate = new ReleaseCandidate
        {
            Version = ver,
            TagName = rawTag,
            Title = $"Serial Tool {ver.ToTagString()}",
            ReleaseNotes = "（当前网络出口触发 GitHub API 匿名限流，已通过官方版本重定向通道检测到新版；可点击右上角「GitHub 页面」查看详细更新说明。）",
            IsPrerelease = false,
            PublishedAt = null,
            HtmlUrl = $"https://github.com/{repoOwner}/{repoName}/releases/tag/{escapedTag}",
            AssetName = assetName,
            AssetSize = 0,
            DownloadUrl = $"https://github.com/{repoOwner}/{repoName}/releases/download/{escapedTag}/{Uri.EscapeDataString(assetName)}",
            Sha256Hex = null,
            IsFallbackRedirect = true,
            SourceName = UpdateSourceEndpoints.GitHubSourceName,
        };
        return true;
    }

    public static bool IsSafeHttpsGitHubUrl(string? url)
    {
        if (!Uri.TryCreate(url, UriKind.Absolute, out var uri))
            return false;
        if (!string.Equals(uri.Scheme, Uri.UriSchemeHttps, StringComparison.OrdinalIgnoreCase))
            return false;
        var host = uri.Host;
        return host.Equals("github.com", StringComparison.OrdinalIgnoreCase)
            || host.EndsWith(".github.com", StringComparison.OrdinalIgnoreCase)
            || host.EndsWith(".githubusercontent.com", StringComparison.OrdinalIgnoreCase);
    }
}
