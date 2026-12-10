using System.IO;
using System.IO.Compression;
using System.Text;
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
}
