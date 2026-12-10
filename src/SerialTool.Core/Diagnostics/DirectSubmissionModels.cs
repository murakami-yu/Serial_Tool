using System.Globalization;
using System.Net;
using System.Security.Cryptography;
using System.Text;
using System.Text.Encodings.Web;
using System.Text.Json;
using System.Text.Json.Serialization;

namespace SerialTool.Core.Diagnostics;

/// <summary>直传诊断日志与意见反馈的体积上限常量。</summary>
public static class SubmissionUploadLimits
{
    /// <summary>单次直传诊断压缩包（.zip）默认体积上限：12 MiB。</summary>
    public const long DefaultMaxUploadBytes = 12L * 1024 * 1024;

    /// <summary>意见反馈 JSON 负载上限：128 KiB（与中转服务端保持一致）。</summary>
    public const int MaxFeedbackPayloadBytes = 128 * 1024;
}

/// <summary>直传服务器基础地址校验与规范化器。</summary>
public static class DiagnosticEndpointValidator
{
    public const string RemoteHttpRejectedMessage = "远程服务器地址必须使用 HTTPS 协议";

    /// <summary>
    /// 校验并规范化提交服务器基础 URL：
    /// - 远程地址强制使用 <c>https://</c>；
    /// - 仅本地回环地址（<c>localhost</c> / <c>127.0.0.1</c> / <c>::1</c>）允许使用 <c>http://</c> 以便本机调试与测试；
    /// - 拒绝包含凭据（userinfo）、查询参数（?）、锚点（#）或控制/空白字符的地址，并去除末尾斜杠。
    /// </summary>
    public static bool TryNormalize(string? rawUrl, out string? normalizedBaseUrl, out string? errorMessage)
    {
        normalizedBaseUrl = null;
        errorMessage = null;

        if (string.IsNullOrWhiteSpace(rawUrl))
        {
            errorMessage = "请输入提交服务器地址。";
            return false;
        }

        var trimmed = rawUrl.Trim();
        for (var i = 0; i < trimmed.Length; i++)
        {
            var ch = trimmed[i];
            if (char.IsWhiteSpace(ch) || char.IsControl(ch))
            {
                errorMessage = "服务器地址不能包含空格或控制字符。";
                return false;
            }
        }

        if (trimmed.Contains('?') || trimmed.Contains('#'))
        {
            errorMessage = "服务器地址不允许包含查询参数（?）或锚点（#）。";
            return false;
        }

        if (!Uri.TryCreate(trimmed, UriKind.Absolute, out var uri))
        {
            errorMessage = "服务器地址格式无效，请输入完整的 HTTPS 地址（例如 https://example.workers.dev）。";
            return false;
        }

        var isHttps = string.Equals(uri.Scheme, Uri.UriSchemeHttps, StringComparison.OrdinalIgnoreCase);
        var isHttp = string.Equals(uri.Scheme, Uri.UriSchemeHttp, StringComparison.OrdinalIgnoreCase);
        if (!isHttps && !isHttp)
        {
            errorMessage = "仅支持 HTTPS 协议地址（本地调试允许 http://localhost 或 http://127.0.0.1）。";
            return false;
        }

        if (!string.IsNullOrEmpty(uri.UserInfo) || HasUserInfoDelimiterInAuthority(trimmed))
        {
            errorMessage = "服务器地址不允许包含用户名或密码凭据。";
            return false;
        }

        if (string.IsNullOrWhiteSpace(uri.Host)
            || uri.HostNameType == UriHostNameType.Unknown
            || uri.Port <= 0)
        {
            errorMessage = "服务器地址缺少有效的主机名或端口。";
            return false;
        }

        if (isHttp && !IsStrictLoopbackHost(uri))
        {
            errorMessage = RemoteHttpRejectedMessage;
            return false;
        }

        var authority = uri.GetLeftPart(UriPartial.Authority);
        var path = uri.AbsolutePath.TrimEnd('/');
        normalizedBaseUrl = string.IsNullOrEmpty(path) ? authority : authority + path;
        return true;
    }

    private static bool IsStrictLoopbackHost(Uri uri)
    {
        var dnsHost = uri.DnsSafeHost;
        if (string.Equals(dnsHost, "localhost", StringComparison.OrdinalIgnoreCase))
            return true;

        if (IPAddress.TryParse(dnsHost, out var ip))
            return ip.Equals(IPAddress.Loopback) || ip.Equals(IPAddress.IPv6Loopback);

        return false;
    }

