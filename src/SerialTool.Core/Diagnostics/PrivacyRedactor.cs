using System.Collections.Concurrent;
using System.Net;
using System.Net.Sockets;
using System.Text.RegularExpressions;

namespace SerialTool.Core.Diagnostics;

/// <summary>
/// 确定性、幂等日志隐私脱敏器：
/// 隐藏用户目录路径、本机主机名、上下文中的用户名、SSH/URI 凭据、密钥键值、
/// 非回环 IPv4、IPv6、以及 USB 实例序列号（保留 VID/PID）与 J-Link S/N。
/// 全程保留原始换行符（CRLF/LF），安全处理 null/空输入。
/// </summary>
public static partial class PrivacyRedactor
{
    private static readonly TimeSpan RegexTimeout = TimeSpan.FromSeconds(1);
    private const int MaxDynamicRegexCacheEntries = 64;

    private static readonly ConcurrentDictionary<string, Regex> MachineRegexCache = new(StringComparer.OrdinalIgnoreCase);
    private static readonly ConcurrentDictionary<string, UserContextRegexSet> UserRegexCache = new(StringComparer.OrdinalIgnoreCase);

    private sealed record UserContextRegexSet(
        Regex AuthRegex,
        Regex DomainUserRegex,
        Regex HostKvRegex,
        Regex HostDomainRegex,
        Regex? PathSegRegex);

    private static readonly HashSet<string> BuiltInWindowsProfileFolders = new(StringComparer.OrdinalIgnoreCase)
    {
        "<user>",
        "Public",
        "Default",
        "Default User",
        "All Users",
    };

    private static readonly HashSet<string> StandardSystemOrProjectFolders = new(StringComparer.OrdinalIgnoreCase)
    {
        "app",
        "logs",
        "crash",
        "terminal",
        "config",
        "diagnostics",
        "bin",
        "obj",
        "debug",
        "release",
        "src",
        "tests",
        "windows",
        "system32",
        "appdata",
        "local",
        "roaming",
        "temp",
        "tmp",
        "programdata",
        "desktop",
        "documents",
        "downloads",
        "public",
        "default",
        "users",
        "home",
    };

    private static readonly HashSet<string> NonSecretLiteralValues = new(StringComparer.OrdinalIgnoreCase)
    {
        "<secret>",
        "null",
        "none",
        "(none)",
        "unknown",
    };

    private static readonly HashSet<string> NonSerialLiteralValues = new(StringComparer.OrdinalIgnoreCase)
    {
        "<serial>",
        "null",
        "none",
        "unknown",
        "empty",
        "true",
        "false",
        "default",
        "auto",
    };

    public static string Redact(string? input, PrivacyRedactionOptions? options = null)
        => RedactWithStats(input, options).Text;

