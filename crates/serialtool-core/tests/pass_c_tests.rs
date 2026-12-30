//! 1:1 golden tests for Pass C (Updating & Diagnostics pure logic):
//! - UpdatingTests (46 cases)
//! - DiagnosticSupportTests pure-logic subset (55 cases: PrivacyRedactor 9, ReportBuilder 16, EndpointValidator 27, Protocol 4 -> 56 cases)
//! Total: 102 test cases.

use std::time::Instant;

use regex::Regex;
use serialtool_core::diagnostics::{
    DiagnosticEndpointValidator, DiagnosticEnvironmentInfo, DiagnosticLogFileItem,
    DiagnosticLogKind, DiagnosticReportBuilder, DirectFeedbackPayload, DirectLogMetadataPayload,
    DirectSubmissionProtocol, FeedbackCategory, FeedbackDraft, LogSubmissionDraft,
    PrivacyRedactionOptions, PrivacyRedactor, SubmissionUploadLimits,
};
use serialtool_core::updating::{
    AppSemVer, DEFAULT_MIRROR_MANIFEST_URL, GITHUB_SOURCE_NAME, GitHubReleaseAssetDto,
    GitHubReleaseParser, MIRROR_SOURCE_NAME, MirrorManifestParser, ReleaseCandidate, TargetArch,
    UpdatePlanResolver,
};

// ==================== UpdatingTests (46 cases) ====================

mod updating_tests {
    use super::*;

    fn make_candidate(tag: &str, prerelease: bool) -> ReleaseCandidate {
        let ver = AppSemVer::parse(tag).unwrap();
        ReleaseCandidate {
            version: ver,
            tag_name: tag.to_owned(),
            title: format!("Serial Tool {tag}"),
            release_notes: "notes".to_owned(),
            is_prerelease: prerelease,
            published_at: None,
            html_url: format!("https://github.com/murakami-yu/Serial_Tool/releases/tag/{tag}"),
            asset_name: "SerialTool.exe".to_owned(),
            asset_size: 76_000_000,
            download_url: format!("https://github.com/murakami-yu/Serial_Tool/releases/download/{tag}/SerialTool.exe"),
            sha256_hex: Some("394a4a6480d7ee065f2359037fea0142f9d61f4be3f2a2afcb8b8dee38c2559d".to_owned()),
            is_fallback_redirect: false,
            source_name: String::new(),
        }
    }

    macro_rules! semver_valid_test {
        ($name:ident, $raw:expr, $maj:expr, $min:expr, $pat:expr, $rev:expr, $pre:expr, $build:expr) => {
            #[test]
            fn $name() {
                let v = AppSemVer::try_parse(Some($raw)).expect("valid semver");
                assert_eq!($maj, v.major);
                assert_eq!($min, v.minor);
                assert_eq!($pat, v.patch);
                assert_eq!($rev, v.revision);
                assert_eq!($pre, v.prerelease);
                assert_eq!($build, v.build_metadata);
                assert_eq!(!$pre.is_empty(), v.is_prerelease());
            }
        };
    }

    semver_valid_test!(semver_valid_1, "1.6.0", 1, 6, 0, 0, "", "");
    semver_valid_test!(semver_valid_2, "v1.6.0", 1, 6, 0, 0, "", "");
    semver_valid_test!(semver_valid_3, "V1.7.0-preview.4+b4d6d30", 1, 7, 0, 0, "preview.4", "b4d6d30");
    semver_valid_test!(semver_valid_4, "1.6.0-preview", 1, 6, 0, 0, "preview", "");
    semver_valid_test!(semver_valid_5, "1.6.0.2", 1, 6, 0, 2, "", "");
    semver_valid_test!(semver_valid_6, "2.0", 2, 0, 0, 0, "", "");

    macro_rules! semver_invalid_test {
        ($name:ident, $raw:expr) => {
            #[test]
            fn $name() {
                assert!(AppSemVer::try_parse($raw).is_none());
            }
        };
    }

    semver_invalid_test!(semver_invalid_01, None);
    semver_invalid_test!(semver_invalid_02, Some(""));
    semver_invalid_test!(semver_invalid_03, Some("   "));
    semver_invalid_test!(semver_invalid_04, Some("v"));
    semver_invalid_test!(semver_invalid_05, Some("1"));
    semver_invalid_test!(semver_invalid_06, Some("1.2.3.4.5"));
    semver_invalid_test!(semver_invalid_07, Some("1.2.3-"));
    semver_invalid_test!(semver_invalid_08, Some("1.2.3-preview..2"));
    semver_invalid_test!(semver_invalid_09, Some("1.2.3+"));
    semver_invalid_test!(semver_invalid_10, Some("abc.def.ghi"));
    semver_invalid_test!(semver_invalid_11, Some("-1.0.0"));

    #[test]
    fn app_semver_ordering_follows_semver_precedence() {
        let ordered = [
            "v1.5.22",
            "v1.6.0-1",
            "v1.6.0-alpha",
            "v1.6.0-preview",
            "v1.6.0-preview.2",
            "v1.6.0-preview.3",
            "v1.6.0-preview.4",
            "v1.6.0-preview.10",
            "v1.6.0+abc1234",
            "v1.6.0.1",
            "v1.7.0-preview.1",
            "v1.7.0",
        ]
        .map(|s| AppSemVer::parse(s).unwrap());

        for w in ordered.windows(2) {
            assert!(w[0] < w[1], "Expected {} < {}", w[0], w[1]);
            assert!(w[1] > w[0], "Expected {} > {}", w[1], w[0]);
            assert_ne!(w[0], w[1]);
        }
    }

    #[test]
    fn app_semver_build_metadata_ignored_in_equality() {
        let a = AppSemVer::parse("1.6.0+sha111").unwrap();
        let b = AppSemVer::parse("v1.6.0+sha222").unwrap();
        let c = AppSemVer::parse("1.6.0.0").unwrap();

        assert_eq!(a, b);
        assert_eq!(a, c);
        assert_eq!(std::cmp::Ordering::Equal, a.cmp(&b));
        assert_eq!("1.6.0", a.to_normalized_string());
        assert_eq!("v1.6.0", a.to_tag_string());
    }

    macro_rules! sha256_extract_test {
        ($name:ident, $digest:expr, $exp_ok:expr, $exp_hex:expr) => {
            #[test]
            fn $name() {
                let res = GitHubReleaseParser::try_extract_sha256_hex(Some($digest));
                assert_eq!($exp_ok, res.is_some());
                assert_eq!($exp_hex, res.as_deref().unwrap_or(""));
            }
        };
    }