    private static bool HasUserInfoDelimiterInAuthority(string rawUrl)
    {
        var schemeSep = rawUrl.IndexOf("://", StringComparison.Ordinal);
        if (schemeSep < 0)
            return false;

        var authorityStart = schemeSep + 3;
        var pathStart = rawUrl.IndexOf('/', authorityStart);
        var authorityEnd = pathStart >= 0 ? pathStart : rawUrl.Length;
        return rawUrl.AsSpan(authorityStart, authorityEnd - authorityStart).Contains('@');
    }
}

/// <summary>免登录直传日志或意见反馈的结果模型。</summary>
public sealed record DirectSubmissionResult(
    bool Success,
    string? SubmissionId,
    int? IssueNumber,
    bool BundleUploaded,
    int HttpStatusCode,
    string Message,
    string? ErrorDetail = null);

/// <summary>中转服务器健康检查结果（GET /api/v1/health）。</summary>
public sealed record EndpointHealthResult(
    bool IsReachable,
    string? ServiceName,
    string? ServiceVersion,
    long? MaxUploadBytes,
    string Message);

/// <summary>直传意见反馈的 JSON 请求体（POST /api/v1/feedback）。</summary>
public sealed record DirectFeedbackPayload(
    [property: JsonPropertyName("submissionId")] string SubmissionId,
    [property: JsonPropertyName("category")] string Category,
    [property: JsonPropertyName("categoryLabel")] string CategoryLabel,
    [property: JsonPropertyName("labels")] IReadOnlyList<string> Labels,
    [property: JsonPropertyName("title")] string Title,
    [property: JsonPropertyName("description")] string Description,
    [property: JsonPropertyName("expectedOutcome")] string ExpectedOutcome,
    [property: JsonPropertyName("includeEnvironmentInfo")] bool IncludeEnvironmentInfo,
    [property: JsonPropertyName("appVersion")] string AppVersion,
    [property: JsonPropertyName("osVersion")] string OsVersion,
    [property: JsonPropertyName("markdown")] string Markdown);

/// <summary>直传诊断日志的 multipart <c>metadata</c> JSON 字段（POST /api/v1/logs）。</summary>
public sealed record DirectLogMetadataPayload(
    [property: JsonPropertyName("submissionId")] string SubmissionId,
    [property: JsonPropertyName("title")] string Title,
    [property: JsonPropertyName("problemDescription")] string ProblemDescription,
    [property: JsonPropertyName("reproductionSteps")] string ReproductionSteps,
    [property: JsonPropertyName("appVersion")] string AppVersion,
    [property: JsonPropertyName("osVersion")] string OsVersion,
    [property: JsonPropertyName("redacted")] bool Redacted,
    [property: JsonPropertyName("redactionCount")] int RedactionCount,
    [property: JsonPropertyName("packagedFileCount")] int PackagedFileCount,
    [property: JsonPropertyName("bundleFileName")] string BundleFileName,
    [property: JsonPropertyName("markdown")] string Markdown);

/// <summary>
/// 免登录直传协议辅助类：负责提交编号生成、JSON 序列化选项，以及中转接口响应解析与错误文案映射。
/// 纯 C# 零外部依赖，供桌面服务与单元测试复用。
/// </summary>
public static class DirectSubmissionProtocol
{
    public const string HealthPath = "/api/v1/health";
    public const string FeedbackPath = "/api/v1/feedback";
    public const string LogsPath = "/api/v1/logs";

    public const string AppVersionHeader = "X-SerialTool-Version";
    public const string AppKeyHeader = "X-SerialTool-App-Key";

    private const int MaxErrorDetailLength = 240;
    private const int MaxServerMessageLength = 320;

    public static readonly JsonSerializerOptions JsonOptions = new()
    {
        PropertyNamingPolicy = JsonNamingPolicy.CamelCase,
        PropertyNameCaseInsensitive = true,
        WriteIndented = false,
        Encoder = JavaScriptEncoder.UnsafeRelaxedJsonEscaping,
    };

    /// <summary>
    /// 生成可读且碰撞极低的提交编号（如 <c>LOG-20261210-A1B2C3</c> 或 <c>FB-20261210-A1B2C3</c>）。
    /// </summary>
    public static string GenerateSubmissionId(string prefix, DateTime utcNow)
    {
        var cleanPrefix = SanitizePrefix(prefix);
        var normalizedUtc = utcNow.Kind switch
        {
            DateTimeKind.Utc => utcNow,
            DateTimeKind.Local => utcNow.ToUniversalTime(),
            _ => DateTime.SpecifyKind(utcNow, DateTimeKind.Utc),
        };

        var dateStamp = normalizedUtc.ToString("yyyyMMdd", CultureInfo.InvariantCulture);
        Span<byte> randomBytes = stackalloc byte[3];
        RandomNumberGenerator.Fill(randomBytes);
        var hex = Convert.ToHexString(randomBytes);
        return $"{cleanPrefix}-{dateStamp}-{hex}";
    }

