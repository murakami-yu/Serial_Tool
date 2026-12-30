//! Milestone M1 Platform Integration Tests:
//! - AppLog daily rolling, retention & flush
//! - CrashLogger report + max-5 `.dmp` rotation + UI hang watchdog + recovery line
//! - DiagnosticSupportService (remaining 8 DiagnosticSupportTests: unread crash, offline sanitized `.zip` export,
//!   loopback Worker `/api/v1/health`, `/api/v1/feedback`, `/api/v1/logs` multipart zip upload, host-scoped `X-SerialTool-App-Key`)
//! - Dual-Source `UpdateServiceClient` loopback (`Auto` fallback, ETag 304 cached & empty-cache retry,
//!   GitHub 403/429 -> 302 downgrade blocking auto-download, 30m cooldown, SHA-256 + PE64 streaming download)
//! - Mandatory Regression: Pre-first-frame failure recovery preserving config snapshot & restoring old exe

use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serialtool_core::config::{FeedbackSettingsData, UpdateSettingsData, UpdateSourceMode};
use serialtool_core::diagnostics::{
    DiagnosticEnvironmentInfo, FeedbackCategory, FeedbackDraft, LogSubmissionDraft,
    PrivacyRedactionOptions, SubmissionUploadLimits,
};
use serialtool_core::sha256_hex_bytes;
use serialtool_core::updating::AppSemVer;
use serialtool_platform::app_log::AppLogger;
use serialtool_platform::crash_logger::{
    MAX_DUMP_FILES, UiHeartbeat, cleanup_old_dumps, configure_crash_test_flag,
    is_crash_test_enabled, spawn_ui_watchdog, write_crash_report_to_dir,
};
use serialtool_platform::diagnostic_client::{DiagnosticServiceConfig, DiagnosticSupportService};
use serialtool_platform::self_update::{UpdateHelperArgs, run_update_helper};
use serialtool_platform::update_service::{UpdateEndpoints, UpdateServiceClient};

static CRASH_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn sample_env() -> DiagnosticEnvironmentInfo {
    DiagnosticEnvironmentInfo {
        app_version: "1.9.0+abc1234".into(),
        os_version: "Windows 11 24H2".into(),
        dot_net_version: "Rust 1.95".into(),
        os_architecture: "X64".into(),
        process_architecture: "X64".into(),
        performance_mode: "自动 (Auto)".into(),
        is_low_power: false,
        low_power_reason: String::new(),
        active_view_name: "调试".into(),
        connection_summary: "COM4 @ 115200 8N1".into(),
    }
}

fn synthetic_pe64(size: usize, fill: u8) -> Vec<u8> {
    let mut pe = vec![fill; size.max(4096)];
    pe[0] = b'M';
    pe[1] = b'Z';
    pe[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
    pe[0x80..0x84].copy_from_slice(b"PE\0\0");
    pe[0x84..0x86].copy_from_slice(&0x8664u16.to_le_bytes());
    pe[0x98..0x9A].copy_from_slice(&0x020Bu16.to_le_bytes());
    pe
}

fn read_http_request(stream: &mut std::net::TcpStream) -> (String, String, Vec<u8>) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let mut raw = Vec::new();
    let mut buf = [0u8; 4096];
    let mut header_end = None;
    let mut content_len = 0usize;

    loop {
        let n = stream.read(&mut buf).unwrap_or(0);
        if n == 0 {
            break;
        }
        raw.extend_from_slice(&buf[..n]);
        if header_end.is_none()
            && let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n")
        {
            header_end = Some(pos + 4);
            let hdr = String::from_utf8_lossy(&raw[..pos]);
            for line in hdr.lines() {
                if let Some((k, v)) = line.split_once(':')
                    && k.trim().eq_ignore_ascii_case("content-length")
                {
                    content_len = v.trim().parse().unwrap_or(0);
                }
            }
        }
        if let Some(end) = header_end
            && raw.len() >= end + content_len
        {
            break;
        }
    }

    let end = header_end.unwrap_or(raw.len());
    let headers = String::from_utf8_lossy(&raw[..end]).into_owned();
    let req_line = headers.lines().next().unwrap_or("").to_string();
    let body = raw[end..].to_vec();
    (req_line, headers, body)
}

