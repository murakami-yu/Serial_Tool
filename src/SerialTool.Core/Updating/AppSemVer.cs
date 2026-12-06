using System.Globalization;

namespace SerialTool.Core.Updating;

/// <summary>
/// 轻量零正则分配的 SemVer 2.0 版本号结构（兼容可选前导 'v'/'V'、可选第 4 段修订号及 '+build' 元数据）。
/// 严格遵循 SemVer 2.0 优先级规则：
///   1.6.0-preview &lt; 1.6.0-preview.2 &lt; 1.6.0-preview.4 &lt; 1.6.0-preview.10 &lt; 1.6.0
/// </summary>
public readonly struct AppSemVer : IComparable<AppSemVer>, IEquatable<AppSemVer>
{
    public int Major { get; }
    public int Minor { get; }
    public int Patch { get; }
    public int Revision { get; }
    public string Prerelease { get; }
    public string BuildMetadata { get; }

    public bool IsPrerelease => !string.IsNullOrEmpty(Prerelease);

    public AppSemVer(
        int major,
        int minor,
        int patch = 0,
        int revision = 0,
        string? prerelease = null,
        string? buildMetadata = null)
    {
        ArgumentOutOfRangeException.ThrowIfNegative(major);
        ArgumentOutOfRangeException.ThrowIfNegative(minor);
        ArgumentOutOfRangeException.ThrowIfNegative(patch);
        ArgumentOutOfRangeException.ThrowIfNegative(revision);

        Major = major;
        Minor = minor;
        Patch = patch;
        Revision = revision;
        Prerelease = prerelease?.Trim() ?? string.Empty;
        BuildMetadata = buildMetadata?.Trim() ?? string.Empty;
    }

    public static AppSemVer Parse(string input)
    {
        if (TryParse(input, out var version))
            return version;
        throw new FormatException($"无效的版本号格式: '{input}'");
    }

    public static bool TryParse(string? input, out AppSemVer version)
    {
        if (string.IsNullOrWhiteSpace(input))
        {
            version = default;
            return false;
        }
        return TryParse(input.AsSpan(), out version);
    }

    public static bool TryParse(ReadOnlySpan<char> input, out AppSemVer version)
    {
        version = default;
        var span = input.Trim();
        if (span.IsEmpty)
            return false;

        if (span[0] is 'v' or 'V')
        {
            span = span[1..].TrimStart();
            if (span.IsEmpty)
                return false;
        }

        // 1. 剥离 +build 元数据
        ReadOnlySpan<char> buildSpan = default;
        var plusIdx = span.IndexOf('+');
        if (plusIdx >= 0)
        {
            buildSpan = span[(plusIdx + 1)..];
            if (buildSpan.IsEmpty)
                return false;
            span = span[..plusIdx];
        }

        // 2. 剥离 -prerelease 预发布标识
        ReadOnlySpan<char> preSpan = default;
        var dashIdx = span.IndexOf('-');
        if (dashIdx >= 0)
        {
            preSpan = span[(dashIdx + 1)..];
            if (!IsValidPrerelease(preSpan))
                return false;
            span = span[..dashIdx];
        }

        if (span.IsEmpty)
            return false;

        // 3. 解析 Major.Minor[.Patch[.Revision]]（至少两段，至多四段）
        Span<int> nums = stackalloc int[4];
        var segCount = 0;
        var remaining = span;
        while (true)
        {
            if (segCount >= 4)
                return false;

            var dotIdx = remaining.IndexOf('.');
            var token = dotIdx >= 0 ? remaining[..dotIdx] : remaining;
            if (token.IsEmpty || !TryParseNonNegativeInt(token, out var val))
                return false;

            nums[segCount++] = val;
            if (dotIdx < 0)
                break;
            remaining = remaining[(dotIdx + 1)..];
        }

        if (segCount < 2)
            return false;

        version = new AppSemVer(
            nums[0],
            nums[1],
            segCount >= 3 ? nums[2] : 0,
            segCount >= 4 ? nums[3] : 0,
            preSpan.IsEmpty ? string.Empty : preSpan.ToString(),
            buildSpan.IsEmpty ? string.Empty : buildSpan.ToString());
        return true;
    }

    private static bool TryParseNonNegativeInt(ReadOnlySpan<char> token, out int value)
    {
        for (var i = 0; i < token.Length; i++)
        {
            if (!char.IsAsciiDigit(token[i]))
            {
                value = 0;
                return false;
            }
        }
        return int.TryParse(token, NumberStyles.None, CultureInfo.InvariantCulture, out value);
    }

    private static bool IsValidPrerelease(ReadOnlySpan<char> pre)
    {
        if (pre.IsEmpty)
            return false;

        var rem = pre;
        while (true)
        {
            var dot = rem.IndexOf('.');
            var part = dot >= 0 ? rem[..dot] : rem;
            if (part.IsEmpty)
                return false;

            for (var i = 0; i < part.Length; i++)
            {
                var c = part[i];
                var ok = char.IsAsciiLetterOrDigit(c) || c == '-';
                if (!ok)
                    return false;
            }

            if (dot < 0)
                return true;
            rem = rem[(dot + 1)..];
        }
    }

    public int CompareTo(AppSemVer other)
    {
        var cmp = Major.CompareTo(other.Major);
        if (cmp != 0) return cmp;

        cmp = Minor.CompareTo(other.Minor);
        if (cmp != 0) return cmp;

        cmp = Patch.CompareTo(other.Patch);
        if (cmp != 0) return cmp;

        cmp = Revision.CompareTo(other.Revision);
        if (cmp != 0) return cmp;

        var aPre = Prerelease.AsSpan();
        var bPre = other.Prerelease.AsSpan();

        if (aPre.IsEmpty && bPre.IsEmpty)
            return 0;
        // 正式版优先级高于同主版本号的预发布版（如 1.6.0 > 1.6.0-preview.4）
        if (aPre.IsEmpty)
            return 1;
        if (bPre.IsEmpty)
            return -1;

        while (true)
        {
            var aDot = aPre.IndexOf('.');
            var bDot = bPre.IndexOf('.');
            var aSeg = aDot >= 0 ? aPre[..aDot] : aPre;
            var bSeg = bDot >= 0 ? bPre[..bDot] : bPre;

            var segCmp = ComparePrereleaseIdentifier(aSeg, bSeg);
            if (segCmp != 0)
                return segCmp;

            if (aDot < 0 && bDot < 0)
                return 0;
            // 前缀完全相同时，字段更多者版本更高（如 1.6.0-preview.2 > 1.6.0-preview）
            if (aDot < 0)
                return -1;
            if (bDot < 0)
                return 1;

            aPre = aPre[(aDot + 1)..];
            bPre = bPre[(bDot + 1)..];
        }
    }

    private static int ComparePrereleaseIdentifier(ReadOnlySpan<char> a, ReadOnlySpan<char> b)
    {
        var aNum = IsAllDigits(a);
        var bNum = IsAllDigits(b);

        if (aNum && bNum)
        {
            var aTrim = TrimLeadingZeros(a);
            var bTrim = TrimLeadingZeros(b);
            var lenCmp = aTrim.Length.CompareTo(bTrim.Length);
            return lenCmp != 0 ? lenCmp : aTrim.SequenceCompareTo(bTrim);
        }

        // SemVer 2.0 §11.4.1：纯数字标识符优先级低于含字母标识符
        if (aNum != bNum)
            return aNum ? -1 : 1;

        return a.SequenceCompareTo(b);
    }

    private static bool IsAllDigits(ReadOnlySpan<char> s)
    {
        if (s.IsEmpty) return false;
        for (var i = 0; i < s.Length; i++)
        {
            if (!char.IsAsciiDigit(s[i]))
                return false;
        }
        return true;
    }

    private static ReadOnlySpan<char> TrimLeadingZeros(ReadOnlySpan<char> s)
    {
        var idx = 0;
        while (idx < s.Length - 1 && s[idx] == '0')
            idx++;
        return s[idx..];
    }

    public bool Equals(AppSemVer other) => CompareTo(other) == 0;

    public override bool Equals(object? obj) => obj is AppSemVer other && Equals(other);

    public override int GetHashCode()
        => HashCode.Combine(Major, Minor, Patch, Revision, Prerelease ?? string.Empty);

    /// <summary>返回不含前导 'v' 与不含 '+build' 的规范化版本号字符串（如 "1.6.0" 或 "1.6.0-preview.4"）。</summary>
    public string ToNormalizedString()
    {
        var core = Revision > 0
            ? string.Create(CultureInfo.InvariantCulture, $"{Major}.{Minor}.{Patch}.{Revision}")
            : string.Create(CultureInfo.InvariantCulture, $"{Major}.{Minor}.{Patch}");
        return string.IsNullOrEmpty(Prerelease) ? core : $"{core}-{Prerelease}";
    }

    /// <summary>返回带 'v' 前缀的标准标签名（如 "v1.6.0"）。</summary>
    public string ToTagString() => $"v{ToNormalizedString()}";

    public override string ToString() => ToNormalizedString();

    public static bool operator ==(AppSemVer left, AppSemVer right) => left.Equals(right);
    public static bool operator !=(AppSemVer left, AppSemVer right) => !left.Equals(right);
    public static bool operator <(AppSemVer left, AppSemVer right) => left.CompareTo(right) < 0;
    public static bool operator <=(AppSemVer left, AppSemVer right) => left.CompareTo(right) <= 0;
    public static bool operator >(AppSemVer left, AppSemVer right) => left.CompareTo(right) > 0;
    public static bool operator >=(AppSemVer left, AppSemVer right) => left.CompareTo(right) >= 0;
}
