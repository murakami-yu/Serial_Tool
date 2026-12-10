import test from "node:test";
import assert from "node:assert/strict";

import workerDefault, {
  DEFAULT_MAX_UPLOAD_BYTES,
  SERVICE_NAME,
  SERVICE_VERSION,
  constantTimeEqual,
  createHandler,
  encodeBase64,
  isValidZipBytes,
  sanitizeArchiveFileName,
  sanitizeLabels,
  sanitizePathSegment,
} from "../src/index.mjs";

const FIXED_NOW_MS = Date.UTC(2026, 11, 10, 14, 30, 0); // 2026-12-10T14:30:00Z

function makeZipBytes(payloadText = "SerialTool test log content", emptyArchive = false) {
  const magic = emptyArchive
    ? Uint8Array.from([0x50, 0x4b, 0x05, 0x06])
    : Uint8Array.from([0x50, 0x4b, 0x03, 0x04]);
  const body = new TextEncoder().encode(payloadText);
  const out = new Uint8Array(magic.length + body.length);
  out.set(magic, 0);
  out.set(body, magic.length);
  return out;
}

function makeFeedbackRequest(bodyObj, headers = {}) {
  return new Request("https://intake.example.workers.dev/api/v1/feedback", {
    method: "POST",
    headers: {
      "Content-Type": "application/json; charset=utf-8",
      "CF-Connecting-IP": "203.0.113.10",
      ...headers,
    },
    body: typeof bodyObj === "string" ? bodyObj : JSON.stringify(bodyObj),
  });
}

function makeLogsRequest({
  metadata,
  metadataAsBlob = false,
  bundleBytes = makeZipBytes(),
  bundleFileName = "SerialTool_Diagnostics_20261210.zip",
  includeBundle = true,
  headers = {},
} = {}) {
  const form = new FormData();
  if (metadata !== undefined) {
    const json = typeof metadata === "string" ? metadata : JSON.stringify(metadata);
    if (metadataAsBlob) {
      form.append(
        "metadata",
        new Blob([json], { type: "application/json" }),
        "metadata.json"
      );
    } else {
      form.append("metadata", json);
    }
  }
  if (includeBundle && bundleBytes !== undefined) {
    form.append(
      "bundle",
      new Blob([bundleBytes], { type: "application/zip" }),
      bundleFileName
    );
  }
  return new Request("https://intake.example.workers.dev/api/v1/logs", {
    method: "POST",
    headers: {
      "CF-Connecting-IP": "203.0.113.20",
      ...headers,
    },
    body: form,
  });
}

function createMockGitHubFetch({
  issueNumber = 42,
  archiveHtmlUrl = "https://github.com/murakami-yu/Serial_Tool_Logs/blob/main/logs/2026/12/archive.zip",
  uploadStatus = 201,
  issueStatus = 201,
  uploadErrorBody = { message: "upload failed" },
  issueErrorBody = { message: "issue failed" },
  throwError = null,
} = {}) {
  const calls = [];
  const fetchImpl = async (url, init = {}) => {
    calls.push({
      url: String(url),
      method: init.method ?? "GET",
      headers: init.headers ?? {},
      body: init.body ? JSON.parse(init.body) : null,
    });

    if (throwError) {
      throw throwError;
    }

    if (String(url).includes("/contents/")) {
      if (uploadStatus >= 400) {
        return new Response(JSON.stringify(uploadErrorBody), {
          status: uploadStatus,
          headers: { "Content-Type": "application/json" },
        });
      }
      return new Response(
        JSON.stringify({
          content: {
            html_url: archiveHtmlUrl,
            path: String(url).split("/contents/")[1],
          },
        }),
        {
          status: uploadStatus,
          headers: { "Content-Type": "application/json" },
        }
      );
    }

    if (String(url).endsWith("/issues")) {
      if (issueStatus >= 400) {
        return new Response(JSON.stringify(issueErrorBody), {
          status: issueStatus,
          headers: { "Content-Type": "application/json" },
        });
      }
      return new Response(
        JSON.stringify({
          number: issueNumber,
          html_url: `https://github.com/example/repo/issues/${issueNumber}`,
        }),
        {
          status: issueStatus,
          headers: { "Content-Type": "application/json" },
        }
      );
    }

    return new Response("not found", { status: 404 });
  };

  return { fetchImpl, calls };
}