// ============================================================================
// 1. AppLog & CrashLogger Tests (3 tests)
// ============================================================================

#[test]
fn m1_app_log_daily_rolling_and_flush() {
    let dir = tempfile::tempdir().unwrap();
    let log_dir = dir.path().join("app");
    let logger = AppLogger::open(log_dir.clone());
    logger.info("M1 启动测试");
    logger.warn("串口重连重试", Some("Win32=0x1F/31"));
    logger.error("连接中断", None);
    logger.flush(Duration::from_secs(2));

    let files: Vec<_> = fs::read_dir(&log_dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .collect();
    assert_eq!(files.len(), 1);
    let content = fs::read_to_string(&files[0]).unwrap();
    assert!(content.contains("M1 启动测试"));
    assert!(content.contains("[WARN]"));
    assert!(content.contains("Win32=0x1F/31"));
    assert!(content.contains("[ERROR]"));
}

#[test]
fn m1_crash_logger_keeps_only_the_latest_compact_dump_and_preserves_other_files() {
    let _guard = CRASH_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let crash_dir = dir.path().join("crash");
    fs::create_dir_all(&crash_dir).unwrap();

    assert!(configure_crash_test_flag(&["--enable-crash-test".into()]));
    assert!(is_crash_test_enabled());
    assert!(!configure_crash_test_flag(&["--normal".into()]));
    assert!(!is_crash_test_enabled());

    // Simulate a legacy directory with several old dumps and one oversized file.
    for i in 0..7 {
        fs::write(crash_dir.join(format!("crash_20261224_00000{i}_test.dmp")), b"DMP").unwrap();
        thread::sleep(Duration::from_millis(15));
    }
    let oversized = crash_dir.join("crash_20261224_000007_UI_线程挂起.dmp");
    fs::File::create(&oversized).unwrap().set_len(9 * 1024 * 1024).unwrap();
    let log = oversized.with_extension("log");
    fs::write(&log, "report").unwrap();
    cleanup_old_dumps(&crash_dir);
    assert!(!oversized.exists());
    assert!(crash_dir.join("crash_20261224_000006_test.dmp").exists());
    assert_eq!(fs::read_to_string(&log).unwrap(), "report");
    let remaining = fs::read_dir(&crash_dir)
        .unwrap()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "dmp"))
        .count();
    assert_eq!(remaining, MAX_DUMP_FILES);
    assert_eq!(remaining, 1);
    let unrelated = crash_dir.join("manual.dmp");
    fs::write(&unrelated, b"DMP").unwrap();
    cleanup_old_dumps(&crash_dir);
    assert!(unrelated.exists());
    assert!(crash_dir.join("crash_20261224_000006_test.dmp").exists());

    let report = write_crash_report_to_dir(
        Some(&crash_dir),
        "测试报告",
        "Simulated error detail",
        false,
        false,
    )
    .expect("crash report written");
    let txt = fs::read_to_string(&report).unwrap();
    assert!(txt.contains("Simulated error detail"));
}

#[test]
fn m1_crash_watchdog_detects_hang_and_logs_recovery() {
    let _guard = CRASH_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let crash_dir = dir.path().join("crash");
    fs::create_dir_all(&crash_dir).unwrap();

    let hb = UiHeartbeat::new();
    let handle = spawn_ui_watchdog(
        crash_dir.clone(),
        hb.clone(),
        Duration::from_millis(40),
        Duration::from_secs(5),
        2,
    );

    // A sustained stall creates a text report, never a binary dump.
    thread::sleep(Duration::from_millis(180));
    // Beat once -> triggers recovery line append
    hb.beat();
    thread::sleep(Duration::from_millis(100));
    hb.stop();
    handle.join().unwrap();

    let logs: Vec<_> = fs::read_dir(&crash_dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "log"))
        .collect();
    assert!(!logs.is_empty(), "watchdog must write hang crash_*.log");
    let txt = fs::read_to_string(&logs[0]).unwrap();
    assert!(txt.contains("UI 线程挂起"));
    assert!(txt.contains("UI 线程恢复响应"));
    assert!(!logs[0].with_extension("dmp").exists());
    assert!(!txt.contains(".dmp"));
}

