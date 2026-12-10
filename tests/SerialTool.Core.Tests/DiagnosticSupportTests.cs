using System.IO;
using System.IO.Compression;
using System.Net;
using System.Net.Http;
using System.Net.Http.Headers;
using System.Net.Sockets;
using System.Security.Authentication;
using System.Text;
using System.Text.Json;
using SerialTool.App.Services;
using SerialTool.Core.Diagnostics;
using SerialTool.Core.Updating;

namespace SerialTool.Core.Tests;

public sealed class DiagnosticSupportTests
{
    private static readonly UTF8Encoding Utf8NoBom = new(encoderShouldEmitUTF8Identifier: false);

    private static DiagnosticEnvironmentInfo SampleEnv(string connSummary = "串口 COM3 @ 115200 8N1") => new(
        AppVersion: "1.7.5",
        OsVersion: "Microsoft Windows NT 10.0.22631.0",
        DotNetVersion: ".NET 10.0.1",
        OsArchitecture: "X64",
        ProcessArchitecture: "X64",
        PerformanceMode: "自动 (Auto)",
        IsLowPower: false,
        LowPowerReason: "标准硬件",
        ActiveViewName: "调试",
        ConnectionSummary: connSummary);

    // ==================== PrivacyRedactor ====================

    [Fact]
    public void PrivacyRedactor_NullAndEmpty_ReturnsEmptyZeroCount()
    {
        var r1 = PrivacyRedactor.RedactWithStats(null);
        var r2 = PrivacyRedactor.RedactWithStats(string.Empty);

        Assert.Equal(string.Empty, r1.Text);
        Assert.Equal(0, r1.ReplacementCount);
        Assert.Equal(string.Empty, r2.Text);
        Assert.Equal(0, r2.ReplacementCount);
        Assert.Equal(string.Empty, PrivacyRedactor.Redact(null));
    }