test("Helper utilities: constantTimeEqual, ZIP check, sanitization, and labels", () => {
  assert.equal(constantTimeEqual("secret-123", "secret-123"), true);
  assert.equal(constantTimeEqual("secret-123", "secret-124"), false);
  assert.equal(constantTimeEqual("secret-123", "secret-12"), false);
  assert.equal(constantTimeEqual("密钥测试", "密钥测试"), true);
  assert.equal(constantTimeEqual("密钥测试", "密钥测A"), false);

  assert.equal(isValidZipBytes(makeZipBytes("hello", false)), true);
  assert.equal(isValidZipBytes(makeZipBytes("", true)), true);
  assert.equal(isValidZipBytes(new TextEncoder().encode("not a zip")), false);
  assert.equal(isValidZipBytes(Uint8Array.from([0x50, 0x4b, 0x03])), false);

  assert.equal(
    sanitizeArchiveFileName("../../evil/../../passwd"),
    "passwd.zip"
  );
  assert.equal(
    sanitizeArchiveFileName("SerialTool_Diag_20261210.ZIP"),
    "SerialTool_Diag_20261210.zip"
  );
  assert.equal(
    sanitizeArchiveFileName("诊断包 (测试).zip"),
    "diagnostics.zip"
  );
  assert.equal(
    sanitizeArchiveFileName("a..b..c.zip"),
    "a_b_c.zip"
  );
  assert.equal(
    sanitizePathSegment("..\\..\\LOG-2026/abc..def", "LOG-FALLBACK"),
    "abc_def"
  );

  assert.deepEqual(
    sanitizeLabels(["ui/ux", "feedback", "FEEDBACK", "bad<script>!", "   "], ["feedback"]),
    ["ui/ux", "feedback", "badscript"]
  );
  assert.deepEqual(sanitizeLabels(["!!!", 123, null], ["feedback"]), ["feedback"]);
});

test("encodeBase64 handles 12 MB binary payload without stack overflow and matches Node Buffer", () => {
  const size = DEFAULT_MAX_UPLOAD_BYTES; // 12,582,912 bytes
  const buf = new Uint8Array(size);
  buf[0] = 0x50;
  buf[1] = 0x4b;
  buf[2] = 0x03;
  buf[3] = 0x04;
  for (let i = 4; i < size; i += 4093) {
    buf[i] = i & 0xff;
  }
  buf[size - 1] = 0xab;

  const actual = encodeBase64(buf);
  const expected = Buffer.from(buf).toString("base64");
  assert.equal(actual.length, expected.length);
  assert.equal(actual, expected);
});

test("GET /api/v1/health reflects configuration capabilities accurately", async () => {
  const handler = createHandler();

  const resUnconfigured = await handler(
    new Request("https://intake.example.workers.dev/api/v1/health"),
    {}
  );
  assert.equal(resUnconfigured.status, 200);
  const bodyUnconfigured = await resUnconfigured.json();
  assert.deepEqual(bodyUnconfigured, {
    ok: true,
    service: SERVICE_NAME,
    version: SERVICE_VERSION,
    maxUploadBytes: DEFAULT_MAX_UPLOAD_BYTES,
    logArchiveEnabled: false,
    issuesEnabled: false,
  });

  const resConfigured = await handler(
    new Request("https://intake.example.workers.dev/api/v1/health"),
    {
      GITHUB_TOKEN: "ghp_test_token",
      ISSUES_OWNER: "murakami-yu",
      ISSUES_REPO: "Serial_Tool",
      LOG_REPO_OWNER: "murakami-yu",
      LOG_REPO_NAME: "Serial_Tool_Logs",
      MAX_UPLOAD_BYTES: "8388608",
    }
  );
  assert.equal(resConfigured.status, 200);
  assert.deepEqual(await resConfigured.json(), {
    ok: true,
    service: SERVICE_NAME,
    version: SERVICE_VERSION,
    maxUploadBytes: 8388608,
    logArchiveEnabled: true,
    issuesEnabled: true,
  });
});