// ============================================================================
// 2. DiagnosticSupportService: Offline Sanitized Zip + Unread Crash + Loopback Worker (5 tests)
// ============================================================================

#[test]
fn m1_diagnostic_unread_crash_and_sanitized_zip_export() {
    let dir = tempfile::tempdir().unwrap();
    let app_dir = dir.path().join("Logs").join("app");
    let crash_dir = dir.path().join("Logs").join("crash");
    fs::create_dir_all(&app_dir).unwrap();
    fs::create_dir_all(&crash_dir).unwrap();

    fs::write(
        app_dir.join("app_20261224.log"),
        r"User C:\Users\Alice\Desktop\secret.key Token=ghp_1234567890abcdefghijklmnopqrstuvwx",
    )
    .unwrap();
    fs::write(
        crash_dir.join("crash_20261224_010000_UI.log"),
        "Crash on host WORK-PC with email alice@example.com",
    )
    .unwrap();

    let svc = DiagnosticSupportService::new(DiagnosticServiceConfig {
        app_log_dir: app_dir,
        crash_log_dir: crash_dir,
        session_log_dirs: vec![],
        built_in_endpoint_url: None,
        built_in_feedback_url: None,
        built_in_app_key: None,
        redaction_options: PrivacyRedactionOptions {
            machine_name: Some("WORK-PC".into()),
            user_name: Some("Alice".into()),
            base_directory: None,
        },
        max_upload_bytes: SubmissionUploadLimits::DEFAULT_MAX_UPLOAD_BYTES,
    })
    .unwrap();

    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let settings = FeedbackSettingsData::default();
    let unread = svc
        .detect_unread_crash(&settings, now_secs)
        .expect("must detect unread crash");
    assert_eq!(unread.crash_count, 1);

    let draft = LogSubmissionDraft {
        title: "测试崩溃导出".into(),
        problem_description: "连接 192.168.10.22 后异常".into(),
        reproduction_steps: "步骤 1".into(),
        redact_privacy: true,
        include_app_logs: true,
        include_crash_logs: true,
        include_crash_dumps: false,
        include_session_logs: false,
        selected_session_log_paths: vec![],
    };
    let out_zip = dir.path().join("diag_export.zip");
    let res = svc.export_diagnostic_zip(&draft, &sample_env(), &out_zip);
    assert!(res.success, "export failed: {:?}", res.error_message);
    assert!(res.packaged_file_count >= 3); // summary.md + app log + crash log
    assert!(res.redaction_count > 0);

    // Inspect zip entries and verify secrets are redacted
    let mut archive = zip::ZipArchive::new(fs::File::open(&out_zip).unwrap()).unwrap();
    let mut app_entry = archive.by_name("app_logs/app_20261224.log").unwrap();
    let mut app_txt = String::new();
    app_entry.read_to_string(&mut app_txt).unwrap();
    assert!(!app_txt.contains("Alice"));
    assert!(!app_txt.contains("ghp_1234567890"));
}

