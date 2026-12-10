/**
 * SerialTool Serverless Intake Relay (Cloudflare Workers, pure ESM, zero runtime deps).
 *
 * Wire contract:
 *   - GET  /api/v1/health    Health & capabilities discovery
 *   - POST /api/v1/feedback  Zero-login user feedback -> GitHub Issue
 *   - POST /api/v1/logs      Zero-login multipart diagnostic .zip -> Private GitHub Archive + Issue
 */

export const SERVICE_NAME = "serial-tool-intake";
export const SERVICE_VERSION = "1.0.0";
export const DEFAULT_MAX_UPLOAD_BYTES = 12 * 1024 * 1024; // 12 MiB (12582912)
export const DEFAULT_MAX_FEEDBACK_BYTES = 128 * 1024; // 128 KiB (131072)
export const DEFAULT_MAX_METADATA_BYTES = 256 * 1024; // 256 KiB
export const MULTIPART_ENVELOPE_OVERHEAD_BYTES = 1024 * 1024; // 1 MiB allowance for multipart boundary + metadata
export const DEFAULT_RATE_LIMIT_PER_HOUR = 20;
export const DEFAULT_ISSUES_OWNER = "murakami-yu";
export const DEFAULT_ISSUES_REPO = "Serial_Tool";

const GITHUB_API_BASE = "https://api.github.com";
const GITHUB_API_VERSION = "2022-11-28";
const GITHUB_USER_AGENT = "SerialTool-Intake-Worker/1.0";
const MAX_ISSUE_TITLE_LENGTH = 200;
const MAX_ISSUE_BODY_LENGTH = 60000;
const RATE_LIMIT_WINDOW_MS = 3600_000;

/**
 * Constant-time UTF-8 string comparison without Node-only crypto APIs.
 * Avoids early exit on length or byte mismatch.
 */
export function constantTimeEqual(a, b) {
  const encoder = new TextEncoder();
  const bufA = encoder.encode(String(a ?? ""));
  const bufB = encoder.encode(String(b ?? ""));
  const maxLen = Math.max(bufA.length, bufB.length);
  let diff = bufA.length ^ bufB.length;
  for (let i = 0; i < maxLen; i++) {
    diff |= (bufA[i] ?? 0) ^ (bufB[i] ?? 0);
  }
  return diff === 0;
}

/**
 * Stack-safe chunked Base64 encoder for arbitrary Uint8Array sizes (including 12 MB+ bundles).
 * Uses chunks that are exact multiples of 3 bytes so intermediate chunks emit no '=' padding.
 */
export function encodeBase64(input) {
  const bytes = input instanceof Uint8Array ? input : new Uint8Array(input);
  if (bytes.byteLength === 0) {
    return "";
  }

  // 24576 = 3 * 8192: multiple of 3 -> intermediate btoa() chunks have zero padding.
  const CHUNK_SIZE = 24576;
  const SUB_CHUNK = 1024;
  const encodedChunks = [];

  for (let offset = 0; offset < bytes.byteLength; offset += CHUNK_SIZE) {
    const end = Math.min(offset + CHUNK_SIZE, bytes.byteLength);
    const subParts = [];
    for (let i = offset; i < end; i += SUB_CHUNK) {
      const sliceEnd = Math.min(i + SUB_CHUNK, end);
      let piece = "";
      for (let j = i; j < sliceEnd; j++) {
        piece += String.fromCharCode(bytes[j]);
      }
      subParts.push(piece);
    }
    encodedChunks.push(btoa(subParts.join("")));
  }

  return encodedChunks.join("");
}

/**
 * Validate ZIP magic bytes:
 * - PK\x03\x04 (local file header)
 * - PK\x05\x06 (empty archive end-of-central-directory record)
 */
export function isValidZipBytes(bytes) {
  if (!(bytes instanceof Uint8Array) || bytes.byteLength < 4) {
    return false;
  }
  const isLocalFileHeader =
    bytes[0] === 0x50 &&
    bytes[1] === 0x4b &&
    bytes[2] === 0x03 &&
    bytes[3] === 0x04;
  const isEmptyArchive =
    bytes[0] === 0x50 &&
    bytes[1] === 0x4b &&
    bytes[2] === 0x05 &&
    bytes[3] === 0x06;
  return isLocalFileHeader || isEmptyArchive;
}

/**
 * Strictly sanitize a single path segment to [A-Za-z0-9._-] with no traversal or leading dots.
 */
export function sanitizePathSegment(raw, fallback, maxLen = 64) {
  const str = typeof raw === "string" ? raw : "";
  const lastSegment = str.split(/[/\\]/).filter(Boolean).pop() ?? "";
  let cleaned = lastSegment
    .replace(/[^A-Za-z0-9._-]+/g, "_")
    .replace(/\.{2,}/g, "_")
    .replace(/^[._-]+|[._-]+$/g, "");

  if (cleaned.length > maxLen) {
    cleaned = cleaned.slice(0, maxLen).replace(/[._-]+$/g, "");
  }
  return cleaned || fallback;
}