    sha256_extract_test!(sha256_extract_1, "sha256:394A4A6480D7EE065F2359037FEA0142F9D61F4BE3F2A2AFCB8B8DEE38C2559D", true, "394a4a6480d7ee065f2359037fea0142f9d61f4be3f2a2afcb8b8dee38c2559d");
    sha256_extract_test!(sha256_extract_2, "394a4a6480d7ee065f2359037fea0142f9d61f4be3f2a2afcb8b8dee38c2559d", true, "394a4a6480d7ee065f2359037fea0142f9d61f4be3f2a2afcb8b8dee38c2559d");
    sha256_extract_test!(sha256_extract_3, "sha256:short", false, "");
    sha256_extract_test!(sha256_extract_4, "md5:394a4a6480d7ee065f2359037fea0142f9d61f4be3f2a2afcb8b8dee38c2559d", false, "");
    sha256_extract_test!(sha256_extract_5, "", false, "");

    #[test]
    fn github_single_release_json_extracts_candidate_and_digest() {
        let json = r###"{
          "tag_name": "v1.7.0",
          "name": "Serial Tool v1.7.0 — 在线自更新正式版",
          "body": "## 新特性\n- 支持在线检测与下载更新",
          "draft": false,
          "prerelease": false,
          "html_url": "https://github.com/murakami-yu/Serial_Tool/releases/tag/v1.7.0",
          "published_at": "2026-12-07T01:00:00Z",
          "assets": [
            {
              "name": "SerialTool_v1.7.0_win-arm64.exe",
              "size": 70000000,
              "browser_download_url": "https://github.com/murakami-yu/Serial_Tool/releases/download/v1.7.0/SerialTool_v1.7.0_win-arm64.exe",
              "digest": "sha256:1111111111111111111111111111111111111111111111111111111111111111"
            },
            {
              "name": "SerialTool_v1.7.0_win-x64.exe",
              "size": 76281775,
              "browser_download_url": "https://github.com/murakami-yu/Serial_Tool/releases/download/v1.7.0/SerialTool_v1.7.0_win-x64.exe",
              "digest": "sha256:394a4a6480d7ee065f2359037fea0142f9d61f4be3f2a2afcb8b8dee38c2559d"
            }
          ]
        }"###;

        let x64 = GitHubReleaseParser::try_parse_single_release_json(json, TargetArch::X64).unwrap();
        assert_eq!(AppSemVer::parse("1.7.0").unwrap(), x64.version);
        assert_eq!("SerialTool_v1.7.0_win-x64.exe", x64.asset_name);
        assert_eq!(76281775, x64.asset_size);
        assert_eq!(Some("394a4a6480d7ee065f2359037fea0142f9d61f4be3f2a2afcb8b8dee38c2559d"), x64.sha256_hex.as_deref());
        assert!(!x64.is_prerelease);