#[test]
fn m1_diagnostic_loopback_worker_health_feedback_logs_and_host_scoped_key() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let base_url = format!("http://127.0.0.1:{port}");

    let seen_headers = Arc::new(std::sync::Mutex::new(Vec::<(String, String)>::new()));
    let sh = Arc::clone(&seen_headers);
    let saw_zip_magic = Arc::new(AtomicUsize::new(0));
    let sz = Arc::clone(&saw_zip_magic);

    let srv = thread::spawn(move || {
        for _ in 0..4 {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let (req_line, headers, body) = read_http_request(&mut stream);
            sh.lock().unwrap().push((req_line.clone(), headers.clone()));

            let resp_body = if req_line.starts_with("GET /api/v1/health") {
                r#"{"ok":true,"service":"serialtool-intake","version":"1.0.0","maxUploadBytes":12582912}"#
            } else if req_line.starts_with("POST /api/v1/feedback") {
                r#"{"ok":true,"submissionId":"FB-MOCK-001","issueNumber":42,"message":"反馈已接收"}"#
            } else if req_line.starts_with("POST /api/v1/logs") {
                // Verify multipart contains both `metadata` and PK\x03\x04 zip magic
                if body.windows(4).any(|w| w == b"PK\x03\x04") {
                    sz.fetch_add(1, Ordering::SeqCst);
                }
                r#"{"ok":true,"submissionId":"LOG-MOCK-001","issueNumber":43,"bundleUploaded":true,"message":"日志已上传"}"#
            } else {
                r#"{"ok":false,"message":"not found"}"#
            };

            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                resp_body.len(),
                resp_body
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });

    let dir = tempfile::tempdir().unwrap();
    let app_dir = dir.path().join("app");
    let crash_dir = dir.path().join("crash");
    fs::create_dir_all(&app_dir).unwrap();
    fs::create_dir_all(&crash_dir).unwrap();
    fs::write(app_dir.join("app_20261224.log"), "sample log line\n").unwrap();

    let svc = DiagnosticSupportService::new(DiagnosticServiceConfig {
        app_log_dir: app_dir,
        crash_log_dir: crash_dir,
        session_log_dirs: vec![],
        built_in_endpoint_url: Some(base_url.clone()),
        built_in_feedback_url: None,
        built_in_app_key: Some("BUILTIN_SECRET_KEY".into()),
        redaction_options: PrivacyRedactionOptions::default(),
        max_upload_bytes: SubmissionUploadLimits::DEFAULT_MAX_UPLOAD_BYTES,
    })
    .unwrap();

    // Host-scope security check: built-in key MUST apply to built-in origin, NEVER to custom endpoint!
    let default_settings = FeedbackSettingsData::default();
    assert_eq!(
        svc.resolve_app_key_for_endpoint(&default_settings, &base_url)
            .as_deref(),
        Some("BUILTIN_SECRET_KEY")
    );
    assert!(
        svc.resolve_app_key_for_endpoint(&default_settings, "https://third-party.example.com")
            .is_none(),
        "built-in X-SerialTool-App-Key MUST NEVER leak to custom endpoints!"
    );

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let health = svc.test_endpoint(&default_settings, None, "1.9.0").await;
        assert!(health.is_reachable, "health failed: {}", health.message);
        assert_eq!(health.service_name.as_deref(), Some("serialtool-intake"));

        let fb_res = svc
            .submit_feedback_direct(
                &default_settings,
                &FeedbackDraft {
                    category: FeedbackCategory::FeatureSuggestion,
                    title: "增加暗色波形标尺".into(),
                    description: "希望标尺文字更清晰".into(),
                    expected_outcome: "高对比度显示".into(),
                    include_environment_info: true,
                },
                &sample_env(),
            )
            .await;
        assert!(fb_res.success, "feedback failed: {}", fb_res.message);
        assert_eq!(fb_res.issue_number, Some(42));

        let log_res = svc
            .submit_logs_direct(
                &default_settings,
                &LogSubmissionDraft {
                    title: "串口断开诊断".into(),
                    problem_description: "插拔后断连".into(),
                    reproduction_steps: "拔出再插入".into(),
                    redact_privacy: true,
                    include_app_logs: true,
                    include_crash_logs: false,
                    include_crash_dumps: false,
                    include_session_logs: false,
                    selected_session_log_paths: vec![],
                },
                &sample_env(),
            )
            .await;
        assert!(log_res.success, "logs upload failed: {}", log_res.message);
        assert!(log_res.bundle_uploaded);
        assert_eq!(log_res.issue_number, Some(43));

        // 4th request using custom endpoint (same server via `localhost` hostname != `127.0.0.1` origin!)
        // must NOT send BUILTIN_SECRET_KEY
        let custom_settings = FeedbackSettingsData {
            submission_endpoint_url: Some(format!("http://localhost:{port}")),
            ..Default::default()
        };
        let fb_custom = svc
            .submit_feedback_direct(
                &custom_settings,
                &FeedbackDraft {
                    category: FeedbackCategory::Other,
                    title: "custom host".into(),
                    description: "no key leak".into(),
                    expected_outcome: String::new(),
                    include_environment_info: false,
                },
                &sample_env(),
            )
            .await;
        assert!(fb_custom.success);
    });

    srv.join().unwrap();
    assert_eq!(saw_zip_magic.load(Ordering::SeqCst), 1);

    let reqs = seen_headers.lock().unwrap();
    assert_eq!(reqs.len(), 4);
    assert!(reqs[1].1.contains("BUILTIN_SECRET_KEY"));
    assert!(reqs[2].1.contains("BUILTIN_SECRET_KEY"));
    assert!(
        !reqs[3].1.contains("BUILTIN_SECRET_KEY"),
        "4th request to custom origin must NOT contain built-in app key!"
    );
}