    public static RedactionResult RedactWithStats(string? input, PrivacyRedactionOptions? options = null)
    {
        if (string.IsNullOrEmpty(input))
            return new RedactionResult(string.Empty, 0);

        var text = input;
        var count = 0;

        // 1. URI 凭据（ssh://user@host、https://user:pass@host 等）
        text = UriCredentialsRegex().Replace(text, m =>
        {
            var scheme = m.Groups["scheme"].Value;
            var creds = m.Groups["creds"].Value;
            var host = m.Groups["host"].Value;

            var hasPass = creds.Contains(':');
            var alreadyRedactedCreds = string.Equals(creds, "<user>", StringComparison.Ordinal)
                                       || string.Equals(creds, "<user>:<secret>", StringComparison.Ordinal);
            var alreadyRedactedHost = string.Equals(host, "<host>", StringComparison.Ordinal)
                                      || string.Equals(host, "<ip>", StringComparison.Ordinal)
                                      || string.Equals(host, "<ipv6>", StringComparison.Ordinal);

            if (alreadyRedactedCreds && alreadyRedactedHost)
                return m.Value;

            count++;
            var maskedCreds = hasPass ? "<user>:<secret>" : "<user>";
            return $"{scheme}{maskedCreds}@<host>";
        });

        // 2. 密码 / Token / Secret 键值对与 Authorization 头
        text = KeyValueSecretRegex().Replace(text, m =>
        {
            var prefix = m.Groups["prefix"].Value;
            var quote = m.Groups["quote"].Value;
            var val = quote.Length > 0 ? m.Groups["qval"].Value : m.Groups["uval"].Value;

            if (string.IsNullOrEmpty(val) || NonSecretLiteralValues.Contains(val))
                return m.Value;

            count++;
            return quote.Length > 0
                ? $"{prefix}{quote}<secret>{quote}"
                : $"{prefix}<secret>";
        });

        text = AuthHeaderSecretRegex().Replace(text, m =>
        {
            var val = m.Groups["val"].Value;
            if (string.Equals(val, "<secret>", StringComparison.Ordinal))
                return m.Value;

            count++;
            return $"{m.Groups["prefix"].Value}<secret>";
        });

        // 3. 裸 user@host[:port]（如 SSH alice@192.168.1.50:22，不误伤 "COM3 @ 115200" 或 "COM3@115200"）
        text = UserAtHostRegex().Replace(text, m =>
        {
            var host = m.Groups["host"].Value;
            if (IsAllAsciiDigits(host))
                return m.Value;

            var port = m.Groups["port"].Value;
            count++;
            return $"<user>@<host>{port}";
        });

        // 4. Windows / Unix 用户目录路径（C:\Users\<name>\ -> C:\Users\<user>\、/Users/<name>/ -> /Users/<user>/）
        var explicitUser = options?.UserName?.Trim();
        text = WindowsUserPathRegex().Replace(text, m =>
        {
            var name = m.Groups["name"].Value;
            if (BuiltInWindowsProfileFolders.Contains(name)
                && !string.Equals(name, explicitUser, StringComparison.OrdinalIgnoreCase))
            {
                return m.Value;
            }

            count++;
            return $"{m.Groups["prefix"].Value}<user>";
        });

        text = UnixUserPathRegex().Replace(text, m =>
        {
            var name = m.Groups["name"].Value;
            if (string.Equals(name, "<user>", StringComparison.Ordinal)
                || (string.Equals(name, "Shared", StringComparison.OrdinalIgnoreCase)
                    && !string.Equals(name, explicitUser, StringComparison.OrdinalIgnoreCase)))
            {
                return m.Value;
            }

            count++;
            return $"{m.Groups["prefix"].Value}<user>";
        });

        // 5. USB 实例序列号（保留 VID/PID）与 J-Link / SerialNumber 序列号
        text = UsbInstanceSerialRegex().Replace(text, m =>
        {
            var sn = m.Groups["sn"].Value;
            if (string.Equals(sn, "<serial>", StringComparison.Ordinal))
                return m.Value;

            count++;
            return $"{m.Groups["prefix"].Value}<serial>";
        });

        text = FtdiBusSerialRegex().Replace(text, m =>
        {
            var sn = m.Groups["sn"].Value;
            if (string.Equals(sn, "<serial>", StringComparison.Ordinal))
                return m.Value;

            count++;
            return $"{m.Groups["prefix"].Value}<serial>";
        });

        text = SerialKeyValueRegex().Replace(text, m =>
        {
            var sn = m.Groups["sn"].Value;
            if (NonSerialLiteralValues.Contains(sn))
                return m.Value;

            count++;
            return $"{m.Groups["prefix"].Value}<serial>";
        });

        text = SerialSpacedRegex().Replace(text, m =>
        {
            var sn = m.Groups["sn"].Value;
            if (NonSerialLiteralValues.Contains(sn))
                return m.Value;

            count++;
            return $"{m.Groups["prefix"].Value}<serial>";
        });

        // 6. IPv6（在 IPv4 之前执行，确保 ::ffff:192.168.1.1 整体脱敏为 <ipv6>）
        text = IPv6CandidateRegex().Replace(text, m =>
        {
            var raw = m.Value;
            var trailingColon = false;
            var candidate = raw;

            if (candidate.EndsWith(':') && !candidate.EndsWith("::", StringComparison.Ordinal))
            {
                candidate = candidate[..^1];
                trailingColon = true;
            }

            if (candidate.Length <= 2 || candidate == "::")
                return m.Value;

            var colonCount = 0;
            var hasHexDigit = false;
            for (var i = 0; i < candidate.Length; i++)
            {
                var ch = candidate[i];
                if (ch == ':') colonCount++;
                else if (Uri.IsHexDigit(ch)) hasHexDigit = true;
            }

            if (colonCount < 2 || !hasHexDigit)
                return m.Value;

            if (!IPAddress.TryParse(candidate, out var ip) || ip.AddressFamily != AddressFamily.InterNetworkV6)
                return m.Value;

            count++;
            return trailingColon ? "<ipv6>:" : "<ipv6>";
        });

        // 7. 非回环 IPv4（保留 127.0.0.1 与 0.0.0.0，且跳过 Version=1.7.5.0 / Windows NT 10.0.x.y 等版本号上下文）
        var beforeIpv4 = text;
        text = IPv4Regex().Replace(beforeIpv4, m =>
        {
            var val = m.Value;
            if (val is "127.0.0.1" or "0.0.0.0")
                return val;

            var lookbackStart = Math.Max(0, m.Index - 28);
            var preceding = beforeIpv4.AsSpan(lookbackStart, m.Index - lookbackStart);
            if (IsVersionContext(preceding))
                return val;

            count++;
            return "<ip>";
        });

        // 8. 显式 MachineName 脱敏（按主机名缓存正则实例，避免逐行流式脱敏重复构造）
        var machineName = options?.MachineName?.Trim();
        if (!string.IsNullOrEmpty(machineName)
            && machineName.Length >= 2
            && !string.Equals(machineName, "<machine>", StringComparison.Ordinal))
        {
            var machineRegex = GetOrCreateMachineRegex(machineName);
            text = machineRegex.Replace(text, _ =>
            {
                count++;
                return "<machine>";
            });
        }

        // 9. 显式 UserName 与从 BaseDirectory 提取的用户段（仅在路径/认证/域/主机上下文中脱敏，避免破坏普通词汇）
        var userCandidates = CollectUserCandidates(options);
        foreach (var userName in userCandidates)
        {
            text = RedactUserNameInContexts(text, userName, ref count);
        }

        return new RedactionResult(text, count);
    }