/**
 * Strictly sanitize a diagnostic archive filename to [A-Za-z0-9._-] and force a single ".zip" suffix.
 */
export function sanitizeArchiveFileName(raw) {
  const str = typeof raw === "string" ? raw : "";
  const lastSegment = str.split(/[/\\]/).filter(Boolean).pop() ?? "";
  const withoutZipExt = lastSegment.replace(/\.zip$/i, "");
  const safeBase = sanitizePathSegment(withoutZipExt, "diagnostics", 80);
  return `${safeBase}.zip`;
}

/**
 * Sanitize GitHub Issue labels to safe characters (preserving e.g. "ui/ux", "diagnostic-log").
 */
export function sanitizeLabels(rawLabels, fallbackLabels = ["feedback"]) {
  const result = [];
  const seen = new Set();

  if (Array.isArray(rawLabels)) {
    for (const item of rawLabels) {
      if (typeof item !== "string") continue;
      const cleaned = item
        .trim()
        .replace(/[^A-Za-z0-9 _.:/-]+/g, "")
        .replace(/\s+/g, " ")
        .trim()
        .slice(0, 50);
      if (!cleaned) continue;
      const key = cleaned.toLowerCase();
      if (seen.has(key)) continue;
      seen.add(key);
      result.push(cleaned);
      if (result.length >= 10) break;
    }
  }

  return result.length > 0 ? result : [...fallbackLabels];
}

function trimOrEmpty(value) {
  return typeof value === "string" ? value.trim() : "";
}

function sanitizeInlineText(value, maxLen = 200) {
  if (typeof value !== "string") return "";
  return value
    .replace(/[\x00-\x1F\x7F]+/g, " ")
    .replace(/\s+/g, " ")
    .trim()
    .slice(0, maxLen);
}