test("Routing: OPTIONS CORS preflight, 405 Method Not Allowed, and 404 Not Found", async () => {
  const handler = createHandler();

  const optRes = await handler(
    new Request("https://intake.example.workers.dev/api/v1/logs", { method: "OPTIONS" }),
    {}
  );
  assert.equal(optRes.status, 204);
  assert.equal(optRes.headers.get("Access-Control-Allow-Origin"), "*");
  assert.match(optRes.headers.get("Access-Control-Allow-Methods") ?? "", /POST/);
  assert.match(
    optRes.headers.get("Access-Control-Allow-Headers") ?? "",
    /X-SerialTool-App-Key/
  );

  const methodHealth = await handler(
    new Request("https://intake.example.workers.dev/api/v1/health", { method: "POST" }),
    {}
  );
  assert.equal(methodHealth.status, 405);
  assert.equal(methodHealth.headers.get("Allow"), "GET, OPTIONS");

  const methodFeedback = await handler(
    new Request("https://intake.example.workers.dev/api/v1/feedback", { method: "GET" }),
    {}
  );
  assert.equal(methodFeedback.status, 405);
  assert.equal(methodFeedback.headers.get("Allow"), "POST, OPTIONS");

  const methodLogs = await handler(
    new Request("https://intake.example.workers.dev/api/v1/logs", { method: "DELETE" }),
    {}
  );
  assert.equal(methodLogs.status, 405);
  assert.equal(methodLogs.headers.get("Allow"), "POST, OPTIONS");

  const notFound = await handler(
    new Request("https://intake.example.workers.dev/api/v1/does-not-exist", { method: "GET" }),
    {}
  );
  assert.equal(notFound.status, 404);
  assert.equal((await notFound.json()).error, "not_found");
});

test("POST /api/v1/feedback enforces APP_CLIENT_KEY when configured", async () => {
  const { fetchImpl, calls } = createMockGitHubFetch({ issueNumber: 101 });
  const handler = createHandler({ fetchImpl, nowFn: () => FIXED_NOW_MS });
  const env = {
    GITHUB_TOKEN: "ghp_secret",
    APP_CLIENT_KEY: "my-super-secret-app-key",
  };

  const missingKeyRes = await handler(
    makeFeedbackRequest({ title: "Test", description: "Body" }),
    env
  );
  assert.equal(missingKeyRes.status, 401);
  assert.deepEqual(await missingKeyRes.json(), {
    ok: false,
    error: "unauthorized",
    message: "客户端密钥校验失败",
  });
  assert.equal(calls.length, 0);

  const wrongKeyRes = await handler(
    makeFeedbackRequest(
      { title: "Test", description: "Body" },
      { "X-SerialTool-App-Key": "wrong-key" }
    ),
    env
  );
  assert.equal(wrongKeyRes.status, 401);
  assert.equal(calls.length, 0);

  const validKeyRes = await handler(
    makeFeedbackRequest(
      { title: "Test", description: "Body" },
      { "X-SerialTool-App-Key": "my-super-secret-app-key" }
    ),
    env
  );
  assert.equal(validKeyRes.status, 201);
  assert.equal(calls.length, 1);
});

test("POST /api/v1/feedback validates JSON, required fields, payload size, and GitHub config", async () => {
  const { fetchImpl } = createMockGitHubFetch();
  const handler = createHandler({ fetchImpl, nowFn: () => FIXED_NOW_MS });
  const env = { GITHUB_TOKEN: "ghp_secret", RATE_LIMIT_PER_HOUR: "100" };

  const badJsonRes = await handler(makeFeedbackRequest("{not valid json"), env);
  assert.equal(badJsonRes.status, 400);
  assert.equal((await badJsonRes.json()).error, "invalid_json");

  const emptyFieldsRes = await handler(
    makeFeedbackRequest({ title: "   ", description: "" }),
    env
  );
  assert.equal(emptyFieldsRes.status, 400);
  assert.equal((await emptyFieldsRes.json()).error, "invalid_payload");

  const oversizedRes = await handler(
    makeFeedbackRequest({ title: "Big", description: "x".repeat(140 * 1024) }),
    env
  );
  assert.equal(oversizedRes.status, 413);
  assert.equal((await oversizedRes.json()).error, "payload_too_large");

  const noTokenRes = await handler(
    makeFeedbackRequest({ title: "Valid title", description: "Valid desc" }),
    {}
  );
  assert.equal(noTokenRes.status, 503);
  assert.deepEqual(await noTokenRes.json(), {
    ok: false,
    error: "not_configured",
    message: "服务端尚未配置 GitHub Token",
  });
});