    private static List<string> CollectUserCandidates(PrivacyRedactionOptions? options)
    {
        var result = new List<string>(2);
        if (options is null)
            return result;

        var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);

        void TryAdd(string? candidate)
        {
            if (string.IsNullOrWhiteSpace(candidate))
                return;

            var trimmed = candidate.Trim();
            if (trimmed.Length < 2
                || string.Equals(trimmed, "<user>", StringComparison.Ordinal)
                || BuiltInWindowsProfileFolders.Contains(trimmed))
            {
                return;
            }

            if (seen.Add(trimmed))
                result.Add(trimmed);
        }

        TryAdd(options.UserName);

        if (!string.IsNullOrWhiteSpace(options.BaseDirectory))
        {
            var baseDir = options.BaseDirectory.Trim();
            var winMatch = WindowsUserPathRegex().Match(baseDir);
            if (winMatch.Success)
            {
                TryAdd(winMatch.Groups["name"].Value);
            }
            else
            {
                var unixMatch = UnixUserPathRegex().Match(baseDir);
                if (unixMatch.Success)
                    TryAdd(unixMatch.Groups["name"].Value);
            }
        }

        return result;
    }

    private static Regex GetOrCreateMachineRegex(string machineName)
    {
        if (MachineRegexCache.TryGetValue(machineName, out var cached))
            return cached;

        var escaped = Regex.Escape(machineName);
        var created = new Regex(
            $@"(?<![A-Za-z0-9_-]){escaped}(?![A-Za-z0-9_-])",
            RegexOptions.IgnoreCase | RegexOptions.CultureInvariant,
            RegexTimeout);

        if (MachineRegexCache.Count < MaxDynamicRegexCacheEntries)
            MachineRegexCache.TryAdd(machineName, created);

        return created;
    }

    private static UserContextRegexSet GetOrCreateUserRegexSet(string userName)
    {
        if (UserRegexCache.TryGetValue(userName, out var cached))
            return cached;

        var escaped = Regex.Escape(userName);

        // 9a. 认证键值上下文：user=alice, username: alice, "user": "alice", 用户：alice
        var authRegex = new Regex(
            $@"(?<prefix>(?:\b(?:user(?:name)?|account|login|owner)\b[""']?|用户|用户名|账号)\s*[:=：]\s*)(?<quote>[""']?){escaped}\k<quote>(?![A-Za-z0-9._-])",
            RegexOptions.IgnoreCase | RegexOptions.CultureInvariant,
            RegexTimeout);

        // 9b. 域\用户 上下文：CORP\alice（排除单字母盘符如 C:\）
        var domainUserRegex = new Regex(
            $@"(?<prefix>(?<![\\/])\b[A-Za-z0-9._-]{{2,64}}\\){escaped}(?![A-Za-z0-9._\\-])",
            RegexOptions.IgnoreCase | RegexOptions.CultureInvariant,
            RegexTimeout);

        // 9c. 主机名上下文：host=alice、主机：alice、alice.local / alice.corp
        var hostKvRegex = new Regex(
            $@"(?<prefix>(?:\b(?:host(?:name)?|machine|computer)\b[""']?|主机|机器)\s*[:=：]\s*){escaped}(?![A-Za-z0-9_-])",
            RegexOptions.IgnoreCase | RegexOptions.CultureInvariant,
            RegexTimeout);

        var hostDomainRegex = new Regex(
            $@"(?<![A-Za-z0-9._-]){escaped}(?<suffix>\.(?:local|lan|internal|corp|home)\b)",
            RegexOptions.IgnoreCase | RegexOptions.CultureInvariant,
            RegexTimeout);

        // 9d. 路径段上下文：\alice\ 或 /alice/（跳过常规系统/项目目录名，避免破坏 Logs\app\ 等路径）
        Regex? pathSegRegex = StandardSystemOrProjectFolders.Contains(userName)
            ? null
            : new Regex(
                $@"(?<sep>[\\/]){escaped}(?=[\\/]|(?:\s|$|[""'）),;\]，。]))",
                RegexOptions.IgnoreCase | RegexOptions.CultureInvariant,
                RegexTimeout);

        var created = new UserContextRegexSet(authRegex, domainUserRegex, hostKvRegex, hostDomainRegex, pathSegRegex);
        if (UserRegexCache.Count < MaxDynamicRegexCacheEntries)
            UserRegexCache.TryAdd(userName, created);

        return created;
    }

    private static string RedactUserNameInContexts(string text, string userName, ref int count)
    {
        var set = GetOrCreateUserRegexSet(userName);
        var localCount = 0;

        text = set.AuthRegex.Replace(text, m =>
        {
            localCount++;
            var quote = m.Groups["quote"].Value;
            return $"{m.Groups["prefix"].Value}{quote}<user>{quote}";
        });

        text = set.DomainUserRegex.Replace(text, m =>
        {
            localCount++;
            return $"{m.Groups["prefix"].Value}<user>";
        });

        text = set.HostKvRegex.Replace(text, m =>
        {
            localCount++;
            return $"{m.Groups["prefix"].Value}<user>";
        });

        text = set.HostDomainRegex.Replace(text, m =>
        {
            localCount++;
            return $"<user>{m.Groups["suffix"].Value}";
        });

        if (set.PathSegRegex is not null)
        {
            text = set.PathSegRegex.Replace(text, m =>
            {
                localCount++;
                return $"{m.Groups["sep"].Value}<user>";
            });
        }

        count += localCount;
        return text;
    }

    private static bool IsAllAsciiDigits(string value)
    {
        if (value.Length == 0)
            return false;
        for (var i = 0; i < value.Length; i++)
        {
            if (!char.IsAsciiDigit(value[i]))
                return false;
        }
        return true;
    }

    private static bool IsVersionContext(ReadOnlySpan<char> preceding)
    {
        if (preceding.IsEmpty)
            return false;

        var trimmed = preceding.TrimEnd();
        if (trimmed.IsEmpty)
            return false;

        // 例如 "Version=1.7.5.0"、"FileVersion: 10.0.0.0"、"Windows NT 10.0.226.0"、".NET 10.0.1.0"、"版本: 1.7.5.0"
        return VersionContextSuffixRegex().IsMatch(preceding.ToString());
    }

    [GeneratedRegex(
        @"(?<scheme>\b(?:ssh|sftp|ftp|ftps|http|https|telnet|tcp|ws|wss)://)(?<creds>[^\s/<>""']+)(?<at>@)(?<host>\[[^\]]+\]|[^\s/:@<>""']+)",
        RegexOptions.IgnoreCase | RegexOptions.CultureInvariant,
        matchTimeoutMilliseconds: 1000)]
    private static partial Regex UriCredentialsRegex();

    [GeneratedRegex(
        @"(?<prefix>\b(?:password|passwd|pwd|passphrase|access_token|refresh_token|auth_token|api[_-]?key|client_secret|token|secret)\b[""']?\s*[:=：]\s*)(?:(?<quote>[""'])(?<qval>[^""'\r\n]+)\k<quote>|(?<uval>[^\s,;\]})""'<>]+))",
        RegexOptions.IgnoreCase | RegexOptions.CultureInvariant,
        matchTimeoutMilliseconds: 1000)]
    private static partial Regex KeyValueSecretRegex();

    [GeneratedRegex(
        @"(?<prefix>\bAuthorization\s*:\s*(?:Bearer|Basic|Token)\s+)(?<val>[^\s,;<>""']+)",
        RegexOptions.IgnoreCase | RegexOptions.CultureInvariant,
        matchTimeoutMilliseconds: 1000)]
    private static partial Regex AuthHeaderSecretRegex();

    [GeneratedRegex(
        @"(?<![A-Za-z0-9._%+<:/\\-])(?<user>[A-Za-z0-9][A-Za-z0-9._%+-]{0,63})@(?<host>\[[0-9A-Fa-f:%]+\]|[A-Za-z0-9](?:[A-Za-z0-9-]{0,61}[A-Za-z0-9])?(?:\.[A-Za-z0-9](?:[A-Za-z0-9-]{0,61}[A-Za-z0-9])?)*)(?<port>:\d{1,5})?(?![A-Za-z0-9._%+-])",
        RegexOptions.CultureInvariant,
        matchTimeoutMilliseconds: 1000)]
    private static partial Regex UserAtHostRegex();

    [GeneratedRegex(
        @"(?<prefix>(?:[A-Za-z]:[\\/]+|\\\\\?[\\/]+[A-Za-z]:[\\/]+)(?:Users|Documents and Settings)[\\/]+)(?<name>[^\\/\r\n""':*?<>|\s,;()\[\]（）【】，。]+(?: [A-Za-z0-9._-]+){0,2}(?=[\\/])|[^\\/\r\n""':*?<>|\s,;()\[\]（）【】，。]+)",
        RegexOptions.IgnoreCase | RegexOptions.CultureInvariant,
        matchTimeoutMilliseconds: 1000)]
    private static partial Regex WindowsUserPathRegex();

    [GeneratedRegex(
        @"(?<![A-Za-z0-9_:])(?<prefix>/(?:Users|home)/)(?<name>[^\\/\r\n""':*?<>|\s,;()\[\]（）【】，。]+)",
        RegexOptions.CultureInvariant,
        matchTimeoutMilliseconds: 1000)]
    private static partial Regex UnixUserPathRegex();

    [GeneratedRegex(
        @"(?<prefix>\b(?:USB|HID|USBSTOR)[\\/]+VID_[0-9A-F]{4}&PID_[0-9A-F]{4}(?:&[^&\\/\s,;""'）)\]\r\n]+)*[\\/]+)(?<sn>[^\\/\s,;""'）)\]<>\r\n]+)",
        RegexOptions.IgnoreCase | RegexOptions.CultureInvariant,
        matchTimeoutMilliseconds: 1000)]
    private static partial Regex UsbInstanceSerialRegex();

    [GeneratedRegex(
        @"(?<prefix>\bFTDIBUS[\\/]+VID_[0-9A-F]{4}\+PID_[0-9A-F]{4}\+)(?<sn>[^\\/\s,;""'）)\]+<>\r\n]+)",
        RegexOptions.IgnoreCase | RegexOptions.CultureInvariant,
        matchTimeoutMilliseconds: 1000)]
    private static partial Regex FtdiBusSerialRegex();

    [GeneratedRegex(
        @"(?<prefix>(?:\bJ-Link\s+)?(?:\bS/N|\bSN|\bSerialNumber|\bSerial\s*No\.?)\s*[:=：]\s*)(?<sn>[A-Za-z0-9][A-Za-z0-9_-]{3,31})(?![A-Za-z0-9_-])",
        RegexOptions.IgnoreCase | RegexOptions.CultureInvariant,
        matchTimeoutMilliseconds: 1000)]
    private static partial Regex SerialKeyValueRegex();

    [GeneratedRegex(
        @"(?<prefix>(?:\bJ-Link\s+)?(?:\bS/N|\bSerialNumber|\bSerial\s*No\.?)\s+)(?<sn>(?=[A-Za-z0-9_-]*\d)[A-Za-z0-9][A-Za-z0-9_-]{3,31})(?![A-Za-z0-9_-])",
        RegexOptions.IgnoreCase | RegexOptions.CultureInvariant,
        matchTimeoutMilliseconds: 1000)]
    private static partial Regex SerialSpacedRegex();

    [GeneratedRegex(
        @"(?<![A-Za-z0-9_:])[0-9A-Fa-f:]+(?:\.\d{1,3}\.\d{1,3}\.\d{1,3})?(?:%[A-Za-z0-9_.-]+)?(?![A-Za-z0-9_:.])",
        RegexOptions.CultureInvariant,
        matchTimeoutMilliseconds: 1000)]
    private static partial Regex IPv6CandidateRegex();

    [GeneratedRegex(
        @"(?<![\w.])(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)(?:\.(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)){3}(?![\w.])",
        RegexOptions.CultureInvariant,
        matchTimeoutMilliseconds: 1000)]
    private static partial Regex IPv4Regex();

    [GeneratedRegex(
        @"(?:(?:\b(?:File|Assembly|Product|Runtime)?Version[*_`""']*\s*[:=]\s*[*_`""']*)|(?:\bWindows\s+NT\s+[*_`""']*)|(?:\.NET\s+[*_`""']*)|(?:版本[*_`""']*\s*[:：]?\s*[*_`""']*))$",
        RegexOptions.IgnoreCase | RegexOptions.CultureInvariant,
        matchTimeoutMilliseconds: 500)]
    private static partial Regex VersionContextSuffixRegex();
}