function sanitizeCodeSpan(value, maxLen = 120) {
  return sanitizeInlineText(value, maxLen).replace(/`/g, "'");
}

function formatByteSize(bytes) {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}

function formatLimitLabel(bytes) {
  if (bytes >= 1024 * 1024) {
    const mb = bytes / (1024 * 1024);
    return Number.isInteger(mb) ? `${mb} MB` : `${mb.toFixed(1)} MB`;
  }
  if (bytes >= 1024) {
    return `${Math.round(bytes / 1024)} KB`;
  }
  return `${bytes} B`;
}

function parsePositiveInt(raw, fallback) {
  if (raw === undefined || raw === null || String(raw).trim() === "") {
    return fallback;
  }
  const num = Number(raw);
  if (!Number.isFinite(num) || num <= 0) {
    return fallback;
  }
  return Math.floor(num);
}

function generateSubmissionId(prefix, nowMs) {
  const d = new Date(nowMs);
  const yyyy = String(d.getUTCFullYear());
  const mm = String(d.getUTCMonth() + 1).padStart(2, "0");
  const dd = String(d.getUTCDate()).padStart(2, "0");
  const rand = new Uint8Array(4);
  globalThis.crypto.getRandomValues(rand);
  const hex = Array.from(rand, (b) => b.toString(16).padStart(2, "0"))
    .join("")
    .toUpperCase();
  return `${prefix}-${yyyy}${mm}${dd}-${hex}`;
}

function resolveSubmissionId(raw, prefix, nowMs) {
  const cleaned = sanitizeInlineText(raw, 64);
  return cleaned || generateSubmissionId(prefix, nowMs);
}

function getClientIp(request) {
  const cfIp = trimOrEmpty(request.headers.get("CF-Connecting-IP"));
  if (cfIp) return cfIp;
  const xff = trimOrEmpty(request.headers.get("X-Forwarded-For"));
  if (xff) {
    const first = xff.split(",")[0]?.trim();
    if (first) return first;
  }
  return "unknown";
}

function getCorsHeaders(env) {
  const allowOrigin = trimOrEmpty(env?.CORS_ALLOW_ORIGIN) || "*";
  return {
    "Access-Control-Allow-Origin": allowOrigin,
    "Access-Control-Allow-Methods": "GET, POST, OPTIONS",
    "Access-Control-Allow-Headers": "Content-Type, X-SerialTool-App-Key, X-SerialTool-Version",
    "Access-Control-Max-Age": "86400",
  };
}

function jsonResponse(body, status, env, extraHeaders = {}) {
  return new Response(JSON.stringify(body), {
    status,
    headers: {
      "Content-Type": "application/json; charset=utf-8",
      "Cache-Control": "no-store",
      "X-Content-Type-Options": "nosniff",
      ...getCorsHeaders(env),
      ...extraHeaders,
    },
  });
}

function resolveConfig(env) {
  const githubToken = trimOrEmpty(env?.GITHUB_TOKEN);
  const issuesOwner = trimOrEmpty(env?.ISSUES_OWNER) || DEFAULT_ISSUES_OWNER;
  const issuesRepo = trimOrEmpty(env?.ISSUES_REPO) || DEFAULT_ISSUES_REPO;
  const logRepoOwner = trimOrEmpty(env?.LOG_REPO_OWNER);
  const logRepoName = trimOrEmpty(env?.LOG_REPO_NAME);
  const logRepoBranch = trimOrEmpty(env?.LOG_REPO_BRANCH);
  const logIssueInMainRepo =
    trimOrEmpty(env?.LOG_ISSUE_IN_MAIN_REPO).toLowerCase() === "true";
  const appClientKey = trimOrEmpty(env?.APP_CLIENT_KEY);
  const maxUploadBytes = parsePositiveInt(env?.MAX_UPLOAD_BYTES, DEFAULT_MAX_UPLOAD_BYTES);
  const maxFeedbackBytes = parsePositiveInt(env?.MAX_FEEDBACK_BYTES, DEFAULT_MAX_FEEDBACK_BYTES);
  const rateLimitPerHour = parsePositiveInt(
    env?.RATE_LIMIT_PER_HOUR,
    DEFAULT_RATE_LIMIT_PER_HOUR
  );

  const logArchiveEnabled = Boolean(logRepoOwner && logRepoName);
  const issuesEnabled = Boolean(githubToken && issuesOwner && issuesRepo);

  return {
    githubToken,
    issuesOwner,
    issuesRepo,
    logRepoOwner,
    logRepoName,
    logRepoBranch,
    logIssueInMainRepo,
    appClientKey,
    maxUploadBytes,
    maxFeedbackBytes,
    rateLimitPerHour,
    logArchiveEnabled,
    issuesEnabled,
  };
}

/**
 * Creates a fixed-window per-IP rate limiter backed by Cloudflare Cache API
 * with graceful fallback to an isolated in-memory Map when Cache API is unavailable.
 */
export function createDefaultRateLimiter(cacheOverride = undefined) {
  const memoryBuckets = new Map();

  return async function checkRateLimit({ ip, limit, nowMs }) {
    const windowId = Math.floor(nowMs / RATE_LIMIT_WINDOW_MS);
    const retryAfterSeconds = Math.max(
      1,
      Math.ceil(((windowId + 1) * RATE_LIMIT_WINDOW_MS - nowMs) / 1000)
    );
    const bucketKey = `${windowId}:${ip}`;

    const cfCache =
      cacheOverride !== undefined
        ? cacheOverride
        : typeof globalThis.caches !== "undefined" &&
            globalThis.caches &&
            globalThis.caches.default
          ? globalThis.caches.default
          : null;

    if (cfCache) {
      try {
        const cacheUrl = `https://rate-limit.serial-tool.internal/v1/window/${windowId}/${encodeURIComponent(ip)}`;
        const cacheReq = new Request(cacheUrl, { method: "GET" });
        const existing = await cfCache.match(cacheReq);
        let count = 0;
        if (existing) {
          const parsed = await existing.json().catch(() => null);
          if (parsed && typeof parsed.count === "number" && Number.isFinite(parsed.count)) {
            count = parsed.count;
          }
        }
        if (count >= limit) {
          return { allowed: false, count, limit, retryAfterSeconds };
        }
        const nextCount = count + 1;
        const entry = new Response(JSON.stringify({ count: nextCount }), {
          status: 200,
          headers: {
            "Content-Type": "application/json",
            "Cache-Control": `public, max-age=${retryAfterSeconds}`,
          },
        });
        await cfCache.put(cacheReq, entry);
        return { allowed: true, count: nextCount, limit, retryAfterSeconds };
      } catch {
        // Fall through gracefully to in-memory counter if Cache API errors out.
      }
    }

    if (memoryBuckets.size > 1000) {
      const currentPrefix = `${windowId}:`;
      for (const key of memoryBuckets.keys()) {
        if (!key.startsWith(currentPrefix)) {
          memoryBuckets.delete(key);
        }
      }
    }

    const current = memoryBuckets.get(bucketKey) ?? 0;
    if (current >= limit) {
      return { allowed: false, count: current, limit, retryAfterSeconds };
    }
    const nextCount = current + 1;
    memoryBuckets.set(bucketKey, nextCount);
    return { allowed: true, count: nextCount, limit, retryAfterSeconds };
  };
}

async function readTextBodyWithLimit(request, maxBytes) {
  const contentLengthHeader = request.headers.get("Content-Length");
  if (contentLengthHeader !== null) {
    const declared = Number(contentLengthHeader);
    if (Number.isFinite(declared) && declared > maxBytes) {
      return { tooLarge: true, text: "" };
    }
  }

  if (!request.body) {
    const text = await request.text();
    const byteLen = new TextEncoder().encode(text).byteLength;
    if (byteLen > maxBytes) {
      return { tooLarge: true, text: "" };
    }
    return { tooLarge: false, text };
  }

  const reader = request.body.getReader();
  const chunks = [];
  let totalBytes = 0;

  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      if (!value) continue;
      totalBytes += value.byteLength;
      if (totalBytes > maxBytes) {
        await reader.cancel().catch(() => {});
        return { tooLarge: true, text: "" };
      }
      chunks.push(value);
    }
  } finally {
    reader.releaseLock();
  }

  const combined = new Uint8Array(totalBytes);
  let offset = 0;
  for (const chunk of chunks) {
    combined.set(chunk, offset);
    offset += chunk.byteLength;
  }

  return {
    tooLarge: false,
    text: new TextDecoder("utf-8").decode(combined),
  };
}