        let arm = GitHubReleaseParser::try_parse_single_release_json(json, TargetArch::Arm64).unwrap();
        assert_eq!("SerialTool_v1.7.0_win-arm64.exe", arm.asset_name);
    }

    #[test]
    fn github_single_release_json_fixed_asset_name_across_arches() {
        let json = r#"{
          "tag_name": "v1.7.1",
          "name": "Serial Tool v1.7.1",
          "body": "固定发布包名测试",
          "draft": false,
          "prerelease": false,
          "html_url": "https://github.com/murakami-yu/Serial_Tool/releases/tag/v1.7.1",
          "published_at": "2026-12-07T02:00:00Z",
          "assets": [
            {
              "name": "SerialTool.exe",
              "size": 76320000,
              "browser_download_url": "https://github.com/murakami-yu/Serial_Tool/releases/download/v1.7.1/SerialTool.exe",
              "digest": "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
            }
          ]
        }"#;

        for arch in [TargetArch::X64, TargetArch::Arm64, TargetArch::X86] {
            let c = GitHubReleaseParser::try_parse_single_release_json(json, arch).unwrap();
            assert_eq!(AppSemVer::parse("1.7.1").unwrap(), c.version);
            assert_eq!("SerialTool.exe", c.asset_name);
            assert_eq!("https://github.com/murakami-yu/Serial_Tool/releases/download/v1.7.1/SerialTool.exe", c.download_url);
            assert_eq!(Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"), c.sha256_hex.as_deref());
        }
    }

    #[test]
    fn github_select_best_exe_asset_fixed_with_optional_arm64() {
        let assets = [
            GitHubReleaseAssetDto {
                name: Some("SerialTool-arm64.exe".to_owned()),
                size: 70_000_000,
                browser_download_url: Some("https://github.com/murakami-yu/Serial_Tool/releases/download/v1.8.0/SerialTool-arm64.exe".to_owned()),
                ..Default::default()
            },
            GitHubReleaseAssetDto {
                name: Some("SerialTool.exe".to_owned()),
                size: 76_000_000,
                browser_download_url: Some("https://github.com/murakami-yu/Serial_Tool/releases/download/v1.8.0/SerialTool.exe".to_owned()),
                ..Default::default()
            },
        ];

        assert_eq!(Some("SerialTool.exe"), GitHubReleaseParser::select_best_exe_asset(&assets, TargetArch::X64).and_then(|a| a.name.as_deref()));
        assert_eq!(Some("SerialTool-arm64.exe"), GitHubReleaseParser::select_best_exe_asset(&assets, TargetArch::Arm64).and_then(|a| a.name.as_deref()));
    }

    #[test]
    fn github_rejects_untrusted_download_domain() {
        let json = r#"{
          "tag_name": "v1.8.0",
          "draft": false,
          "prerelease": false,
          "assets": [
            {
              "name": "SerialTool_v1.8.0_win-x64.exe",
              "size": 1024,
              "browser_download_url": "http://evil.example.com/SerialTool_v1.8.0_win-x64.exe"
            }
          ]
        }"#;
        assert!(GitHubReleaseParser::try_parse_single_release_json(json, TargetArch::X64).is_none());
    }

    #[test]
    fn github_redirect_fallback_constructs_official_url() {
        let c = GitHubReleaseParser::try_create_from_latest_redirect_location(
            "https://github.com/murakami-yu/Serial_Tool/releases/tag/v1.7.2",
            "murakami-yu",
            "Serial_Tool",
            TargetArch::X64,
        )
        .unwrap();
        assert!(c.is_fallback_redirect);
        assert_eq!(AppSemVer::parse("1.7.2").unwrap(), c.version);
        assert_eq!("SerialTool.exe", c.asset_name);
        assert_eq!("https://github.com/murakami-yu/Serial_Tool/releases/download/v1.7.2/SerialTool.exe", c.download_url);
        assert!(c.sha256_hex.is_none());
    }

    #[test]
    fn update_plan_resolver_respects_channel_and_skipped_version() {
        let candidates = [
            make_candidate("v1.6.0", false),
            make_candidate("v1.7.0-preview.1", true),
            make_candidate("v1.7.0-preview.2", true),
            make_candidate("v1.6.1", false),
        ];
        let current = AppSemVer::parse("1.6.0").unwrap();

        let stable = UpdatePlanResolver::select_available_update(&current, &candidates, false, None, false).unwrap();
        assert_eq!(AppSemVer::parse("1.6.1").unwrap(), stable.version);

        let preview = UpdatePlanResolver::select_available_update(&current, &candidates, true, None, false).unwrap();
        assert_eq!(AppSemVer::parse("1.7.0-preview.2").unwrap(), preview.version);

        assert!(UpdatePlanResolver::select_available_update(&current, &candidates, false, Some("1.6.1"), false).is_none());

        let manual = UpdatePlanResolver::select_available_update(&current, &candidates, false, Some("1.6.1"), true).unwrap();
        assert_eq!(AppSemVer::parse("1.6.1").unwrap(), manual.version);
    }

    #[test]
    fn update_plan_resolver_preview_user_upgrades_to_stable() {
        let current = AppSemVer::parse("1.7.0-preview.4").unwrap();
        let candidates = [make_candidate("v1.7.0", false)];
        let next = UpdatePlanResolver::select_available_update(&current, &candidates, false, None, false).unwrap();
        assert_eq!(AppSemVer::parse("1.7.0").unwrap(), next.version);
    }

    macro_rules! resolve_filename_test {
        ($name:ident, $cur:expr, $remote:expr, $ver:expr, $exp:expr) => {
            #[test]
            fn $name() {
                let actual = UpdatePlanResolver::resolve_target_executable_file_name(
                    $cur,
                    $remote,
                    &AppSemVer::parse($ver).unwrap(),
                );
                assert_eq!($exp, actual);
            }
        };
    }

    resolve_filename_test!(resolve_name_1, r"D:\Tools\SerialTool.exe", Some("SerialTool.exe"), "1.7.1", "SerialTool.exe");
    resolve_filename_test!(resolve_name_2, r"D:\Tools\Serial Tool.exe", Some("SerialTool.exe"), "1.7.1", "Serial Tool.exe");
    resolve_filename_test!(resolve_name_3, r"D:\Tools\串口调试助手.exe", Some("SerialTool.exe"), "1.7.1", "串口调试助手.exe");
    resolve_filename_test!(resolve_name_4, r"D:\Tools\SerialTool_v1.7.0_win-x64.exe", Some("SerialTool.exe"), "1.7.1", "SerialTool.exe");
    resolve_filename_test!(resolve_name_5, r"D:\Tools\SerialTool_v1.6.0-preview.4_win-x64.exe", Some("SerialTool.exe"), "1.7.1", "SerialTool.exe");
    resolve_filename_test!(resolve_name_6, r"D:\Tools\SerialTool_v1.6.0_win-x64.exe", Some("SerialTool_v1.7.0_win-x64.exe"), "1.7.0", "SerialTool_v1.7.0_win-x64.exe");
    resolve_filename_test!(resolve_name_7, r"D:\Tools\SerialTool_v1.7.0_win-x64.exe", Some("../evil.txt"), "1.7.1", "SerialTool.exe");
    resolve_filename_test!(resolve_name_8, r"D:\Tools\SerialTool_v1.7.0_win-x64.exe", None, "1.7.1", "SerialTool.exe");

    #[test]
    fn update_plan_resolver_valid_pe_and_rejects_html() {
        let mut fake_pe = [0u8; 256];
        fake_pe[0] = b'M';
        fake_pe[1] = b'Z';
        fake_pe[0x3C..0x40].copy_from_slice(&0x80i32.to_le_bytes());
        fake_pe[0x80..0x84].copy_from_slice(b"PE\0\0");
        fake_pe[0x84..0x86].copy_from_slice(&0x8664u16.to_le_bytes());
        assert!(UpdatePlanResolver::is_valid_windows_executable_header(&fake_pe));

        let html = b"<!DOCTYPE html><html><body>Login Required</body></html>";
        assert!(!UpdatePlanResolver::is_valid_windows_executable_header(html));
    }

    #[test]
    fn mirror_manifest_parser_valid_resolves_relative_url_and_sha256() {
        let json = r###"{
          "schemaVersion": 1,
          "appName": "Serial Tool",
          "version": "1.8.4",
          "tagName": "v1.8.4",
          "title": "Serial Tool v1.8.4 — 官方镜像自更新支持",
          "channel": "stable",
          "prerelease": false,
          "publishedAt": "2026-12-10T16:00:00Z",
          "releaseNotes": "## 新特性\n- 支持官方镜像与 GitHub 自由切换",
          "htmlUrl": "https://github.com/murakami-yu/Serial_Tool/releases/tag/v1.8.4",
          "packages": [
            {
              "rid": "win-x64",
              "assetName": "SerialTool.exe",
              "url": "./latest/SerialTool.exe",
              "sha256": "d942d9b9c57b0eb2a3be3c0fbdf007751d1b8497a6df04e7a2bdaae113e67595",
              "sizeBytes": 89351368,
              "selfContained": true
            }
          ]
        }"###;

        let c = MirrorManifestParser::try_parse_manifest_json(json, DEFAULT_MIRROR_MANIFEST_URL, TargetArch::X64, false).unwrap();
        assert_eq!(AppSemVer::parse("1.8.4").unwrap(), c.version);
        assert_eq!("v1.8.4", c.tag_name);
        assert_eq!("SerialTool.exe", c.asset_name);
        assert_eq!(89351368, c.asset_size);
        assert_eq!("https://app.cor2m4tes.com/serial-tool/latest/SerialTool.exe", c.download_url);
        assert_eq!(Some("d942d9b9c57b0eb2a3be3c0fbdf007751d1b8497a6df04e7a2bdaae113e67595"), c.sha256_hex.as_deref());
        assert_eq!(MIRROR_SOURCE_NAME, c.source_name);
        assert!(!c.is_prerelease);

        let arm = MirrorManifestParser::try_parse_manifest_json(json, DEFAULT_MIRROR_MANIFEST_URL, TargetArch::Arm64, false).unwrap();
        assert_eq!("https://app.cor2m4tes.com/serial-tool/latest/SerialTool.exe", arm.download_url);
    }

    macro_rules! mirror_domain_test {
        ($name:ident, $url:expr, $exp:expr) => {
            #[test]
            fn $name() {
                let json = format!(r#"{{
                  "schemaVersion": 1,
                  "version": "1.8.4",
                  "packages": [
                    {{
                      "rid": "win-x64",
                      "assetName": "SerialTool.exe",
                      "url": "{}",
                      "sha256": "d942d9b9c57b0eb2a3be3c0fbdf007751d1b8497a6df04e7a2bdaae113e67595",
                      "sizeBytes": 1024
                    }}
                  ]
                }}"#, $url);
                let ok = MirrorManifestParser::try_parse_manifest_json(&json, DEFAULT_MIRROR_MANIFEST_URL, TargetArch::X64, false).is_some();
                assert_eq!($exp, ok);
            }
        };
    }

    mirror_domain_test!(mirror_domain_evil, "https://evil.example.com/SerialTool.exe", false);
    mirror_domain_test!(mirror_domain_http, "http://app.cor2m4tes.com/serial-tool/latest/SerialTool.exe", false);
    mirror_domain_test!(mirror_domain_https_ok, "https://app.cor2m4tes.com/serial-tool/latest/SerialTool.exe", true);

    #[test]
    fn mirror_manifest_allows_loopback_only_when_enabled() {
        let json = r#"{
          "schemaVersion": 1,
          "version": "1.8.4",
          "packages": [
            {
              "rid": "win-x64",
              "assetName": "SerialTool.exe",
              "url": "./latest/SerialTool.exe",
              "sizeBytes": 4096
            }
          ]
        }"#;
        let loopback = "http://127.0.0.1:18080/serial-tool/manifest.json";
        assert!(MirrorManifestParser::try_parse_manifest_json(json, loopback, TargetArch::X64, false).is_none());
        let c = MirrorManifestParser::try_parse_manifest_json(json, loopback, TargetArch::X64, true).unwrap();
        assert_eq!("http://127.0.0.1:18080/serial-tool/latest/SerialTool.exe", c.download_url);
    }

    #[test]
    fn update_plan_resolver_auto_tie_breaking_prefers_earlier_mirror() {
        let mut mirror = make_candidate("v1.8.4", false);
        mirror.download_url = "https://app.cor2m4tes.com/serial-tool/latest/SerialTool.exe".to_owned();
        mirror.source_name = MIRROR_SOURCE_NAME.to_owned();

        let mut github = make_candidate("v1.8.4", false);
        github.source_name = GITHUB_SOURCE_NAME.to_owned();

        let candidates = [mirror, github];
        let chosen = UpdatePlanResolver::select_available_update(
            &AppSemVer::parse("1.8.3").unwrap(),
            &candidates,
            false,
            None,
            false,
        )
        .unwrap();
        assert_eq!(MIRROR_SOURCE_NAME, chosen.source_name);
        assert!(chosen.download_url.starts_with("https://app.cor2m4tes.com/"));
    }
}