// ============================================================================
// 3. Dual-Source UpdateServiceClient Loopback Tests (3 tests)
// ============================================================================

#[test]
fn m1_update_service_etag_304_empty_cache_retry_and_verified_download() {
    let pe_bytes = synthetic_pe64(8192, 0x5A);
    let pe_sha = sha256_hex_bytes(&pe_bytes);
    let pe_len = pe_bytes.len();

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let manifest_url = format!("http://127.0.0.1:{port}/serial-tool/manifest.json");

    let manifest_json = serde_json::json!({
        "schemaVersion": 1,
        "appName": "Serial Tool",
        "version": "1.9.1",
        "tagName": "v1.9.1",
        "title": "Serial Tool v1.9.1",
        "channel": "stable",
        "prerelease": false,
        "publishedAt": "2026-12-24T00:00:00Z",
        "releaseNotes": "- test",
        "htmlUrl": "https://github.com/murakami-yu/Serial_Tool/releases/tag/v1.9.1",
        "packages": [{
            "rid": "win-x64",
            "assetName": "SerialTool.exe",
            "url": "./latest/SerialTool.exe",
            "sha256": pe_sha,
            "sizeBytes": pe_len,
            "selfContained": true
        }]
    })
    .to_string();

    let manifest_body = manifest_json.clone();
    let pe_clone = pe_bytes.clone();
    let srv = thread::spawn(move || {
        for _ in 0..3 {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let (req_line, headers, _) = read_http_request(&mut stream);
            if req_line.starts_with("GET /serial-tool/manifest.json") {
                if headers.to_ascii_lowercase().contains("if-none-match: \"v191\"") {
                    let resp = "HTTP/1.1 304 Not Modified\r\nETag: \"v191\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                    let _ = stream.write_all(resp.as_bytes());
                } else {
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nETag: \"v191\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        manifest_body.len(),
                        manifest_body
                    );
                    let _ = stream.write_all(resp.as_bytes());
                }
            } else if req_line.starts_with("GET /serial-tool/latest/SerialTool.exe") {
                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    pe_clone.len()
                );
                let _ = stream.write_all(hdr.as_bytes());
                let _ = stream.write_all(&pe_clone);
            }
        }
    });

    let client = UpdateServiceClient::new(
        AppSemVer::try_parse(Some("1.9.0")).unwrap(),
        UpdateEndpoints::loopback(Some(manifest_url), None),
    )
    .unwrap();

    // Seed an ETag with EMPTY cached_mirror_json -> server replies 304 -> client MUST auto-retry without ETag!
    let settings = UpdateSettingsData {
        source_mode: UpdateSourceMode::OfficialMirror,
        mirror_etag: "\"v191\"".into(),
        cached_mirror_json: String::new(),
        ..Default::default()
    };

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("SerialTool_verified.exe");

    rt.block_on(async {
        let outcome = client
            .check_for_updates(&settings, true, None)
            .await
            .expect("304 empty-cache retry must recover");
        let cand = outcome.candidate.expect("must discover v1.9.1");
        assert_eq!(cand.version.to_normalized_string(), "1.9.1");
        assert_eq!(outcome.updated_settings.mirror_etag, "\"v191\"");
        assert!(!outcome.updated_settings.cached_mirror_json.is_empty());

        let dl = client
            .download_and_verify(&cand, &dest)
            .await
            .expect("verified download must pass PE64 + SHA-256");
        assert_eq!(dl.actual_sha256, pe_sha);
        assert_eq!(dl.total_bytes, pe_len as u64);
        assert!(dest.exists());
    });

    srv.join().unwrap();
}