    /// <summary>
    /// 解析 <c>POST /api/v1/logs</c> 或 <c>POST /api/v1/feedback</c> 的 HTTP 响应。
    /// </summary>
    public static DirectSubmissionResult ParseSubmissionResponse(
        int statusCode,
        string? responseBody,
        string fallbackSubmissionId)
    {
        var is2xx = statusCode is >= 200 and <= 299;
        var hasJson = TryParseJsonObject(
            responseBody,
            out var ok,
            out var submissionId,
            out var issueNumber,
            out var bundleUploaded,
            out var serverMessage,
            out var errorCode,
            out var errorDetail);

        var resolvedId = !string.IsNullOrWhiteSpace(submissionId)
            ? submissionId
            : (string.IsNullOrWhiteSpace(fallbackSubmissionId) ? null : fallbackSubmissionId.Trim());

        if (is2xx)
        {
            if (hasJson && ok == false)
            {
                var failMsg = !string.IsNullOrWhiteSpace(serverMessage)
                    ? serverMessage
                    : "服务器拒绝了本次提交，请稍后重试。";
                return new DirectSubmissionResult(
                    Success: false,
                    SubmissionId: resolvedId,
                    IssueNumber: issueNumber,
                    BundleUploaded: bundleUploaded ?? false,
                    HttpStatusCode: statusCode,
                    Message: failMsg,
                    ErrorDetail: CombineErrorDetail(errorCode, errorDetail));
            }

            if (hasJson && (ok == true || (errorCode is null && (submissionId is not null || issueNumber.HasValue || serverMessage is not null))))
            {
                var successMsg = !string.IsNullOrWhiteSpace(serverMessage)
                    ? serverMessage
                    : "提交成功！";
                return new DirectSubmissionResult(
                    Success: true,
                    SubmissionId: resolvedId,
                    IssueNumber: issueNumber,
                    BundleUploaded: bundleUploaded ?? false,
                    HttpStatusCode: statusCode,
                    Message: successMsg,
                    ErrorDetail: null);
            }

            return new DirectSubmissionResult(
                Success: false,
                SubmissionId: resolvedId,
                IssueNumber: null,
                BundleUploaded: false,
                HttpStatusCode: statusCode,
                Message: "服务器返回了非预期的响应格式，请确认提交服务器地址是否正确。",
                ErrorDetail: TruncateSnippet(responseBody, MaxErrorDetailLength));
        }

        var message = !string.IsNullOrWhiteSpace(serverMessage)
            ? serverMessage
            : MapSubmissionHttpStatusMessage(statusCode);
        var detail = hasJson
            ? CombineErrorDetail(errorCode, errorDetail)
            : TruncateSnippet(responseBody, MaxErrorDetailLength);

        return new DirectSubmissionResult(
            Success: false,
            SubmissionId: resolvedId,
            IssueNumber: issueNumber,
            BundleUploaded: bundleUploaded ?? false,
            HttpStatusCode: statusCode,
            Message: message,
            ErrorDetail: detail);
    }