function truncateIssueBody(markdown) {
  if (markdown.length <= MAX_ISSUE_BODY_LENGTH) {
    return markdown;
  }
  const notice = "\n\n---\n> *(正文内容已因 GitHub Issue 字符上限自动截断)*";
  const cut = Math.max(0, MAX_ISSUE_BODY_LENGTH - notice.length);
  return `${markdown.slice(0, cut)}${notice}`;
}

function buildFeedbackIssueTitle(payload, submissionId) {
  const cleanTitle = sanitizeInlineText(payload.title, 160);
  const categoryLabel = sanitizeInlineText(payload.categoryLabel, 40);

  if (cleanTitle) {
    if (cleanTitle.startsWith("[")) {
      return cleanTitle.slice(0, MAX_ISSUE_TITLE_LENGTH);
    }
    const prefix = categoryLabel ? `[${categoryLabel}] ` : "[意见反馈] ";
    return `${prefix}${cleanTitle}`.slice(0, MAX_ISSUE_TITLE_LENGTH);
  }

  const firstDescLine = sanitizeInlineText(
    String(payload.description ?? "").split(/\r?\n/).find((l) => l.trim().length > 0) ?? "",
    120
  );
  const prefix = categoryLabel ? `[${categoryLabel}] ` : "[意见反馈] ";
  return `${prefix}${firstDescLine || submissionId}`.slice(0, MAX_ISSUE_TITLE_LENGTH);
}

function buildFeedbackIssueBody(payload, submissionId, fallbackVersion) {
  const appVersion =
    sanitizeCodeSpan(payload.appVersion, 64) ||
    sanitizeCodeSpan(fallbackVersion, 64) ||
    "unknown";
  const categoryLabel = sanitizeInlineText(payload.categoryLabel, 64);
  const category = sanitizeCodeSpan(payload.category, 64);
  const includeEnv = payload.includeEnvironmentInfo !== false;
  const osVersion = includeEnv ? sanitizeCodeSpan(payload.osVersion, 120) : "";

  const headerLines = [
    "> **SerialTool 意见反馈（自动免登录提交通道）**",
    `> - **Submission ID**: \`${sanitizeCodeSpan(submissionId, 64)}\``,
    `> - **应用版本**: \`${appVersion}\``,
  ];
  if (categoryLabel || category) {
    const catDisplay =
      categoryLabel && category
        ? `${categoryLabel} (\`${category}\`)`
        : categoryLabel || `\`${category}\``;
    headerLines.push(`> - **反馈分类**: ${catDisplay}`);
  }
  if (osVersion) {
    headerLines.push(`> - **系统环境**: \`${osVersion}\``);
  }

  const submittedMarkdown = trimOrEmpty(payload.markdown);
  let bodyContent = submittedMarkdown;
  if (!bodyContent) {
    const sections = [];
    const description = trimOrEmpty(payload.description);
    if (description) {
      sections.push(`## 反馈内容\n\n${description}`);
    }
    const expectedOutcome = trimOrEmpty(payload.expectedOutcome);
    if (expectedOutcome) {
      sections.push(`## 期望行为 / 建议方案\n\n${expectedOutcome}`);
    }
    bodyContent = sections.join("\n\n") || "（未提供补充描述）";
  }

  return truncateIssueBody(`${headerLines.join("\n")}\n\n${bodyContent}`);
}

function buildLogIssueTitle(metadata, submissionId) {
  const cleanTitle = sanitizeInlineText(metadata.title, 160);
  if (cleanTitle) {
    if (cleanTitle.startsWith("[")) {
      return cleanTitle.slice(0, MAX_ISSUE_TITLE_LENGTH);
    }
    return `[诊断日志] ${cleanTitle}`.slice(0, MAX_ISSUE_TITLE_LENGTH);
  }

  const firstDescLine = sanitizeInlineText(
    String(metadata.problemDescription ?? "")
      .split(/\r?\n/)
      .find((l) => l.trim().length > 0) ?? "",
    120
  );
  return `[诊断日志] ${firstDescLine || submissionId}`.slice(0, MAX_ISSUE_TITLE_LENGTH);
}

