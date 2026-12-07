using System.Buffers.Binary;
using System.IO;

namespace SerialTool.Core.Updating;

/// <summary>
/// 在线更新核心纯函数决策器：
/// 1. 结合正式版/预览版通道与「跳过此版本」选出最高可用新版本；
/// 2. 智能文件名策略（固定名保留原名保住快捷方式；带旧版本号包名自动迁移为新版固定名 SerialTool.exe）；
/// 3. Windows PE64 可执行文件头部校验（防认证网关返回 HTML 页面损坏本地程序）。
/// </summary>
public static class UpdatePlanResolver
{
    /// <summary>从候选 Release 集合中选出严格高于当前版本的最佳升级目标。</summary>
    public static ReleaseCandidate? SelectAvailableUpdate(
        AppSemVer currentVersion,
        IEnumerable<ReleaseCandidate>? candidates,
        bool includePrerelease,
        string? skippedVersion = null,
        bool ignoreSkippedVersion = false)
    {
        if (candidates is null)
            return null;

        AppSemVer? skippedSemVer = null;
        if (!ignoreSkippedVersion
            && !string.IsNullOrWhiteSpace(skippedVersion)
            && AppSemVer.TryParse(skippedVersion, out var parsedSkip))
        {
            skippedSemVer = parsedSkip;
        }

        ReleaseCandidate? best = null;
        foreach (var c in candidates)
        {
            if (!includePrerelease && c.IsPrerelease)
                continue;
            if (c.Version <= currentVersion)
                continue;
            if (skippedSemVer.HasValue && c.Version == skippedSemVer.Value)
                continue;

            if (best is null || c.Version > best.Version)
                best = c;
        }

        return best;
    }

    /// <summary>
    /// 判断当前 exe 文件名是否属于带版本号的旧版官方发布包命名（如 "SerialTool_v1.7.0_win-x64.exe"）。
    /// </summary>
    public static bool IsVersionedPackageFileName(string? fileName)
    {
        if (string.IsNullOrWhiteSpace(fileName))
            return false;

        var name = Path.GetFileName(fileName.Trim());
        if (!name.EndsWith(".exe", StringComparison.OrdinalIgnoreCase))
            return false;

        var stem = name[..^4];
        const string prefix1 = "SerialTool_v";
        const string prefix2 = "SerialTool-v";

        ReadOnlySpan<char> rest;
        if (stem.StartsWith(prefix1, StringComparison.OrdinalIgnoreCase))
            rest = stem.AsSpan(prefix1.Length);
        else if (stem.StartsWith(prefix2, StringComparison.OrdinalIgnoreCase))
            rest = stem.AsSpan(prefix2.Length);
        else
            return false;

        return !rest.IsEmpty && char.IsAsciiDigit(rest[0]);
    }

    /// <summary>
    /// 根据当前 exe 文件名与远端资产名计算更新后的目标文件名：
    /// - 若当前已是固定名或用户自定义名（如 "SerialTool.exe" / "Serial Tool.exe" / "串口助手.exe"），保持原文件名不变以保护桌面快捷方式与任务栏固定；
    /// - 若当前仍是带旧版本号的发布包名（如 "SerialTool_v1.7.0_win-x64.exe"），则自动迁移为远端资产文件名（默认 "SerialTool.exe"）。
    /// </summary>
    public static string ResolveTargetExecutableFileName(
        string currentExePathOrName,
        string? remoteAssetFileName,
        AppSemVer newVersion)
    {
        _ = newVersion;
        const string defaultFixedName = GitHubReleaseParser.DefaultReleaseAssetName;
        var currentName = SanitizeExeFileName(currentExePathOrName, fallback: defaultFixedName);
        if (!IsVersionedPackageFileName(currentName))
            return currentName;

        if (string.IsNullOrWhiteSpace(remoteAssetFileName))
            return defaultFixedName;

        return SanitizeExeFileName(remoteAssetFileName, fallback: defaultFixedName);
    }

    private static string SanitizeExeFileName(string rawName, string fallback)
    {
        var fileName = Path.GetFileName(rawName.Trim());
        if (string.IsNullOrWhiteSpace(fileName))
            return fallback;

        var invalid = Path.GetInvalidFileNameChars();
        if (fileName.IndexOfAny(invalid) >= 0)
            return fallback;

        if (!fileName.EndsWith(".exe", StringComparison.OrdinalIgnoreCase))
            return fallback;

        if (fileName.Equals(".exe", StringComparison.OrdinalIgnoreCase))
            return fallback;

        return fileName;
    }

    /// <summary>
    /// 验证下载产物的前 512~4096 字节是否为合法的 Windows PE 可执行文件（x64 / ARM64 / x86）。
    /// 防止网络门户劫持把 HTML 登录页写入本地替换程序。
    /// </summary>
    public static bool IsValidWindowsExecutableHeader(ReadOnlySpan<byte> headerBytes)
    {
        // DOS Header 至少 64 字节，且以 'MZ' 开头
        if (headerBytes.Length < 128 || headerBytes[0] != (byte)'M' || headerBytes[1] != (byte)'Z')
            return false;

        var peOffset = BinaryPrimitives.ReadInt32LittleEndian(headerBytes.Slice(0x3C, 4));
        // PE Signature (4B) + COFF File Header (20B) 需要落在已读取的头部切片内
        if (peOffset < 0x40 || peOffset > headerBytes.Length - 24)
            return false;

        if (headerBytes[peOffset] != (byte)'P'
            || headerBytes[peOffset + 1] != (byte)'E'
            || headerBytes[peOffset + 2] != 0
            || headerBytes[peOffset + 3] != 0)
        {
            return false;
        }

        var machine = BinaryPrimitives.ReadUInt16LittleEndian(headerBytes.Slice(peOffset + 4, 2));
        // 0x8664 = IMAGE_FILE_MACHINE_AMD64, 0xAA64 = IMAGE_FILE_MACHINE_ARM64, 0x014C = IMAGE_FILE_MACHINE_I386
        return machine is 0x8664 or 0xAA64 or 0x014C;
    }
}