    /// <summary>
    /// 解析 <c>GET /api/v1/health</c> 健康检查响应。
    /// </summary>
    public static EndpointHealthResult ParseHealthResponse(int statusCode, string? responseBody)
    {
        var is2xx = statusCode is >= 200 and <= 299;

        bool? ok = null;
        string? serviceName = null;
        string? serviceVersion = null;
        long? maxUploadBytes = null;
        bool? issuesEnabled = null;
        string? serverMessage = null;
        var hasJson = false;

        if (!string.IsNullOrWhiteSpace(responseBody))
        {
            try
            {
                using var doc = JsonDocument.Parse(responseBody);
                if (doc.RootElement.ValueKind == JsonValueKind.Object)
                {
                    hasJson = true;
                    foreach (var prop in doc.RootElement.EnumerateObject())
                    {
                        if (prop.Name.Equals("ok", StringComparison.OrdinalIgnoreCase) && prop.Value.ValueKind is JsonValueKind.True or JsonValueKind.False)
                            ok = prop.Value.GetBoolean();
                        else if (prop.Name.Equals("service", StringComparison.OrdinalIgnoreCase) && prop.Value.ValueKind == JsonValueKind.String)
                            serviceName = TrimOrNull(prop.Value.GetString(), 80);
                        else if (prop.Name.Equals("version", StringComparison.OrdinalIgnoreCase) && prop.Value.ValueKind == JsonValueKind.String)
                            serviceVersion = TrimOrNull(prop.Value.GetString(), 40);
                        else if (prop.Name.Equals("maxUploadBytes", StringComparison.OrdinalIgnoreCase) && prop.Value.ValueKind == JsonValueKind.Number && prop.Value.TryGetInt64(out var limit) && limit > 0)
                            maxUploadBytes = limit;
                        else if (prop.Name.Equals("issuesEnabled", StringComparison.OrdinalIgnoreCase) && prop.Value.ValueKind is JsonValueKind.True or JsonValueKind.False)
                            issuesEnabled = prop.Value.GetBoolean();
                        else if (prop.Name.Equals("message", StringComparison.OrdinalIgnoreCase) && prop.Value.ValueKind == JsonValueKind.String)
                            serverMessage = TrimOrNull(prop.Value.GetString(), MaxServerMessageLength);
                    }
                }
            }
            catch (JsonException)
            {
                hasJson = false;
            }
        }

        if (!is2xx)
        {
            var errMsg = !string.IsNullOrWhiteSpace(serverMessage)
                ? serverMessage
                : MapHealthHttpStatusMessage(statusCode);
            return new EndpointHealthResult(
                IsReachable: false,
                ServiceName: serviceName,
                ServiceVersion: serviceVersion,
                MaxUploadBytes: maxUploadBytes,
                Message: errMsg);
        }

        if (!hasJson || ok == false || (ok is null && serviceName is null))
        {
            var msg = ok == false && !string.IsNullOrWhiteSpace(serverMessage)
                ? serverMessage
                : "服务器返回了非预期的健康检查响应，请确认地址是否为 Serial Tool 接收服务。";
            return new EndpointHealthResult(
                IsReachable: false,
                ServiceName: serviceName,
                ServiceVersion: serviceVersion,
                MaxUploadBytes: maxUploadBytes,
                Message: msg);
        }

        var sb = new StringBuilder(96);
        sb.Append("连接成功");
        if (!string.IsNullOrWhiteSpace(serviceName))
        {
            sb.Append('（').Append(serviceName);
            if (!string.IsNullOrWhiteSpace(serviceVersion))
                sb.Append(" v").Append(serviceVersion);
            sb.Append('）');
        }
        else if (!string.IsNullOrWhiteSpace(serviceVersion))
        {
            sb.Append("（v").Append(serviceVersion).Append('）');
        }

        if (maxUploadBytes.HasValue)
            sb.Append("，单包上限 ").Append(DiagnosticReportBuilder.FormatFileSize(maxUploadBytes.Value));

        if (issuesEnabled == false)
            sb.Append("；服务端尚未配置 GitHub Token");

        return new EndpointHealthResult(
            IsReachable: true,
            ServiceName: serviceName,
            ServiceVersion: serviceVersion,
            MaxUploadBytes: maxUploadBytes,
            Message: sb.ToString());
    }