test("POST /api/v1/feedback creates GitHub Issue with exact headers, labels, and Markdown", async () => {
  const { fetchImpl, calls } = createMockGitHubFetch({ issueNumber: 88 });
  const handler = createHandler({ fetchImpl, nowFn: () => FIXED_NOW_MS });
  const env = {
    GITHUB_TOKEN: "ghp_feedback_token",
    ISSUES_OWNER: "murakami-yu",
    ISSUES_REPO: "Serial_Tool",
  };

  const res = await handler(
    makeFeedbackRequest(
      {
        submissionId: "FB-20261210-ABCD12",
        category: "UiUxImprovement",
        categoryLabel: "界面与体验",
        labels: ["ui/ux", "feedback", "invalid<tag>"],
        title: "支持更多暗色高对比主题",
        description: "希望能增加一个适合强光环境的主题",
        expectedOutcome: "在设置中可切换高对比主题",
        includeEnvironmentInfo: false,
        appVersion: "1.7.0",
        osVersion: "Windows 11 24H2",
        markdown: "## 反馈内容\n希望能增加一个适合强光环境的主题",
      },
      { "X-SerialTool-Version": "1.7.0" }
    ),
    env
  );

  assert.equal(res.status, 201);
  assert.deepEqual(await res.json(), {
    ok: true,
    submissionId: "FB-20261210-ABCD12",
    issueNumber: 88,
    bundleUploaded: false,
    message: "意见反馈已提交成功，感谢你的建议！",
  });

  assert.equal(calls.length, 1);
  const call = calls[0];
  assert.equal(call.method, "POST");
  assert.equal(call.url, "https://api.github.com/repos/murakami-yu/Serial_Tool/issues");
  assert.equal(call.headers.Authorization, "Bearer ghp_feedback_token");
  assert.equal(call.headers.Accept, "application/vnd.github+json");
  assert.equal(call.headers["X-GitHub-Api-Version"], "2022-11-28");
  assert.equal(call.headers["User-Agent"], "SerialTool-Intake-Worker/1.0");
  assert.equal(call.body.title, "[界面与体验] 支持更多暗色高对比主题");
  assert.deepEqual(call.body.labels, ["ui/ux", "feedback", "invalidtag"]);
  assert.match(call.body.body, /FB-20261210-ABCD12/);
  assert.match(call.body.body, /1\.7\.0/);
  assert.match(call.body.body, /希望能增加一个适合强光环境的主题/);
  // includeEnvironmentInfo === false must not inject osVersion into header
  assert.doesNotMatch(call.body.body, /Windows 11 24H2/);
});

test("POST /api/v1/logs validates multipart, metadata, ZIP magic header, and max upload size", async () => {
  const { fetchImpl } = createMockGitHubFetch();
  const handler = createHandler({ fetchImpl, nowFn: () => FIXED_NOW_MS });
  const env = { GITHUB_TOKEN: "ghp_secret", RATE_LIMIT_PER_HOUR: "100" };

  const wrongCt = await handler(
    new Request("https://intake.example.workers.dev/api/v1/logs", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: "{}",
    }),
    env
  );
  assert.equal(wrongCt.status, 400);

  const missingMeta = await handler(
    makeLogsRequest({ metadata: undefined }),
    env
  );
  assert.equal(missingMeta.status, 400);
  assert.equal((await missingMeta.json()).error, "invalid_metadata");

  const missingBundle = await handler(
    makeLogsRequest({ metadata: { submissionId: "LOG-1" }, includeBundle: false }),
    env
  );
  assert.equal(missingBundle.status, 400);
  assert.deepEqual(await missingBundle.json(), {
    ok: false,
    error: "invalid_bundle",
    message: "无效的 ZIP 诊断包文件",
  });

  const badZip = await handler(
    makeLogsRequest({
      metadata: { submissionId: "LOG-1" },
      bundleBytes: new TextEncoder().encode("NOT-A-ZIP-FILE"),
    }),
    env
  );
  assert.equal(badZip.status, 400);
  assert.deepEqual(await badZip.json(), {
    ok: false,
    error: "invalid_bundle",
    message: "无效的 ZIP 诊断包文件",
  });

  // Oversized bundle with default 12 MB limit -> exact Chinese error message
  const bigBytes = new Uint8Array(DEFAULT_MAX_UPLOAD_BYTES + 1);
  bigBytes[0] = 0x50;
  bigBytes[1] = 0x4b;
  bigBytes[2] = 0x03;
  bigBytes[3] = 0x04;
  const tooLarge = await handler(
    makeLogsRequest({
      metadata: { submissionId: "LOG-BIG" },
      bundleBytes: bigBytes,
    }),
    env
  );
  assert.equal(tooLarge.status, 413);
  assert.deepEqual(await tooLarge.json(), {
    ok: false,
    error: "payload_too_large",
    message: "诊断包超过服务端 12 MB 大小限制",
  });

  // Missing GITHUB_TOKEN -> 503
  const noToken = await handler(
    makeLogsRequest({ metadata: { submissionId: "LOG-NO-TOKEN" } }),
    {}
  );
  assert.equal(noToken.status, 503);
  assert.equal((await noToken.json()).error, "not_configured");
});