    [Fact]
    public void PrivacyRedactor_PreservesLineEndings_AndIsDeterministicAndIdempotent()
    {
        var options = new PrivacyRedactionOptions(
            MachineName: "DEV-WORKSTATION-01",
            UserName: "Alice",
            BaseDirectory: @"C:\Users\Alice\Desktop\SerialTool\");

        const string input =
            "机器: DEV-WORKSTATION-01 / Microsoft Windows NT 10.0.22631.0\r\n" +
            "基目录 C:\\Users\\Alice\\Desktop\\SerialTool\\\r\n" +
            "SSH alice@192.168.1.50:22（密码认证）\n" +
            "J-Link S/N 601012345";

        var first = PrivacyRedactor.RedactWithStats(input, options);
        var repeat = PrivacyRedactor.RedactWithStats(input, options);
        var secondPass = PrivacyRedactor.RedactWithStats(first.Text, options);

        Assert.Equal(first.Text, repeat.Text);
        Assert.Equal(first.ReplacementCount, repeat.ReplacementCount);
        Assert.True(first.ReplacementCount >= 4);

        // 幂等性：再次脱敏不再变更也不再重复计数
        Assert.Equal(first.Text, secondPass.Text);
        Assert.Equal(0, secondPass.ReplacementCount);

        // 保留原始 CRLF 与 LF
        Assert.Contains("10.0.22631.0\r\n基目录", first.Text);
        Assert.Contains("SerialTool\\\r\nSSH", first.Text);
        Assert.Contains("（密码认证）\nJ-Link", first.Text);
    }

    [Fact]
    public void PrivacyRedactor_RedactsWindowsAndUnixUserPaths_KeepingSystemFolders()
    {
        const string input =
            "Win1: C:\\Users\\MurakamiYu\\AppData\\Local\\SerialTool\\Logs\\app.log\n" +
            "Win2: D:/Users/John Doe/Projects/app.exe\n" +
            "WinEnd: 目录 C:\\Users\\Alice 无法访问 D:\\Logs\\app.log\n" +
            "WinPublic: C:\\Users\\Public\\Documents\\demo.txt\n" +
            "Mac: /Users/bob/work/serial.log\n" +
            "Linux: /home/charlie/.ssh/known_hosts\n" +
            "WebUrl: https://example.com/Users/docs/readme";

        var result = PrivacyRedactor.RedactWithStats(input);

        Assert.Contains(@"C:\Users\<user>\AppData\Local\SerialTool\Logs\app.log", result.Text);
        Assert.Contains("D:/Users/<user>/Projects/app.exe", result.Text);
        Assert.Contains(@"目录 C:\Users\<user> 无法访问 D:\Logs\app.log", result.Text);
        Assert.Contains(@"C:\Users\Public\Documents\demo.txt", result.Text);
        Assert.Contains("/Users/<user>/work/serial.log", result.Text);
        Assert.Contains("/home/<user>/.ssh/known_hosts", result.Text);
        Assert.Contains("https://example.com/Users/docs/readme", result.Text);
        Assert.Equal(5, result.ReplacementCount);
    }

    [Fact]
    public void PrivacyRedactor_ExplicitMachineAndUserName_ContextAwareWithoutBreakingCommonWords()
    {
        var optsTestUser = new PrivacyRedactionOptions(
            MachineName: "DESKTOP-9988",
            UserName: "test",
            BaseDirectory: @"C:\Users\test\SerialTool");

        const string input1 =
            "Run unit test on DESKTOP-9988 with user=test, CORP\\test, path D:\\profiles\\test\\cfg and C:\\Users\\test\\Logs\\app\\app_20261210.log";

        var r1 = PrivacyRedactor.RedactWithStats(input1, optsTestUser);

        Assert.Contains("Run unit test on <machine>", r1.Text);
        Assert.Contains("user=<user>", r1.Text);
        Assert.Contains(@"CORP\<user>", r1.Text);
        Assert.Contains(@"D:\profiles\<user>\cfg", r1.Text);
        Assert.Contains(@"C:\Users\<user>\Logs\app\app_20261210.log", r1.Text);

        // 即使 UserName 恰好叫 "app"，也不会破坏 Logs\app\app_20261210.log
        var optsAppUser = new PrivacyRedactionOptions(UserName: "app");
        const string input2 = @"C:\Users\app\SerialTool\Logs\app\app_20261210.log user=app";
        var r2 = PrivacyRedactor.RedactWithStats(input2, optsAppUser);
        Assert.Equal(@"C:\Users\<user>\SerialTool\Logs\app\app_20261210.log user=<user>", r2.Text);

        // 仅提供 BaseDirectory 时也能提取其中的用户段并在认证上下文脱敏
        var optsBaseOnly = new PrivacyRedactionOptions(BaseDirectory: @"C:\Users\SecretDev\Tools\SerialTool");
        var r3 = PrivacyRedactor.RedactWithStats("登录失败 user=SecretDev", optsBaseOnly);
        Assert.Equal("登录失败 user=<user>", r3.Text);
    }

    [Fact]
    public void PrivacyRedactor_RedactsSshUriCredentialsAndSecrets_WithoutTouchingSerialBaud()
    {
        const string input =
            "串口 COM3 @ 115200 8N1\n" +
            "SSH alice@192.168.1.50:22（密码认证）\n" +
            "uri1: ssh://bob@dev-server.internal:2222\n" +
            "uri2: https://ops:p@ssw0rd@proxy.corp.local:8443/api\n" +
            "kv1: password=mySecret123 token=\"ghp_1234567890\" secret='top secret val'\n" +
            "hdr: Authorization: Bearer eyJhbGciOiJIUzI1NiJ9.abc.def\n" +
            "safe: https://github.com/murakami-yu/Serial_Tool";

        var result = PrivacyRedactor.RedactWithStats(input);

        Assert.Contains("串口 COM3 @ 115200 8N1", result.Text);
        Assert.Contains("SSH <user>@<host>:22（密码认证）", result.Text);
        Assert.Contains("uri1: ssh://<user>@<host>:2222", result.Text);
        Assert.Contains("uri2: https://<user>:<secret>@<host>:8443/api", result.Text);
        Assert.Contains("password=<secret>", result.Text);
        Assert.Contains("token=\"<secret>\"", result.Text);
        Assert.Contains("secret='<secret>'", result.Text);
        Assert.Contains("Authorization: Bearer <secret>", result.Text);
        Assert.Contains("https://github.com/murakami-yu/Serial_Tool", result.Text);
        Assert.DoesNotContain("alice", result.Text);
        Assert.DoesNotContain("mySecret123", result.Text);
        Assert.DoesNotContain("ghp_1234567890", result.Text);
        Assert.DoesNotContain("top secret val", result.Text);
    }

    [Fact]
    public void PrivacyRedactor_RedactsNonLoopbackIPv4AndIPv6_PreservesLoopbackAndVersions()
    {
        const string input =
            "Local: 127.0.0.1:8080 Any: 0.0.0.0:0\n" +
            "Lan: TCP 192.168.1.50:5000 Public: 8.8.8.8\n" +
            "WinVer: Microsoft Windows NT 10.0.22631.0\n" +
            "AsmVer: SerialTool.App, Version=1.7.5.0, Core Version=10.0.0.0, Tag v1.7.5.0\n" +
            "IPv6A: [2001:db8::1]:8080 IPv6B: fe80::1a2b:3c4d:5e6f:7890%12\n" +
            "IPv6Mapped: ::ffff:192.168.1.99\n" +
            "Time: [2026-12-10 12:34:56.789] Code: global::System.String";

        var result = PrivacyRedactor.RedactWithStats(input);

        Assert.Contains("Local: 127.0.0.1:8080 Any: 0.0.0.0:0", result.Text);
        Assert.Contains("Lan: TCP <ip>:5000 Public: <ip>", result.Text);
        Assert.Contains("Microsoft Windows NT 10.0.22631.0", result.Text);
        Assert.Contains("Version=1.7.5.0, Core Version=10.0.0.0, Tag v1.7.5.0", result.Text);
        Assert.Contains("IPv6A: [<ipv6>]:8080 IPv6B: <ipv6>", result.Text);
        Assert.Contains("IPv6Mapped: <ipv6>", result.Text);
        Assert.Contains("[2026-12-10 12:34:56.789] Code: global::System.String", result.Text);
    }

    [Fact]
    public void PrivacyRedactor_RedactsJLinkAndUsbSerials_KeepingVidPid()
    {
        const string input =
            "探测到 J-Link S/N 601012345\n" +
            "S/N: 987654321, SN=AB12CD34, SerialNumber=000601012345\n" +
            "Empty: SerialNumber=null, S/N not found\n" +
            @"Usb1: USB\VID_1366&PID_0101\000601012345" + "\n" +
            @"Usb2: USB\VID_1A86&PID_7523&MI_00\5&1234AB56&0&3" + "\n" +
            @"Ftdi: FTDIBUS\VID_0403+PID_6001+A50285BIA\0000";

        var result = PrivacyRedactor.RedactWithStats(input);

        Assert.Contains("J-Link S/N <serial>", result.Text);
        Assert.Contains("S/N: <serial>, SN=<serial>, SerialNumber=<serial>", result.Text);
        Assert.Contains("SerialNumber=null, S/N not found", result.Text);
        Assert.Contains(@"USB\VID_1366&PID_0101\<serial>", result.Text);
        Assert.Contains(@"USB\VID_1A86&PID_7523&MI_00\<serial>", result.Text);
        Assert.Contains(@"FTDIBUS\VID_0403+PID_6001+<serial>\0000", result.Text);
        Assert.DoesNotContain("601012345", result.Text);
        Assert.DoesNotContain("AB12CD34", result.Text);
        Assert.DoesNotContain("A50285BIA", result.Text);
    }

    [Fact]
    public void PrivacyRedactor_Regression_UsbReDoS_JsonSecrets_MarkdownVersions_AndNumericAtBaud()
    {
        // 1. ReDoS 回归：重复 &a 段不得触发指数回溯或 RegexMatchTimeoutException
        var pathologicalUsb = @"USB\VID_1234&PID_5678" + string.Concat(Enumerable.Repeat("&a", 40));
        var sw = System.Diagnostics.Stopwatch.StartNew();
        var redosResult = PrivacyRedactor.RedactWithStats(pathologicalUsb);
        sw.Stop();
        Assert.Equal(pathologicalUsb, redosResult.Text);
        Assert.Equal(0, redosResult.ReplacementCount);
        Assert.True(sw.ElapsedMilliseconds < 500, $"Expected linear-time redaction, took {sw.ElapsedMilliseconds}ms");

        // 2. JSON 键值对凭据（键名后带引号）必须脱敏
        const string jsonInput = """{"password": "mySecret123", "api_key": "sk-test-9999", "token":"ghp_xyz789", "secret": null}""";
        var jsonRes = PrivacyRedactor.RedactWithStats(jsonInput);
        Assert.Contains("\"password\": \"<secret>\"", jsonRes.Text);
        Assert.Contains("\"api_key\": \"<secret>\"", jsonRes.Text);
        Assert.Contains("\"token\":\"<secret>\"", jsonRes.Text);
        Assert.Contains("\"secret\": null", jsonRes.Text);
        Assert.Equal(3, jsonRes.ReplacementCount);

        // 3. Markdown 四段版本号与无空格 COM3@115200 不得误判为 IP 或 SSH 账号
        var envFourPart = SampleEnv("COM3@115200 8N1") with { AppVersion = "1.7.5.0" };
        var envMd = DiagnosticReportBuilder.BuildEnvironmentMarkdown(envFourPart, redact: true);
        Assert.Contains("- **软件版本**: `1.7.5.0`", envMd);
        Assert.Contains("- **连接状态**: `COM3@115200 8N1`", envMd);
        Assert.DoesNotContain("<ip>", envMd);
        Assert.DoesNotContain("<user>@<host>", envMd);
    }

    [Fact]
    public void DiagnosticSupportService_LargeSingleLineAppLog_DoesNotReturnEmptyTail()
    {
        var tempRoot = Path.Combine(Path.GetTempPath(), $"SerialToolSingleLineTest_{Guid.NewGuid():N}");
        var appDir = Path.Combine(tempRoot, "Logs", "app");
        var crashDir = Path.Combine(tempRoot, "Logs", "crash");
        Directory.CreateDirectory(appDir);
        Directory.CreateDirectory(crashDir);

        try
        {
            // 构造超过 256 KB 且全程无换行符的单行日志，确认 ReadLogTailSafe 不会把缓冲区整段丢弃
            var marker = "TAIL_END_MARKER_987654";
            var hugeSingleLine = new string('X', 300_000) + marker;
            File.WriteAllText(Path.Combine(appDir, "app_20261210.log"), hugeSingleLine, Utf8NoBom);

            var service = new DiagnosticSupportService(
                appLogDir: appDir,
                crashLogDir: crashDir,
                sessionLogDirs: Array.Empty<string>(),
                loadSettings: static () => new FeedbackSettingsData(),
                saveSettings: static _ => { });

            var draft = new LogSubmissionDraft(
                Title: "单行大日志测试",
                ProblemDescription: "测试尾部截取",
                ReproductionSteps: "",
                RedactPrivacy: true,
                IncludeAppLogs: true,
                IncludeCrashLogs: false,
                IncludeCrashDumps: false,
                IncludeSessionLogs: false,
                SelectedSessionLogPaths: Array.Empty<string>());

            var preview = service.BuildLogPreview(draft, SampleEnv());
            Assert.Contains("## 最近运行日志摘要 (AppLog)", preview.Markdown);
            Assert.Contains(marker, preview.Markdown);
        }
        finally
        {
            try
            {
                if (Directory.Exists(tempRoot))
                    Directory.Delete(tempRoot, recursive: true);
            }
            catch { }
        }
    }

    // ==================== DiagnosticReportBuilder ====================

    [Theory]
    [InlineData(FeedbackCategory.FeatureSuggestion, "功能建议", "enhancement")]
    [InlineData(FeedbackCategory.BugReport, "缺陷反馈", "bug")]
    [InlineData(FeedbackCategory.UiUxImprovement, "界面与体验", "ui/ux")]
    [InlineData(FeedbackCategory.PerformanceIssue, "性能优化", "performance")]
    [InlineData(FeedbackCategory.Other, "其他", "feedback")]
    public void ReportBuilder_CategoryDisplayNameAndLabels(
        FeedbackCategory category,
        string expectedName,
        string expectedLabel)
    {
        Assert.Equal(expectedName, DiagnosticReportBuilder.GetCategoryDisplayName(category));
        var labels = DiagnosticReportBuilder.GetCategoryGitHubLabels(category);
        Assert.Contains(expectedLabel, labels);
        Assert.Contains("feedback", labels);
    }

    [Theory]
    [InlineData(-10, "0 B")]
    [InlineData(0, "0 B")]
    [InlineData(512, "512 B")]
    [InlineData(1536, "1.5 KB")]
    [InlineData(2 * 1024 * 1024, "2.00 MB")]
    [InlineData(3L * 1024 * 1024 * 1024, "3.00 GB")]
    public void ReportBuilder_FormatFileSize(long bytes, string expected)
    {
        Assert.Equal(expected, DiagnosticReportBuilder.FormatFileSize(bytes));
    }

    [Fact]
    public void ReportBuilder_ExtractLogTail_HonorsLineAndCharCaps()
    {
        var lines = Enumerable.Range(1, 200).Select(i => $"line-{i:D3}: sample diagnostic payload");
        var text = string.Join("\r\n", lines) + "\r\n";

        var tailByLines = DiagnosticReportBuilder.ExtractLogTail(text, maxLines: 10, maxChars: 10000);
        var splitLines = tailByLines.Split('\n');
        Assert.Equal(10, splitLines.Length);
        Assert.StartsWith("line-191:", splitLines[0]);
        Assert.StartsWith("line-200:", splitLines[^1]);

        var tailByChars = DiagnosticReportBuilder.ExtractLogTail(text, maxLines: 200, maxChars: 120);
        Assert.True(tailByChars.Length <= 120);
        Assert.Contains("line-200:", tailByChars);

        Assert.Equal(string.Empty, DiagnosticReportBuilder.ExtractLogTail(null));
        Assert.Equal(string.Empty, DiagnosticReportBuilder.ExtractLogTail(""));
    }

    [Fact]
    public void ReportBuilder_BuildLogSubmissionMarkdown_RedactsAndStripsZipPath()
    {
        var draft = new LogSubmissionDraft(
            Title: "SSH 连接断开异常",
            ProblemDescription: "在 C:\\Users\\Alice\\Desktop 启动后连接失败",
            ReproductionSteps: "1. 连接 ssh://alice@10.20.30.40:22",
            RedactPrivacy: true,
            IncludeAppLogs: true,
            IncludeCrashLogs: true,
            IncludeCrashDumps: false,
            IncludeSessionLogs: false,
            SelectedSessionLogPaths: Array.Empty<string>());

        var env = SampleEnv("SSH alice@10.20.30.40:22（密码认证）");
        var opts = new PrivacyRedactionOptions("DEV-PC", "Alice", @"C:\Users\Alice\Desktop");

        var (md, count) = DiagnosticReportBuilder.BuildLogSubmissionMarkdown(
            draft,
            env,
            appLogTail: "[INFO] 机器 DEV-PC 打开 ```block```",
            crashLogTail: "崩溃: J-Link S/N 601012345",
            exportedZipFileName: @"C:\Users\Alice\Logs\diagnostics\SerialTool_Diag_v1.7.5_20261210_120000.zip",
            redactionOptions: opts);

        Assert.True(count > 0);
        Assert.Contains("SerialTool_Diag_v1.7.5_20261210_120000.zip", md);
        Assert.DoesNotContain(@"C:\Users\Alice", md);
        Assert.DoesNotContain("10.20.30.40", md);
        Assert.DoesNotContain("DEV-PC", md);
        Assert.DoesNotContain("601012345", md);
        // 包含 ``` 的日志自动升级为四反引号围栏
        Assert.Contains("````text", md);
    }

    [Fact]
    public void ReportBuilder_BuildFeedbackMarkdown_OptionalEnvironmentInfo()
    {
        var env = SampleEnv("TCP 192.168.10.20:9000");
        var draftWithEnv = new FeedbackDraft(
            Category: FeedbackCategory.UiUxImprovement,
            Title: "希望支持快捷键切换标签",
            Description: "建议增加 Ctrl+Tab 切换体验",
            ExpectedOutcome: "减少鼠标移动",
            IncludeEnvironmentInfo: true);

        var (mdWithEnv, redactions) = DiagnosticReportBuilder.BuildFeedbackMarkdown(draftWithEnv, env);
        Assert.Contains("## 反馈类别", mdWithEnv);
        Assert.Contains("界面与体验", mdWithEnv);
        Assert.Contains("## 运行环境（已脱敏）", mdWithEnv);
        Assert.Contains("TCP <ip>:9000", mdWithEnv);
        Assert.Equal(1, redactions);

        var draftNoEnv = draftWithEnv with { IncludeEnvironmentInfo = false };
        var (mdNoEnv, _) = DiagnosticReportBuilder.BuildFeedbackMarkdown(draftNoEnv, env);
        Assert.DoesNotContain("## 运行环境", mdNoEnv);
    }

    [Fact]
    public void ReportBuilder_BuildGitHubIssueUrl_SafeAndTruncatesWithinLimit()
    {
        var shortResult = DiagnosticReportBuilder.BuildGitHubIssueUrl(
            title: "简单测试标题",
            body: "## 问题描述\n一切正常",
            labels: ["bug", "diagnostics", "BUG"]);

        Assert.False(shortResult.WasBodyTruncated);
        Assert.True(GitHubReleaseParser.IsSafeHttpsGitHubUrl(shortResult.Url));
        Assert.True(shortResult.Url.Length <= DiagnosticReportBuilder.MaxGitHubIssueUrlLength);
        Assert.Contains("labels=bug%2Cdiagnostics", shortResult.Url);
        Assert.DoesNotContain("template=", shortResult.Url);

        // 超长中文与代码块正文必须安全截断在 MaxGitHubIssueUrlLength 内，并附带清晰中文提示
        var hugeLog = string.Join("\n", Enumerable.Range(1, 400).Select(i => $"[2026-12-10 12:00:{i % 60:D2}] 中文日志内容第 {i} 行，包含连接状态与诊断记录"));
        var hugeBody = $"## 问题描述\n卡顿\n\n## 日志\n```text\n{hugeLog}\n```";

        var truncated = DiagnosticReportBuilder.BuildGitHubIssueUrl(
            title: "超长日志截断测试",
            body: hugeBody,
            labels: ["bug", "diagnostics"]);

        Assert.True(truncated.WasBodyTruncated);
        Assert.True(GitHubReleaseParser.IsSafeHttpsGitHubUrl(truncated.Url));
        Assert.True(truncated.Url.Length <= DiagnosticReportBuilder.MaxGitHubIssueUrlLength);

        var decoded = Uri.UnescapeDataString(truncated.Url);
        Assert.Contains("已自动截断", decoded);
        // 截断发生在代码块内部时应自动闭合围栏
        var fenceCount = decoded.Split("```").Length - 1;
        Assert.True(fenceCount % 2 == 0, $"Expected closed code fences, got {fenceCount} occurrences.");

        // 恶意 repo 参数应回落至官方仓库名并通过 HTTPS 域名校验
        var sanitized = DiagnosticReportBuilder.BuildGitHubIssueUrl(
            title: "safe",
            body: "body",
            repoOwner: "evil.com/foo",
            repoName: "../bar");
        Assert.StartsWith("https://github.com/murakami-yu/Serial_Tool/issues/new", sanitized.Url);
        Assert.True(GitHubReleaseParser.IsSafeHttpsGitHubUrl(sanitized.Url));
    }

    [Fact]
    public void ReportBuilder_HasNewCrashSince_HandlesFirstRunAckAndSessionMarker()
    {
        var now = new DateTime(2026, 12, 10, 12, 0, 0, DateTimeKind.Utc);
        var sessionOnly = new[]
        {
            new DiagnosticLogFileItem("session.log", "session.log", "crash_logs/session.log",
                DiagnosticLogKind.SessionMarker, 128, now.AddMinutes(-5), true),
        };
        Assert.False(DiagnosticReportBuilder.HasNewCrashSince(sessionOnly, null, now));

        var oldCrash = new[]
        {
            new DiagnosticLogFileItem("crash_old.log", "crash_old.log", "crash_logs/crash_old.log",
                DiagnosticLogKind.CrashLog, 512, now.AddDays(-10), true),
        };
        Assert.False(DiagnosticReportBuilder.HasNewCrashSince(oldCrash, null, now, firstRunLookbackDays: 7));

        var recentCrashTime = now.AddHours(-2);
        var recentCrash = new[]
        {
            new DiagnosticLogFileItem("crash_new.log", "crash_new.log", "crash_logs/crash_new.log",
                DiagnosticLogKind.CrashLog, 512, recentCrashTime, true),
        };
        Assert.True(DiagnosticReportBuilder.HasNewCrashSince(recentCrash, null, now, firstRunLookbackDays: 7));
        Assert.False(DiagnosticReportBuilder.HasNewCrashSince(recentCrash, recentCrashTime, now));
        Assert.True(DiagnosticReportBuilder.HasNewCrashSince(recentCrash, recentCrashTime.AddSeconds(-1), now));
    }

    // ==================== DiagnosticSupportService ====================

    [Fact]
    public async Task DiagnosticSupportService_FullWorkflow_ScanAckPreviewExportAndLockSafety()
    {
        var tempRoot = Path.Combine(Path.GetTempPath(), $"SerialToolDiagTest_{Guid.NewGuid():N}");
        var appDir = Path.Combine(tempRoot, "Logs", "app");
        var crashDir = Path.Combine(tempRoot, "Logs", "crash");
        var logsRoot = Path.Combine(tempRoot, "Logs");
        var termDir = Path.Combine(tempRoot, "Logs", "terminal");
        var exportDir = Path.Combine(tempRoot, "Logs", "diagnostics");

        Directory.CreateDirectory(appDir);
        Directory.CreateDirectory(crashDir);
        Directory.CreateDirectory(termDir);

        try
        {
            var fixedNow = new DateTime(2026, 12, 10, 10, 0, 0, DateTimeKind.Utc);
            var settings = new FeedbackSettingsData();
            var flushCalled = 0;

            var appLogPath = Path.Combine(appDir, "app_20261210.log");
            File.WriteAllText(
                appLogPath,
                "[2026-12-10 09:50:00.000] [INFO] 基目录 C:\\Users\\Alice\\SerialTool\\ 连接 SSH alice@192.168.1.88:22\r\n",
                Utf8NoBom);
            File.SetLastWriteTimeUtc(appLogPath, fixedNow.AddMinutes(-10));

            var crashLogPath = Path.Combine(crashDir, "crash_20261210_095500_UI.log");
            File.WriteAllText(
                crashLogPath,
                "机器: WORK-PC-07 / Microsoft Windows NT 10.0.22631.0\r\nJ-Link S/N 601099887\r\n",
                Utf8NoBom);
            File.SetLastWriteTimeUtc(crashLogPath, fixedNow.AddMinutes(-5));

            var sessionMarkerPath = Path.Combine(crashDir, "session.log");
            File.WriteAllText(sessionMarkerPath, "[2026-12-10 09:40:00.000] 启动 (PID 1234)\r\n", Utf8NoBom);

            var dumpPath = Path.Combine(crashDir, "crash_20261210_095500_UI.dmp");
            var fakeDumpBytes = new byte[] { 0x4D, 0x44, 0x4D, 0x50, 0x93, 0xA7, 0x00, 0x01 };
            File.WriteAllBytes(dumpPath, fakeDumpBytes);

            var serialLogPath = Path.Combine(logsRoot, "COM3_20261210.log");
            File.WriteAllText(serialLogPath, "RX: secret=device_secret_token IP=10.1.2.3\n", Utf8NoBom);

            var termLogPath = Path.Combine(termDir, "ssh_session.txt");
            File.WriteAllText(termLogPath, "root@10.9.8.7:~# echo hi\n", Utf8NoBom);

            var service = new DiagnosticSupportService(
                appLogDir: appDir,
                crashLogDir: crashDir,
                sessionLogDirs: [logsRoot, termDir],
                loadSettings: () => new FeedbackSettingsData
                {
                    LastAcknowledgedCrashUtc = settings.LastAcknowledgedCrashUtc,
                    PreferRedactPrivacy = settings.PreferRedactPrivacy,
                },
                saveSettings: updated =>
                {
                    settings.LastAcknowledgedCrashUtc = updated.LastAcknowledgedCrashUtc;
                    settings.PreferRedactPrivacy = updated.PreferRedactPrivacy;
                },
                utcNow: () => fixedNow,
                flushAppLog: () => flushCalled++,
                redactionOptions: new PrivacyRedactionOptions("WORK-PC-07", "Alice", @"C:\Users\Alice\SerialTool"),
                defaultExportDir: exportDir);

            // 1. 扫描清单与默认包含策略
            var inv = service.ScanLogs();
            Assert.Single(inv.AppLogs);
            Assert.True(inv.AppLogs[0].IsIncludedByDefault);
            Assert.Equal(2, inv.CrashLogs.Count); // crash_*.log + session.log
            Assert.Single(inv.CrashDumps);
            Assert.False(inv.CrashDumps[0].IsIncludedByDefault);
            Assert.Equal(2, inv.SessionLogs.Count);
            Assert.All(inv.SessionLogs, item => Assert.False(item.IsIncludedByDefault));

            // 2. 未读崩溃检测与确认闭环
            var unread = service.DetectUnreadCrash();
            Assert.NotNull(unread);
            Assert.Equal(1, unread!.CrashCount);
            Assert.Equal("crash_20261210_095500_UI.log", unread.LatestCrashFileName);

            service.AcknowledgeCrashes();
            Assert.Null(service.DetectUnreadCrash());

            // 3. 偏好设置持久化
            Assert.True(service.GetPreferredRedactPrivacy());
            service.SetPreferredRedactPrivacy(false);
            Assert.False(service.GetPreferredRedactPrivacy());
            service.SetPreferredRedactPrivacy(true);
            Assert.True(service.GetPreferredRedactPrivacy());

            // 4. 在活跃日志文件正被写句柄持有（FileShare.ReadWrite）的情况下预览和导出诊断包
            var env = SampleEnv("SSH alice@192.168.1.88:22（密码认证）");
            var draft = new LogSubmissionDraft(
                Title: "测试诊断导出",
                ProblemDescription: "发生一次 UI 异常",
                ReproductionSteps: "打开连接后复现",
                RedactPrivacy: true,
                IncludeAppLogs: true,
                IncludeCrashLogs: true,
                IncludeCrashDumps: true,
                IncludeSessionLogs: true,
                SelectedSessionLogPaths: [serialLogPath]);

            var zipPath = Path.Combine(exportDir, service.SuggestDefaultExportFileName());

            using (var activeWriterLock = new FileStream(appLogPath, FileMode.Open, FileAccess.Write, FileShare.ReadWrite))
            {
                var preview = service.BuildLogPreview(draft, env, Path.GetFileName(zipPath));
                Assert.True(flushCalled >= 1);
                Assert.Equal(5, preview.IncludedFileCount); // 1 app + 2 crash + 1 dump + 1 selected session
                Assert.True(preview.EstimatedRawBytes > 0);
                Assert.True(preview.RedactionCount > 0);
                Assert.DoesNotContain("192.168.1.88", preview.Markdown);
                Assert.DoesNotContain("WORK-PC-07", preview.Markdown);
                Assert.DoesNotContain("601099887", preview.Markdown);

                var issueUrl = service.BuildLogSubmissionIssueUrl(draft, env, Path.GetFileName(zipPath));
                Assert.True(GitHubReleaseParser.IsSafeHttpsGitHubUrl(issueUrl.Url));
                Assert.True(issueUrl.Url.Length <= DiagnosticReportBuilder.MaxGitHubIssueUrlLength);
                Assert.DoesNotContain("template=", issueUrl.Url);

                var export = await service.ExportDiagnosticBundleAsync(draft, env, zipPath);
                Assert.True(export.Success, export.ErrorMessage);
                Assert.Equal(zipPath, export.ZipPath);
                Assert.True(File.Exists(zipPath));
                Assert.Equal(7, export.PackagedFileCount); // README_SUMMARY.md + environment.txt + 5 files
                Assert.True(export.ZipSizeBytes > 0);
                Assert.True(export.RedactionCount > 0);
            }

            // 5. 校验 zip 内每个文件内容与脱敏效果
            using (var archive = ZipFile.OpenRead(zipPath))
            {
                Assert.NotNull(archive.GetEntry("README_SUMMARY.md"));
                Assert.NotNull(archive.GetEntry("environment.txt"));
                Assert.NotNull(archive.GetEntry("app_logs/app_20261210.log"));
                Assert.NotNull(archive.GetEntry("crash_logs/crash_20261210_095500_UI.log"));
                Assert.NotNull(archive.GetEntry("crash_logs/session.log"));
                Assert.NotNull(archive.GetEntry("crash_dumps/crash_20261210_095500_UI.dmp"));
                Assert.NotNull(archive.GetEntry("session_logs/COM3_20261210.log"));
                Assert.Null(archive.GetEntry("session_logs/terminal/ssh_session.txt")); // 未勾选

                var appText = ReadZipEntryText(archive, "app_logs/app_20261210.log");
                Assert.Contains(@"C:\Users\<user>\SerialTool\", appText);
                Assert.Contains("SSH <user>@<host>:22", appText);
                Assert.DoesNotContain("Alice", appText);
                Assert.DoesNotContain("192.168.1.88", appText);

                var crashText = ReadZipEntryText(archive, "crash_logs/crash_20261210_095500_UI.log");
                Assert.Contains("机器: <machine>", crashText);
                Assert.Contains("J-Link S/N <serial>", crashText);

                var serialText = ReadZipEntryText(archive, "session_logs/COM3_20261210.log");
                Assert.Contains("secret=<secret>", serialText);
                Assert.Contains("IP=<ip>", serialText);

                // 二进制 dump 原样无损保留
                using var dmpStream = archive.GetEntry("crash_dumps/crash_20261210_095500_UI.dmp")!.Open();
                using var ms = new MemoryStream();
                dmpStream.CopyTo(ms);
                Assert.Equal(fakeDumpBytes, ms.ToArray());
            }

            // 6. 反馈 Issue 链接与安全校验
            var feedbackUrl = service.BuildFeedbackIssueUrl(
                new FeedbackDraft(FeedbackCategory.FeatureSuggestion, "新功能", "希望支持某功能", "提升效率", true),
                env);
            Assert.True(GitHubReleaseParser.IsSafeHttpsGitHubUrl(feedbackUrl.Url));
            Assert.DoesNotContain("template=", feedbackUrl.Url);

            // 7. 拒绝不安全的非 GitHub 链接（不触发浏览器启动）
            Assert.False(service.TryOpenGitHubIssue("http://evil.example.com/phish", out var err));
            Assert.False(string.IsNullOrWhiteSpace(err));
            Assert.False(service.TryOpenGitHubIssue("javascript:alert(1)", out _));
        }
        finally
        {
            try
            {
                if (Directory.Exists(tempRoot))
                    Directory.Delete(tempRoot, recursive: true);
            }
            catch
            {
                // 临时目录清理忽略
            }
        }
    }

    private static string ReadZipEntryText(ZipArchive archive, string entryName)
    {
        var entry = archive.GetEntry(entryName);
        Assert.NotNull(entry);
        using var stream = entry!.Open();
        using var reader = new StreamReader(stream, Encoding.UTF8);
        return reader.ReadToEnd();
    }

    // ==================== DirectSubmission: Endpoint Validation ====================

    [Theory]
    [InlineData("https://serialtool-intake.example.workers.dev", "https://serialtool-intake.example.workers.dev")]
    [InlineData("https://serialtool-intake.example.workers.dev/", "https://serialtool-intake.example.workers.dev")]
    [InlineData("  https://SerialTool-Intake.Example.Workers.Dev///  ", "https://serialtool-intake.example.workers.dev")]
    [InlineData("https://example.com:443/intake/", "https://example.com/intake")]
    [InlineData("https://example.com:8443/api/", "https://example.com:8443/api")]
    [InlineData("http://localhost:8787/", "http://localhost:8787")]
    [InlineData("http://127.0.0.1:8787", "http://127.0.0.1:8787")]
    [InlineData("http://[::1]:8787/", "http://[::1]:8787")]
    public void EndpointValidator_ValidUrls_NormalizesCorrectly(string rawUrl, string expected)
    {
        var ok = DiagnosticEndpointValidator.TryNormalize(rawUrl, out var normalized, out var error);
        Assert.True(ok, error);
        Assert.Equal(expected, normalized);
        Assert.Null(error);
    }

    [Theory]
    [InlineData("http://example.com")]
    [InlineData("http://serialtool-intake.workers.dev/")]
    [InlineData("http://192.168.1.50:8787")]
    [InlineData("http://127.0.0.2:8787")]
    public void EndpointValidator_RemoteHttp_RejectedWithExactChineseMessage(string rawUrl)
    {
        var ok = DiagnosticEndpointValidator.TryNormalize(rawUrl, out var normalized, out var error);
        Assert.False(ok);
        Assert.Null(normalized);
        Assert.Equal("远程服务器地址必须使用 HTTPS 协议", error);
    }

    [Theory]
    [InlineData(null)]
    [InlineData("")]
    [InlineData("   ")]
    [InlineData("not-a-url")]
    [InlineData("ftp://example.com")]
    [InlineData("javascript:alert(1)")]
    [InlineData("https://")]
    [InlineData("https://user:pass@example.com")]
    [InlineData("https://user@example.com")]
    [InlineData("https://@example.com")]
    [InlineData("https://example.com?foo=bar")]
    [InlineData("https://example.com?")]
    [InlineData("https://example.com#section")]
    [InlineData("https://example.com#")]
    [InlineData("https://example.com/has space")]
    public void EndpointValidator_InvalidOrUnsafeUrls_Rejected(string? rawUrl)
    {
        var ok = DiagnosticEndpointValidator.TryNormalize(rawUrl, out var normalized, out var error);
        Assert.False(ok);
        Assert.Null(normalized);
        Assert.False(string.IsNullOrWhiteSpace(error));
    }

    // ==================== DirectSubmission: Wire Contract & Protocol ====================

    [Fact]
    public void DirectSubmissionProtocol_GenerateSubmissionId_FormatAndUniqueness()
    {
        var fixedUtc = new DateTime(2026, 12, 10, 15, 30, 0, DateTimeKind.Utc);
        var logId1 = DirectSubmissionProtocol.GenerateSubmissionId("log", fixedUtc);
        var logId2 = DirectSubmissionProtocol.GenerateSubmissionId("LOG", fixedUtc);
        var fbId = DirectSubmissionProtocol.GenerateSubmissionId("fb!", fixedUtc);

        Assert.Matches(@"^LOG-20261210-[0-9A-F]{6}$", logId1);
        Assert.Matches(@"^LOG-20261210-[0-9A-F]{6}$", logId2);
        Assert.Matches(@"^FB-20261210-[0-9A-F]{6}$", fbId);
        Assert.NotEqual(logId1, logId2);
    }

    [Fact]
    public void DirectSubmissionProtocol_PayloadJsonKeys_MatchWorkerWireContractExactly()
    {
        var feedback = new DirectFeedbackPayload(
            SubmissionId: "FB-20261210-A1B2C3",
            Category: "FeatureSuggestion",
            CategoryLabel: "功能建议",
            Labels: ["enhancement", "feedback"],
            Title: "支持快捷键",
            Description: "详细建议",
            ExpectedOutcome: "效率翻倍",
            IncludeEnvironmentInfo: true,
            AppVersion: "1.8.1",
            OsVersion: "Microsoft Windows NT 10.0.22631.0",
            Markdown: "## 详细说明\n详细建议");

        var fbJson = JsonSerializer.Serialize(feedback, DirectSubmissionProtocol.JsonOptions);
        using (var doc = JsonDocument.Parse(fbJson))
        {
            var root = doc.RootElement;
            string[] expectedFbKeys =
            [
                "submissionId", "category", "categoryLabel", "labels", "title",
                "description", "expectedOutcome", "includeEnvironmentInfo",
                "appVersion", "osVersion", "markdown"
            ];
            foreach (var key in expectedFbKeys)
                Assert.True(root.TryGetProperty(key, out _), $"Missing feedback JSON key: {key}");
            Assert.Equal("功能建议", root.GetProperty("categoryLabel").GetString());
        }

        var logMeta = new DirectLogMetadataPayload(
            SubmissionId: "LOG-20261210-D4E5F6",
            Title: "崩溃报告",
            ProblemDescription: "打开串口后异常",
            ReproductionSteps: "步骤1",
            AppVersion: "1.8.1",
            OsVersion: "Microsoft Windows NT 10.0.22631.0",
            Redacted: true,
            RedactionCount: 3,
            PackagedFileCount: 5,
            BundleFileName: "SerialTool_Diag_v1.8.1_20261210_180000.zip",
            Markdown: "## 问题描述\n打开串口后异常");

        var logJson = JsonSerializer.Serialize(logMeta, DirectSubmissionProtocol.JsonOptions);
        using (var doc = JsonDocument.Parse(logJson))
        {
            var root = doc.RootElement;
            string[] expectedLogKeys =
            [
                "submissionId", "title", "problemDescription", "reproductionSteps",
                "appVersion", "osVersion", "redacted", "redactionCount",
                "packagedFileCount", "bundleFileName", "markdown"
            ];
            foreach (var key in expectedLogKeys)
                Assert.True(root.TryGetProperty(key, out _), $"Missing log metadata JSON key: {key}");
            Assert.Equal(5, root.GetProperty("packagedFileCount").GetInt32());
        }
    }

    [Fact]
    public void DirectSubmissionProtocol_ParseSubmissionResponse_HandlesSuccessErrorsAndNonJson()
    {
        var ok = DirectSubmissionProtocol.ParseSubmissionResponse(
            201,
            """{"ok":true,"submissionId":"LOG-20261210-112233","issueNumber":42,"bundleUploaded":true,"message":"诊断日志已提交成功，开发者将尽快排查！"}""",
            "LOG-FALLBACK");
        Assert.True(ok.Success);
        Assert.Equal("LOG-20261210-112233", ok.SubmissionId);
        Assert.Equal(42, ok.IssueNumber);
        Assert.True(ok.BundleUploaded);
        Assert.Equal(201, ok.HttpStatusCode);
        Assert.Equal("诊断日志已提交成功，开发者将尽快排查！", ok.Message);

        // 200 OK 但返回 HTML（例如代理/认证页），不得误判为成功
        var html200 = DirectSubmissionProtocol.ParseSubmissionResponse(200, "<html><body>Login</body></html>", "LOG-FALLBACK");
        Assert.False(html200.Success);
        Assert.Equal("LOG-FALLBACK", html200.SubmissionId);
        Assert.Equal(200, html200.HttpStatusCode);

        // 200 OK 但 ok=false
        var softFail = DirectSubmissionProtocol.ParseSubmissionResponse(200, """{"ok":false,"error":"rejected","message":"已被拒绝"}""", "FB-1");
        Assert.False(softFail.Success);
        Assert.Equal("已被拒绝", softFail.Message);
        Assert.Equal("rejected", softFail.ErrorDetail);

        // 401 / 413 / 429 / 503
        var r401 = DirectSubmissionProtocol.ParseSubmissionResponse(401, """{"ok":false,"error":"unauthorized","message":"客户端密钥校验失败"}""", "FB-1");
        Assert.False(r401.Success);
        Assert.Equal(401, r401.HttpStatusCode);
        Assert.Equal("客户端密钥校验失败", r401.Message);
        Assert.Equal("unauthorized", r401.ErrorDetail);

        var r413 = DirectSubmissionProtocol.ParseSubmissionResponse(413, "", "LOG-1");
        Assert.False(r413.Success);
        Assert.Equal(413, r413.HttpStatusCode);
        Assert.Contains("413", r413.Message);

        var r429 = DirectSubmissionProtocol.ParseSubmissionResponse(429, """{"ok":false,"error":"rate_limited","message":"提交过于频繁，请稍后再试"}""", "LOG-1");
        Assert.False(r429.Success);
        Assert.Equal("提交过于频繁，请稍后再试", r429.Message);

        var r503 = DirectSubmissionProtocol.ParseSubmissionResponse(503, """{"ok":false,"error":"not_configured","message":"服务端尚未配置 GitHub Token"}""", "LOG-1");
        Assert.False(r503.Success);
        Assert.Equal("服务端尚未配置 GitHub Token", r503.Message);
    }

    [Fact]
    public void DirectSubmissionProtocol_ParseHealthResponse_HandlesReachableAndFailureStates()
    {
        var ok = DirectSubmissionProtocol.ParseHealthResponse(
            200,
            """{"ok":true,"service":"serial-tool-intake","version":"1.0.0","maxUploadBytes":12582912,"logArchiveEnabled":true,"issuesEnabled":true}""");
        Assert.True(ok.IsReachable);
        Assert.Equal("serial-tool-intake", ok.ServiceName);
        Assert.Equal("1.0.0", ok.ServiceVersion);
        Assert.Equal(SubmissionUploadLimits.DefaultMaxUploadBytes, ok.MaxUploadBytes);
        Assert.Contains("连接成功", ok.Message);
        Assert.Contains("12.00 MB", ok.Message);

        var noToken = DirectSubmissionProtocol.ParseHealthResponse(
            200,
            """{"ok":true,"service":"serial-tool-intake","version":"1.0.0","maxUploadBytes":12582912,"issuesEnabled":false}""");
        Assert.True(noToken.IsReachable);
        Assert.Contains("GitHub Token", noToken.Message);

        var html = DirectSubmissionProtocol.ParseHealthResponse(200, "<html>Not Worker</html>");
        Assert.False(html.IsReachable);

        var notFound = DirectSubmissionProtocol.ParseHealthResponse(404, "");
        Assert.False(notFound.IsReachable);
        Assert.Contains("404", notFound.Message);
    }

    // ==================== DirectSubmission: Endpoint Config & Precedence ====================

    [Fact]
    public void DiagnosticSupportService_EndpointPrecedence_CustomOverridesBuiltInOverridesEnv()
    {
        var settings = new FeedbackSettingsData();
        var envVars = new Dictionary<string, string?>
        {
            ["SERIALTOOL_FEEDBACK_ENDPOINT"] = "https://env-relay.example.workers.dev/",
        };

        var service = CreateDirectService(
            tempRoot: Path.GetTempPath(),
            settings: settings,
            handler: new StubHttpMessageHandler((_, _) => Task.FromResult(new HttpResponseMessage(HttpStatusCode.OK))),
            builtInEndpointUrl: "https://builtin-relay.example.workers.dev/",
            envVars: envVars);

        // 1. 无自定义配置时使用内置地址（优先级高于环境变量）
        Assert.Equal("https://builtin-relay.example.workers.dev", service.GetBuiltInEndpointUrl());
        Assert.Null(service.GetCustomEndpointUrl());
        Assert.Equal("https://builtin-relay.example.workers.dev", service.GetEffectiveEndpointUrl());
        Assert.True(service.HasConfiguredEndpoint());

        // 2. 设置非法远程 HTTP 地址失败，不污染已保存配置
        Assert.False(service.TrySetCustomEndpointUrl("http://insecure.example.com", out var err));
        Assert.Equal("远程服务器地址必须使用 HTTPS 协议", err);
        Assert.Null(service.GetCustomEndpointUrl());

        // 3. 设置合法自定义地址后覆盖内置地址
        Assert.True(service.TrySetCustomEndpointUrl("https://custom.example.com/relay/", out err));
        Assert.Null(err);
        Assert.Equal("https://custom.example.com/relay", service.GetCustomEndpointUrl());
        Assert.Equal("https://custom.example.com/relay", service.GetEffectiveEndpointUrl());

        // 4. 传 null / 空白清除自定义地址，恢复回内置地址
        Assert.True(service.TrySetCustomEndpointUrl("   ", out err));
        Assert.Null(err);
        Assert.Null(service.GetCustomEndpointUrl());
        Assert.Equal("https://builtin-relay.example.workers.dev", service.GetEffectiveEndpointUrl());

        // 5. 无内置且无自定义时回退到环境变量
        var envOnlyService = CreateDirectService(
            tempRoot: Path.GetTempPath(),
            settings: new FeedbackSettingsData(),
            handler: new StubHttpMessageHandler((_, _) => Task.FromResult(new HttpResponseMessage(HttpStatusCode.OK))),
            builtInEndpointUrl: null,
            envVars: envVars);
        Assert.Null(envOnlyService.GetBuiltInEndpointUrl());
        Assert.Equal("https://env-relay.example.workers.dev", envOnlyService.GetEffectiveEndpointUrl());
        Assert.True(envOnlyService.HasConfiguredEndpoint());
    }

    [Fact]
    public void FeedbackSettingsData_BackwardsCompatibleJsonDeserialization()
    {
        // 旧版 feedback_settings.json 不包含 SubmissionEndpointUrl / SubmissionAppKey 字段
        const string legacyJson = """{"LastAcknowledgedCrashUtc":"2026-12-10T09:00:00Z","PreferRedactPrivacy":false}""";
        var legacy = JsonSerializer.Deserialize<FeedbackSettingsData>(legacyJson);
        Assert.NotNull(legacy);
        Assert.False(legacy!.PreferRedactPrivacy);
        Assert.Null(legacy.SubmissionEndpointUrl);
        Assert.Null(legacy.SubmissionAppKey);

        // 新版配置字段正常往返序列化
        var modern = new FeedbackSettingsData
        {
            PreferRedactPrivacy = true,
            SubmissionEndpointUrl = "https://intake.example.workers.dev",
            SubmissionAppKey = "key-123",
        };
        var roundTrip = JsonSerializer.Deserialize<FeedbackSettingsData>(JsonSerializer.Serialize(modern));
        Assert.NotNull(roundTrip);
        Assert.Equal("https://intake.example.workers.dev", roundTrip!.SubmissionEndpointUrl);
        Assert.Equal("key-123", roundTrip.SubmissionAppKey);
    }

    // ==================== DirectSubmission: Health Check ====================

    [Fact]
    public async Task DiagnosticSupportService_TestEndpointAsync_SuccessAndErrorMapping()
    {
        Uri? capturedUri = null;
        string? capturedVersion = null;
        var handler = new StubHttpMessageHandler((req, _) =>
        {
            capturedUri = req.RequestUri;
            capturedVersion = req.Headers.TryGetValues(DirectSubmissionProtocol.AppVersionHeader, out var vals)
                ? vals.FirstOrDefault()
                : null;
            return Task.FromResult(new HttpResponseMessage(HttpStatusCode.OK)
            {
                Content = new StringContent(
                    """{"ok":true,"service":"serial-tool-intake","version":"1.0.0","maxUploadBytes":12582912,"logArchiveEnabled":true,"issuesEnabled":true}""",
                    Utf8NoBom,
                    "application/json"),
            });
        });

        var service = CreateDirectService(Path.GetTempPath(), new FeedbackSettingsData(), handler);

        // 未配置时直接返回失败，不发 HTTP 请求
        var unconfigured = await service.TestEndpointAsync();
        Assert.False(unconfigured.IsReachable);
        Assert.Null(capturedUri);

        // 传入非法候选地址直接校验拒绝
        var badCandidate = await service.TestEndpointAsync("http://remote.example.com");
        Assert.False(badCandidate.IsReachable);
        Assert.Equal("远程服务器地址必须使用 HTTPS 协议", badCandidate.Message);
        Assert.Null(capturedUri);

        // 传入合法本地地址探测成功
        var ok = await service.TestEndpointAsync("http://127.0.0.1:8787/");
        Assert.True(ok.IsReachable, ok.Message);
        Assert.Equal("http://127.0.0.1:8787/api/v1/health", capturedUri?.ToString());
        Assert.False(string.IsNullOrWhiteSpace(capturedVersion));
        Assert.Equal("serial-tool-intake", ok.ServiceName);
        Assert.Equal(SubmissionUploadLimits.DefaultMaxUploadBytes, ok.MaxUploadBytes);

        // 超时映射
        var timeoutHandler = new StubHttpMessageHandler(async (_, ct) =>
        {
            await Task.Delay(TimeSpan.FromSeconds(5), ct);
            return new HttpResponseMessage(HttpStatusCode.OK);
        });
        var timeoutService = CreateDirectService(
            Path.GetTempPath(),
            new FeedbackSettingsData { SubmissionEndpointUrl = "https://slow.example.workers.dev" },
            timeoutHandler,
            healthTimeout: TimeSpan.FromMilliseconds(50));
        var timedOut = await timeoutService.TestEndpointAsync();
        Assert.False(timedOut.IsReachable);
        Assert.Contains("超时", timedOut.Message);

        // DNS 与 TLS 异常映射
        var dnsService = CreateDirectService(
            Path.GetTempPath(),
            new FeedbackSettingsData { SubmissionEndpointUrl = "https://missing.example.workers.dev" },
            new StubHttpMessageHandler((_, _) => throw new HttpRequestException(HttpRequestError.NameResolutionError, "No such host")));
        var dnsRes = await dnsService.TestEndpointAsync();
        Assert.False(dnsRes.IsReachable);
        Assert.Contains("域名", dnsRes.Message);

        var tlsService = CreateDirectService(
            Path.GetTempPath(),
            new FeedbackSettingsData { SubmissionEndpointUrl = "https://badtls.example.workers.dev" },
            new StubHttpMessageHandler((_, _) => throw new HttpRequestException("TLS failed", new AuthenticationException("cert invalid"))));
        var tlsRes = await tlsService.TestEndpointAsync();
        Assert.False(tlsRes.IsReachable);
        Assert.Contains("证书", tlsRes.Message);

        var connService = CreateDirectService(
            Path.GetTempPath(),
            new FeedbackSettingsData { SubmissionEndpointUrl = "http://127.0.0.1:19999" },
            new StubHttpMessageHandler((_, _) => throw new HttpRequestException("Refused", new SocketException((int)SocketError.ConnectionRefused))));
        var connRes = await connService.TestEndpointAsync();
        Assert.False(connRes.IsReachable);
        Assert.Contains("无法连接", connRes.Message);
    }

    // ==================== DirectSubmission: Logs Multipart Upload ====================

    [Fact]
    public async Task DiagnosticSupportService_SubmitLogsDirectAsync_MultipartWireContractRedactionAndCleanup()
    {
        var tempRoot = Path.Combine(Path.GetTempPath(), $"SerialToolDirectLogTest_{Guid.NewGuid():N}");
        var appDir = Path.Combine(tempRoot, "Logs", "app");
        var crashDir = Path.Combine(tempRoot, "Logs", "crash");
        Directory.CreateDirectory(appDir);
        Directory.CreateDirectory(crashDir);

        try
        {
            File.WriteAllText(
                Path.Combine(appDir, "app_20261210.log"),
                "[2026-12-10 10:00:00.000] [INFO] 机器 DEV-BOX-99 用户 C:\\Users\\Alice\\SerialTool\\ SSH alice@192.168.1.77:22\r\n",
                Utf8NoBom);

            var fixedNow = new DateTime(2026, 12, 10, 12, 0, 0, DateTimeKind.Utc);
            var settings = new FeedbackSettingsData();

            string? capturedUrl = null;
            string? capturedVersionHeader = null;
            string? capturedAppKeyHeader = null;
            string? capturedMetadataJson = null;
            string? capturedBundleFileName = null;
            string? capturedBundleContentType = null;
            byte[]? capturedBundleBytes = null;

            var handler = new StubHttpMessageHandler(async (req, ct) =>
            {
                capturedUrl = req.RequestUri?.ToString();
                capturedVersionHeader = req.Headers.TryGetValues(DirectSubmissionProtocol.AppVersionHeader, out var v) ? v.FirstOrDefault() : null;
                capturedAppKeyHeader = req.Headers.TryGetValues(DirectSubmissionProtocol.AppKeyHeader, out var k) ? k.FirstOrDefault() : null;

                var multipart = Assert.IsType<MultipartFormDataContent>(req.Content);
                foreach (var part in multipart)
                {
                    var name = part.Headers.ContentDisposition?.Name?.Trim('"');
                    if (name == "metadata")
                    {
                        capturedMetadataJson = await part.ReadAsStringAsync(ct);
                    }
                    else if (name == "bundle")
                    {
                        capturedBundleFileName = part.Headers.ContentDisposition?.FileName?.Trim('"');
                        capturedBundleContentType = part.Headers.ContentType?.MediaType;
                        capturedBundleBytes = await part.ReadAsByteArrayAsync(ct);
                    }
                }

                return new HttpResponseMessage(HttpStatusCode.Created)
                {
                    Content = new StringContent(
                        """{"ok":true,"submissionId":"LOG-20261210-ABCDEF","issueNumber":108,"bundleUploaded":true,"message":"诊断日志已提交成功，开发者将尽快排查！"}""",
                        Utf8NoBom,
                        "application/json"),
                };
            });

            var service = CreateDirectService(
                tempRoot: tempRoot,
                settings: settings,
                handler: handler,
                builtInEndpointUrl: "https://intake.example.workers.dev/",
                builtInAppKey: "app-secret-key-01",
                utcNow: () => fixedNow,
                redactionOptions: new PrivacyRedactionOptions("DEV-BOX-99", "Alice", @"C:\Users\Alice\SerialTool"));

            var draft = new LogSubmissionDraft(
                Title: "连接 192.168.1.77 异常",
                ProblemDescription: "目录 C:\\Users\\Alice\\SerialTool 报错",
                ReproductionSteps: "登录 ssh://alice@192.168.1.77:22",
                RedactPrivacy: true,
                IncludeAppLogs: true,
                IncludeCrashLogs: true,
                IncludeCrashDumps: false,
                IncludeSessionLogs: false,
                SelectedSessionLogPaths: Array.Empty<string>());

            var beforeTempDirs = Directory.GetDirectories(Path.GetTempPath(), "SerialTool_Upload_*").Length;
            var result = await service.SubmitLogsDirectAsync(draft, SampleEnv("SSH alice@192.168.1.77:22"));
            var afterTempDirs = Directory.GetDirectories(Path.GetTempPath(), "SerialTool_Upload_*").Length;

            Assert.True(result.Success, result.Message);
            Assert.Equal("LOG-20261210-ABCDEF", result.SubmissionId);
            Assert.Equal(108, result.IssueNumber);
            Assert.True(result.BundleUploaded);
            Assert.Equal(201, result.HttpStatusCode);

            // 验证请求路由与头
            Assert.Equal("https://intake.example.workers.dev/api/v1/logs", capturedUrl);
            Assert.Equal("1.7.5", capturedVersionHeader);
            Assert.Equal("app-secret-key-01", capturedAppKeyHeader);

            // 验证 metadata JSON 协议与隐私脱敏
            Assert.False(string.IsNullOrWhiteSpace(capturedMetadataJson));
            using (var doc = JsonDocument.Parse(capturedMetadataJson!))
            {
                var root = doc.RootElement;
                Assert.Matches(@"^LOG-20261210-[0-9A-F]{6}$", root.GetProperty("submissionId").GetString()!);
                Assert.DoesNotContain("192.168.1.77", root.GetProperty("title").GetString()!);
                Assert.DoesNotContain("Alice", root.GetProperty("problemDescription").GetString()!);
                Assert.DoesNotContain("192.168.1.77", root.GetProperty("reproductionSteps").GetString()!);
                Assert.True(root.GetProperty("redacted").GetBoolean());
                Assert.True(root.GetProperty("redactionCount").GetInt32() > 0);
                Assert.Equal(3, root.GetProperty("packagedFileCount").GetInt32()); // README_SUMMARY + environment + app_20261210.log
                Assert.EndsWith(".zip", root.GetProperty("bundleFileName").GetString()!);
                var metadataMarkdown = root.GetProperty("markdown").GetString()!;
                Assert.DoesNotContain("DEV-BOX-99", metadataMarkdown);
                Assert.DoesNotContain("拖拽上传", metadataMarkdown);
                Assert.DoesNotContain("GitHub Issue 编辑框", metadataMarkdown);
            }

            // 验证 ZIP 诊断包魔数与内容
            Assert.NotNull(capturedBundleBytes);
            Assert.Equal("application/zip", capturedBundleContentType);
            Assert.EndsWith(".zip", capturedBundleFileName);
            Assert.True(capturedBundleBytes!.Length >= 4);
            Assert.Equal((byte)'P', capturedBundleBytes[0]);
            Assert.Equal((byte)'K', capturedBundleBytes[1]);
            Assert.Equal((byte)0x03, capturedBundleBytes[2]);
            Assert.Equal((byte)0x04, capturedBundleBytes[3]);

            using (var ms = new MemoryStream(capturedBundleBytes))
            using (var archive = new ZipArchive(ms, ZipArchiveMode.Read))
            {
                var summaryText = ReadZipEntryText(archive, "README_SUMMARY.md");
                Assert.DoesNotContain("拖拽上传", summaryText);
                Assert.DoesNotContain("GitHub Issue 编辑框", summaryText);
                Assert.NotNull(archive.GetEntry("environment.txt"));
                var appText = ReadZipEntryText(archive, "app_logs/app_20261210.log");
                Assert.DoesNotContain("DEV-BOX-99", appText);
                Assert.DoesNotContain("Alice", appText);
                Assert.DoesNotContain("192.168.1.77", appText);
            }

            // 验证临时上传目录已被清理
            Assert.Equal(beforeTempDirs, afterTempDirs);
        }
        finally
        {
            TryCleanupDirectory(tempRoot);
        }
    }

    [Fact]
    public async Task DiagnosticSupportService_SubmitLogsDirectAsync_UnconfiguredOversizedAndAppKeyIsolation()
    {
        var tempRoot = Path.Combine(Path.GetTempPath(), $"SerialToolDirectLogEdge_{Guid.NewGuid():N}");
        var appDir = Path.Combine(tempRoot, "Logs", "app");
        var crashDir = Path.Combine(tempRoot, "Logs", "crash");
        Directory.CreateDirectory(appDir);
        Directory.CreateDirectory(crashDir);

        try
        {
            File.WriteAllText(Path.Combine(appDir, "app_20261210.log"), new string('A', 4096), Utf8NoBom);
            var draft = new LogSubmissionDraft("测试", "内容", "", true, true, false, false, false, Array.Empty<string>());

            // 1. 未配置地址 -> 返回指定提示且不发请求
            var callCount = 0;
            var noEndpointService = CreateDirectService(
                tempRoot,
                new FeedbackSettingsData(),
                new StubHttpMessageHandler((_, _) => { callCount++; return Task.FromResult(new HttpResponseMessage(HttpStatusCode.OK)); }));
            var noEndpointRes = await noEndpointService.SubmitLogsDirectAsync(draft, SampleEnv());
            Assert.False(noEndpointRes.Success);
            Assert.Equal(0, noEndpointRes.HttpStatusCode);
            Assert.Equal("尚未配置提交服务器地址，请先填写服务器地址或使用离线导出诊断包", noEndpointRes.Message);
            Assert.Equal(0, callCount);

            // 2. 超过大小上限 -> 客户端拦截提示取消 .dmp 或离线导出，不发请求
            var oversizedService = CreateDirectService(
                tempRoot,
                new FeedbackSettingsData { SubmissionEndpointUrl = "https://intake.example.workers.dev" },
                new StubHttpMessageHandler((_, _) => { callCount++; return Task.FromResult(new HttpResponseMessage(HttpStatusCode.OK)); }),
                maxUploadBytes: 64);
            var oversizedRes = await oversizedService.SubmitLogsDirectAsync(draft, SampleEnv());
            Assert.False(oversizedRes.Success);
            Assert.Equal(0, oversizedRes.HttpStatusCode);
            Assert.Contains(".dmp", oversizedRes.Message);
            Assert.Contains("离线导出", oversizedRes.Message);
            Assert.Equal(0, callCount);

            // 3. 安全隔离：自定义第三方地址不得携带内置官方 AppKey
            string? leakedAppKey = null;
            var isolationService = CreateDirectService(
                tempRoot,
                new FeedbackSettingsData { SubmissionEndpointUrl = "https://thirdparty.example.com" },
                new StubHttpMessageHandler((req, _) =>
                {
                    leakedAppKey = req.Headers.TryGetValues(DirectSubmissionProtocol.AppKeyHeader, out var vals)
                        ? vals.FirstOrDefault()
                        : null;
                    return Task.FromResult(new HttpResponseMessage(HttpStatusCode.Created)
                    {
                        Content = new StringContent("""{"ok":true,"submissionId":"LOG-1","issueNumber":1,"bundleUploaded":true,"message":"ok"}""", Utf8NoBom, "application/json"),
                    });
                }),
                builtInEndpointUrl: "https://official.example.workers.dev",
                builtInAppKey: "official-only-secret");
            var isoRes = await isolationService.SubmitLogsDirectAsync(draft, SampleEnv());
            Assert.True(isoRes.Success);
            Assert.Null(leakedAppKey);
        }
        finally
        {
            TryCleanupDirectory(tempRoot);
        }
    }

    // ==================== DirectSubmission: Feedback JSON Upload ====================

    [Fact]
    public async Task DiagnosticSupportService_SubmitFeedbackDirectAsync_JsonContractValidationAndErrors()
    {
        var settings = new FeedbackSettingsData
        {
            SubmissionEndpointUrl = "https://intake.example.workers.dev",
            SubmissionAppKey = "custom-client-key",
        };

        string? capturedUrl = null;
        string? capturedMediaType = null;
        string? capturedBody = null;
        string? capturedAppKey = null;

        var handler = new StubHttpMessageHandler(async (req, ct) =>
        {
            capturedUrl = req.RequestUri?.ToString();
            capturedMediaType = req.Content?.Headers.ContentType?.MediaType;
            capturedBody = req.Content is not null ? await req.Content.ReadAsStringAsync(ct) : null;
            capturedAppKey = req.Headers.TryGetValues(DirectSubmissionProtocol.AppKeyHeader, out var vals) ? vals.FirstOrDefault() : null;
            return new HttpResponseMessage(HttpStatusCode.Created)
            {
                Content = new StringContent(
                    """{"ok":true,"submissionId":"FB-20261210-998877","issueNumber":55,"bundleUploaded":false,"message":"意见反馈已提交成功，感谢你的建议！"}""",
                    Utf8NoBom,
                    "application/json"),
            };
        });

        var service = CreateDirectService(Path.GetTempPath(), settings, handler);

        // 1. 标题与说明均为空 -> 客户端拦截
        var emptyRes = await service.SubmitFeedbackDirectAsync(
            new FeedbackDraft(FeedbackCategory.Other, "   ", "", "", true),
            SampleEnv());
        Assert.False(emptyRes.Success);
        Assert.Equal(0, emptyRes.HttpStatusCode);
        Assert.Null(capturedUrl);

        // 2. 正常提交并校验 JSON 字段与隐私脱敏
        var okRes = await service.SubmitFeedbackDirectAsync(
            new FeedbackDraft(
                Category: FeedbackCategory.UiUxImprovement,
                Title: "优化连接 192.168.1.99 提示",
                Description: "建议在状态栏显示密码 password=topsecret 脱敏状态",
                ExpectedOutcome: "体验更顺畅",
                IncludeEnvironmentInfo: true),
            SampleEnv("TCP 192.168.1.99:9000"));

        Assert.True(okRes.Success, okRes.Message);
        Assert.Equal("FB-20261210-998877", okRes.SubmissionId);
        Assert.Equal(55, okRes.IssueNumber);
        Assert.False(okRes.BundleUploaded);
        Assert.Equal(201, okRes.HttpStatusCode);
        Assert.Equal("https://intake.example.workers.dev/api/v1/feedback", capturedUrl);
        Assert.Equal("application/json", capturedMediaType);
        Assert.Equal("custom-client-key", capturedAppKey);

        Assert.False(string.IsNullOrWhiteSpace(capturedBody));
        using (var doc = JsonDocument.Parse(capturedBody!))
        {
            var root = doc.RootElement;
            Assert.Equal("UiUxImprovement", root.GetProperty("category").GetString());
            Assert.Equal("界面与体验", root.GetProperty("categoryLabel").GetString());
            Assert.Contains("ui/ux", root.GetProperty("labels").EnumerateArray().Select(e => e.GetString()));
            Assert.DoesNotContain("192.168.1.99", root.GetProperty("title").GetString()!);
            Assert.DoesNotContain("topsecret", root.GetProperty("description").GetString()!);
            Assert.DoesNotContain("192.168.1.99", root.GetProperty("markdown").GetString()!);
            Assert.True(root.GetProperty("includeEnvironmentInfo").GetBoolean());
            Assert.Equal("1.7.5", root.GetProperty("appVersion").GetString());
            Assert.Equal("Microsoft Windows NT 10.0.22631.0", root.GetProperty("osVersion").GetString());
        }

        // 2b. 关闭附带脱敏环境信息时，线协议 osVersion 必须为空且 markdown 不包含运行环境节
        capturedBody = null;
        var noEnvRes = await service.SubmitFeedbackDirectAsync(
            new FeedbackDraft(
                Category: FeedbackCategory.FeatureSuggestion,
                Title: "纯文字建议",
                Description: "不附带任何系统环境信息",
                ExpectedOutcome: "",
                IncludeEnvironmentInfo: false),
            SampleEnv());
        Assert.True(noEnvRes.Success, noEnvRes.Message);
        Assert.False(string.IsNullOrWhiteSpace(capturedBody));
        using (var doc = JsonDocument.Parse(capturedBody!))
        {
            var root = doc.RootElement;
            Assert.False(root.GetProperty("includeEnvironmentInfo").GetBoolean());
            Assert.Equal(string.Empty, root.GetProperty("osVersion").GetString());
            Assert.DoesNotContain("## 运行环境", root.GetProperty("markdown").GetString()!);
            Assert.DoesNotContain("Windows NT", root.GetProperty("markdown").GetString()!);
        }

        // 3. 超大反馈文本（>128KB）客户端拦截
        var hugeRes = await service.SubmitFeedbackDirectAsync(
            new FeedbackDraft(FeedbackCategory.BugReport, "超长", new string('x', 140_000), "", false),
            SampleEnv());
        Assert.False(hugeRes.Success);
        Assert.Equal(0, hugeRes.HttpStatusCode);
        Assert.Contains("128 KB", hugeRes.Message);

        // 4. 服务端限流 429 与取消处理
        var rateLimitedService = CreateDirectService(
            Path.GetTempPath(),
            settings,
            new StubHttpMessageHandler((_, _) => Task.FromResult(new HttpResponseMessage((HttpStatusCode)429)
            {
                Content = new StringContent("""{"ok":false,"error":"rate_limited","message":"提交过于频繁，请稍后再试"}""", Utf8NoBom, "application/json"),
            })));
        var rlRes = await rateLimitedService.SubmitFeedbackDirectAsync(
            new FeedbackDraft(FeedbackCategory.FeatureSuggestion, "建议", "内容", "", false),
            SampleEnv());
        Assert.False(rlRes.Success);
        Assert.Equal(429, rlRes.HttpStatusCode);
        Assert.Equal("提交过于频繁，请稍后再试", rlRes.Message);
        Assert.Equal("rate_limited", rlRes.ErrorDetail);

        using var cts = new CancellationTokenSource();
        cts.Cancel();
        var canceledRes = await service.SubmitFeedbackDirectAsync(
            new FeedbackDraft(FeedbackCategory.FeatureSuggestion, "建议", "内容", "", false),
            SampleEnv(),
            cts.Token);
        Assert.False(canceledRes.Success);
        Assert.Contains("已取消", canceledRes.Message);

        // 5. 未配置服务器地址 -> 返回未配置提示且不发请求
        var unconfiguredFb = CreateDirectService(
            Path.GetTempPath(),
            new FeedbackSettingsData(),
            new StubHttpMessageHandler((_, _) => throw new InvalidOperationException("Should not invoke HTTP")));
        var unconfRes = await unconfiguredFb.SubmitFeedbackDirectAsync(
            new FeedbackDraft(FeedbackCategory.BugReport, "标题", "描述", "", false),
            SampleEnv());
        Assert.False(unconfRes.Success);
        Assert.Equal(0, unconfRes.HttpStatusCode);
        Assert.Contains("尚未配置提交服务器地址", unconfRes.Message);
    }

    [Fact]
    public async Task DiagnosticSupportService_SubmitLogsDirectAsync_ErrorTimeoutCancelStillCleansTempFiles()
    {
        var tempRoot = Path.Combine(Path.GetTempPath(), $"SerialToolDirectLogErr_{Guid.NewGuid():N}");
        var appDir = Path.Combine(tempRoot, "Logs", "app");
        var crashDir = Path.Combine(tempRoot, "Logs", "crash");
        Directory.CreateDirectory(appDir);
        Directory.CreateDirectory(crashDir);

        try
        {
            File.WriteAllText(Path.Combine(appDir, "app_20261210.log"), "[INFO] sample log\r\n", Utf8NoBom);
            var draft = new LogSubmissionDraft("异常", "描述", "", true, true, false, false, false, Array.Empty<string>());
            var settings = new FeedbackSettingsData { SubmissionEndpointUrl = "https://intake.example.workers.dev" };
            var beforeTempDirs = Directory.GetDirectories(Path.GetTempPath(), "SerialTool_Upload_*").Length;

            // 1. 服务端返回 503
            var s503 = CreateDirectService(
                tempRoot,
                settings,
                new StubHttpMessageHandler((_, _) => Task.FromResult(new HttpResponseMessage(HttpStatusCode.ServiceUnavailable)
                {
                    Content = new StringContent("""{"ok":false,"error":"not_configured","message":"服务端尚未配置 GitHub Token"}""", Utf8NoBom, "application/json"),
                })));
            var r503 = await s503.SubmitLogsDirectAsync(draft, SampleEnv());
            Assert.False(r503.Success);
            Assert.Equal(503, r503.HttpStatusCode);
            Assert.Equal("服务端尚未配置 GitHub Token", r503.Message);

            // 2. 上传超时
            var sTimeout = CreateDirectService(
                tempRoot,
                settings,
                new StubHttpMessageHandler(async (_, ct) =>
                {
                    await Task.Delay(TimeSpan.FromSeconds(5), ct);
                    return new HttpResponseMessage(HttpStatusCode.Created);
                }),
                logSubmitTimeout: TimeSpan.FromMilliseconds(50));
            var rTimeout = await sTimeout.SubmitLogsDirectAsync(draft, SampleEnv());
            Assert.False(rTimeout.Success);
            Assert.Equal(0, rTimeout.HttpStatusCode);
            Assert.Contains("超时", rTimeout.Message);
            Assert.Equal("timeout", rTimeout.ErrorDetail);

            // 3. 用户主动取消
            using var cts = new CancellationTokenSource();
            cts.Cancel();
            var rCancel = await s503.SubmitLogsDirectAsync(draft, SampleEnv(), cts.Token);
            Assert.False(rCancel.Success);
            Assert.Contains("已取消", rCancel.Message);

            // 4. 确认所有失败路径均已清理临时上传目录
            var afterTempDirs = Directory.GetDirectories(Path.GetTempPath(), "SerialTool_Upload_*").Length;
            Assert.Equal(beforeTempDirs, afterTempDirs);
        }
        finally
        {
            TryCleanupDirectory(tempRoot);
        }
    }

    private static DiagnosticSupportService CreateDirectService(
        string tempRoot,
        FeedbackSettingsData settings,
        HttpMessageHandler handler,
        string? builtInEndpointUrl = null,
        string? builtInAppKey = null,
        IReadOnlyDictionary<string, string?>? envVars = null,
        Func<DateTime>? utcNow = null,
        PrivacyRedactionOptions? redactionOptions = null,
        TimeSpan? healthTimeout = null,
        TimeSpan? feedbackSubmitTimeout = null,
        TimeSpan? logSubmitTimeout = null,
        long? maxUploadBytes = null)
    {
        var appDir = Path.Combine(tempRoot, "Logs", "app");
        var crashDir = Path.Combine(tempRoot, "Logs", "crash");
        var exportDir = Path.Combine(tempRoot, "Logs", "diagnostics");

        return new DiagnosticSupportService(
            appLogDir: appDir,
            crashLogDir: crashDir,
            sessionLogDirs: Array.Empty<string>(),
            loadSettings: () => new FeedbackSettingsData
            {
                LastAcknowledgedCrashUtc = settings.LastAcknowledgedCrashUtc,
                PreferRedactPrivacy = settings.PreferRedactPrivacy,
                SubmissionEndpointUrl = settings.SubmissionEndpointUrl,
                SubmissionAppKey = settings.SubmissionAppKey,
            },
            saveSettings: updated =>
            {
                settings.LastAcknowledgedCrashUtc = updated.LastAcknowledgedCrashUtc;
                settings.PreferRedactPrivacy = updated.PreferRedactPrivacy;
                settings.SubmissionEndpointUrl = updated.SubmissionEndpointUrl;
                settings.SubmissionAppKey = updated.SubmissionAppKey;
            },
            utcNow: utcNow,
            flushAppLog: static () => { },
            redactionOptions: redactionOptions,
            defaultExportDir: exportDir,
            httpMessageHandler: handler,
            builtInEndpointUrl: builtInEndpointUrl,
            builtInAppKey: builtInAppKey,
            getEnvironmentVariable: envVars is null
                ? (static _ => null)
                : name => envVars.TryGetValue(name, out var val) ? val : null,
            healthTimeout: healthTimeout,
            feedbackSubmitTimeout: feedbackSubmitTimeout,
            logSubmitTimeout: logSubmitTimeout,
            maxUploadBytes: maxUploadBytes);
    }

    private static void TryCleanupDirectory(string path)
    {
        try
        {
            if (Directory.Exists(path))
                Directory.Delete(path, recursive: true);
        }
        catch
        {
            // 临时目录清理忽略
        }
    }

    private sealed class StubHttpMessageHandler(
        Func<HttpRequestMessage, CancellationToken, Task<HttpResponseMessage>> responder) : HttpMessageHandler
    {
        protected override Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken cancellationToken)
            => responder(request, cancellationToken);
    }
}