    private static bool TryParseJsonObject(
        string? responseBody,
        out bool? ok,
        out string? submissionId,
        out int? issueNumber,
        out bool? bundleUploaded,
        out string? serverMessage,
        out string? errorCode,
        out string? errorDetail)
    {
        ok = null;
        submissionId = null;
        issueNumber = null;
        bundleUploaded = null;
        serverMessage = null;
        errorCode = null;
        errorDetail = null;

        if (string.IsNullOrWhiteSpace(responseBody))
            return false;

        try
        {
            using var doc = JsonDocument.Parse(responseBody);
            if (doc.RootElement.ValueKind != JsonValueKind.Object)
                return false;

            foreach (var prop in doc.RootElement.EnumerateObject())
            {
                if (prop.Name.Equals("ok", StringComparison.OrdinalIgnoreCase) && prop.Value.ValueKind is JsonValueKind.True or JsonValueKind.False)
                    ok = prop.Value.GetBoolean();
                else if (prop.Name.Equals("submissionId", StringComparison.OrdinalIgnoreCase) && prop.Value.ValueKind == JsonValueKind.String)
                    submissionId = TrimOrNull(prop.Value.GetString(), 80);
                else if (prop.Name.Equals("issueNumber", StringComparison.OrdinalIgnoreCase) && prop.Value.ValueKind == JsonValueKind.Number && prop.Value.TryGetInt32(out var num) && num > 0)
                    issueNumber = num;
                else if (prop.Name.Equals("bundleUploaded", StringComparison.OrdinalIgnoreCase) && prop.Value.ValueKind is JsonValueKind.True or JsonValueKind.False)
                    bundleUploaded = prop.Value.GetBoolean();
                else if (prop.Name.Equals("message", StringComparison.OrdinalIgnoreCase) && prop.Value.ValueKind == JsonValueKind.String)
                    serverMessage = TrimOrNull(prop.Value.GetString(), MaxServerMessageLength);
                else if (prop.Name.Equals("error", StringComparison.OrdinalIgnoreCase) && prop.Value.ValueKind == JsonValueKind.String)
                    errorCode = TrimOrNull(prop.Value.GetString(), 80);
                else if ((prop.Name.Equals("errorDetail", StringComparison.OrdinalIgnoreCase) || prop.Name.Equals("detail", StringComparison.OrdinalIgnoreCase))
                    && prop.Value.ValueKind == JsonValueKind.String)
                    errorDetail = TrimOrNull(prop.Value.GetString(), MaxErrorDetailLength);
            }

            return true;
        }
        catch (JsonException)
        {
            return false;
        }
    }

    private static string MapSubmissionHttpStatusMessage(int statusCode) => statusCode switch
    {
        301 or 302 or 307 or 308 => $"服务器返回了重定向（HTTP {statusCode}），请填写最终的 HTTPS 接口地址。",
        400 => "提交内容格式无效（HTTP 400），请检查填写内容后重试。",
        401 or 403 => $"客户端密钥校验失败或服务器拒绝访问（HTTP {statusCode}）。",
        404 => "未找到提交接口（HTTP 404），请检查提交服务器地址是否正确。",
        405 => "服务器不支持当前请求方式（HTTP 405），请检查服务器地址。",
        413 => "提交内容体积超出服务器限制（HTTP 413），请取消勾选内存转储 (.dmp) 或改用离线导出。",
        429 => "提交过于频繁（HTTP 429），请稍后再试。",
        503 => "提交服务暂不可用或尚未完成服务端配置（HTTP 503），请稍后再试或使用离线导出。",
        >= 500 and <= 599 => $"服务器处理异常（HTTP {statusCode}），请稍后再试或使用离线导出。",
        _ => $"提交失败（HTTP {statusCode}）。",
    };

    private static string MapHealthHttpStatusMessage(int statusCode) => statusCode switch
    {
        301 or 302 or 307 or 308 => $"服务器返回了重定向（HTTP {statusCode}），请填写最终的 HTTPS 接口地址。",
        401 or 403 => $"服务器拒绝访问（HTTP {statusCode}）。",
        404 => "未找到健康检查接口（/api/v1/health，HTTP 404），请确认服务器地址是否正确。",
        >= 500 and <= 599 => $"服务器暂不可用（HTTP {statusCode}）。",
        _ => $"连接失败（HTTP {statusCode}）。",
    };

    private static string SanitizePrefix(string? prefix)
    {
        if (string.IsNullOrWhiteSpace(prefix))
            return "SUB";

        var sb = new StringBuilder(Math.Min(prefix.Length, 12));
        foreach (var ch in prefix.Trim())
        {
            if (char.IsAsciiLetterOrDigit(ch))
            {
                sb.Append(char.ToUpperInvariant(ch));
                if (sb.Length >= 12)
                    break;
            }
        }
        return sb.Length > 0 ? sb.ToString() : "SUB";
    }

    private static string? CombineErrorDetail(string? errorCode, string? errorDetail)
    {
        if (string.IsNullOrWhiteSpace(errorCode))
            return errorDetail;
        if (string.IsNullOrWhiteSpace(errorDetail))
            return errorCode;
        return $"{errorCode}: {errorDetail}";
    }

    private static string? TrimOrNull(string? value, int maxLen)
    {
        if (string.IsNullOrWhiteSpace(value))
            return null;
        var trimmed = value.Trim();
        return trimmed.Length <= maxLen ? trimmed : trimmed[..maxLen] + "…";
    }

    private static string? TruncateSnippet(string? value, int maxLen)
    {
        if (string.IsNullOrWhiteSpace(value))
            return null;
        var singleLine = value.Replace('\r', ' ').Replace('\n', ' ').Trim();
        return singleLine.Length <= maxLen ? singleLine : singleLine[..maxLen] + "…";
    }
}