function buildLogIssueBody({
  metadata,
  submissionId,
  fallbackVersion,
  bundleByteLength,
  bundleUploaded,
  archiveFileName,
  archivePath,
  archiveHtmlUrl,
  logRepoFullName,
}) {
  const appVersion =
    sanitizeCodeSpan(metadata.appVersion, 64) ||
    sanitizeCodeSpan(fallbackVersion, 64) ||
    "unknown";
  const osVersion = sanitizeCodeSpan(metadata.osVersion, 120);

  const headerLines = [
    "> **SerialTool 诊断日志（自动免登录提交通道）**",
    `> - **Submission ID**: \`${sanitizeCodeSpan(submissionId, 64)}\``,
    `> - **应用版本**: \`${appVersion}\``,
  ];
  if (osVersion) {
    headerLines.push(`> - **系统环境**: \`${osVersion}\``);
  }
  if (typeof metadata.redacted === "boolean") {
    const redactionCount =
      typeof metadata.redactionCount === "number" && Number.isFinite(metadata.redactionCount)
        ? Math.max(0, Math.floor(metadata.redactionCount))
        : null;
    const redactionSummary = metadata.redacted
      ? redactionCount !== null
        ? `已开启（脱敏 ${redactionCount} 处）`
        : "已开启"
      : "已关闭";
    headerLines.push(`> - **隐私脱敏**: ${redactionSummary}`);
  }
  if (
    typeof metadata.packagedFileCount === "number" &&
    Number.isFinite(metadata.packagedFileCount)
  ) {
    headerLines.push(
      `> - **打包文件数**: ${Math.max(0, Math.floor(metadata.packagedFileCount))}`
    );
  }
  headerLines.push(`> - **诊断包体积**: ${formatByteSize(bundleByteLength)}`);

  if (bundleUploaded) {
    const archiveLabel = archiveFileName || archivePath || "diagnostics.zip";
    if (archiveHtmlUrl) {
      headerLines.push(
        `> - **私有归档诊断包**: [${archiveLabel}](${archiveHtmlUrl})（存储于 \`${logRepoFullName}\`，仅仓库所有者可访问）`
      );
    } else {
      headerLines.push(
        `> - **私有归档诊断包**: \`${logRepoFullName}/${archivePath}\`（仅仓库所有者可访问）`
      );
    }
  } else {
    headerLines.push(
      "> - **私有归档诊断包**: 未配置私有日志仓库，仅保存脱敏诊断摘要"
    );
  }

  const submittedMarkdown = trimOrEmpty(metadata.markdown);
  let bodyContent = submittedMarkdown;
  if (!bodyContent) {
    const sections = [];
    const problem = trimOrEmpty(metadata.problemDescription);
    if (problem) {
      sections.push(`## 问题描述\n\n${problem}`);
    }
    const repro = trimOrEmpty(metadata.reproductionSteps);
    if (repro) {
      sections.push(`## 复现步骤\n\n${repro}`);
    }
    bodyContent = sections.join("\n\n") || "（未提供补充文字描述）";
  }

  return truncateIssueBody(`${headerLines.join("\n")}\n\n${bodyContent}`);
}

function buildGitHubHeaders(githubToken) {
  return {
    Authorization: `Bearer ${githubToken}`,
    Accept: "application/vnd.github+json",
    "X-GitHub-Api-Version": GITHUB_API_VERSION,
    "User-Agent": GITHUB_USER_AGENT,
    "Content-Type": "application/json; charset=utf-8",
  };
}

async function createGitHubIssue({
  fetchImpl,
  githubToken,
  owner,
  repo,
  title,
  body,
  labels,
}) {
  const url = `${GITHUB_API_BASE}/repos/${encodeURIComponent(owner)}/${encodeURIComponent(repo)}/issues`;
  const resp = await fetchImpl(url, {
    method: "POST",
    headers: buildGitHubHeaders(githubToken),
    body: JSON.stringify({ title, body, labels }),
  });

  if (!resp.ok) {
    return { ok: false, status: resp.status, issueNumber: null };
  }

  const data = await resp.json().catch(() => null);
  const issueNumber = typeof data?.number === "number" ? data.number : null;
  return { ok: true, status: resp.status, issueNumber };
}

async function uploadBundleToGitHubRepo({
  fetchImpl,
  githubToken,
  owner,
  repo,
  branch,
  archivePath,
  submissionId,
  bundleBytes,
}) {
  const url = `${GITHUB_API_BASE}/repos/${encodeURIComponent(owner)}/${encodeURIComponent(repo)}/contents/${archivePath}`;
  const payload = {
    message: `chore(logs): archive diagnostic bundle ${submissionId}`,
    content: encodeBase64(bundleBytes),
  };
  if (branch) {
    payload.branch = branch;
  }

  const resp = await fetchImpl(url, {
    method: "PUT",
    headers: buildGitHubHeaders(githubToken),
    body: JSON.stringify(payload),
  });

  if (!resp.ok) {
    return { ok: false, status: resp.status, htmlUrl: null };
  }

  const data = await resp.json().catch(() => null);
  const htmlUrl = typeof data?.content?.html_url === "string" ? data.content.html_url : null;
  return { ok: true, status: resp.status, htmlUrl };
}

/**
 * Factory creating the Worker fetch handler with injectable dependencies
 * for deterministic Node.js unit testing without external frameworks.
 */