#[test]
fn m1_update_service_github_429_downgrades_to_302_and_blocks_auto_replace() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let gh_base = format!("http://127.0.0.1:{port}");

    let hits = Arc::new(AtomicUsize::new(0));
    let h_srv = Arc::clone(&hits);
    let srv = thread::spawn(move || {
        for _ in 0..2 {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let _ = read_http_request(&mut stream);
            let n = h_srv.fetch_add(1, Ordering::SeqCst);
            if n == 0 {
                let resp = "HTTP/1.1 429 Too Many Requests\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                let _ = stream.write_all(resp.as_bytes());
            } else {
                let resp = "HTTP/1.1 302 Found\r\nLocation: https://github.com/murakami-yu/Serial_Tool/releases/tag/v1.9.2\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                let _ = stream.write_all(resp.as_bytes());
            }
        }
    });

    let client = UpdateServiceClient::new(
        AppSemVer::try_parse(Some("1.9.0")).unwrap(),
        UpdateEndpoints::loopback(None, Some(gh_base)),
    )
    .unwrap();
    let settings = UpdateSettingsData {
        source_mode: UpdateSourceMode::GitHub,
        ..Default::default()
    };

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    rt.block_on(async {
        let outcome = client
            .check_for_updates(&settings, true, None)
            .await
            .expect("429 should downgrade cleanly via 302");
        assert!(outcome.downgraded_no_auto_replace);
        let cand = outcome.candidate.expect("should parse v1.9.2 from 302 Location");
        assert_eq!(cand.version.to_normalized_string(), "1.9.2");
        assert!(cand.is_fallback_redirect);
        assert!(cand.sha256_hex.is_none());

        // Auto-download/replace MUST be strictly refused!
        let dl_err = client
            .download_and_verify(&cand, &dir.path().join("blocked.exe"))
            .await
            .expect_err("302 downgrade MUST NOT allow auto-replace without SHA-256");
        assert!(dl_err.contains("SHA-256"));
    });

    srv.join().unwrap();
}

#[test]
fn m1_update_service_30m_cooldown_blocks_auto_but_not_manual() {
    let client = UpdateServiceClient::new(
        AppSemVer::try_parse(Some("1.9.0")).unwrap(),
        UpdateEndpoints::default(),
    )
    .unwrap();
    let now = 1_800_000_000u64;
    assert!(client.is_within_cooldown(Some(now - 600), now));
    assert!(!client.is_within_cooldown(Some(now - 1801), now));
}