// ==================== DiagnosticSupportTests pure-logic (56 cases) ====================

mod diagnostics_tests {
    use super::*;

    fn sample_env(conn: &str) -> DiagnosticEnvironmentInfo {
        DiagnosticEnvironmentInfo {
            app_version: "1.7.5".to_owned(),
            os_version: "Microsoft Windows NT 10.0.22631.0".to_owned(),
            dot_net_version: ".NET 10.0.1".to_owned(),
            os_architecture: "X64".to_owned(),
            process_architecture: "X64".to_owned(),
            performance_mode: "自动 (Auto)".to_owned(),
            is_low_power: false,
            low_power_reason: "标准硬件".to_owned(),
            active_view_name: "调试".to_owned(),
            connection_summary: conn.to_owned(),
        }
    }

    #[test]
    fn privacy_redactor_null_and_empty() {
        let r1 = PrivacyRedactor::redact_with_stats(None, None);
        let r2 = PrivacyRedactor::redact_with_stats(Some(""), None);
        assert_eq!("", r1.text);
        assert_eq!(0, r1.replacement_count);
        assert_eq!("", r2.text);
        assert_eq!(0, r2.replacement_count);
        assert_eq!("", PrivacyRedactor::redact(None, None));
    }

    #[test]
    fn privacy_redactor_preserves_line_endings_deterministic_idempotent() {
        let opts = PrivacyRedactionOptions {
            machine_name: Some("DEV-WORKSTATION-01".to_owned()),
            user_name: Some("Alice".to_owned()),
            base_directory: Some(r"C:\Users\Alice\Desktop\SerialTool\".to_owned()),
        };
        let input = concat!(
            "机器: DEV-WORKSTATION-01 / Microsoft Windows NT 10.0.22631.0\r\n",
            "基目录 C:\\Users\\Alice\\Desktop\\SerialTool\\\r\n",
            "SSH alice@192.168.1.50:22（密码认证）\n",
            "J-Link S/N 601012345"
        );

        let first = PrivacyRedactor::redact_with_stats(Some(input), Some(&opts));
        let repeat = PrivacyRedactor::redact_with_stats(Some(input), Some(&opts));
        let second = PrivacyRedactor::redact_with_stats(Some(&first.text), Some(&opts));

        assert_eq!(first.text, repeat.text);
        assert_eq!(first.replacement_count, repeat.replacement_count);
        assert!(first.replacement_count >= 4);
        assert_eq!(first.text, second.text);
        assert_eq!(0, second.replacement_count);
        assert!(first.text.contains("10.0.22631.0\r\n基目录"));
        assert!(first.text.contains("SerialTool\\\r\nSSH"));
        assert!(first.text.contains("（密码认证）\nJ-Link"));
    }

    #[test]
    fn privacy_redactor_windows_and_unix_user_paths_keep_system_folders() {
        let input = concat!(
            "Win1: C:\\Users\\MurakamiYu\\AppData\\Local\\SerialTool\\Logs\\app.log\n",
            "Win2: D:/Users/John Doe/Projects/app.exe\n",
            "WinEnd: 目录 C:\\Users\\Alice 无法访问 D:\\Logs\\app.log\n",
            "WinPublic: C:\\Users\\Public\\Documents\\demo.txt\n",
            "Mac: /Users/bob/work/serial.log\n",
            "Linux: /home/charlie/.ssh/known_hosts\n",
            "WebUrl: https://example.com/Users/docs/readme"
        );
        let res = PrivacyRedactor::redact_with_stats(Some(input), None);
        assert!(res.text.contains(r"C:\Users\<user>\AppData\Local\SerialTool\Logs\app.log"));
        assert!(res.text.contains("D:/Users/<user>/Projects/app.exe"));
        assert!(res.text.contains(r"目录 C:\Users\<user> 无法访问 D:\Logs\app.log"));
        assert!(res.text.contains(r"C:\Users\Public\Documents\demo.txt"));
        assert!(res.text.contains("/Users/<user>/work/serial.log"));
        assert!(res.text.contains("/home/<user>/.ssh/known_hosts"));
        assert!(res.text.contains("https://example.com/Users/docs/readme"));
        assert_eq!(5, res.replacement_count);
    }

    #[test]
    fn privacy_redactor_explicit_machine_and_username_context_aware() {
        let opts = PrivacyRedactionOptions {
            machine_name: Some("DESKTOP-9988".to_owned()),
            user_name: Some("test".to_owned()),
            base_directory: Some(r"C:\Users\test\SerialTool".to_owned()),
        };
        let input1 = r"Run unit test on DESKTOP-9988 with user=test, CORP\test, path D:\profiles\test\cfg and C:\Users\test\Logs\app\app_20261210.log";
        let r1 = PrivacyRedactor::redact_with_stats(Some(input1), Some(&opts));
        assert!(r1.text.contains("Run unit test on <machine>"));
        assert!(r1.text.contains("user=<user>"));
        assert!(r1.text.contains(r"CORP\<user>"));
        assert!(r1.text.contains(r"D:\profiles\<user>\cfg"));
        assert!(r1.text.contains(r"C:\Users\<user>\Logs\app\app_20261210.log"));

        let opts_app = PrivacyRedactionOptions {
            user_name: Some("app".to_owned()),
            ..Default::default()
        };
        let r2 = PrivacyRedactor::redact_with_stats(
            Some(r"C:\Users\app\SerialTool\Logs\app\app_20261210.log user=app"),
            Some(&opts_app),
        );
        assert_eq!(r"C:\Users\<user>\SerialTool\Logs\app\app_20261210.log user=<user>", r2.text);

        let opts_base = PrivacyRedactionOptions {
            base_directory: Some(r"C:\Users\SecretDev\Tools\SerialTool".to_owned()),
            ..Default::default()
        };
        let r3 = PrivacyRedactor::redact_with_stats(Some("登录失败 user=SecretDev"), Some(&opts_base));
        assert_eq!("登录失败 user=<user>", r3.text);
    }

    #[test]
    fn privacy_redactor_ssh_uri_credentials_and_secrets_preserve_serial_baud() {
        let input = concat!(
            "串口 COM3 @ 115200 8N1\n",
            "SSH alice@192.168.1.50:22（密码认证）\n",
            "uri1: ssh://bob@dev-server.internal:2222\n",
            "uri2: https://ops:p@ssw0rd@proxy.corp.local:8443/api\n",
            "kv1: password=mySecret123 token=\"ghp_1234567890\" secret='top secret val'\n",
            "hdr: Authorization: Bearer eyJhbGciOiJIUzI1NiJ9.abc.def\n",
            "safe: https://github.com/murakami-yu/Serial_Tool"
        );
        let res = PrivacyRedactor::redact_with_stats(Some(input), None);
        assert!(res.text.contains("串口 COM3 @ 115200 8N1"));
        assert!(res.text.contains("SSH <user>@<host>:22（密码认证）"));
        assert!(res.text.contains("uri1: ssh://<user>@<host>:2222"));
        assert!(res.text.contains("uri2: https://<user>:<secret>@<host>:8443/api"));
        assert!(res.text.contains("password=<secret>"));
        assert!(res.text.contains("token=\"<secret>\""));
        assert!(res.text.contains("secret='<secret>'"));
        assert!(res.text.contains("Authorization: Bearer <secret>"));
        assert!(res.text.contains("https://github.com/murakami-yu/Serial_Tool"));
        assert!(!res.text.contains("alice"));
        assert!(!res.text.contains("mySecret123"));
        assert!(!res.text.contains("ghp_1234567890"));
        assert!(!res.text.contains("top secret val"));
    }

    #[test]
    fn privacy_redactor_ipv4_ipv6_preserve_loopback_and_versions() {
        let input = concat!(
            "Local: 127.0.0.1:8080 Any: 0.0.0.0:0\n",
            "Lan: TCP 192.168.1.50:5000 Public: 8.8.8.8\n",
            "WinVer: Microsoft Windows NT 10.0.22631.0\n",
            "AsmVer: SerialTool.App, Version=1.7.5.0, Core Version=10.0.0.0, Tag v1.7.5.0\n",
            "IPv6A: [2001:db8::1]:8080 IPv6B: fe80::1a2b:3c4d:5e6f:7890%12\n",
            "IPv6Mapped: ::ffff:192.168.1.99\n",
            "Time: [2026-12-10 12:34:56.789] Code: global::System.String"
        );
        let res = PrivacyRedactor::redact_with_stats(Some(input), None);
        assert!(res.text.contains("Local: 127.0.0.1:8080 Any: 0.0.0.0:0"));
        assert!(res.text.contains("Lan: TCP <ip>:5000 Public: <ip>"));
        assert!(res.text.contains("Microsoft Windows NT 10.0.22631.0"));
        assert!(res.text.contains("Version=1.7.5.0, Core Version=10.0.0.0, Tag v1.7.5.0"));
        assert!(res.text.contains("IPv6A: [<ipv6>]:8080 IPv6B: <ipv6>"));
        assert!(res.text.contains("IPv6Mapped: <ipv6>"));
        assert!(res.text.contains("[2026-12-10 12:34:56.789] Code: global::System.String"));
    }

    #[test]
    fn privacy_redactor_jlink_and_usb_serials_keep_vid_pid() {
        let input = concat!(
            "探测到 J-Link S/N 601012345\n",
            "S/N: 987654321, SN=AB12CD34, SerialNumber=000601012345\n",
            "Empty: SerialNumber=null, S/N not found\n",
            "Usb1: USB\\VID_1366&PID_0101\\000601012345\n",
            "Usb2: USB\\VID_1A86&PID_7523&MI_00\\5&1234AB56&0&3\n",
            "Ftdi: FTDIBUS\\VID_0403+PID_6001+A50285BIA\\0000"
        );
        let res = PrivacyRedactor::redact_with_stats(Some(input), None);
        assert!(res.text.contains("J-Link S/N <serial>"));
        assert!(res.text.contains("S/N: <serial>, SN=<serial>, SerialNumber=<serial>"));
        assert!(res.text.contains("SerialNumber=null, S/N not found"));
        assert!(res.text.contains(r"USB\VID_1366&PID_0101\<serial>"));
        assert!(res.text.contains(r"USB\VID_1A86&PID_7523&MI_00\<serial>"));
        assert!(res.text.contains(r"FTDIBUS\VID_0403+PID_6001+<serial>\0000"));
        assert!(!res.text.contains("601012345"));
        assert!(!res.text.contains("AB12CD34"));
        assert!(!res.text.contains("A50285BIA"));
    }

    #[test]
    fn privacy_redactor_regression_usb_redos_json_secrets_markdown_versions() {
        let pathological = format!(r"USB\VID_1234&PID_5678{}", "&a".repeat(40));
        let start = Instant::now();
        let redos = PrivacyRedactor::redact_with_stats(Some(&pathological), None);
        assert_eq!(pathological, redos.text);
        assert_eq!(0, redos.replacement_count);
        assert!(start.elapsed().as_millis() < 500);

        let json_in = r#"{"password": "mySecret123", "api_key": "sk-test-9999", "token":"ghp_xyz789", "secret": null}"#;
        let json_res = PrivacyRedactor::redact_with_stats(Some(json_in), None);
        assert!(json_res.text.contains(r#""password": "<secret>""#));
        assert!(json_res.text.contains(r#""api_key": "<secret>""#));
        assert!(json_res.text.contains(r#""token":"<secret>""#));
        assert!(json_res.text.contains(r#""secret": null"#));
        assert_eq!(3, json_res.replacement_count);

        let mut env = sample_env("COM3@115200 8N1");
        env.app_version = "1.7.5.0".to_owned();
        let md = DiagnosticReportBuilder::build_environment_markdown(&env, true, None);
        assert!(md.contains("- **软件版本**: `1.7.5.0`"));
        assert!(md.contains("- **连接状态**: `COM3@115200 8N1`"));
        assert!(!md.contains("<ip>"));
        assert!(!md.contains("<user>@<host>"));
    }

    #[test]
    fn privacy_redactor_utf16_lookback_with_chinese_emoji_version_and_ip() {
        // M0 spec mandatory check: Chinese + 4-byte emoji + version + IPv4 within 28 UTF-16 code units never panics
        let input = "状态🚀🎉中文测试前缀版本: 1.9.0.0 连接🚀目标 10.20.30.40 结束";
        let res = PrivacyRedactor::redact_with_stats(Some(input), None);
        assert!(res.text.contains("版本: 1.9.0.0"));
        assert!(res.text.contains("连接🚀目标 <ip> 结束"));
        assert_eq!(1, res.replacement_count);
    }

    macro_rules! category_test {
        ($name:ident, $cat:expr, $exp_name:expr, $exp_lbl:expr) => {
            #[test]
            fn $name() {
                assert_eq!($exp_name, DiagnosticReportBuilder::category_display_name($cat));
                let labels = DiagnosticReportBuilder::category_github_labels($cat);
                assert!(labels.contains(&$exp_lbl));
                assert!(labels.contains(&"feedback"));
            }
        };
    }

    category_test!(cat_feature, FeedbackCategory::FeatureSuggestion, "功能建议", "enhancement");
    category_test!(cat_bug, FeedbackCategory::BugReport, "缺陷反馈", "bug");
    category_test!(cat_uiux, FeedbackCategory::UiUxImprovement, "界面与体验", "ui/ux");
    category_test!(cat_perf, FeedbackCategory::PerformanceIssue, "性能优化", "performance");
    category_test!(cat_other, FeedbackCategory::Other, "其他", "feedback");

    macro_rules! format_size_test {
        ($name:ident, $bytes:expr, $exp:expr) => {
            #[test]
            fn $name() {
                assert_eq!($exp, DiagnosticReportBuilder::format_file_size($bytes));
            }
        };
    }

    format_size_test!(fmt_size_neg, -10, "0 字节");
    format_size_test!(fmt_size_zero, 0, "0 字节");
    format_size_test!(fmt_size_bytes, 512, "512 字节");
    format_size_test!(fmt_size_kb, 1536, "1.5 KB");
    format_size_test!(fmt_size_mb, 2 * 1024 * 1024, "2.00 MB");
    format_size_test!(fmt_size_gb, 3 * 1024 * 1024 * 1024, "3.00 GB");

    #[test]
    fn report_builder_extract_log_tail_honors_line_and_char_caps() {
        let text: String = (1..=200)
            .map(|i| format!("line-{i:03}: sample diagnostic payload\r\n"))
            .collect();

        let tail_lines = DiagnosticReportBuilder::extract_log_tail(Some(&text), 10, 10000);
        let split: Vec<&str> = tail_lines.split('\n').collect();
        assert_eq!(10, split.len());
        assert!(split[0].starts_with("line-191:"));
        assert!(split[9].starts_with("line-200:"));

        let tail_chars = DiagnosticReportBuilder::extract_log_tail(Some(&text), 200, 120);
        assert!(tail_chars.chars().count() <= 120);
        assert!(tail_chars.contains("line-200:"));

        assert_eq!("", DiagnosticReportBuilder::extract_log_tail(None, 120, 12000));
        assert_eq!("", DiagnosticReportBuilder::extract_log_tail(Some(""), 120, 12000));
    }

    #[test]
    fn report_builder_build_log_submission_markdown_redacts_and_strips_zip_path() {
        let draft = LogSubmissionDraft {
            title: "SSH 连接断开异常".to_owned(),
            problem_description: r"在 C:\Users\Alice\Desktop 启动后连接失败".to_owned(),
            reproduction_steps: "1. 连接 ssh://alice@10.20.30.40:22".to_owned(),
            redact_privacy: true,
            include_app_logs: true,
            include_crash_logs: true,
            include_crash_dumps: false,
            include_session_logs: false,
            selected_session_log_paths: Vec::new(),
        };
        let env = sample_env("SSH alice@10.20.30.40:22（密码认证）");
        let opts = PrivacyRedactionOptions {
            machine_name: Some("DEV-PC".to_owned()),
            user_name: Some("Alice".to_owned()),
            base_directory: Some(r"C:\Users\Alice\Desktop".to_owned()),
        };

        let (md, count) = DiagnosticReportBuilder::build_log_submission_markdown(
            &draft,
            &env,
            Some("[INFO] 机器 DEV-PC 打开 ```block```"),
            Some("崩溃: J-Link S/N 601012345"),
            Some(r"C:\Users\Alice\Logs\diagnostics\SerialTool_Diag_v1.7.5_20261210_120000.zip"),
            Some(&opts),
        );

        assert!(count > 0);
        assert!(md.contains("SerialTool_Diag_v1.7.5_20261210_120000.zip"));
        assert!(!md.contains(r"C:\Users\Alice"));
        assert!(!md.contains("10.20.30.40"));
        assert!(!md.contains("DEV-PC"));
        assert!(!md.contains("601012345"));
        assert!(md.contains("````text"));
    }

    #[test]
    fn report_builder_build_feedback_markdown_optional_env() {
        let env = sample_env("TCP 192.168.10.20:9000");
        let draft_with = FeedbackDraft {
            category: FeedbackCategory::UiUxImprovement,
            title: "希望支持快捷键切换标签".to_owned(),
            description: "建议增加 Ctrl+Tab 切换体验".to_owned(),
            expected_outcome: "减少鼠标移动".to_owned(),
            include_environment_info: true,
        };
        let (md_with, redactions) = DiagnosticReportBuilder::build_feedback_markdown(&draft_with, &env, None);
        assert!(md_with.contains("## 反馈类别"));
        assert!(md_with.contains("界面与体验"));
        assert!(md_with.contains("## 运行环境（已脱敏）"));
        assert!(md_with.contains("TCP <ip>:9000"));
        assert_eq!(1, redactions);

        let mut draft_no = draft_with;
        draft_no.include_environment_info = false;
        let (md_no, _) = DiagnosticReportBuilder::build_feedback_markdown(&draft_no, &env, None);
        assert!(!md_no.contains("## 运行环境"));
    }

    #[test]
    fn report_builder_build_github_issue_url_safe_and_truncates() {
        let short = DiagnosticReportBuilder::build_github_issue_url(
            "简单测试标题",
            "## 问题描述\n一切正常",
            Some(&["bug", "diagnostics", "BUG"]),
            None,
            None,
            None,
        );
        assert!(!short.was_body_truncated);
        assert!(GitHubReleaseParser::is_safe_https_github_url(Some(&short.url)));
        assert!(short.url.len() <= DiagnosticReportBuilder::MAX_GITHUB_ISSUE_URL_LENGTH);
        assert!(short.url.contains("labels=bug%2Cdiagnostics"));
        assert!(!short.url.contains("template="));

        let huge_log: String = (1..=400)
            .map(|i| format!("[2026-12-10 12:00:{:02}] 中文日志内容第 {i} 行，包含连接状态与诊断记录", i % 60))
            .collect::<Vec<_>>()
            .join("\n");
        let huge_body = format!("## 问题描述\n卡顿\n\n## 日志\n```text\n{huge_log}\n```");
        let trunc = DiagnosticReportBuilder::build_github_issue_url(
            "超长日志截断测试",
            &huge_body,
            Some(&["bug", "diagnostics"]),
            None,
            None,
            None,
        );
        assert!(trunc.was_body_truncated);
        assert!(GitHubReleaseParser::is_safe_https_github_url(Some(&trunc.url)));
        assert!(trunc.url.len() <= DiagnosticReportBuilder::MAX_GITHUB_ISSUE_URL_LENGTH);

        let decoded = url::form_urlencoded::parse(trunc.url.split('?').nth(1).unwrap().as_bytes())
            .find(|(k, _)| k == "body")
            .unwrap()
            .1;
        assert!(decoded.contains("已自动截断"));
        let fence_count = decoded.matches("```").count();
        assert_eq!(0, fence_count % 2);

        let sanitized = DiagnosticReportBuilder::build_github_issue_url(
            "safe",
            "body",
            None,
            None,
            Some("evil.com/foo"),
            Some("../bar"),
        );
        assert!(sanitized.url.starts_with("https://github.com/murakami-yu/Serial_Tool/issues/new"));
        assert!(GitHubReleaseParser::is_safe_https_github_url(Some(&sanitized.url)));
    }

    #[test]
    fn report_builder_has_new_crash_since() {
        let now = 1_796_904_000i64;
        let session_only = [DiagnosticLogFileItem {
            file_path: "session.log".to_owned(),
            file_name: "session.log".to_owned(),
            archive_entry_path: "crash_logs/session.log".to_owned(),
            kind: DiagnosticLogKind::SessionMarker,
            size_bytes: 128,
            last_write_utc_secs: now - 300,
            is_included_by_default: true,
        }];
        assert!(!DiagnosticReportBuilder::has_new_crash_since(&session_only, None, now, 7));

        let old_crash = [DiagnosticLogFileItem {
            file_path: "crash_old.log".to_owned(),
            file_name: "crash_old.log".to_owned(),
            archive_entry_path: "crash_logs/crash_old.log".to_owned(),
            kind: DiagnosticLogKind::CrashLog,
            size_bytes: 512,
            last_write_utc_secs: now - 10 * 86_400,
            is_included_by_default: true,
        }];
        assert!(!DiagnosticReportBuilder::has_new_crash_since(&old_crash, None, now, 7));

        let recent_time = now - 7200;
        let recent_crash = [DiagnosticLogFileItem {
            file_path: "crash_new.log".to_owned(),
            file_name: "crash_new.log".to_owned(),
            archive_entry_path: "crash_logs/crash_new.log".to_owned(),
            kind: DiagnosticLogKind::CrashLog,
            size_bytes: 512,
            last_write_utc_secs: recent_time,
            is_included_by_default: true,
        }];
        assert!(DiagnosticReportBuilder::has_new_crash_since(&recent_crash, None, now, 7));
        assert!(!DiagnosticReportBuilder::has_new_crash_since(&recent_crash, Some(recent_time), now, 7));
        assert!(DiagnosticReportBuilder::has_new_crash_since(&recent_crash, Some(recent_time - 1), now, 7));
    }

    macro_rules! endpoint_valid_test {
        ($name:ident, $raw:expr, $exp:expr) => {
            #[test]
            fn $name() {
                let norm = DiagnosticEndpointValidator::try_normalize(Some($raw)).expect("valid url");
                assert_eq!($exp, norm);
            }
        };
    }

    endpoint_valid_test!(ep_valid_1, "https://serialtool-intake.example.workers.dev", "https://serialtool-intake.example.workers.dev");
    endpoint_valid_test!(ep_valid_2, "https://serialtool-intake.example.workers.dev/", "https://serialtool-intake.example.workers.dev");
    endpoint_valid_test!(ep_valid_3, "  https://SerialTool-Intake.Example.Workers.Dev///  ", "https://serialtool-intake.example.workers.dev");
    endpoint_valid_test!(ep_valid_4, "https://example.com:443/intake/", "https://example.com/intake");
    endpoint_valid_test!(ep_valid_5, "https://example.com:8443/api/", "https://example.com:8443/api");
    endpoint_valid_test!(ep_valid_6, "http://localhost:8787/", "http://localhost:8787");
    endpoint_valid_test!(ep_valid_7, "http://127.0.0.1:8787", "http://127.0.0.1:8787");
    endpoint_valid_test!(ep_valid_8, "http://[::1]:8787/", "http://[::1]:8787");

    macro_rules! endpoint_remote_http_test {
        ($name:ident, $raw:expr) => {
            #[test]
            fn $name() {
                let err = DiagnosticEndpointValidator::try_normalize(Some($raw)).unwrap_err();
                assert_eq!("远程服务器地址必须使用 HTTPS 协议", err);
            }
        };
    }

    endpoint_remote_http_test!(ep_http_1, "http://example.com");
    endpoint_remote_http_test!(ep_http_2, "http://serialtool-intake.workers.dev/");
    endpoint_remote_http_test!(ep_http_3, "http://192.168.1.50:8787");
    endpoint_remote_http_test!(ep_http_4, "http://127.0.0.2:8787");

    macro_rules! endpoint_invalid_test {
        ($name:ident, $raw:expr) => {
            #[test]
            fn $name() {
                let err = DiagnosticEndpointValidator::try_normalize($raw).unwrap_err();
                assert!(!err.trim().is_empty());
            }
        };
    }

    endpoint_invalid_test!(ep_bad_01, None);
    endpoint_invalid_test!(ep_bad_02, Some(""));
    endpoint_invalid_test!(ep_bad_03, Some("   "));
    endpoint_invalid_test!(ep_bad_04, Some("not-a-url"));
    endpoint_invalid_test!(ep_bad_05, Some("ftp://example.com"));
    endpoint_invalid_test!(ep_bad_06, Some("javascript:alert(1)"));
    endpoint_invalid_test!(ep_bad_07, Some("https://"));
    endpoint_invalid_test!(ep_bad_08, Some("https://user:pass@example.com"));
    endpoint_invalid_test!(ep_bad_09, Some("https://user@example.com"));
    endpoint_invalid_test!(ep_bad_10, Some("https://@example.com"));
    endpoint_invalid_test!(ep_bad_11, Some("https://example.com?foo=bar"));
    endpoint_invalid_test!(ep_bad_12, Some("https://example.com?"));
    endpoint_invalid_test!(ep_bad_13, Some("https://example.com#section"));
    endpoint_invalid_test!(ep_bad_14, Some("https://example.com#"));
    endpoint_invalid_test!(ep_bad_15, Some("https://example.com/has space"));

    #[test]
    fn direct_submission_protocol_generate_submission_id() {
        let log1 = DirectSubmissionProtocol::generate_submission_id("log", 2026, 12, 10);
        let log2 = DirectSubmissionProtocol::generate_submission_id("LOG", 2026, 12, 10);
        let fb = DirectSubmissionProtocol::generate_submission_id("fb!", 2026, 12, 10);

        let re_log = Regex::new(r"^LOG-20261210-[0-9A-F]{6}$").unwrap();
        let re_fb = Regex::new(r"^FB-20261210-[0-9A-F]{6}$").unwrap();
        assert!(re_log.is_match(&log1), "{log1}");
        assert!(re_log.is_match(&log2), "{log2}");
        assert!(re_fb.is_match(&fb), "{fb}");
        assert_ne!(log1, log2);
    }

    #[test]
    fn direct_submission_protocol_payload_json_keys_match_worker() {
        let fb = DirectFeedbackPayload {
            submission_id: "FB-20261210-A1B2C3".to_owned(),
            category: "FeatureSuggestion".to_owned(),
            category_label: "功能建议".to_owned(),
            labels: vec!["enhancement".to_owned(), "feedback".to_owned()],
            title: "支持快捷键".to_owned(),
            description: "详细建议".to_owned(),
            expected_outcome: "效率翻倍".to_owned(),
            include_environment_info: true,
            app_version: "1.8.1".to_owned(),
            os_version: "Microsoft Windows NT 10.0.22631.0".to_owned(),
            markdown: "## 详细说明\n详细建议".to_owned(),
        };
        let fb_val = serde_json::to_value(&fb).unwrap();
        for key in [
            "submissionId",
            "category",
            "categoryLabel",
            "labels",
            "title",
            "description",
            "expectedOutcome",
            "includeEnvironmentInfo",
            "appVersion",
            "osVersion",
            "markdown",
        ] {
            assert!(fb_val.get(key).is_some(), "Missing feedback key: {key}");
        }
        assert_eq!("功能建议", fb_val["categoryLabel"].as_str().unwrap());

        let log_meta = DirectLogMetadataPayload {
            submission_id: "LOG-20261210-D4E5F6".to_owned(),
            title: "崩溃报告".to_owned(),
            problem_description: "打开串口后异常".to_owned(),
            reproduction_steps: "步骤1".to_owned(),
            app_version: "1.8.1".to_owned(),
            os_version: "Microsoft Windows NT 10.0.22631.0".to_owned(),
            redacted: true,
            redaction_count: 3,
            packaged_file_count: 5,
            bundle_file_name: "SerialTool_Diag_v1.8.1_20261210_180000.zip".to_owned(),
            markdown: "## 问题描述\n打开串口后异常".to_owned(),
        };
        let log_val = serde_json::to_value(&log_meta).unwrap();
        for key in [
            "submissionId",
            "title",
            "problemDescription",
            "reproductionSteps",
            "appVersion",
            "osVersion",
            "redacted",
            "redactionCount",
            "packagedFileCount",
            "bundleFileName",
            "markdown",
        ] {
            assert!(log_val.get(key).is_some(), "Missing log key: {key}");
        }
        assert_eq!(5, log_val["packagedFileCount"].as_i64().unwrap());
    }

    #[test]
    fn direct_submission_protocol_parse_submission_response() {
        let ok = DirectSubmissionProtocol::parse_submission_response(
            201,
            Some(r#"{"ok":true,"submissionId":"LOG-20261210-112233","issueNumber":42,"bundleUploaded":true,"message":"诊断日志已提交成功，开发者将尽快排查！"}"#),
            "LOG-FALLBACK",
        );
        assert!(ok.success);
        assert_eq!(Some("LOG-20261210-112233"), ok.submission_id.as_deref());
        assert_eq!(Some(42), ok.issue_number);
        assert!(ok.bundle_uploaded);
        assert_eq!(201, ok.http_status_code);

        let html200 = DirectSubmissionProtocol::parse_submission_response(200, Some("<html><body>Login</body></html>"), "LOG-FALLBACK");
        assert!(!html200.success);
        assert_eq!(Some("LOG-FALLBACK"), html200.submission_id.as_deref());

        let soft_fail = DirectSubmissionProtocol::parse_submission_response(200, Some(r#"{"ok":false,"error":"rejected","message":"已被拒绝"}"#), "FB-1");
        assert!(!soft_fail.success);
        assert_eq!("已被拒绝", soft_fail.message);
        assert_eq!(Some("rejected"), soft_fail.error_detail.as_deref());

        let r401 = DirectSubmissionProtocol::parse_submission_response(401, Some(r#"{"ok":false,"error":"unauthorized","message":"客户端密钥校验失败"}"#), "FB-1");
        assert!(!r401.success);
        assert_eq!(401, r401.http_status_code);
        assert_eq!("客户端密钥校验失败", r401.message);

        let r413 = DirectSubmissionProtocol::parse_submission_response(413, Some(""), "LOG-1");
        assert!(!r413.success);
        assert!(r413.message.contains("413"));

        let r429 = DirectSubmissionProtocol::parse_submission_response(429, Some(r#"{"ok":false,"error":"rate_limited","message":"提交过于频繁，请稍后再试"}"#), "LOG-1");
        assert!(!r429.success);
        assert_eq!("提交过于频繁，请稍后再试", r429.message);

        let r503 = DirectSubmissionProtocol::parse_submission_response(503, Some(r#"{"ok":false,"error":"not_configured","message":"服务端尚未配置 GitHub Token"}"#), "LOG-1");
        assert!(!r503.success);
        assert_eq!("服务端尚未配置 GitHub Token", r503.message);
    }

    #[test]
    fn direct_submission_protocol_parse_health_response() {
        let ok = DirectSubmissionProtocol::parse_health_response(
            200,
            Some(r#"{"ok":true,"service":"serial-tool-intake","version":"1.0.0","maxUploadBytes":12582912,"logArchiveEnabled":true,"issuesEnabled":true}"#),
        );
        assert!(ok.is_reachable);
        assert_eq!(Some("serial-tool-intake"), ok.service_name.as_deref());
        assert_eq!(Some("1.0.0"), ok.service_version.as_deref());
        assert_eq!(Some(SubmissionUploadLimits::DEFAULT_MAX_UPLOAD_BYTES), ok.max_upload_bytes);
        assert!(ok.message.contains("连接成功"));
        assert!(ok.message.contains("12.00 MB"));

        let no_token = DirectSubmissionProtocol::parse_health_response(
            200,
            Some(r#"{"ok":true,"service":"serial-tool-intake","version":"1.0.0","maxUploadBytes":12582912,"issuesEnabled":false}"#),
        );
        assert!(no_token.is_reachable);
        assert!(no_token.message.contains("GitHub Token"));

        let html = DirectSubmissionProtocol::parse_health_response(200, Some("<html>Not Worker</html>"));
        assert!(!html.is_reachable);

        let not_found = DirectSubmissionProtocol::parse_health_response(404, Some(""));
        assert!(!not_found.is_reachable);
        assert!(not_found.message.contains("404"));
    }
}