export function createHandler({
  fetchImpl = (...args) => globalThis.fetch(...args),
  nowFn = () => Date.now(),
  rateLimiter = null,
  cache = undefined,
} = {}) {
  const resolvedRateLimiter = rateLimiter ?? createDefaultRateLimiter(cache);

  async function enforceAuthAndRateLimit(request, env, ctx, cfg) {
    if (cfg.appClientKey) {
      const providedKey = request.headers.get("X-SerialTool-App-Key") ?? "";
      if (!constantTimeEqual(providedKey, cfg.appClientKey)) {
        return jsonResponse(
          {
            ok: false,
            error: "unauthorized",
            message: "客户端密钥校验失败",
          },
          401,
          env
        );
      }
    }

    const clientIp = getClientIp(request);
    const rateResult = await resolvedRateLimiter({
      ip: clientIp,
      limit: cfg.rateLimitPerHour,
      nowMs: nowFn(),
      request,
      env,
      ctx,
    });

    if (!rateResult?.allowed) {
      const retryAfter = String(Math.max(1, Number(rateResult?.retryAfterSeconds) || 60));
      return jsonResponse(
        {
          ok: false,
          error: "rate_limited",
          message: "提交过于频繁，请稍后再试",
        },
        429,
        env,
        { "Retry-After": retryAfter }
      );
    }

    return null;
  }

  async function handleHealth(env, cfg) {
    return jsonResponse(
      {
        ok: true,
        service: SERVICE_NAME,
        version: SERVICE_VERSION,
        maxUploadBytes: cfg.maxUploadBytes,
        logArchiveEnabled: cfg.logArchiveEnabled,
        issuesEnabled: cfg.issuesEnabled,
      },
      200,
      env
    );
  }

  async function handleFeedback(request, env, ctx, cfg) {
    const guardResponse = await enforceAuthAndRateLimit(request, env, ctx, cfg);
    if (guardResponse) return guardResponse;

    const { tooLarge, text } = await readTextBodyWithLimit(request, cfg.maxFeedbackBytes);
    if (tooLarge) {
      return jsonResponse(
        {
          ok: false,
          error: "payload_too_large",
          message: "反馈内容超过服务端大小限制",
        },
        413,
        env
      );
    }

    let payload;
    try {
      payload = JSON.parse(text);
    } catch {
      return jsonResponse(
        {
          ok: false,
          error: "invalid_json",
          message: "请求体必须为有效的 JSON 格式",
        },
        400,
        env
      );
    }

    if (!payload || typeof payload !== "object" || Array.isArray(payload)) {
      return jsonResponse(
        {
          ok: false,
          error: "invalid_json",
          message: "请求体必须为有效的 JSON 对象",
        },
        400,
        env
      );
    }

    const title = trimOrEmpty(payload.title);
    const description = trimOrEmpty(payload.description);
    if (!title && !description) {
      return jsonResponse(
        {
          ok: false,
          error: "invalid_payload",
          message: "请至少填写反馈标题或详细描述",
        },
        400,
        env
      );
    }

    if (!cfg.issuesEnabled) {
      return jsonResponse(
        {
          ok: false,
          error: "not_configured",
          message: "服务端尚未配置 GitHub Token",
        },
        503,
        env
      );
    }

    const submissionId = resolveSubmissionId(payload.submissionId, "FB", nowFn());
    const issueTitle = buildFeedbackIssueTitle(payload, submissionId);
    const issueLabels = sanitizeLabels(payload.labels, ["feedback"]);
    const issueBody = buildFeedbackIssueBody(
      payload,
      submissionId,
      request.headers.get("X-SerialTool-Version")
    );

    let issueResult;
    try {
      issueResult = await createGitHubIssue({
        fetchImpl,
        githubToken: cfg.githubToken,
        owner: cfg.issuesOwner,
        repo: cfg.issuesRepo,
        title: issueTitle,
        body: issueBody,
        labels: issueLabels,
      });
    } catch {
      return jsonResponse(
        {
          ok: false,
          error: "upstream_error",
          message: "意见反馈提交失败，请稍后重试",
        },
        502,
        env
      );
    }

    if (!issueResult.ok) {
      return jsonResponse(
        {
          ok: false,
          error: "upstream_error",
          message: "意见反馈提交失败，请稍后重试",
        },
        502,
        env
      );
    }

    return jsonResponse(
      {
        ok: true,
        submissionId,
        issueNumber: issueResult.issueNumber,
        bundleUploaded: false,
        message: "意见反馈已提交成功，感谢你的建议！",
      },
      201,
      env
    );
  }

  async function handleLogs(request, env, ctx, cfg) {
    const guardResponse = await enforceAuthAndRateLimit(request, env, ctx, cfg);
    if (guardResponse) return guardResponse;

    const contentType = request.headers.get("Content-Type") ?? "";
    if (!contentType.toLowerCase().includes("multipart/form-data")) {
      return jsonResponse(
        {
          ok: false,
          error: "invalid_content_type",
          message: "日志上传必须使用 multipart/form-data 格式",
        },
        400,
        env
      );
    }

    const maxLimitLabel = formatLimitLabel(cfg.maxUploadBytes);
    const contentLengthHeader = request.headers.get("Content-Length");
    if (contentLengthHeader !== null) {
      const declared = Number(contentLengthHeader);
      if (
        Number.isFinite(declared) &&
        declared > cfg.maxUploadBytes + MULTIPART_ENVELOPE_OVERHEAD_BYTES
      ) {
        return jsonResponse(
          {
            ok: false,
            error: "payload_too_large",
            message: `诊断包超过服务端 ${maxLimitLabel} 大小限制`,
          },
          413,
          env
        );
      }
    }

    let formData;
    try {
      formData = await request.formData();
    } catch {
      return jsonResponse(
        {
          ok: false,
          error: "invalid_multipart",
          message: "无法解析 multipart/form-data 请求",
        },
        400,
        env
      );
    }

    const metadataField = formData.get("metadata");
    if (metadataField === null || metadataField === undefined) {
      return jsonResponse(
        {
          ok: false,
          error: "invalid_metadata",
          message: "缺少有效的 metadata 元数据字段",
        },
        400,
        env
      );
    }

    let metadataText = "";
    if (typeof metadataField === "string") {
      if (new TextEncoder().encode(metadataField).byteLength > DEFAULT_MAX_METADATA_BYTES) {
        return jsonResponse(
          {
            ok: false,
            error: "payload_too_large",
            message: "元数据字段超过服务端大小限制",
          },
          413,
          env
        );
      }
      metadataText = metadataField;
    } else if (typeof metadataField.text === "function") {
      if (
        typeof metadataField.size === "number" &&
        metadataField.size > DEFAULT_MAX_METADATA_BYTES
      ) {
        return jsonResponse(
          {
            ok: false,
            error: "payload_too_large",
            message: "元数据字段超过服务端大小限制",
          },
          413,
          env
        );
      }
      metadataText = await metadataField.text();
      if (new TextEncoder().encode(metadataText).byteLength > DEFAULT_MAX_METADATA_BYTES) {
        return jsonResponse(
          {
            ok: false,
            error: "payload_too_large",
            message: "元数据字段超过服务端大小限制",
          },
          413,
          env
        );
      }
    } else {
      return jsonResponse(
        {
          ok: false,
          error: "invalid_metadata",
          message: "缺少有效的 metadata 元数据字段",
        },
        400,
        env
      );
    }

    let metadata;
    try {
      metadata = JSON.parse(metadataText);
    } catch {
      return jsonResponse(
        {
          ok: false,
          error: "invalid_metadata",
          message: "metadata 元数据必须为有效的 JSON 格式",
        },
        400,
        env
      );
    }

    if (!metadata || typeof metadata !== "object" || Array.isArray(metadata)) {
      return jsonResponse(
        {
          ok: false,
          error: "invalid_metadata",
          message: "metadata 元数据必须为有效的 JSON 对象",
        },
        400,
        env
      );
    }

    const bundleField = formData.get("bundle");
    if (
      !bundleField ||
      typeof bundleField === "string" ||
      typeof bundleField.arrayBuffer !== "function"
    ) {
      return jsonResponse(
        {
          ok: false,
          error: "invalid_bundle",
          message: "无效的 ZIP 诊断包文件",
        },
        400,
        env
      );
    }

    if (typeof bundleField.size === "number" && bundleField.size > cfg.maxUploadBytes) {
      return jsonResponse(
        {
          ok: false,
          error: "payload_too_large",
          message: `诊断包超过服务端 ${maxLimitLabel} 大小限制`,
        },
        413,
        env
      );
    }

    const bundleBytes = new Uint8Array(await bundleField.arrayBuffer());
    if (bundleBytes.byteLength > cfg.maxUploadBytes) {
      return jsonResponse(
        {
          ok: false,
          error: "payload_too_large",
          message: `诊断包超过服务端 ${maxLimitLabel} 大小限制`,
        },
        413,
        env
      );
    }

    if (!isValidZipBytes(bundleBytes)) {
      return jsonResponse(
        {
          ok: false,
          error: "invalid_bundle",
          message: "无效的 ZIP 诊断包文件",
        },
        400,
        env
      );
    }

    if (!cfg.githubToken) {
      return jsonResponse(
        {
          ok: false,
          error: "not_configured",
          message: "服务端尚未配置 GitHub Token",
        },
        503,
        env
      );
    }

    const nowMs = nowFn();
    const submissionId = resolveSubmissionId(metadata.submissionId, "LOG", nowMs);
    const useLogRepoForIssue = cfg.logArchiveEnabled && !cfg.logIssueInMainRepo;
    const issueTargetOwner = useLogRepoForIssue ? cfg.logRepoOwner : cfg.issuesOwner;
    const issueTargetRepo = useLogRepoForIssue ? cfg.logRepoName : cfg.issuesRepo;

    if (!issueTargetOwner || !issueTargetRepo) {
      return jsonResponse(
        {
          ok: false,
          error: "not_configured",
          message: "服务端尚未配置目标仓库",
        },
        503,
        env
      );
    }

    let bundleUploaded = false;
    let archiveHtmlUrl = null;
    let archivePath = "";
    let archiveFileName = "";

    if (cfg.logArchiveEnabled) {
      const nowDate = new Date(nowMs);
      const yyyy = String(nowDate.getUTCFullYear());
      const mm = String(nowDate.getUTCMonth() + 1).padStart(2, "0");
      const safeSubmissionId = sanitizePathSegment(
        submissionId,
        generateSubmissionId("LOG", nowMs),
        48
      );
      const rawFileName =
        trimOrEmpty(metadata.bundleFileName) ||
        (typeof bundleField.name === "string" ? bundleField.name : "") ||
        "diagnostics.zip";
      const safeFileName = sanitizeArchiveFileName(rawFileName);
      archiveFileName = `${safeSubmissionId}_${safeFileName}`;
      archivePath = `logs/${yyyy}/${mm}/${archiveFileName}`;

      let uploadResult;
      try {
        uploadResult = await uploadBundleToGitHubRepo({
          fetchImpl,
          githubToken: cfg.githubToken,
          owner: cfg.logRepoOwner,
          repo: cfg.logRepoName,
          branch: cfg.logRepoBranch,
          archivePath,
          submissionId,
          bundleBytes,
        });
      } catch {
        return jsonResponse(
          {
            ok: false,
            error: "upstream_error",
            message: "诊断包归档失败，请稍后重试或改用离线导出",
          },
          502,
          env
        );
      }

      if (!uploadResult.ok) {
        return jsonResponse(
          {
            ok: false,
            error: "upstream_error",
            message: "诊断包归档失败，请稍后重试或改用离线导出",
          },
          502,
          env
        );
      }

      bundleUploaded = true;
      archiveHtmlUrl = uploadResult.htmlUrl;
    }

    const issueTitle = buildLogIssueTitle(metadata, submissionId);
    const issueLabels = sanitizeLabels(metadata.labels, ["diagnostic-log"]);
    const issueBody = buildLogIssueBody({
      metadata,
      submissionId,
      fallbackVersion: request.headers.get("X-SerialTool-Version"),
      bundleByteLength: bundleBytes.byteLength,
      bundleUploaded,
      archiveFileName,
      archivePath,
      archiveHtmlUrl,
      logRepoFullName: cfg.logArchiveEnabled
        ? `${cfg.logRepoOwner}/${cfg.logRepoName}`
        : "",
    });

    let issueResult;
    try {
      issueResult = await createGitHubIssue({
        fetchImpl,
        githubToken: cfg.githubToken,
        owner: issueTargetOwner,
        repo: issueTargetRepo,
        title: issueTitle,
        body: issueBody,
        labels: issueLabels,
      });
    } catch {
      return jsonResponse(
        {
          ok: false,
          error: "upstream_error",
          message: "诊断日志提交失败，请稍后重试",
        },
        502,
        env
      );
    }

    if (!issueResult.ok) {
      return jsonResponse(
        {
          ok: false,
          error: "upstream_error",
          message: "诊断日志提交失败，请稍后重试",
        },
        502,
        env
      );
    }

    return jsonResponse(
      {
        ok: true,
        submissionId,
        issueNumber: issueResult.issueNumber,
        bundleUploaded,
        message: "诊断日志已提交成功，开发者将尽快排查！",
      },
      201,
      env
    );
  }

  return async function handleRequest(request, env = {}, ctx = undefined) {
    try {
      const url = new URL(request.url);
      const pathname = url.pathname.replace(/\/+$/, "") || "/";
      const method = request.method.toUpperCase();

      if (method === "OPTIONS") {
        return new Response(null, {
          status: 204,
          headers: getCorsHeaders(env),
        });
      }

      const cfg = resolveConfig(env);

      if (pathname === "/api/v1/health") {
        if (method !== "GET") {
          return jsonResponse(
            {
              ok: false,
              error: "method_not_allowed",
              message: "不支持的 HTTP 请求方法",
            },
            405,
            env,
            { Allow: "GET, OPTIONS" }
          );
        }
        return handleHealth(env, cfg);
      }

      if (pathname === "/api/v1/feedback") {
        if (method !== "POST") {
          return jsonResponse(
            {
              ok: false,
              error: "method_not_allowed",
              message: "不支持的 HTTP 请求方法",
            },
            405,
            env,
            { Allow: "POST, OPTIONS" }
          );
        }
        return await handleFeedback(request, env, ctx, cfg);
      }

      if (pathname === "/api/v1/logs") {
        if (method !== "POST") {
          return jsonResponse(
            {
              ok: false,
              error: "method_not_allowed",
              message: "不支持的 HTTP 请求方法",
            },
            405,
            env,
            { Allow: "POST, OPTIONS" }
          );
        }
        return await handleLogs(request, env, ctx, cfg);
      }

      return jsonResponse(
        {
          ok: false,
          error: "not_found",
          message: "请求的接口不存在",
        },
        404,
        env
      );
    } catch {
      return jsonResponse(
        {
          ok: false,
          error: "internal_error",
          message: "服务端处理请求时发生内部错误",
        },
        500,
        env
      );
    }
  };
}

const defaultHandler = createHandler();

export default {
  async fetch(request, env, ctx) {
    return defaultHandler(request, env, ctx);
  },
};