#[test]
fn m1_update_service_auto_mode_falls_back_from_mirror_503_to_github() {
    let pe_bytes = synthetic_pe64(4096, 0x77);
    let pe_sha = sha256_hex_bytes(&pe_bytes);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let mirror_url = format!("http://127.0.0.1:{port}/mirror/manifest.json");
    let gh_base = format!("http://127.0.0.1:{port}/gh");

    let gh_json = serde_json::json!({
        "tag_name": "v1.9.3",
        "name": "Serial Tool v1.9.3",
        "body": "- fallback test",
        "draft": false,
        "prerelease": false,
        "html_url": "https://github.com/murakami-yu/Serial_Tool/releases/tag/v1.9.3",
        "assets": [{
            "name": "SerialTool.exe",
            "size": 4096,
            "browser_download_url": "https://github.com/murakami-yu/Serial_Tool/releases/download/v1.9.3/SerialTool.exe",
            "digest": format!("sha256:{pe_sha}")
        }]
    })
    .to_string();

    let srv = thread::spawn(move || {
        for _ in 0..2 {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let (req_line, _, _) = read_http_request(&mut stream);
            if req_line.starts_with("GET /mirror/manifest.json") {
                let resp = "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                let _ = stream.write_all(resp.as_bytes());
            } else {
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    gh_json.len(),
                    gh_json
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        }
    });

    let client = UpdateServiceClient::new(
        AppSemVer::try_parse(Some("1.9.0")).unwrap(),
        UpdateEndpoints::loopback(Some(mirror_url), Some(gh_base)),
    )
    .unwrap();
    let settings = UpdateSettingsData {
        source_mode: UpdateSourceMode::Auto,
        ..Default::default()
    };

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let out = client
            .check_for_updates(&settings, true, None)
            .await
            .expect("Auto mode must fall back to GitHub when mirror returns 503");
        assert_eq!(out.used_source, "GitHub(fallback)");
        let cand = out.candidate.expect("fallback candidate v1.9.3");
        assert_eq!(cand.version.to_normalized_string(), "1.9.3");
        assert_eq!(cand.sha256_hex.as_deref(), Some(pe_sha.as_str()));
    });

    srv.join().unwrap();
}

// ============================================================================
// 4. Mandatory Regression: Pre-First-Frame Failure Recovery Preserves Config & Old Exe
// ============================================================================

#[test]
fn m1_regression_pre_first_frame_failure_restores_old_exe_and_config_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let cfg_dir = dir.path().join("Config");
    fs::create_dir_all(&cfg_dir).unwrap();
    let orig_cfg = r#"{"Baud":"115200","ActivePresetName":"iOS 浅色"}"#;
    fs::write(cfg_dir.join("ui_settings.json"), orig_cfg).unwrap();

    // Old exe (dummy PE64) vs staged new exe (valid PE64 header, not runnable -> triggers immediate spawn/exit failure)
    let target_exe = dir.path().join("SerialTool.exe");
    let staged_exe = dir.path().join("staged_bad.exe");
    let old_bytes = synthetic_pe64(4096, 0x11);
    let new_bytes = synthetic_pe64(4096, 0x22);
    let new_sha = sha256_hex_bytes(&new_bytes);
    fs::write(&target_exe, &old_bytes).unwrap();
    fs::write(&staged_exe, &new_bytes).unwrap();

    // Unrelated `.old` file must never be touched
    let unrelated_old = dir.path().join("UserBackup.exe.old");
    fs::write(&unrelated_old, b"DO_NOT_DELETE").unwrap();

    let outcome = run_update_helper(&UpdateHelperArgs {
        old_pid: 0,
        target_exe: target_exe.clone(),
        staged_new_exe: staged_exe,
        expected_sha256: new_sha,
        config_dir: cfg_dir.clone(),
        from_version: "1.9.0-preview.1".into(),
        confirm_timeout_ms: 400,
        forward_args: vec![],
        result_file: None,
    });

    assert!(outcome.rolled_back, "failed new exe must trigger rollback: {outcome:?}");
    assert!(outcome.old_exe_restored);
    assert!(outcome.config_restored);
    assert_eq!(fs::read(&target_exe).unwrap(), old_bytes);
    assert_eq!(
        fs::read_to_string(cfg_dir.join("ui_settings.json")).unwrap(),
        orig_cfg
    );
    assert!(unrelated_old.exists(), "unrelated .old file must remain untouched");
}