test("POST /api/v1/logs archives ZIP to private LOG_REPO and opens private Issue by default", async () => {
  const archiveHtmlUrl =
    "https://github.com/murakami-yu/Serial_Tool_Logs/blob/main/logs/2026/12/LOG-20261210-A1B2C3_diag.zip";
  const { fetchImpl, calls } = createMockGitHubFetch({
    issueNumber: 17,
    archiveHtmlUrl,
  });
  const handler = createHandler({ fetchImpl, nowFn: () => FIXED_NOW_MS });
  const env = {
    GITHUB_TOKEN: "ghp_logs_token",
    ISSUES_OWNER: "murakami-yu",
    ISSUES_REPO: "Serial_Tool",
    LOG_REPO_OWNER: "murakami-yu",
    LOG_REPO_NAME: "Serial_Tool_Logs",
  };

  const zipPayload = makeZipBytes("PK-content-with-binary-\u0000-test");
  const res = await handler(
    makeLogsRequest({
      metadataAsBlob: true,
      metadata: {
        submissionId: "LOG-20261210-A1B2C3",
        title: "高速波特率切换时偶发卡顿",
        problemDescription: "切换到 921600 波特率后界面短暂无响应",
        reproductionSteps: "1. 打开 COM3\n2. 切换波特率",
        appVersion: "1.7.0",
        osVersion: "Windows 11 24H2 (x64)",
        redacted: true,
        redactionCount: 6,
        packagedFileCount: 4,
        bundleFileName: "../../evil/SerialTool_Diag 01.zip",
        markdown: "## 问题描述\n切换到 921600 波特率后界面短暂无响应",
      },
      bundleBytes: zipPayload,
      bundleFileName: "ignored.zip",
    }),
    env
  );

  assert.equal(res.status, 201);
  assert.deepEqual(await res.json(), {
    ok: true,
    submissionId: "LOG-20261210-A1B2C3",
    issueNumber: 17,
    bundleUploaded: true,
    message: "诊断日志已提交成功，开发者将尽快排查！",
  });

  assert.equal(calls.length, 2);

  // Call 1: GitHub Contents API upload to private LOG_REPO with sanitized path
  const uploadCall = calls[0];
  assert.equal(uploadCall.method, "PUT");
  assert.equal(
    uploadCall.url,
    "https://api.github.com/repos/murakami-yu/Serial_Tool_Logs/contents/logs/2026/12/LOG-20261210-A1B2C3_SerialTool_Diag_01.zip"
  );
  assert.equal(uploadCall.headers.Authorization, "Bearer ghp_logs_token");
  const decoded = new Uint8Array(Buffer.from(uploadCall.body.content, "base64"));
  assert.deepEqual(decoded, zipPayload);

  // Call 2: GitHub Issue created INSIDE private LOG_REPO (privacy by default)
  const issueCall = calls[1];
  assert.equal(issueCall.method, "POST");
  assert.equal(
    issueCall.url,
    "https://api.github.com/repos/murakami-yu/Serial_Tool_Logs/issues"
  );
  assert.equal(issueCall.body.title, "[诊断日志] 高速波特率切换时偶发卡顿");
  assert.match(issueCall.body.body, /LOG-20261210-A1B2C3/);
  assert.match(issueCall.body.body, /已开启（脱敏 6 处）/);
  assert.match(issueCall.body.body, new RegExp(archiveHtmlUrl.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")));
});

test("POST /api/v1/logs creates Issue in main repo when LOG_ISSUE_IN_MAIN_REPO === 'true'", async () => {
  const archiveHtmlUrl =
    "https://github.com/murakami-yu/Serial_Tool_Logs/blob/main/logs/2026/12/LOG-MAIN_diag.zip";
  const { fetchImpl, calls } = createMockGitHubFetch({
    issueNumber: 55,
    archiveHtmlUrl,
  });
  const handler = createHandler({ fetchImpl, nowFn: () => FIXED_NOW_MS });
  const env = {
    GITHUB_TOKEN: "ghp_logs_token",
    ISSUES_OWNER: "murakami-yu",
    ISSUES_REPO: "Serial_Tool",
    LOG_REPO_OWNER: "murakami-yu",
    LOG_REPO_NAME: "Serial_Tool_Logs",
    LOG_ISSUE_IN_MAIN_REPO: "true",
  };

  const res = await handler(
    makeLogsRequest({
      metadata: {
        submissionId: "LOG-MAIN",
        title: "主仓库追踪问题",
        appVersion: "1.7.0",
        bundleFileName: "diag.zip",
      },
      bundleBytes: makeZipBytes("empty-eocd", true),
    }),
    env
  );

  assert.equal(res.status, 201);
  const json = await res.json();
  assert.equal(json.bundleUploaded, true);
  assert.equal(json.issueNumber, 55);

  assert.equal(calls.length, 2);
  assert.match(calls[0].url, /\/repos\/murakami-yu\/Serial_Tool_Logs\/contents\//);
  assert.equal(
    calls[1].url,
    "https://api.github.com/repos/murakami-yu/Serial_Tool/issues"
  );
  assert.match(calls[1].body.body, /Serial_Tool_Logs/);
});

test("POST /api/v1/logs falls back to main repo without archive when LOG_REPO is not configured", async () => {
  const { fetchImpl, calls } = createMockGitHubFetch({ issueNumber: 99 });
  const handler = createHandler({ fetchImpl, nowFn: () => FIXED_NOW_MS });
  const env = {
    GITHUB_TOKEN: "ghp_logs_token",
    ISSUES_OWNER: "murakami-yu",
    ISSUES_REPO: "Serial_Tool",
  };

  const res = await handler(
    makeLogsRequest({
      metadata: {
        submissionId: "LOG-NO-ARCHIVE",
        title: "无私有归档仓库场景",
        appVersion: "1.7.0",
        markdown: "## 脱敏摘要\n正常",
      },
    }),
    env
  );

  assert.equal(res.status, 201);
  assert.deepEqual(await res.json(), {
    ok: true,
    submissionId: "LOG-NO-ARCHIVE",
    issueNumber: 99,
    bundleUploaded: false,
    message: "诊断日志已提交成功，开发者将尽快排查！",
  });

  // Only Issue creation call, no Contents API upload
  assert.equal(calls.length, 1);
  assert.equal(
    calls[0].url,
    "https://api.github.com/repos/murakami-yu/Serial_Tool/issues"
  );
  assert.match(calls[0].body.body, /未配置私有日志仓库/);
});

test("Rate limiting enforces per-IP fixed window (in-memory fallback + Cloudflare Cache API)", async () => {
  let currentNow = FIXED_NOW_MS;
  const { fetchImpl } = createMockGitHubFetch({ issueNumber: 1 });
  const handler = createHandler({ fetchImpl, nowFn: () => currentNow });
  const env = {
    GITHUB_TOKEN: "ghp_secret",
    RATE_LIMIT_PER_HOUR: "2",
  };

  // IP A: 2 allowed, 3rd rejected with 429
  const r1 = await handler(
    makeFeedbackRequest({ title: "1" }, { "CF-Connecting-IP": "198.51.100.1" }),
    env
  );
  const r2 = await handler(
    makeFeedbackRequest({ title: "2" }, { "CF-Connecting-IP": "198.51.100.1" }),
    env
  );
  const r3 = await handler(
    makeFeedbackRequest({ title: "3" }, { "CF-Connecting-IP": "198.51.100.1" }),
    env
  );
  assert.equal(r1.status, 201);
  assert.equal(r2.status, 201);
  assert.equal(r3.status, 429);
  assert.ok(Number(r3.headers.get("Retry-After")) > 0);
  assert.deepEqual(await r3.json(), {
    ok: false,
    error: "rate_limited",
    message: "提交过于频繁，请稍后再试",
  });

  // IP B (via X-Forwarded-For fallback): independent quota
  const rOtherIp = await handler(
    makeFeedbackRequest(
      { title: "Other" },
      { "CF-Connecting-IP": "", "X-Forwarded-For": "198.51.100.2, 10.0.0.1" }
    ),
    env
  );
  assert.equal(rOtherIp.status, 201);

  // Advance clock by 1 hour -> IP A quota resets
  currentNow += 3600_000;
  const rAfterReset = await handler(
    makeFeedbackRequest({ title: "After reset" }, { "CF-Connecting-IP": "198.51.100.1" }),
    env
  );
  assert.equal(rAfterReset.status, 201);

  // Verify Cloudflare Cache API code path with mock cache
  const store = new Map();
  let putCalls = 0;
  const mockCache = {
    async match(req) {
      const hit = store.get(req.url);
      return hit ? hit.clone() : undefined;
    },
    async put(req, res) {
      putCalls += 1;
      store.set(req.url, res.clone());
    },
  };
  const cachedHandler = createHandler({
    fetchImpl,
    nowFn: () => FIXED_NOW_MS,
    cache: mockCache,
  });
  const c1 = await cachedHandler(
    makeFeedbackRequest({ title: "c1" }, { "CF-Connecting-IP": "198.51.100.9" }),
    { GITHUB_TOKEN: "ghp_secret", RATE_LIMIT_PER_HOUR: "1" }
  );
  const c2 = await cachedHandler(
    makeFeedbackRequest({ title: "c2" }, { "CF-Connecting-IP": "198.51.100.9" }),
    { GITHUB_TOKEN: "ghp_secret", RATE_LIMIT_PER_HOUR: "1" }
  );
  assert.equal(c1.status, 201);
  assert.equal(c2.status, 429);
  assert.equal(putCalls, 1);
});

test("Security: never leaks GITHUB_TOKEN or raw upstream GitHub error responses", async () => {
  const secretToken = "github_pat_SUPER_SENSITIVE_TOKEN_1234567890";

  // Case 1: Upstream returns 401 echoing secret token in body
  const mockUpstreamErr = createMockGitHubFetch({
    issueStatus: 401,
    issueErrorBody: {
      message: `Bad credentials for token ${secretToken}`,
      documentation_url: "https://docs.github.com",
    },
  });
  const handlerErr = createHandler({
    fetchImpl: mockUpstreamErr.fetchImpl,
    nowFn: () => FIXED_NOW_MS,
  });
  const res1 = await handlerErr(makeFeedbackRequest({ title: "leak test" }), {
    GITHUB_TOKEN: secretToken,
  });
  assert.equal(res1.status, 502);
  const rawBody1 = await res1.text();
  assert.equal(rawBody1.includes(secretToken), false);
  assert.equal(rawBody1.includes("Bad credentials"), false);
  assert.equal(JSON.parse(rawBody1).error, "upstream_error");

  // Case 2: Upstream fetch throws exception containing secret token
  const mockThrow = createMockGitHubFetch({
    throwError: new Error(`Socket failure with Authorization: Bearer ${secretToken}`),
  });
  const handlerThrow = createHandler({
    fetchImpl: mockThrow.fetchImpl,
    nowFn: () => FIXED_NOW_MS,
  });
  const res2 = await handlerThrow(
    makeLogsRequest({ metadata: { submissionId: "LOG-LEAK" } }),
    {
      GITHUB_TOKEN: secretToken,
      LOG_REPO_OWNER: "murakami-yu",
      LOG_REPO_NAME: "Serial_Tool_Logs",
    }
  );
  assert.equal(res2.status, 502);
  const rawBody2 = await res2.text();
  assert.equal(rawBody2.includes(secretToken), false);
  assert.equal(rawBody2.includes("Socket failure"), false);
});

test("Default Cloudflare Worker export handles health endpoint directly", async () => {
  const res = await workerDefault.fetch(
    new Request("https://intake.example.workers.dev/api/v1/health"),
    { GITHUB_TOKEN: "ghp_x" }
  );
  assert.equal(res.status, 200);
  const data = await res.json();
  assert.equal(data.ok, true);
  assert.equal(data.issuesEnabled, true);
});
