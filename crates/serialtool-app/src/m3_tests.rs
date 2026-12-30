//! Milestone M3 Test Suite:
//! - All 12 Category D `PopupToggleGuardTests` equivalent flyout mutual-exclusion & toggle determinism tests
//! - All 16 remaining Category B `DiagnosticSupportTests` ZIP/HTTP loopback integration tests
//! - Headless `egui 0.38` render tests for View 4 (`TemplateStudioView`), View 5 (all 7 `ToolkitView` panels),
//!   `UpdateFlyout` (active-session restart confirmation & loopback check/download), `SupportFlyout`
//!   (double-consent `.dmp` guard & unread crash badge), and `--enable-crash-test` crash/hang E2E!

use std::io::Read;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::Utc;
use serialtool_core::config::{
    FeedbackSettingsData, ToolsSettingsDto, UpdateSettingsData, UpdateSourceMode,
};
use serialtool_core::diagnostics::{
    DiagnosticEnvironmentInfo, FeedbackCategory, FeedbackDraft, LogSubmissionDraft,
    PrivacyRedactionOptions,
};
use serialtool_core::framing::FrameTemplate;
use serialtool_platform::crash_logger::{
    UiHeartbeat, configure_crash_test_flag, is_crash_test_enabled, spawn_ui_watchdog,
    write_crash_report_to_dir,
};
use serialtool_platform::diagnostic_client::{DiagnosticServiceConfig, DiagnosticSupportService};
use serialtool_platform::update_service::{UpdateEndpoints, UpdateServiceClient};
use serialtool_ui::{ActiveFlyout, BaudComboBoxState, Palette52};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::flyout_guard::{FlyoutAnchor, FlyoutController};
use crate::support_flyout::{SupportFlyoutState, draw_support_flyout};
use crate::template_view::{TemplateStudioState, draw_template_studio_view};
use crate::toolkit_view::{ToolkitViewState, draw_toolkit_view};
use crate::update_flyout::{
    ActiveSessionSummary, UpdateFlyoutState, UpdatePhase, draw_update_flyout,
};

// =========================================================================
// Category D: 12 Flyout Mutual-Exclusion & Deterministic Toggle Tests
// (1:1 parity with `tests/SerialTool.Core.Tests/PopupToggleGuardTests.cs`)
// =========================================================================

#[test]
fn d_flyout_01_fast_click_on_same_anchor_stays_closed_and_immediate_reopen_works() {
    let mut ctrl = FlyoutController::new();
    assert_eq!(ctrl.toggle_top_flyout(ActiveFlyout::Palette), ActiveFlyout::Palette);

    // Passive pointer-down on same anchor closes and suppresses matching click reopen
    ctrl.on_pointer_down(Some(FlyoutAnchor::Palette));
    assert_eq!(ctrl.active_flyout(), ActiveFlyout::None);
    assert!(ctrl.has_pending_suppression());

    assert_eq!(ctrl.toggle_top_flyout(ActiveFlyout::Palette), ActiveFlyout::None);
    ctrl.on_pointer_up_completed();
    assert!(!ctrl.has_pending_suppression());

    // Immediate next click reopens with zero dead-zone delay
    assert_eq!(ctrl.toggle_top_flyout(ActiveFlyout::Palette), ActiveFlyout::Palette);
}

#[test]
fn d_flyout_02_slow_hold_click_still_stays_closed_without_reopen() {
    let mut ctrl = FlyoutController::new();
    ctrl.toggle_top_flyout(ActiveFlyout::Update);
    ctrl.on_pointer_down(Some(FlyoutAnchor::Update));
    // Even after long hold (>400ms equivalent), suppression remains active until click/release
    assert!(ctrl.has_pending_suppression());
    assert_eq!(ctrl.toggle_top_flyout(ActiveFlyout::Update), ActiveFlyout::None);
    ctrl.on_pointer_up_completed();
    assert_eq!(ctrl.active_flyout(), ActiveFlyout::None);
    // Next click opens immediately
    assert_eq!(ctrl.toggle_top_flyout(ActiveFlyout::Update), ActiveFlyout::Update);
}

#[test]
fn d_flyout_03_press_on_trigger_then_drag_off_does_not_eat_next_click() {
    let mut ctrl = FlyoutController::new();
    ctrl.toggle_top_flyout(ActiveFlyout::Support);
    ctrl.on_pointer_down(Some(FlyoutAnchor::Support));
    assert!(ctrl.has_pending_suppression());
    // User drags off and releases elsewhere -> no Click event fired, only pointer-up completes
    ctrl.on_pointer_up_completed();
    assert!(!ctrl.has_pending_suppression());
    // Next genuine click opens on first try
    assert_eq!(ctrl.toggle_top_flyout(ActiveFlyout::Support), ActiveFlyout::Support);
}

#[test]
fn d_flyout_04_lost_mouse_up_outside_window_cleared_by_next_pointer_down() {
    let mut ctrl = FlyoutController::new();
    ctrl.toggle_top_flyout(ActiveFlyout::Palette);
    ctrl.on_pointer_down(Some(FlyoutAnchor::Palette));
    assert!(ctrl.has_pending_suppression());
    // Simulate lost mouse-up outside window; next pointer-down clears stale suppression
    ctrl.on_pointer_down(Some(FlyoutAnchor::Palette));
    assert!(!ctrl.has_pending_suppression());
    assert_eq!(ctrl.toggle_top_flyout(ActiveFlyout::Palette), ActiveFlyout::Palette);
}

#[test]
fn d_flyout_05_click_outside_then_immediate_trigger_click_opens_without_delay() {
    let mut ctrl = FlyoutController::new();
    ctrl.toggle_top_flyout(ActiveFlyout::Update);
    ctrl.on_click_outside();
    assert_eq!(ctrl.active_flyout(), ActiveFlyout::None);
    assert!(!ctrl.has_pending_suppression());
    assert_eq!(ctrl.toggle_top_flyout(ActiveFlyout::Update), ActiveFlyout::Update);
}

#[test]
fn d_flyout_06_multi_anchor_same_closes_different_switches_in_one_click() {
    let mut ctrl = FlyoutController::new();
    assert_eq!(ctrl.toggle_color_popover(37), Some(37)); // TX
    assert_eq!(ctrl.toggle_color_popover(38), Some(38)); // RX switches in 1 click!
    assert_eq!(ctrl.toggle_color_popover(38), None); // Same anchor closes
    assert_eq!(ctrl.toggle_color_popover(37), Some(37)); // Immediate reopen
}

#[test]
fn d_flyout_07_baud_dropdown_real_toggle_cycle_open_close_reopen() {
    let mut ctrl = FlyoutController::new();
    let mut baud = BaudComboBoxState::new(115_200);
    assert!(ctrl.toggle_baud_dropdown());
    baud.open();
    assert!(baud.is_open);

    ctrl.on_pointer_down(Some(FlyoutAnchor::BaudDropdown));
    assert!(!ctrl.is_baud_dropdown_open());
    assert!(!ctrl.toggle_baud_dropdown()); // Suppressed reopen
    ctrl.on_pointer_up_completed();
    baud.close();
    assert!(!baud.is_open);

    assert!(ctrl.toggle_baud_dropdown());
    baud.open();
    assert!(baud.is_open);
}

#[test]
fn d_flyout_08_palette_and_nested_font_menu_coordinate_cleanly() {
    let mut ctrl = FlyoutController::new();
    assert_eq!(ctrl.toggle_top_flyout(ActiveFlyout::Palette), ActiveFlyout::Palette);
    assert!(ctrl.toggle_nested_font_menu());
    assert!(ctrl.is_nested_font_menu_open());
    // Escape closes nested font menu FIRST while keeping PaletteFlyout open!
    assert!(ctrl.on_escape());
    assert!(!ctrl.is_nested_font_menu_open());
    assert_eq!(ctrl.active_flyout(), ActiveFlyout::Palette);
    // Second Escape closes PaletteFlyout
    assert!(ctrl.on_escape());
    assert_eq!(ctrl.active_flyout(), ActiveFlyout::None);
}

#[test]
fn d_flyout_09_top_level_palette_update_support_strictly_mutually_exclusive() {
    let mut ctrl = FlyoutController::new();
    assert_eq!(ctrl.toggle_top_flyout(ActiveFlyout::Palette), ActiveFlyout::Palette);
    assert!(ctrl.toggle_nested_font_menu());
    // Clicking Update swaps cleanly in one click AND closes nested Palette menu!
    assert_eq!(ctrl.toggle_top_flyout(ActiveFlyout::Update), ActiveFlyout::Update);
    assert!(!ctrl.is_nested_font_menu_open());
    // Clicking Support swaps cleanly
    assert_eq!(ctrl.toggle_top_flyout(ActiveFlyout::Support), ActiveFlyout::Support);
    // Clicking Support again closes cleanly
    assert_eq!(ctrl.toggle_top_flyout(ActiveFlyout::Support), ActiveFlyout::None);
}

#[test]
fn d_flyout_10_programmatic_close_never_suppresses_subsequent_click() {
    let mut ctrl = FlyoutController::new();
    ctrl.toggle_top_flyout(ActiveFlyout::Support);
    ctrl.close_all();
    assert_eq!(ctrl.active_flyout(), ActiveFlyout::None);
    assert!(!ctrl.has_pending_suppression());
    assert_eq!(ctrl.toggle_top_flyout(ActiveFlyout::Support), ActiveFlyout::Support);
}

#[test]
fn d_flyout_11_cross_anchor_pointer_down_does_not_suppress_different_target() {
    let mut ctrl = FlyoutController::new();
    ctrl.toggle_top_flyout(ActiveFlyout::Palette);
    // Pointer down on Update (not Palette): Palette wasn't the anchor under pointer,
    // so clicking Update immediately opens Update without suppression.
    ctrl.on_pointer_down(Some(FlyoutAnchor::Update));
    assert!(!ctrl.has_pending_suppression());
    assert_eq!(ctrl.toggle_top_flyout(ActiveFlyout::Update), ActiveFlyout::Update);
}

#[test]
fn support_pages_slide_both_ways_without_moving_the_flyout_or_losing_drafts() {
    let ctx = egui::Context::default();
    let palette = Palette52::default();
    let dir = tempfile::tempdir().unwrap();
    let mut state = SupportFlyoutState::new(
        FeedbackSettingsData::default(),
        make_test_diag_cfg(dir.path(), None, None),
        "test".into(),
    );
    state.log_title = "log draft".into();
    state.fb_title = "feedback draft".into();
    let env = sample_env_info();
    let mut render = |time, tab| {
        state.active_tab = tab;
        let input = egui::RawInput {
            time: Some(time),
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1360., 820.))),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            let actions = draw_support_flyout(ui.ctx(), &palette, &mut state, &env);
            assert!(!actions.submit_logs_requested && !actions.submit_feedback_requested);
        });
        out.textures_delta.clear();
        let x = |label| out.shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Text(text) if text.galley.text() == label => Some(text.pos.x),
            _ => None,
        });
        (state.last_flyout_rect.unwrap(), x("一键提交日志"), x("反馈类型"))
    };
    render(0., 0);
    render(0.1, 0);
    let (rect, logs, _) = render(0.4, 0);
    render(0.5, 1);
    let (mid, leaving, entering) = render(0.55, 1);
    assert_eq!(mid, rect);
    assert!(leaving.unwrap() < logs.unwrap() - 40.);
    let (end, _, feedback) = render(0.8, 1);
    assert_eq!(end, rect);
    assert!(entering.unwrap() > feedback.unwrap() + 40.);
    render(0.9, 0);
    let (back, _, sliding_out) = render(0.95, 0);
    assert_eq!(back, rect);
    assert!(sliding_out.unwrap() > feedback.unwrap() + 40.);
    let (_, _, reversed) = render(0.95, 1);
    assert_eq!(reversed, sliding_out);
    serialtool_ui::set_animations_enabled(&ctx, false);
    let (_, snapped, hidden) = render(0.96, 0);
    assert_eq!(snapped, logs);
    assert_eq!(hidden, None);
    assert_eq!(state.log_title, "log draft");
    assert_eq!(state.fb_title, "feedback draft");
}

#[test]
fn template_help_preserves_selection_and_shows_the_complete_name() {
    let ctx = egui::Context::default();
    serialtool_ui::load_system_fonts_with_terminal_cjk(&ctx, "");
    let palette = Palette52::default();
    palette.apply_to_ctx(&ctx);
    let mut templates = FrameTemplate::default_presets();
    let long_name = "Temperature sensor with two long channel identifiers";
    templates[1].name = long_name.to_owned();
    let enabled = templates[1].enabled;
    let mut state = TemplateStudioState::default();
    let mut frame = |click: Option<egui::Pos2>| {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1360., 820.),
            )),
            ..Default::default()
        };
        if let Some(pos) = click {
            input.events.push(egui::Event::PointerMoved(pos));
            for pressed in [true, false] {
                input.events.push(egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                });
            }
        }
        let mut output = ctx.run_ui(input, |ui| {
            draw_template_studio_view(ui, &palette, &mut templates, &mut state);
        });
        output.textures_delta.clear();
        (output, state.selected_idx, templates[1].enabled)
    };
    frame(None);
    let (before, _, _) = frame(None);
    let (name, help) = before
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(t) if t.galley.text() == long_name && t.galley.elided => {
                let ink = t.visual_bounding_rect();
                assert!(ink.right() <= shape.clip_rect.right() + 1.);
                Some((
                    ink.center(),
                    egui::pos2(shape.clip_rect.right() + 15., ink.center().y),
                ))
            }
            _ => None,
        })
        .expect("long template name fits the label slot");
    frame(Some(help));
    let (shown, selected, active) = frame(None);
    assert_eq!((selected, active), (0, enabled));
    assert!(shown.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t)
        if t.galley.text().starts_with(long_name) && t.galley.text().contains("帧头") && !t.galley.elided)));
    assert_eq!(frame(Some(name)).1, 1);
}

#[test]
fn d_flyout_12_headless_views_4_5_and_update_support_flyouts_render_cleanly() {
    let ctx = egui::Context::default();
    let palette = Palette52::default();
    let mut templates = FrameTemplate::default_presets();
    let mut tpl_state = TemplateStudioState::default();
    let mut tk_state = ToolkitViewState::from_settings(ToolsSettingsDto::default());
    let dir = tempfile::tempdir().unwrap();
    let mut upd_state = UpdateFlyoutState::new(
        UpdateSettingsData::default(),
        UpdateEndpoints::default(),
        dir.path().join("staging"),
        "1.9.0".into(),
        Some("1.8.5"),
    );
    upd_state.phase = UpdatePhase::ReadyToRestart;
    upd_state.restart_confirm_open = true;

    let svc_cfg = make_test_diag_cfg(dir.path(), None, None);
    let mut sup_state = SupportFlyoutState::new(FeedbackSettingsData::default(), svc_cfg, "1.9.0".into());
    assert!(!sup_state.include_crash_dumps, ".dmp MUST default unchecked");
    sup_state.include_crash_dumps = true;
    assert!(sup_state.dumps_need_confirmation(), "must require explicit second consent for .dmp");
    assert!(!sup_state.build_log_draft().include_crash_dumps);
    sup_state.confirm_unredacted_dumps = true;
    assert!(!sup_state.dumps_need_confirmation());
    assert!(sup_state.build_log_draft().include_crash_dumps);

    let env_info = sample_env_info();
    let activity = ActiveSessionSummary {
        main_connected: true,
        main_link_label: "COM4 · 115200".into(),
        main_logging: true,
        active_cyclic_timers: 0,
        active_terminal_count: 1,
        active_terminal_log_count: 1,
    };
    assert!(activity.warning_text().contains("COM4"));

    // Render TemplateStudioView + all 7 ToolkitView panels + UpdateFlyout + SupportFlyout (both tabs)
    for tool_idx in 0..7 {
        tk_state.settings.selected_tool_index = Some(tool_idx);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let _ = draw_template_studio_view(ui, &palette, &mut templates, &mut tpl_state);
            let _ = draw_toolkit_view(ui, &palette, &mut tk_state);
            let _ = draw_update_flyout(ui.ctx(), &palette, &mut upd_state, &activity);
            sup_state.active_tab = (tool_idx as usize) % 2;
            let _ = draw_support_flyout(ui.ctx(), &palette, &mut sup_state, &env_info);
        });
        out.textures_delta.clear();
    }
}

// =========================================================================
// Category B: 16 Remaining Diagnostic ZIP & Loopback HTTP Worker Tests
// (1:1 parity with `tests/SerialTool.Core.Tests/DiagnosticSupportTests.cs`)
// =========================================================================

pub(crate) fn make_test_diag_cfg(
    root: &std::path::Path,
    built_in_url: Option<String>,
    built_in_key: Option<String>,
) -> DiagnosticServiceConfig {
    let app_dir = root.join("Logs").join("app");
    let crash_dir = root.join("Logs").join("crash");
    let sess_dir = root.join("Logs").join("sessions");
    let _ = std::fs::create_dir_all(&app_dir);
    let _ = std::fs::create_dir_all(&crash_dir);
    let _ = std::fs::create_dir_all(&sess_dir);
    DiagnosticServiceConfig {
        app_log_dir: app_dir,
        crash_log_dir: crash_dir,
        session_log_dirs: vec![sess_dir],
        built_in_endpoint_url: built_in_url,
        built_in_feedback_url: None,
        built_in_app_key: built_in_key,
        redaction_options: PrivacyRedactionOptions {
            machine_name: Some("DEV-WORKSTATION".into()),
            user_name: Some("alice".into()),
            base_directory: Some(root.display().to_string()),
        },
        max_upload_bytes: 2 * 1024 * 1024,
    }
}

pub(crate) fn sample_env_info() -> DiagnosticEnvironmentInfo {
    DiagnosticEnvironmentInfo {
        app_version: "1.9.0".into(),
        os_version: "Windows x86_64".into(),
        dot_net_version: "Rust 1.9.0".into(),
        os_architecture: "x86_64".into(),
        process_architecture: "x86_64".into(),
        performance_mode: "auto".into(),
        is_low_power: false,
        low_power_reason: "自动 · 当前标准".into(),
        active_view_name: "调试".into(),
        connection_summary: "COM4 · 115200".into(),
    }
}

async fn spawn_mock_http_server(
    status_line: &'static str,
    response_body: String,
    captured_out: Arc<Mutex<Vec<String>>>,
) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        if let Ok((mut stream, _)) = listener.accept().await {
            let mut buf = vec![0u8; 256 * 1024];
            let mut total = 0usize;
            loop {
                let n = tokio::time::timeout(
                    Duration::from_millis(300),
                    stream.read(&mut buf[total..]),
                )
                .await
                .ok()
                .and_then(|r| r.ok())
                .unwrap_or(0);
                if n == 0 {
                    break;
                }
                total += n;
                // Check Content-Length to stop promptly
                let req_str = String::from_utf8_lossy(&buf[..total]);
                if let Some(hdr_end) = req_str.find("\r\n\r\n") {
                    let cl = req_str[..hdr_end]
                        .lines()
                        .find_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            if k.eq_ignore_ascii_case("content-length") {
                                v.trim().parse::<usize>().ok()
                            } else {
                                None
                            }
                        })
                        .unwrap_or(0);
                    if total >= hdr_end + 4 + cl {
                        break;
                    }
                }
            }
            captured_out
                .lock()
                .unwrap()
                .push(String::from_utf8_lossy(&buf[..total]).into_owned());
            let resp = format!(
                "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                response_body.len(),
                response_body
            );
            let _ = stream.write_all(resp.as_bytes()).await;
            let _ = stream.shutdown().await;
        }
    });
    format!("http://127.0.0.1:{}", addr.port())
}

#[test]
fn b_diag_01_large_single_line_app_log_tail_never_empty() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = make_test_diag_cfg(dir.path(), None, None);
    let huge = "X".repeat(400_000) + "TAIL_MARKER_98765";
    std::fs::write(cfg.app_log_dir.join("app_20261224.log"), huge).unwrap();

    let svc = DiagnosticSupportService::new(cfg).unwrap();
    let zip_path = dir.path().join("out.zip");
    let draft = LogSubmissionDraft {
        title: "large".into(),
        problem_description: "test".into(),
        reproduction_steps: String::new(),
        redact_privacy: true,
        include_app_logs: true,
        include_crash_logs: false,
        include_crash_dumps: false,
        include_session_logs: false,
        selected_session_log_paths: Vec::new(),
    };
    let res = svc.export_diagnostic_zip(&draft, &sample_env_info(), &zip_path);
    assert!(res.success);
    let mut archive = zip::ZipArchive::new(std::fs::File::open(&zip_path).unwrap()).unwrap();
    let mut summary = String::new();
    archive.by_name("summary.md").unwrap().read_to_string(&mut summary).unwrap();
    assert!(summary.contains("TAIL_MARKER_98765"));
}

#[test]
fn b_diag_02_full_workflow_scan_unread_crash_ack_and_redacted_zip() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = make_test_diag_cfg(dir.path(), None, None);
    std::fs::write(
        cfg.app_log_dir.join("app_20261224.log"),
        r"Connected ssh://admin:secret123@192.168.50.9:22 from C:\Users\alice\docs\key.pem",
    )
    .unwrap();
    std::fs::write(
        cfg.crash_log_dir.join("crash_20261224_120000_test.log"),
        "Panic at DEV-WORKSTATION with host 10.20.30.40",
    )
    .unwrap();
    std::fs::write(
        cfg.crash_log_dir.join("crash_20261224_120000_test.dmp"),
        b"MDMP_BINARY_DUMP",
    )
    .unwrap();

    let svc = DiagnosticSupportService::new(cfg).unwrap();
    let inv = svc.scan_logs();
    assert_eq!(inv.app_logs.len(), 1);
    assert_eq!(inv.crash_logs.len(), 1);
    assert_eq!(inv.crash_dumps.len(), 1);

    let mut settings = FeedbackSettingsData::default();
    let now = Utc::now().timestamp();
    let unread = svc.detect_unread_crash(&settings, now).expect("should detect unread crash");
    assert_eq!(unread.crash_count, 1);

    // Acknowledge crash -> unread clears
    settings.last_acknowledged_crash_utc = Some(Utc::now().to_rfc3339());
    assert!(svc.detect_unread_crash(&settings, now + 10).is_none());

    // Export ZIP without dumps -> secrets redacted, .dmp absent
    let zip_path = dir.path().join("diag.zip");
    let draft = LogSubmissionDraft {
        title: "crash".into(),
        problem_description: r"Path C:\Users\alice\test".into(),
        reproduction_steps: String::new(),
        redact_privacy: true,
        include_app_logs: true,
        include_crash_logs: true,
        include_crash_dumps: false,
        include_session_logs: false,
        selected_session_log_paths: Vec::new(),
    };
    let res = svc.export_diagnostic_zip(&draft, &sample_env_info(), &zip_path);
    assert!(res.success);
    assert!(res.redaction_count > 0);

    let mut archive = zip::ZipArchive::new(std::fs::File::open(&zip_path).unwrap()).unwrap();
    assert!(archive.by_name("crash_dumps/crash_20261224_120000_test.dmp").is_err());
    let mut app_txt = String::new();
    archive.by_name("app_logs/app_20261224.log").unwrap().read_to_string(&mut app_txt).unwrap();
    assert!(!app_txt.contains("secret123"));
    assert!(!app_txt.contains("192.168.50.9"));
    assert!(!app_txt.contains("alice"));
}

#[test]
fn b_diag_03_endpoint_precedence_custom_overrides_built_in() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = make_test_diag_cfg(
        dir.path(),
        Some("https://builtin.example.com".into()),
        Some("BUILTIN-SECRET".into()),
    );
    let svc = DiagnosticSupportService::new(cfg).unwrap();
    let mut settings = FeedbackSettingsData::default();
    assert_eq!(
        svc.effective_endpoint(&settings).as_deref(),
        Some("https://builtin.example.com")
    );
    settings.submission_endpoint_url = Some("https://custom.example.com/".into());
    assert_eq!(
        svc.effective_endpoint(&settings).as_deref(),
        Some("https://custom.example.com")
    );
}

#[test]
fn b_diag_04_feedback_settings_backward_compatible_json_preserves_unknown_fields() {
    let raw = r#"{"PreferRedactPrivacy":null,"SubmissionEndpointUrl":"https://intake.test","FutureField":42}"#;
    let parsed = FeedbackSettingsData::from_json_str(raw).unwrap();
    assert!(parsed.prefer_redact_privacy, "null PreferRedactPrivacy defaults true");
    assert_eq!(parsed.submission_endpoint_url.as_deref(), Some("https://intake.test"));
    let out = parsed.to_json_pretty().unwrap();
    assert!(out.contains("\"FutureField\": 42"));
}

#[test]
fn b_diag_packaged_support_uses_builtin_server_until_overridden() {
    let label = env!("SERIALTOOL_RELEASE_LABEL");
    let endpoint = env!("SERIALTOOL_BUILTIN_LOG_ENDPOINT");
    let feedback = env!("SERIALTOOL_BUILTIN_FEEDBACK_ENDPOINT");
    assert!(!feedback.is_empty());
    if endpoint.is_empty() {
        assert_eq!(feedback, "https://app.cor2m4tes.com/serial-tool-feedback");
    }
    if env!("SERIALTOOL_LABELED_BUILD") == "true" {
        assert!(!endpoint.is_empty(), "package missing feedback endpoint");
        if std::env::var("SERIALTOOL_FEEDBACK_ENDPOINT").ok().is_none_or(|s| s.trim().is_empty()) {
            assert_eq!(endpoint, "https://serialtool-intake.cor2m4tes.workers.dev");
            assert_eq!(feedback, "https://app.cor2m4tes.com/serial-tool-feedback");
        } else {
            assert_eq!(feedback, endpoint);
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = make_test_diag_cfg(dir.path(), Some(endpoint.to_owned()), None);
    cfg.built_in_feedback_url = (!feedback.is_empty()).then(|| feedback.into());
    let mut support = SupportFlyoutState::new(FeedbackSettingsData::default(), cfg, label.into());
    let default = support.effective_endpoint();
    support.active_tab = 1;
    if !feedback.is_empty() {
        assert_eq!(support.effective_endpoint().as_deref(), Some(feedback));
    }
    support.active_tab = 0;
    if !endpoint.is_empty() {
        assert!(default.is_some(), "packaged feedback endpoint must be valid");
    }
    support.settings.submission_endpoint_url = Some("https://private.example.com".into());
    assert_eq!(support.effective_endpoint().as_deref(), Some("https://private.example.com"));
    support.settings.submission_endpoint_url = None;
    assert_eq!(support.effective_endpoint(), default);
}

#[test]
fn vps_requires_durable_matching_receipt_and_does_not_forward_worker_keys() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        for (status, body) in [
            ("201 Created", r#"{"ok":true,"submissionId":"FB-20010101-BBBBBB","receivedAt":"2026-12-30T00:00:00Z"}"#),
            ("200 OK", r#"{"ok":true,"submissionId":"FB-20010101-AAAAAA"}"#),
            ("202 Accepted", r#"{"ok":true,"submissionId":"FB-20010101-AAAAAA","receivedAt":"2026-12-30T00:00:00Z"}"#),
            ("503 Unavailable", r#"{"ok":false,"error":"unavailable"}"#),
        ] {
            let cap = Arc::new(Mutex::new(Vec::new()));
            let url = spawn_mock_http_server(status, body.into(), cap.clone()).await;
            let dir = tempfile::tempdir().unwrap();
            let mut cfg = make_test_diag_cfg(dir.path(), Some("http://127.0.0.1:1".into()), Some("test".into()));
            cfg.built_in_feedback_url = Some(url);
            let svc = DiagnosticSupportService::new(cfg).unwrap();
            let draft = FeedbackDraft {
                category: FeedbackCategory::Other,
                title: "合成标题".into(),
                description: String::new(),
                expected_outcome: String::new(),
                include_environment_info: false,
            };
            let res = svc.submit_feedback_with_id(
                &FeedbackSettingsData::default(), &draft, &sample_env_info(), "FB-20010101-AAAAAA".into(),
            ).await;
            assert!(!res.success);
            let captured = cap.lock().unwrap();
            assert_eq!(captured.len(), 1);
            assert!(!captured[0].to_ascii_lowercase().contains("x-serialtool-app-key"));
        }
    });
}

#[test]
fn b_diag_05_test_endpoint_reachable_200_success() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let cap = Arc::new(Mutex::new(Vec::new()));
        let url = spawn_mock_http_server(
            "200 OK",
            r#"{"ok":true,"service":"serialtool-intake","version":"1.2.0","maxUploadBytes":10485760}"#.into(),
            cap.clone(),
        )
        .await;
        let dir = tempfile::tempdir().unwrap();
        let svc = DiagnosticSupportService::new(make_test_diag_cfg(dir.path(), None, None)).unwrap();
        let h = svc.test_endpoint(&FeedbackSettingsData::default(), Some(&url), "1.9.0").await;
        assert!(h.is_reachable);
        assert_eq!(h.service_name.as_deref(), Some("serialtool-intake"));
        assert_eq!(h.max_upload_bytes, Some(10_485_760));
    });
}

#[test]
fn b_diag_06_test_endpoint_503_and_invalid_url_error_mapping() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let cap = Arc::new(Mutex::new(Vec::new()));
        let url = spawn_mock_http_server("503 Service Unavailable", r#"{"error":"maintenance"}"#.into(), cap).await;
        let dir = tempfile::tempdir().unwrap();
        let svc = DiagnosticSupportService::new(make_test_diag_cfg(dir.path(), None, None)).unwrap();

        let h503 = svc.test_endpoint(&FeedbackSettingsData::default(), Some(&url), "1.9.0").await;
        assert!(!h503.is_reachable);

        let hbad = svc
            .test_endpoint(&FeedbackSettingsData::default(), Some("http://remote-insecure.example.com"), "1.9.0")
            .await;
        assert!(!hbad.is_reachable);
        assert!(hbad.message.contains("HTTPS"));
    });
}

#[test]
fn b_diag_07_submit_logs_direct_multipart_wire_contract_and_builtin_key() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let cap = Arc::new(Mutex::new(Vec::new()));
        let url = spawn_mock_http_server(
            "200 OK",
            r#"{"ok":true,"submissionId":"LOG-20261224-ABCD","issueNumber":88,"bundleUploaded":true}"#.into(),
            cap.clone(),
        )
        .await;
        let dir = tempfile::tempdir().unwrap();
        let cfg = make_test_diag_cfg(dir.path(), Some(url.clone()), Some("BUILTIN-APP-KEY-99".into()));
        std::fs::write(cfg.app_log_dir.join("app_20261224.log"), "hello log").unwrap();
        let svc = DiagnosticSupportService::new(cfg).unwrap();
        let draft = LogSubmissionDraft {
            title: "wire check".into(),
            problem_description: "multipart verify".into(),
            reproduction_steps: String::new(),
            redact_privacy: true,
            include_app_logs: true,
            include_crash_logs: false,
            include_crash_dumps: false,
            include_session_logs: false,
            selected_session_log_paths: Vec::new(),
        };
        let mut env = sample_env_info();
        env.app_version = "1.9.4-preview.9".into();
        let res = svc.submit_logs_direct(&FeedbackSettingsData::default(), &draft, &env).await;
        assert!(res.success);
        assert_eq!(res.issue_number, Some(88));
        assert!(res.bundle_uploaded);

        let reqs = cap.lock().unwrap();
        let raw = &reqs[0];
        assert!(raw.contains("POST /api/v1/logs"));
        assert!(raw.to_ascii_lowercase().contains("x-serialtool-version: 1.9.4-preview.9"));
        assert!(raw.to_ascii_lowercase().contains("x-serialtool-app-key: builtin-app-key-99"));
        assert!(raw.contains("name=\"metadata\""));
        assert!(raw.contains("name=\"bundle\""));
    });
}

#[test]
fn b_diag_08_host_scoped_app_key_never_leaks_to_third_party_endpoint() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = make_test_diag_cfg(
        dir.path(),
        Some("https://official.example.com".into()),
        Some("SECRET-OFFICIAL-KEY".into()),
    );
    let svc = DiagnosticSupportService::new(cfg).unwrap();
    let mut settings = FeedbackSettingsData::default();
    assert_eq!(
        svc.resolve_app_key_for_endpoint(&settings, "https://official.example.com/api/v1/logs").as_deref(),
        Some("SECRET-OFFICIAL-KEY")
    );
    assert_eq!(
        svc.resolve_app_key_for_endpoint(&settings, "https://evil-third-party.example.com/api/v1/logs"),
        None,
        "built-in app key MUST NEVER leak to another origin!"
    );
    settings.submission_app_key = Some("CUSTOM-KEY".into());
    settings.submission_endpoint_url = Some("https://custom.example.com".into());
    assert!(svc.resolve_app_key_for_endpoint(&settings, "https://custom.example.com/other").is_none());
    assert_eq!(
        svc.resolve_app_key_for_endpoint(&settings, "https://custom.example.com").as_deref(),
        Some("CUSTOM-KEY")
    );
}

#[test]
fn b_diag_09_submit_logs_unconfigured_endpoint_fails_cleanly() {
    // A runtime override would turn this deliberately unconfigured client into a real uploader.
    if std::env::var("SERIALTOOL_FEEDBACK_ENDPOINT").is_ok_and(|s| !s.trim().is_empty()) {
        return;
    }
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let dir = tempfile::tempdir().unwrap();
        let svc = DiagnosticSupportService::new(make_test_diag_cfg(dir.path(), None, None)).unwrap();
        let draft = LogSubmissionDraft {
            title: "t".into(),
            problem_description: "d".into(),
            reproduction_steps: String::new(),
            redact_privacy: true,
            include_app_logs: true,
            include_crash_logs: false,
            include_crash_dumps: false,
            include_session_logs: false,
            selected_session_log_paths: Vec::new(),
        };
        let res = svc.submit_logs_direct(&FeedbackSettingsData::default(), &draft, &sample_env_info()).await;
        assert!(!res.success);
        assert!(res.message.contains("尚未配置"));
    });
}

#[test]
fn b_diag_10_submit_logs_oversize_bundle_rejected_and_temp_zip_cleaned() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = make_test_diag_cfg(dir.path(), Some("http://127.0.0.1:9".into()), None);
        cfg.max_upload_bytes = 64; // Tiny cap forces oversize rejection
        std::fs::write(cfg.app_log_dir.join("app_20261224.log"), "A".repeat(4096)).unwrap();
        let svc = DiagnosticSupportService::new(cfg).unwrap();
        let draft = LogSubmissionDraft {
            title: "oversize".into(),
            problem_description: "huge".into(),
            reproduction_steps: String::new(),
            redact_privacy: true,
            include_app_logs: true,
            include_crash_logs: false,
            include_crash_dumps: false,
            include_session_logs: false,
            selected_session_log_paths: Vec::new(),
        };
        let res = svc.submit_logs_direct(&FeedbackSettingsData::default(), &draft, &sample_env_info()).await;
        assert!(!res.success);
        assert_eq!(res.error_detail.as_deref(), Some("payload_too_large"));
        // Verify temp zip cleaned up
        if let Some(sub_id) = res.submission_id {
            assert!(!std::env::temp_dir().join(format!("SerialTool_Diag_{sub_id}.zip")).exists());
        }
    });
}

#[test]
fn b_diag_11_submit_logs_http_429_error_mapping_and_temp_cleanup() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let cap = Arc::new(Mutex::new(Vec::new()));
        let url = spawn_mock_http_server(
            "429 Too Many Requests",
            r#"{"ok":false,"error":"rate_limited","message":"提交过于频繁"}"#.into(),
            cap,
        )
        .await;
        let dir = tempfile::tempdir().unwrap();
        let svc = DiagnosticSupportService::new(make_test_diag_cfg(dir.path(), Some(url), None)).unwrap();
        let draft = LogSubmissionDraft {
            title: "t".into(),
            problem_description: "d".into(),
            reproduction_steps: String::new(),
            redact_privacy: true,
            include_app_logs: false,
            include_crash_logs: false,
            include_crash_dumps: false,
            include_session_logs: false,
            selected_session_log_paths: Vec::new(),
        };
        let res = svc.submit_logs_direct(&FeedbackSettingsData::default(), &draft, &sample_env_info()).await;
        assert!(!res.success);
        assert_eq!(res.http_status_code, 429);
        if let Some(sub_id) = res.submission_id {
            assert!(!std::env::temp_dir().join(format!("SerialTool_Diag_{sub_id}.zip")).exists());
        }
    });
}

#[test]
fn b_diag_12_submit_logs_network_refused_cleans_up_temp_zip() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        // Bind and immediately drop a local port so connection is refused fast
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);

        let dir = tempfile::tempdir().unwrap();
        let svc = DiagnosticSupportService::new(make_test_diag_cfg(
            dir.path(),
            Some(format!("http://127.0.0.1:{port}")),
            None,
        ))
        .unwrap();
        let draft = LogSubmissionDraft {
            title: "neterr".into(),
            problem_description: "refused".into(),
            reproduction_steps: String::new(),
            redact_privacy: true,
            include_app_logs: false,
            include_crash_logs: false,
            include_crash_dumps: false,
            include_session_logs: false,
            selected_session_log_paths: Vec::new(),
        };
        let res = svc.submit_logs_direct(&FeedbackSettingsData::default(), &draft, &sample_env_info()).await;
        assert!(!res.success);
        assert_eq!(res.error_detail.as_deref(), Some("network_error"));
        if let Some(sub_id) = res.submission_id {
            assert!(!std::env::temp_dir().join(format!("SerialTool_Diag_{sub_id}.zip")).exists());
        }
    });
}

#[test]
fn b_diag_13_submit_feedback_direct_json_wire_contract() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let cap = Arc::new(Mutex::new(Vec::new()));
        let url = spawn_mock_http_server(
            "200 OK",
            r#"{"ok":true,"submissionId":"FB-20261224-1234","issueNumber":105}"#.into(),
            cap.clone(),
        )
        .await;
        let dir = tempfile::tempdir().unwrap();
        let svc = DiagnosticSupportService::new(make_test_diag_cfg(dir.path(), Some(url), None)).unwrap();
        let draft = FeedbackDraft {
            category: FeedbackCategory::BugReport,
            title: "SSH 断线重连建议".into(),
            description: "在 192.168.88.20 测试时断开".into(),
            expected_outcome: "自动提示重连".into(),
            include_environment_info: true,
        };
        let mut env = sample_env_info();
        env.app_version = "1.9.4-preview.9".into();
        let res = svc
            .submit_feedback_direct(&FeedbackSettingsData::default(), &draft, &env)
            .await;
        assert!(res.success);
        assert_eq!(res.issue_number, Some(105));
        let raw = &cap.lock().unwrap()[0];
        assert!(raw.contains("POST /api/v1/feedback"));
        assert!(raw.to_ascii_lowercase().contains("x-serialtool-version: 1.9.4-preview.9"));
        assert!(raw.contains("\"category\":\"BugReport\""));
        assert!(!raw.contains("192.168.88.20"), "IP in feedback MUST be redacted!");
    });
}

#[test]
fn b_diag_14_submit_feedback_empty_rejected_locally() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let dir = tempfile::tempdir().unwrap();
        let svc = DiagnosticSupportService::new(make_test_diag_cfg(
            dir.path(),
            Some("http://127.0.0.1:9".into()),
            None,
        ))
        .unwrap();
        let draft = FeedbackDraft {
            category: FeedbackCategory::Other,
            title: "   ".into(),
            description: "".into(),
            expected_outcome: String::new(),
            include_environment_info: false,
        };
        let res = svc
            .submit_feedback_direct(&FeedbackSettingsData::default(), &draft, &sample_env_info())
            .await;
        assert!(!res.success);
        assert!(res.message.contains("请至少填写"));
    });
}

#[test]
fn b_diag_15_submit_feedback_oversize_rejected_locally() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let dir = tempfile::tempdir().unwrap();
        let svc = DiagnosticSupportService::new(make_test_diag_cfg(
            dir.path(),
            Some("http://127.0.0.1:9".into()),
            None,
        ))
        .unwrap();
        let draft = FeedbackDraft {
            category: FeedbackCategory::FeatureSuggestion,
            title: "Huge".into(),
            description: "Z".repeat(140_000),
            expected_outcome: String::new(),
            include_environment_info: false,
        };
        let res = svc
            .submit_feedback_direct(&FeedbackSettingsData::default(), &draft, &sample_env_info())
            .await;
        assert!(!res.success);
        assert!(res.message.contains("128 KB"));
    });
}

#[test]
fn b_diag_16_export_zip_dump_toggle_and_crash_test_end_to_end() {
    let dir = tempfile::tempdir().unwrap();
    // 1. Verify --enable-crash-test flag parser
    assert!(configure_crash_test_flag(&["--enable-crash-test".into()]));
    assert!(is_crash_test_enabled());

    let crash_dir = dir.path().join("Logs").join("crash");
    std::fs::create_dir_all(&crash_dir).unwrap();

    // 2. Simulate controlled crash report + .dmp (non-fatal flag so static FATAL_REPORTED doesn't collide)
    let log_path = write_crash_report_to_dir(
        Some(&crash_dir),
        "Ctrl+Alt+F12 受控崩溃测试",
        "CONTROLLED_CRASH_TEST backtrace",
        true,
        false,
    )
    .expect("crash report written");
    assert!(log_path.exists());
    let dmp_path = log_path.with_extension("dmp");
    assert!(dmp_path.exists(), "MiniDumpWriteDump must generate .dmp alongside .log");

    assert!(dmp_path.metadata().unwrap().len() <= serialtool_platform::crash_logger::MAX_DUMP_BYTES);
    // 3. A subsequent UI stall must leave the original crash dump alone.
    let hb = UiHeartbeat::new();
    let wd = spawn_ui_watchdog(
        crash_dir.clone(),
        hb.clone(),
        Duration::from_millis(40),
        Duration::from_secs(5),
        2,
    );
    std::thread::sleep(Duration::from_millis(220));
    hb.beat();
    std::thread::sleep(Duration::from_millis(70));
    hb.stop();
    let _ = wd.join();

    // 4. Verify next-launch SupportFlyout detects unread crash badge & dump inclusion toggle works
    let cfg = make_test_diag_cfg(dir.path(), None, None);
    let mut sup = SupportFlyoutState::new(FeedbackSettingsData::default(), cfg.clone(), "1.9.0".into());
    assert!(sup.has_unread_crash(), "next launch MUST display unread crash badge!");
    assert!(sup.inventory.crash_dumps.is_empty());
    sup.refresh_inventory();
    assert!(sup.has_unread_crash());
    assert_eq!(sup.inventory.crash_dumps.len(), 1);
    assert!(dmp_path.exists());

    let svc = DiagnosticSupportService::new(cfg).unwrap();
    let zip_with_dmp = dir.path().join("with_dmp.zip");
    let draft_with = LogSubmissionDraft {
        title: "with dump".into(),
        problem_description: "test".into(),
        reproduction_steps: String::new(),
        redact_privacy: true,
        include_app_logs: false,
        include_crash_logs: true,
        include_crash_dumps: true,
        include_session_logs: false,
        selected_session_log_paths: Vec::new(),
    };
    let res = svc.export_diagnostic_zip(&draft_with, &sample_env_info(), &zip_with_dmp);
    assert!(res.success);
    let archive = zip::ZipArchive::new(std::fs::File::open(&zip_with_dmp).unwrap()).unwrap();
    let has_dmp = (0..archive.len()).any(|i| archive.name_for_index(i).is_some_and(|n| n.ends_with(".dmp")));
    assert!(has_dmp, "explicitly confirmed dump export must pack .dmp");
}

#[test]
fn m3_update_flyout_loopback_check_and_verified_download() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        // Create valid minimal PE64 payload (>= 1 MiB) + matching SHA-256
        let mut fake_pe = vec![0u8; 2 * 1024 * 1024];
        fake_pe[0..2].copy_from_slice(b"MZ");
        fake_pe[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        fake_pe[0x80..0x84].copy_from_slice(b"PE\0\0");
        fake_pe[0x84..0x86].copy_from_slice(&0x8664u16.to_le_bytes()); // IMAGE_FILE_MACHINE_AMD64
        fake_pe[0x98..0x9A].copy_from_slice(&0x020Bu16.to_le_bytes()); // PE32+ optional magic
        let sha = serialtool_core::sha256_hex_bytes(&fake_pe);

        // Spawn loopback server serving /manifest.json then /SerialTool.exe
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base_url = format!("http://127.0.0.1:{}", addr.port());
        let manifest_json = format!(
            r#"{{"schemaVersion":1,"appName":"Serial Tool","version":"1.9.1","tagName":"v1.9.1","title":"v1.9.1 Test","releaseNotes":"Loopback update test","packages":[{{"rid":"win-x64","assetName":"SerialTool.exe","url":"{base_url}/SerialTool.exe","sha256":"{sha}","sizeBytes":{},"selfContained":true}}]}}"#,
            fake_pe.len()
        );
        let pe_clone = fake_pe.clone();
        tokio::spawn(async move {
            for _ in 0..2 {
                if let Ok((mut s, _)) = listener.accept().await {
                    let mut buf = [0u8; 4096];
                    let n = s.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    if req.starts_with("GET /manifest.json") {
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            manifest_json.len(),
                            manifest_json
                        );
                        let _ = s.write_all(resp.as_bytes()).await;
                    } else {
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            pe_clone.len()
                        );
                        let _ = s.write_all(hdr.as_bytes()).await;
                        let _ = s.write_all(&pe_clone).await;
                    }
                    let _ = s.shutdown().await;
                }
            }
        });

        let client = UpdateServiceClient::new(
            serialtool_core::updating::AppSemVer::try_parse(Some("1.9.0")).unwrap(),
            UpdateEndpoints::loopback(Some(format!("{base_url}/manifest.json")), None),
        )
        .unwrap();
        let settings = UpdateSettingsData {
            source_mode: UpdateSourceMode::OfficialMirror,
            ..Default::default()
        };
        let chk = client.check_for_updates(&settings, true, None).await.unwrap();
        let cand = chk.candidate.expect("candidate returned");
        assert_eq!(cand.tag_name, "v1.9.1");

        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("SerialTool_1.9.1.exe");
        let prog_hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let p2 = Arc::clone(&prog_hits);
        let dl = client
            .download_and_verify_with_progress(
                &cand,
                &dest,
                Some(Arc::new(move |_, _| {
                    p2.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                })),
            )
            .await
            .unwrap();
        assert_eq!(dl.actual_sha256, sha);
        assert!(dest.exists());
        assert!(prog_hits.load(std::sync::atomic::Ordering::Relaxed) >= 1);
    });
}

// =========================================================================
// v1.8.5 Interactive Animation Headless Integration & LowPower Tests
// =========================================================================

#[test]
fn anim_headless_debug_sidebar_drawer_and_find_bar_settle_with_zero_idle_repaints() {
    use crate::debug_view::{DebugViewState, draw_debug_view};
    use serialtool_ui::{PerformanceMode, PerformanceProfile, set_animations_enabled};

    let ctx = egui::Context::default();
    let mut palette = Palette52::default();
    let mut perf = PerformanceProfile::for_hardware(2, 8, 16 * 1024 * 1024 * 1024);
    let templates = FrameTemplate::default_presets();
    let mut dbg = DebugViewState::new(std::path::PathBuf::from("session_anim_test.log"));

    let step = |ctx: &egui::Context,
                time: f64,
                pal: &mut Palette52,
                pf: &PerformanceProfile,
                st: &mut DebugViewState|
     -> bool {
        set_animations_enabled(ctx, pf.animations_enabled());
        let mut raw = egui::RawInput::default();
        raw.time = Some(time);
        raw.screen_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1280.0, 820.0),
        ));
        let mut out = ctx.run_ui(raw, |ui| {
            let _ = draw_debug_view(ui, pal, pf, st, "设备 1", &templates);
        });
        out.textures_delta.clear();
        out.viewport_output
            .values()
            .any(|v| v.repaint_delay.is_zero())
    };

    // Mount & let egui's initial layout/ScrollArea scrollbar fade-in stabilize (ScrollArea animate_bool steps by stable_dt)
    for i in 0..8 {
        let _ = step(&ctx, 1.0 + i as f64 * 0.05, &mut palette, &perf, &mut dbg);
    }
    let rep_idle0 = step(&ctx, 1.5, &mut palette, &perf, &mut dbg);
    assert!(!rep_idle0, "idle DebugView must have zero repaint wakeups");

    // Standard mode: collapse sidebar + close right drawer + open Ctrl+F Find bar -> animates!
    dbg.sidebar_collapsed = true;
    dbg.show_right_drawer = false;
    dbg.rx_model.find_open = true;
    let rep_mid = step(&ctx, 1.55, &mut palette, &perf, &mut dbg);
    assert!(rep_mid, "Standard mode transitions must request repaint while in flight");

    // After >300ms + 2 layout-settle passes, all 3 transitions settle to exact targets with zero idle repaints
    let _ = step(&ctx, 2.0, &mut palette, &perf, &mut dbg);
    let _ = step(&ctx, 2.05, &mut palette, &perf, &mut dbg);
    let rep_settled = step(&ctx, 2.10, &mut palette, &perf, &mut dbg);
    assert!(
        !rep_settled,
        "after transitions finish, DebugView must settle to zero idle repaints"
    );

    // LowPower mode: toggling everything back snaps in 0ms; after egui's layout pass, zero idle repaints
    perf.set_mode(PerformanceMode::LowPower);
    dbg.sidebar_collapsed = false;
    dbg.show_right_drawer = true;
    dbg.rx_model.find_open = false;
    let _ = step(&ctx, 2.15, &mut palette, &perf, &mut dbg);
    let _ = step(&ctx, 2.20, &mut palette, &perf, &mut dbg);
    let rep_lp = step(&ctx, 2.25, &mut palette, &perf, &mut dbg);
    assert!(
        !rep_lp,
        "LowPower mode must snap instantly without animation repaint spin"
    );
}

#[test]
fn anim_headless_flyouts_and_template_pulse_respect_low_power_and_settle() {
    use serialtool_ui::{
        PaletteFlyoutState, PerformanceMode, PerformanceProfile, draw_palette_flyout,
        set_animations_enabled,
    };

    let ctx = egui::Context::default();
    let mut palette = Palette52::default();
    let mut perf = PerformanceProfile::for_hardware(2, 8, 16 * 1024 * 1024 * 1024);
    let mut pal_state = PaletteFlyoutState::default();
    let mut templates = FrameTemplate::default_presets();
    let mut tpl_state = TemplateStudioState::default();

    let run_pal = |ctx: &egui::Context,
                   time: f64,
                   pal: &mut Palette52,
                   pf: &mut PerformanceProfile,
                   st: &mut PaletteFlyoutState|
     -> bool {
        set_animations_enabled(ctx, pf.animations_enabled());
        let mut raw = egui::RawInput::default();
        raw.time = Some(time);
        raw.screen_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1280.0, 820.0),
        ));
        let mut out = ctx.run_ui(raw, |ui| {
            let _ = draw_palette_flyout(ui.ctx(), pal, pf, st);
        });
        out.textures_delta.clear();
        out.viewport_output
            .values()
            .any(|v| v.repaint_delay.is_zero())
    };

    // Standard mode: first open of PaletteFlyout plays 140ms/160ms entrance, then settles cleanly
    let rep_open = run_pal(&ctx, 10.0, &mut palette, &mut perf, &mut pal_state);
    assert!(rep_open, "PaletteFlyout open should animate in Standard mode");
    let _ = run_pal(&ctx, 10.25, &mut palette, &mut perf, &mut pal_state);
    let _ = run_pal(&ctx, 10.30, &mut palette, &mut perf, &mut pal_state);
    let rep_done = run_pal(&ctx, 10.35, &mut palette, &mut perf, &mut pal_state);
    assert!(!rep_done, "PaletteFlyout must settle to zero idle repaints");

    // LowPower mode: TemplateStudio anatomy pulse settles with zero animation repaints
    let tpl_ctx = egui::Context::default();
    perf.set_mode(PerformanceMode::LowPower);
    tpl_state.focus_pulse_seq = 1;
    let mut rep_tpl = true;
    for i in 0..8 {
        let mut raw = egui::RawInput::default();
        raw.time = Some(11.0 + i as f64 * 0.05);
        raw.screen_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1280.0, 820.0),
        ));
        set_animations_enabled(&tpl_ctx, perf.animations_enabled());
        let mut out_tpl = tpl_ctx.run_ui(raw, |ui| {
            let _ = draw_template_studio_view(ui, &palette, &mut templates, &mut tpl_state);
        });
        out_tpl.textures_delta.clear();
        rep_tpl = out_tpl
            .viewport_output
            .values()
            .any(|v| v.repaint_delay.is_zero());
    }
    assert!(
        !rep_tpl,
        "TemplateStudioView in LowPower mode must not spin animation repaints (causes: {:?})",
        tpl_ctx.repaint_causes()
    );
}

#[test]
fn anim_headless_minimized_zero_viewport_during_active_transitions_never_panics() {
    use crate::debug_view::{DebugViewState, draw_debug_view};
    use serialtool_ui::{PerformanceProfile, set_animations_enabled};

    let ctx = egui::Context::default();
    let mut palette = Palette52::default();
    let perf = PerformanceProfile::for_hardware(2, 8, 16 * 1024 * 1024 * 1024);
    let templates = FrameTemplate::default_presets();
    let mut dbg = DebugViewState::new(std::path::PathBuf::from("session_min_test.log"));

    set_animations_enabled(&ctx, true);
    // Start active sidebar, drawer, and find-bar animations at normal size
    for (t, size) in [
        (1.0, egui::vec2(1280.0, 820.0)),
        (1.05, egui::vec2(1280.0, 820.0)),
        // Simulate abrupt OS minimize (0x0 viewport) mid-animation!
        (1.10, egui::vec2(0.0, 0.0)),
        (1.15, egui::vec2(1.0, 1.0)),
        (1.40, egui::vec2(1280.0, 820.0)),
    ] {
        if (t - 1.05_f64).abs() < 1e-6 {
            dbg.sidebar_collapsed = true;
            dbg.show_right_drawer = false;
            dbg.rx_model.find_open = true;
        }
        let mut raw = egui::RawInput::default();
        raw.time = Some(t);
        raw.screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size));
        let mut out = ctx.run_ui(raw, |ui| {
            let _ = draw_debug_view(ui, &mut palette, &perf, &mut dbg, "设备 1", &templates);
        });
        out.textures_delta.clear();
    }
}

#[test]
fn sidebar_card_drag_realtime_neighbor_displacement_and_drop_settle() {
    use crate::debug_view::{DragCardMetric, SIDEBAR_CARD_GAP, SidebarCardDragState};

    let metrics = vec![
        DragCardMetric { key: "conn".into(), base_top: 0.0, actual_h: 256.0, slot_h: 256.0 + SIDEBAR_CARD_GAP },
        DragCardMetric { key: "pins".into(), base_top: 263.0, actual_h: 98.0, slot_h: 98.0 + SIDEBAR_CARD_GAP },
        DragCardMetric { key: "rxcfg".into(), base_top: 368.0, actual_h: 176.0, slot_h: 176.0 + SIDEBAR_CARD_GAP },
        DragCardMetric { key: "parse".into(), base_top: 551.0, actual_h: 38.0, slot_h: 38.0 + SIDEBAR_CARD_GAP },
        DragCardMetric { key: "log".into(), base_top: 596.0, actual_h: 38.0, slot_h: 38.0 + SIDEBAR_CARD_GAP },
    ];
    let mut order: Vec<String> = metrics.iter().map(|m| m.key.clone()).collect();
    let mut drag = SidebarCardDragState::default();

    // Press header of "pins" at y=280 (grab_offset_y = 17)
    drag.begin_press("pins", 280.0, 263.0);
    // Below 5px threshold -> not dragging yet
    drag.update_drag(283.0, &metrics, 1.0, true);
    assert!(!drag.is_dragging);

    // Drag down so bottom edge crosses rxcfg midpoint (368 + 88 = 456):
    // drag_top = 410 - 17 = 393, drag_bottom = 393 + 98 = 491 > 456!
    drag.update_drag(410.0, &metrics, 1.05, true);
    assert!(drag.is_dragging);
    assert_eq!(drag.target_vis_idx, 2);

    // 100ms into the 200ms CubicOut neighbor glide -> rxcfg smoothly moves upward toward -105.0
    let (rxcfg_mid, rxcfg_anim) = drag.sample_card_offset("rxcfg", 1.15, true);
    assert!(rxcfg_anim, "displaced neighbor must animate in Standard mode");
    assert!(
        rxcfg_mid < -80.0 && rxcfg_mid > -105.0,
        "expected cubic ease-out mid displacement for rxcfg, got {rxcfg_mid}"
    );
    let (slot_mid, slot_anim) = drag.drop_slot_y.sample(1.15, true);
    assert!(slot_anim);
    assert!(slot_mid > 263.0 && slot_mid < 446.0);

    // At +210ms neighbor displacement & drop-slot settle cleanly with zero repaints
    let (rxcfg_done, rxcfg_still) = drag.sample_card_offset("rxcfg", 1.26, true);
    assert!((rxcfg_done - (-105.0)).abs() < 0.01);
    assert!(!rxcfg_still);

    // Release mouse -> order commits & 150ms CubicOut drop-settle glides "pins" into its final slot
    let changed = drag.finish_drop(&mut order, 1.30, true);
    assert!(changed);
    assert_eq!(order, vec!["conn", "rxcfg", "pins", "parse", "log"]);
    assert!(!drag.is_dragging);
    assert!(drag.is_animating(), "drop-settle must animate into final slot");

    let (settle_mid, s_anim) = drag.sample_card_offset("pins", 1.375, true);
    assert!(s_anim);
    assert!(settle_mid.abs() < (393.0 - 446.0_f32).abs());

    // After 150ms drop-settle completes -> exact 0.0 and ZERO idle repaints!
    let (settle_done, s_still) = drag.sample_card_offset("pins", 1.46, true);
    assert_eq!(settle_done, 0.0);
    assert!(!s_still);
    assert!(!drag.is_animating(), "must settle to zero idle repaints");
}

#[test]
fn sidebar_card_drag_low_power_snaps_instantly_and_preserves_hidden_pins() {
    use crate::debug_view::{DragCardMetric, SIDEBAR_CARD_GAP, SidebarCardDragState};

    // Simulate TCP/SSH mode where "pins" is hidden from visible_metrics
    let visible = vec![
        DragCardMetric { key: "conn".into(), base_top: 0.0, actual_h: 220.0, slot_h: 220.0 + SIDEBAR_CARD_GAP },
        DragCardMetric { key: "rxcfg".into(), base_top: 227.0, actual_h: 176.0, slot_h: 176.0 + SIDEBAR_CARD_GAP },
        DragCardMetric { key: "parse".into(), base_top: 410.0, actual_h: 38.0, slot_h: 38.0 + SIDEBAR_CARD_GAP },
        DragCardMetric { key: "log".into(), base_top: 455.0, actual_h: 38.0, slot_h: 38.0 + SIDEBAR_CARD_GAP },
    ];
    let mut full_order: Vec<String> = ["conn", "pins", "rxcfg", "parse", "log"]
        .into_iter()
        .map(str::to_owned)
        .collect();
    let mut drag = SidebarCardDragState::default();

    // Drag "rxcfg" above "conn" in LowPower mode (anim_enabled = false)
    drag.begin_press("rxcfg", 240.0, 227.0);
    drag.update_drag(60.0, &visible, 2.0, false);
    assert!(drag.is_dragging);
    assert_eq!(drag.target_vis_idx, 0);
    assert!(
        !drag.is_animating(),
        "LowPower mode must snap neighbor displacement & drop-slot in 0ms"
    );
    let (conn_off, conn_anim) = drag.sample_card_offset("conn", 2.0, false);
    assert!((conn_off - (176.0 + SIDEBAR_CARD_GAP)).abs() < 0.01);
    assert!(!conn_anim);

    let changed = drag.finish_drop(&mut full_order, 2.05, false);
    assert!(changed);
    // "rxcfg" moved before "conn", and hidden "pins" is cleanly preserved!
    assert_eq!(full_order, vec!["rxcfg", "conn", "pins", "parse", "log"]);
    assert!(!drag.is_animating(), "LowPower drop-settle must snap in 0ms");
}

#[test]
fn sidebar_pins_slide_and_parse_log_expand_settle_with_zero_idle_repaints() {
    use crate::debug_view::{DebugViewState, draw_debug_view};
    use serialtool_ui::{PerformanceMode, PerformanceProfile, set_animations_enabled};

    let ctx = egui::Context::default();
    let mut palette = Palette52::default();
    let mut perf = PerformanceProfile::for_hardware(2, 8, 16 * 1024 * 1024 * 1024);
    let templates = FrameTemplate::default_presets();
    let mut dbg = DebugViewState::new(std::path::PathBuf::from("session_cards_anim.log"));

    let step = |ctx: &egui::Context,
                time: f64,
                pal: &mut Palette52,
                pf: &PerformanceProfile,
                st: &mut DebugViewState|
     -> bool {
        set_animations_enabled(ctx, pf.animations_enabled());
        ctx.global_style_mut(|s| {
            s.animation_time = if pf.animations_enabled() { 1.0 / 12.0 } else { 0.0 };
        });
        let mut raw = egui::RawInput::default();
        raw.time = Some(time);
        raw.screen_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1280.0, 820.0),
        ));
        let mut out = ctx.run_ui(raw, |ui| {
            let _ = draw_debug_view(ui, pal, pf, st, "设备 1", &templates);
        });
        out.textures_delta.clear();
        out.viewport_output
            .values()
            .any(|v| v.repaint_delay.is_zero())
    };

    for i in 0..8 {
        let _ = step(&ctx, 1.0 + i as f64 * 0.05, &mut palette, &perf, &mut dbg);
    }

    // Standard mode: toggle Serial -> TCP (CardPins 240ms slide-out) + expand Parse & Log (220ms dropdown)
    dbg.conn_type_index = 1;
    dbg.parse_enabled = true;
    dbg.log_active = true;
    let rep_anim = step(&ctx, 1.5, &mut palette, &perf, &mut dbg);
    assert!(rep_anim, "Standard mode sidebar card transitions must animate");

    // Settle after >300ms + ScrollArea scrollbar fade passes -> ZERO idle repaints!
    for i in 0..8 {
        let _ = step(&ctx, 1.9 + i as f64 * 0.03, &mut palette, &perf, &mut dbg);
    }
    let rep_idle = step(&ctx, 2.2, &mut palette, &perf, &mut dbg);
    assert!(!rep_idle, "Sidebar card animations must settle to zero idle repaints");

    // LowPower mode: toggle everything back -> snaps immediately with zero spin
    perf.set_mode(PerformanceMode::LowPower);
    dbg.conn_type_index = 0;
    dbg.parse_enabled = false;
    dbg.log_active = false;
    let _ = step(&ctx, 2.25, &mut palette, &perf, &mut dbg);
    let _ = step(&ctx, 2.30, &mut palette, &perf, &mut dbg);
    let rep_lp = step(&ctx, 2.35, &mut palette, &perf, &mut dbg);
    assert!(!rep_lp, "LowPower mode must snap sidebar card transitions cleanly");
}

#[test]
fn v185_parity_titlebar_bar_bg_compositing_all_six_presets() {
    use serialtool_ui::{builtin_presets, idx};

    for preset in builtin_presets() {
        let mut pal = Palette52::default();
        pal.apply_preset(&preset.name);
        let comp = pal.composited_bar_argb(idx::MAIN_BG);
        assert_eq!(comp.a, 255, "composited bar bg must be fully opaque for {}", preset.name);

        if preset.name == "iOS 浅色" {
            // Exact WPF compositing: #E0F9F9FB over #F2F2F7 = #F8F8FA (NOT dark gray #DEDEE0 over black!)
            assert!(
                comp.r >= 245 && comp.g >= 245 && comp.b >= 248,
                "iOS 浅色 titlebar must be bright near-white (#F8F8FA), got #{:02X}{:02X}{:02X}",
                comp.r,
                comp.g,
                comp.b
            );
            let sep = pal.composited_separator_over(comp);
            assert!(
                sep.r() >= 220 && sep.g() >= 220 && sep.b() >= 224,
                "iOS 浅色 titlebar separator must be subtle light hairline, got {:?}",
                sep
            );
        }
    }
}

#[test]
fn v185_parity_combo_popup_width_bounds_never_stretch() {
    use serialtool_ui::compute_combo_popup_width;

    // Tx line-ending trigger (68px, options: 无 / LF / CR / CRLF ~28px text) must stay tightly 68px!
    let line_end_w = compute_combo_popup_width(68.0, 28.0);
    assert!(
        (line_end_w - 68.0).abs() < 0.01,
        "narrow line-ending dropdown must match trigger width 68px, got {line_end_w}"
    );

    // Narrow 52px parity trigger with 34px text expands cleanly to 60px (min clamp), never 500px!
    let parity_w = compute_combo_popup_width(52.0, 34.0);
    assert!(
        parity_w >= 60.0 && parity_w <= 72.0,
        "parity dropdown width out of compact bounds: {parity_w}"
    );

    // Wide port name expands cleanly up to 360px cap without overflowing viewport
    let long_port_w = compute_combo_popup_width(180.0, 500.0);
    assert!(
        long_port_w <= 360.0 && long_port_w >= 280.0,
        "long port dropdown should cap cleanly around 360px, got {long_port_w}"
    );
}

#[test]
fn v185_parity_sidebar_parse_log_zero_horizontal_width_bounce() {
    use crate::debug_view::{DebugViewState, draw_debug_view};
    use serialtool_ui::{PerformanceProfile, set_animations_enabled};

    let ctx = egui::Context::default();
    let mut palette = Palette52::default();
    let perf = PerformanceProfile::for_hardware(2, 8, 16 * 1024 * 1024 * 1024);
    palette.apply_to_ctx_with_perf(&ctx, Some(&perf));
    let templates = FrameTemplate::default_presets();
    let mut dbg = DebugViewState::new(std::path::PathBuf::from("session_zero_bounce.log"));
    // Match owner Image #7: SSH mode (no pins card -> no scrollbar initially), then toggle Parse & Log ON!
    dbg.conn_type_index = 2;

    let step = |ctx: &egui::Context,
                time: f64,
                pal: &mut Palette52,
                pf: &PerformanceProfile,
                st: &mut DebugViewState| {
        set_animations_enabled(ctx, pf.animations_enabled());
        let mut raw = egui::RawInput::default();
        raw.time = Some(time);
        raw.screen_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1280.0, 760.0),
        ));
        let mut out = ctx.run_ui(raw, |ui| {
            let _ = draw_debug_view(ui, pal, pf, st, "设备 1", &templates);
        });
        out.textures_delta.clear();
    };

    for i in 0..5 {
        step(&ctx, 1.0 + i as f64 * 0.04, &mut palette, &perf, &mut dbg);
    }
    let baseline_w = dbg.last_sidebar_card_width;
    assert!(baseline_w >= 240.0, "expected full sidebar card width, got {baseline_w}");

    // Enable BOTH Parse and Log -> triggers vertical overflow/scrollbar; card width MUST stay identical (0.00px delta)!
    dbg.parse_enabled = true;
    dbg.log_active = true;
    for i in 0..12 {
        step(&ctx, 1.4 + i as f64 * 0.03, &mut palette, &perf, &mut dbg);
        assert!(
            (dbg.last_sidebar_card_width - baseline_w).abs() < 0.01,
            "sidebar card width bounced on frame {i}: baseline={baseline_w}, now={}",
            dbg.last_sidebar_card_width
        );
    }
}

#[test]
fn v185_parity_dual_cross_slide_conn_drawer_and_sidebar_stagger_settle_zero_idle() {
    use crate::debug_view::{DebugViewState, draw_debug_view};
    use serialtool_ui::{
        PerformanceMode, PerformanceProfile, animate_dual_cross_slide, set_animations_enabled,
    };

    // 1. Unit check on DualCrossSlide: simultaneous outgoing + incoming mid-flight, 0ms LowPower, clean settle
    let ctx = egui::Context::default();
    let id = egui::Id::NULL.with("dual_slide_unit");
    let run_slide = |time: f64, enabled: bool, idx: usize| {
        set_animations_enabled(&ctx, enabled);
        let mut raw = egui::RawInput::default();
        raw.time = Some(time);
        let mut sample = None;
        let mut out = ctx.run_ui(raw, |ui| {
            sample = Some(animate_dual_cross_slide(
                ui.ctx(),
                id,
                idx,
                90.0,
                0.72,
                0.20,
                0.165,
                0.22,
                0.185,
            ));
        });
        out.textures_delta.clear();
        sample.expect("sample")
    };

    let s0 = run_slide(1.0, true, 0);
    assert!(!s0.is_animating);
    assert!(s0.outgoing.is_none());

    let _ = run_slide(1.05, true, 2);
    let mid = run_slide(1.13, true, 2);
    assert!(mid.is_animating);
    let (out_idx, out_x, out_op) = mid.outgoing.expect("outgoing layer must render simultaneously");
    assert_eq!(out_idx, 0);
    assert!(out_x < -10.0, "outgoing layer must slide left when moving 0 -> 2, got {out_x}");
    assert!(out_op > 0.0 && out_op < 1.0);
    assert!(mid.in_x > 0.0 && mid.in_x < 90.0);

    let done = run_slide(1.40, true, 2);
    assert!(!done.is_animating);
    assert!(done.outgoing.is_none());
    assert!((done.in_x).abs() < 1e-4 && (done.in_opacity - 1.0).abs() < 1e-4);

    // LowPower snaps instantaneously with no outgoing ghost
    let lp = run_slide(1.45, false, 1);
    assert!(!lp.is_animating);
    assert!(lp.outgoing.is_none());

    // 2. Full DebugView headless check: sidebar collapse/expand + conn switch + ssh auth + right drawer tab + refresh spin
    let ctx2 = egui::Context::default();
    let mut palette = Palette52::default();
    let mut perf = PerformanceProfile::for_hardware(2, 8, 16 * 1024 * 1024 * 1024);
    palette.apply_to_ctx_with_perf(&ctx2, Some(&perf));
    let templates = FrameTemplate::default_presets();
    let mut dbg = DebugViewState::new(std::path::PathBuf::from("session_dual_parity.log"));

    let step = |time: f64, pal: &mut Palette52, pf: &PerformanceProfile, st: &mut DebugViewState| -> bool {
        set_animations_enabled(&ctx2, pf.animations_enabled());
        ctx2.global_style_mut(|s| {
            s.animation_time = if pf.animations_enabled() { 1.0 / 12.0 } else { 0.0 };
        });
        let mut raw = egui::RawInput::default();
        raw.time = Some(time);
        raw.screen_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1280.0, 820.0),
        ));
        let mut out = ctx2.run_ui(raw, |ui| {
            let _ = draw_debug_view(ui, pal, pf, st, "设备 1", &templates);
        });
        out.textures_delta.clear();
        out.viewport_output
            .values()
            .any(|v| v.repaint_delay.is_zero())
    };

    for i in 0..8 {
        let _ = step(1.0 + i as f64 * 0.05, &mut palette, &perf, &mut dbg);
    }

    // Trigger ConnForm (Serial -> SSH), SSH Auth (Password -> KeyFile), Right Drawer Tab (0 -> 1), RefreshSpin
    dbg.conn_type_index = 2;
    dbg.ssh_auth_index = 1;
    dbg.right_drawer_tab = 1;
    dbg.refresh_spin_seq = 1;
    let animating = step(1.5, &mut palette, &perf, &mut dbg);
    assert!(animating, "ConnForm + RightDrawer + RefreshSpin must animate in Standard mode");

    // Collapse sidebar -> staggered 260ms cross-fade
    dbg.sidebar_collapsed = true;
    let collapsing = step(1.55, &mut palette, &perf, &mut dbg);
    assert!(collapsing);

    // After >500ms + settle frames -> ZERO idle repaints!
    for i in 0..8 {
        let _ = step(2.15 + i as f64 * 0.03, &mut palette, &perf, &mut dbg);
    }
    let settled = step(2.5, &mut palette, &perf, &mut dbg);
    assert!(!settled, "All v1.8.5 parity transitions must settle with zero idle repaints");

    // LowPower expand back -> snaps with zero spin
    perf.set_mode(PerformanceMode::LowPower);
    dbg.sidebar_collapsed = false;
    dbg.conn_type_index = 0;
    dbg.right_drawer_tab = 0;
    let _ = step(2.55, &mut palette, &perf, &mut dbg);
    let _ = step(2.60, &mut palette, &perf, &mut dbg);
    let lp_idle = step(2.65, &mut palette, &perf, &mut dbg);
    assert!(!lp_idle, "LowPower mode must snap all sidebar/conn/drawer transitions cleanly");
}

#[test]
fn dual_cross_slide_conn_form_zero_width_and_monotonic_height_every_frame() {
    use crate::debug_view::{DebugViewState, draw_debug_view};
    use serialtool_ui::{PerformanceProfile, set_animations_enabled};

    let ctx = egui::Context::default();
    let mut palette = Palette52::default();
    let perf = PerformanceProfile::for_hardware(2, 8, 16 * 1024 * 1024 * 1024);
    palette.apply_to_ctx_with_perf(&ctx, Some(&perf));
    let templates = FrameTemplate::default_presets();
    let mut dbg = DebugViewState::new(std::path::PathBuf::from("session_conn_zero_mut.log"));

    let step = |time: f64, pal: &mut Palette52, st: &mut DebugViewState| -> bool {
        set_animations_enabled(&ctx, true);
        let mut raw = egui::RawInput::default();
        raw.time = Some(time);
        raw.screen_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1280.0, 820.0),
        ));
        let mut out = ctx.run_ui(raw, |ui| {
            let _ = draw_debug_view(ui, pal, &perf, st, "设备 1", &templates);
        });
        out.textures_delta.clear();
        out.viewport_output
            .values()
            .any(|v| v.repaint_delay.is_zero())
    };

    // Stabilize initial mount on Serial (0)
    for i in 0..8 {
        let _ = step(1.0 + i as f64 * 0.04, &mut palette, &mut dbg);
    }
    let base_rect = dbg.last_conn_card_rect;
    assert!(base_rect.width() >= 240.0, "expected full CardConn width, got {:?}", base_rect);

    // Cycle 串口 (0) -> TCP (1) -> SSH (2) -> 串口 (0) in 16ms increments:
    // Assert 0.00px outer card width & left drift and strictly bounded smooth height on EVERY frame!
    let mut t = 1.50;
    for next_idx in [1usize, 2, 0] {
        dbg.conn_type_index = next_idx;
        for f in 0..24 {
            t += 0.016;
            let _ = step(t, &mut palette, &mut dbg);
            let r = dbg.last_conn_card_rect;
            assert!(
                (r.width() - base_rect.width()).abs() < 0.01,
                "CardConn width mutated on idx={next_idx} frame={f}: base={}, now={}",
                base_rect.width(),
                r.width()
            );
            assert!(
                (r.left() - base_rect.left()).abs() < 0.01,
                "CardConn left edge shifted on idx={next_idx} frame={f}: base={}, now={}",
                base_rect.left(),
                r.left()
            );
            assert!(
                r.height() >= 240.0 && r.height() <= 360.0,
                "CardConn height collapsed or exploded on idx={next_idx} frame={f}: h={}",
                r.height()
            );
        }
    }

    // Settle completely -> zero idle repaints!
    for _ in 0..8 {
        t += 0.04;
        let _ = step(t, &mut palette, &mut dbg);
    }
    let idle = step(t + 0.1, &mut palette, &mut dbg);
    assert!(!idle, "ConnForm transitions must settle with zero idle repaints");
}

#[test]
fn dual_cross_slide_right_drawer_zero_width_border_shift_every_frame() {
    use crate::debug_view::{DebugViewState, draw_debug_view};
    use serialtool_ui::{PerformanceProfile, set_animations_enabled};

    let ctx = egui::Context::default();
    let mut palette = Palette52::default();
    let perf = PerformanceProfile::for_hardware(2, 8, 16 * 1024 * 1024 * 1024);
    palette.apply_to_ctx_with_perf(&ctx, Some(&perf));
    let templates = FrameTemplate::default_presets();
    let mut dbg = DebugViewState::new(std::path::PathBuf::from("session_drawer_zero_mut.log"));
    dbg.show_right_drawer = true;

    let step = |time: f64, pal: &mut Palette52, st: &mut DebugViewState| -> bool {
        set_animations_enabled(&ctx, true);
        let mut raw = egui::RawInput::default();
        raw.time = Some(time);
        raw.screen_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1280.0, 820.0),
        ));
        let mut out = ctx.run_ui(raw, |ui| {
            let _ = draw_debug_view(ui, pal, &perf, st, "设备 1", &templates);
        });
        out.textures_delta.clear();
        out.viewport_output
            .values()
            .any(|v| v.repaint_delay.is_zero())
    };

    for i in 0..8 {
        let _ = step(1.0 + i as f64 * 0.04, &mut palette, &mut dbg);
    }
    let base_rect = dbg.last_right_drawer_rect;
    assert!(
        base_rect.width() >= 320.0 && base_rect.height() >= 400.0,
        "expected full RightDrawer rect, got {:?}",
        base_rect
    );

    // Cycle 多帧发送 (0) -> 自动应答 (1) -> 多帧发送 (0) in 16ms increments:
    // Assert 0.00px width, left, top, and bottom mutation on EVERY frame!
    let mut t = 1.50;
    for next_tab in [1usize, 0] {
        dbg.right_drawer_tab = next_tab;
        for f in 0..22 {
            t += 0.016;
            let _ = step(t, &mut palette, &mut dbg);
            let r = dbg.last_right_drawer_rect;
            assert!(
                (r.width() - base_rect.width()).abs() < 0.01,
                "RightDrawer width mutated on tab={next_tab} frame={f}: base={}, now={}",
                base_rect.width(),
                r.width()
            );
            assert!(
                (r.left() - base_rect.left()).abs() < 0.01
                    && (r.top() - base_rect.top()).abs() < 0.01
                    && (r.bottom() - base_rect.bottom()).abs() < 0.01,
                "RightDrawer borders shifted on tab={next_tab} frame={f}: base={:?}, now={:?}",
                base_rect,
                r
            );
        }
    }

    for _ in 0..8 {
        t += 0.04;
        let _ = step(t, &mut palette, &mut dbg);
    }
    let idle = step(t + 0.1, &mut palette, &mut dbg);
    assert!(!idle, "RightDrawer tab transitions must settle with zero idle repaints");
}

// =========================================================================
// Section 6.3 Rehearsal Automated Integration Tests (Scenarios A/B/C/D)
// =========================================================================

#[test]
fn section63_candidate_chain_preview_to_rc_to_stable_full_matrix() {
    use serialtool_core::config::UpdateSettingsData;
    use serialtool_core::updating::AppSemVer;
    use serialtool_core::sha256_hex_bytes;
    use serialtool_platform::self_update::verify_staged_package;
    use serialtool_platform::update_service::{UpdateEndpoints, UpdateServiceClient};
    use std::sync::atomic::{AtomicUsize, Ordering};

    // 1. SemVer strict ordering: 1.9.0-preview.1 < 1.9.0-rc.1 < 1.9.0
    let v_prev = AppSemVer::try_parse(Some("1.9.0-preview.1")).unwrap();
    let v_rc = AppSemVer::try_parse(Some("1.9.0-rc.1")).unwrap();
    let v_stable = AppSemVer::try_parse(Some("1.9.0")).unwrap();
    assert!(v_prev < v_rc && v_rc < v_stable);

    // Synthesize valid PE64 binary payload (>=4096 B)
    let mut fake_pe = vec![0u8; 8192];
    fake_pe[0] = b'M';
    fake_pe[1] = b'Z';
    fake_pe[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
    fake_pe[0x80..0x84].copy_from_slice(b"PE\0\0");
    fake_pe[0x84..0x86].copy_from_slice(&0x8664u16.to_le_bytes());
    fake_pe[0x98..0x9A].copy_from_slice(&0x020Bu16.to_le_bytes());
    let fake_sha = sha256_hex_bytes(&fake_pe);

    // Verify missing SHA-256 refuses automatic replacement
    let tmp_dir = tempfile::tempdir().unwrap();
    let staged_pe = tmp_dir.path().join("staged_rc1.exe");
    std::fs::write(&staged_pe, &fake_pe).unwrap();
    assert!(verify_staged_package(&staged_pe, "").is_err());
    assert!(verify_staged_package(&staged_pe, &fake_sha).is_ok());

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{addr}");

        let gh_hits = Arc::new(AtomicUsize::new(0));
        let gh_hits_srv = gh_hits.clone();
        let sha_srv = fake_sha.clone();
        let base_srv = base.clone();
        let pe_srv = fake_pe.clone();

        let srv = tokio::spawn(async move {
            for _ in 0..32 {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = vec![0u8; 4096];
                let n = tokio::io::AsyncReadExt::read(&mut sock, &mut buf)
                    .await
                    .unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let first = req.lines().next().unwrap_or("");
                let has_if_none_match = req
                    .lines()
                    .any(|l| l.to_ascii_lowercase().starts_with("if-none-match:"));

                let resp_bytes = if first.contains("/mirror-rc/manifest.json") {
                    let body = serde_json::json!({
                        "schemaVersion": 1,
                        "appName": "Serial Tool",
                        "version": "1.9.0-rc.1",
                        "tagName": "v1.9.0-rc.1",
                        "title": "Serial Tool v1.9.0-rc.1",
                        "channel": "preview",
                        "prerelease": true,
                        "publishedAt": "2026-12-25T00:00:00Z",
                        "releaseNotes": "- RC1 mirror build",
                        "htmlUrl": format!("{base_srv}/releases/v1.9.0-rc.1"),
                        "packages": [{
                            "rid": "win-x64",
                            "assetName": "SerialTool.exe",
                            "url": format!("{base_srv}/SerialTool.exe"),
                            "sha256": sha_srv,
                            "sizeBytes": pe_srv.len(),
                            "selfContained": true
                        }]
                    })
                    .to_string();
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nETag: \"rc1-v1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    )
                    .into_bytes()
                } else if first.contains("/mirror-503/manifest.json") {
                    b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_vec()
                } else if first.contains("/gh-same/releases") {
                    let body = serde_json::json!([
                        {
                            "tag_name": "v1.9.0-rc.1",
                            "name": "Serial Tool v1.9.0-rc.1",
                            "body": "RC1 from GitHub",
                            "draft": false,
                            "prerelease": true,
                            "html_url": format!("{base_srv}/releases/v1.9.0-rc.1"),
                            "assets": [{
                                "name": "SerialTool.exe",
                                "size": pe_srv.len(),
                                "browser_download_url": format!("{base_srv}/SerialTool.exe"),
                                "digest": format!("sha256:{sha_srv}")
                            }]
                        }
                    ])
                    .to_string();
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nETag: \"gh-same\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    )
                    .into_bytes()
                } else if first.contains("/gh-403/releases/latest") {
                    if req.to_ascii_lowercase().contains("accept: application/vnd.github+json") {
                        b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            .to_vec()
                    } else {
                        format!(
                            "HTTP/1.1 302 Found\r\nLocation: {base_srv}/releases/tag/v1.9.0\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        )
                        .into_bytes()
                    }
                } else if first.contains("/releases/latest") {
                    gh_hits_srv.fetch_add(1, Ordering::Relaxed);
                    if has_if_none_match {
                        b"HTTP/1.1 304 Not Modified\r\nETag: \"gh-stable\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            .to_vec()
                    } else {
                        let body = serde_json::json!({
                            "tag_name": "v1.9.0",
                            "name": "Serial Tool v1.9.0",
                            "body": "Stable 1.9.0",
                            "draft": false,
                            "prerelease": false,
                            "html_url": format!("{base_srv}/releases/v1.9.0"),
                            "assets": [{
                                "name": "SerialTool.exe",
                                "size": pe_srv.len(),
                                "browser_download_url": format!("{base_srv}/SerialTool.exe"),
                                "digest": format!("sha256:{sha_srv}")
                            }]
                        })
                        .to_string();
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nETag: \"gh-stable\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        )
                        .into_bytes()
                    }
                } else if first.contains("/releases?per_page=") {
                    gh_hits_srv.fetch_add(1, Ordering::Relaxed);
                    if has_if_none_match {
                        b"HTTP/1.1 304 Not Modified\r\nETag: \"gh-rc1\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            .to_vec()
                    } else {
                        let body = serde_json::json!([
                            {
                                "tag_name": "v1.9.0-rc.1",
                                "name": "Serial Tool v1.9.0-rc.1",
                                "body": "RC1 from GitHub",
                                "draft": false,
                                "prerelease": true,
                                "html_url": format!("{base_srv}/releases/v1.9.0-rc.1"),
                                "assets": [{
                                    "name": "SerialTool.exe",
                                    "size": pe_srv.len(),
                                    "browser_download_url": format!("{base_srv}/SerialTool.exe"),
                                    "digest": format!("sha256:{sha_srv}")
                                }]
                            },
                            {
                                "tag_name": "v1.9.0",
                                "name": "Serial Tool v1.9.0",
                                "body": "Stable 1.9.0",
                                "draft": false,
                                "prerelease": false,
                                "html_url": format!("{base_srv}/releases/v1.9.0"),
                                "assets": [{
                                    "name": "SerialTool.exe",
                                    "size": pe_srv.len(),
                                    "browser_download_url": format!("{base_srv}/SerialTool.exe"),
                                    "digest": format!("sha256:{sha_srv}")
                                }]
                            }
                        ])
                        .to_string();
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nETag: \"gh-rc1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        )
                        .into_bytes()
                    }
                } else {
                    let mut out = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        pe_srv.len()
                    )
                    .into_bytes();
                    out.extend_from_slice(&pe_srv);
                    out
                };
                let _ = tokio::io::AsyncWriteExt::write_all(&mut sock, &resp_bytes).await;
            }
        });

        // 2. Mirror vs GitHub same-version preference: both serve 1.9.0-rc.1 -> Mirror wins!
        let ep_both = UpdateEndpoints::loopback(
            Some(format!("{base}/mirror-rc/manifest.json")),
            Some(format!("{base}/gh-same")),
        );
        let client_prev = UpdateServiceClient::new(v_prev.clone(), ep_both).unwrap();
        let mut s = UpdateSettingsData {
            include_prerelease: true,
            ..Default::default()
        };
        let res_mirror = client_prev.check_for_updates(&s, true, None).await.unwrap();
        let cand_rc = res_mirror.candidate.expect("rc.1 candidate");
        assert_eq!(cand_rc.version, v_rc);
        assert_eq!(res_mirror.used_source, "OfficialMirror");
        assert!(
            cand_rc.source_name.contains("镜像"),
            "Mirror must win when Mirror and GitHub offer same version, got {}",
            cand_rc.source_name
        );

        // 3. Preview toggle OFF from 1.9.0-preview.1 -> skips 1.9.0-rc.1, picks stable 1.9.0 from GitHub!
        let ep_gh_only = UpdateEndpoints::loopback(
            Some(format!("{base}/mirror-503/manifest.json")),
            Some(base.clone()),
        );
        let client_stable = UpdateServiceClient::new(v_prev.clone(), ep_gh_only.clone()).unwrap();
        s.include_prerelease = false;
        let res_stable = client_stable.check_for_updates(&s, true, None).await.unwrap();
        let cand_stable = res_stable.candidate.expect("stable 1.9.0 candidate");
        assert_eq!(cand_stable.version, v_stable);

        // 4. SkippedVersion respected on auto-check, ignored on manual check
        let mut s_skip = res_stable.updated_settings.clone();
        s_skip.skipped_version = "1.9.0".into();
        let auto_skip = client_stable
            .check_for_updates(&s_skip, false, None)
            .await
            .unwrap();
        assert!(
            auto_skip.candidate.is_none(),
            "auto-check must respect SkippedVersion"
        );
        let manual_override = client_stable
            .check_for_updates(&s_skip, true, None)
            .await
            .unwrap();
        assert_eq!(
            manual_override.candidate.expect("manual overrides skip").version,
            v_stable
        );

        // 5. ETag + 304 Not Modified with EMPTY cache retries cleanly without If-None-Match
        let mut s_empty_304 = UpdateSettingsData {
            include_prerelease: false,
            stable_etag: "\"gh-rc1\"".into(),
            cached_stable_json: String::new(),
            ..Default::default()
        };
        let before_hits = gh_hits.load(Ordering::Relaxed);
        let res_304_retry = client_stable
            .check_for_updates(&s_empty_304, true, None)
            .await
            .unwrap();
        assert_eq!(res_304_retry.candidate.expect("retried candidate").version, v_stable);
        assert!(
            gh_hits.load(Ordering::Relaxed) >= before_hits + 2,
            "304 with empty cache must retry without If-None-Match"
        );
        s_empty_304 = res_304_retry.updated_settings;
        assert!(!s_empty_304.cached_stable_json.is_empty());

        // 6. ETag + 304 Not Modified with VALID cache reuses cached JSON (single request!)
        let hits_before_cached = gh_hits.load(Ordering::Relaxed);
        let res_304_cached = client_stable
            .check_for_updates(&s_empty_304, true, None)
            .await
            .unwrap();
        assert_eq!(res_304_cached.candidate.expect("cached 304 candidate").version, v_stable);
        assert_eq!(
            gh_hits.load(Ordering::Relaxed),
            hits_before_cached + 1,
            "304 with valid cache must not retry"
        );

        // 7. GitHub 403 rate-limit -> 302 redirect downgrade refuses automatic download/replace
        let ep_403 = UpdateEndpoints::loopback(
            Some(format!("{base}/mirror-503/manifest.json")),
            Some(format!("{base}/gh-403")),
        );
        let client_403 = UpdateServiceClient::new(v_rc.clone(), ep_403).unwrap();
        let res_403 = client_403
            .check_for_updates(&UpdateSettingsData::default(), true, None)
            .await
            .unwrap();
        assert!(res_403.downgraded_no_auto_replace);
        let cand_302 = res_403.candidate.expect("302 fallback candidate");
        assert!(cand_302.is_fallback_redirect);
        assert!(cand_302.sha256_hex.is_none());
        let dl_refused = client_403
            .download_and_verify(&cand_302, &tmp_dir.path().join("must_not_exist.exe"))
            .await;
        assert!(
            dl_refused.is_err(),
            "302 downgrade without SHA-256 must refuse auto-download/replace"
        );

        srv.abort();
    });
}

#[test]
fn section63_readonly_fallback_and_write_failure_preserve_existing_files() {
    use serialtool_core::sha256_hex_bytes;
    use serialtool_platform::self_update::save_verified_fallback_update;

    let dir = tempfile::tempdir().unwrap();
    let ro_dir = dir.path().join("readonly_install");
    let fallback_updates = dir.path().join("local_appdata").join("Updates");
    std::fs::create_dir_all(&ro_dir).unwrap();

    // Valid PE64 staged binary
    let mut pe = vec![0u8; 8192];
    pe[0] = b'M';
    pe[1] = b'Z';
    pe[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
    pe[0x80..0x84].copy_from_slice(b"PE\0\0");
    pe[0x84..0x86].copy_from_slice(&0x8664u16.to_le_bytes());
    pe[0x98..0x9A].copy_from_slice(&0x020Bu16.to_le_bytes());
    let sha = sha256_hex_bytes(&pe);

    let staged = dir.path().join("staged_rc1.exe");
    std::fs::write(&staged, &pe).unwrap();
    let existing = ro_dir.join("SerialTool.exe");
    std::fs::write(&existing, b"EXISTING_OLD_BINARY").unwrap();

    // Tampered SHA-256 is rejected cleanly without creating fallback file
    let bad_sha = "f".repeat(64);
    assert!(save_verified_fallback_update(&staged, &bad_sha, &fallback_updates, "v1.9.0-rc.1").is_err());

    // Valid fallback save writes verified binary into fallback Updates dir without touching ro_dir!
    let saved = save_verified_fallback_update(&staged, &sha, &fallback_updates, "v1.9.0-rc.1")
        .expect("verified fallback update saved");
    assert_eq!(saved.file_name().unwrap(), "SerialTool_v1.9.0-rc.1.exe");
    assert_eq!(std::fs::read(&saved).unwrap(), pe);
    assert_eq!(std::fs::read(&existing).unwrap(), b"EXISTING_OLD_BINARY");
}

#[test]
fn section63_active_session_summary_and_all_11_fixtures_52_color_migration() {
    use crate::update_flyout::ActiveSessionSummary;
    use serialtool_platform::paths::{ConfigStorage, StorageRoots};

    // 1. Active session + cyclic timer summary
    let idle = ActiveSessionSummary::default();
    assert!(!idle.has_any_activity());
    let active = ActiveSessionSummary {
        main_connected: true,
        main_link_label: "COM4 · 115200".into(),
        main_logging: true,
        active_cyclic_timers: 2,
        active_terminal_count: 1,
        active_terminal_log_count: 1,
    };
    assert!(active.has_any_activity());
    let warn = active.warning_text();
    assert!(warn.contains("COM4 · 115200"));
    assert!(warn.contains("2 个定时发送任务"));
    assert!(warn.contains("调试会话日志录制"));
    assert!(warn.contains("1 个活跃终端会话"));
    assert!(warn.contains("1 路终端实时日志"));

    // 2. Copy all 11 sanitized fixtures from fixtures/config_v185/ and verify lossless load + 52 colors
    let fixtures_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("fixtures")
        .join("config_v185");
    let tmp = tempfile::tempdir().unwrap();
    let cfg_dir = tmp.path().join("Config");
    std::fs::create_dir_all(&cfg_dir).unwrap();
    let mut copied = 0usize;
    for entry in std::fs::read_dir(&fixtures_dir).unwrap() {
        let entry = entry.unwrap();
        let p = entry.path();
        if p.extension().and_then(|e| e.to_str()) == Some("json") {
            std::fs::copy(&p, cfg_dir.join(entry.file_name())).unwrap();
            copied += 1;
        }
    }
    assert_eq!(copied, 11, "must load all 11 sanitized v1.8.5 fixture configs");

    let storage = ConfigStorage::new(StorageRoots {
        exe_dir: tmp.path().to_path_buf(),
        config_dir: cfg_dir.clone(),
        logs_dir: tmp.path().join("Logs"),
        fell_back_to_local_appdata: false,
    });

    let ui = storage.load_ui_settings();
    assert!(!ui.used_default && ui.corrupt_backup.is_none());
    let pal = Palette52::from_ui_settings(&ui.value);
    assert_eq!(pal.active_preset, "iOS 浅色");
    // Verify round-trip preserves all 52 color tokens without corruption
    let mut round = ui.value.clone();
    pal.write_to_ui_settings(&mut round);
    assert_eq!(round.bar_bg, ui.value.bar_bg);
    assert_eq!(round.main_bg, ui.value.main_bg);
    assert_eq!(round.term_tab_strip_bg_hex, ui.value.term_tab_strip_bg_hex);

    assert!(storage.load_frame_templates().corrupt_backup.is_none());
    assert!(storage.load_send_frames().corrupt_backup.is_none());
    assert!(storage.load_field_plots().corrupt_backup.is_none());
    assert!(storage.load_auto_replies().corrupt_backup.is_none());
    assert!(storage.load_known_hosts().corrupt_backup.is_none());
    assert!(storage.load_terminal_sessions().corrupt_backup.is_none());
    assert!(storage.load_rtt_last().corrupt_backup.is_none());
    assert!(storage.load_tools_settings().corrupt_backup.is_none());
    assert!(storage.load_update_settings().corrupt_backup.is_none());
    assert!(storage.load_feedback_settings().corrupt_backup.is_none());
}

#[test]
fn debug_tab_switch_back_preserves_three_column_layout_and_right_drawer_width() {
    use crate::debug_view::{DebugViewState, draw_debug_view};
    use crate::template_view::{TemplateStudioState, draw_template_studio_view};
    use crate::terminal_view::{TerminalWorkspaceState, draw_terminal_view};
    use crate::toolkit_view::{ToolkitViewState, draw_toolkit_view};
    use serialtool_core::config::{SendFrameDto, ToolsSettingsDto};
    use serialtool_ui::{
        ActiveFlyout, AppView, ChartViewState, PerformanceProfile, TitleBarProps,
        animate_directional_switch, draw_chart_view, draw_title_bar, load_system_fonts,
        paint_clipped_child, set_animations_enabled, snap_scalar,
    };

    let ctx = egui::Context::default();
    let mut palette = Palette52::default();
    let _ = load_system_fonts(&ctx);
    let perf = PerformanceProfile::for_hardware(2, 8, 16 * 1024 * 1024 * 1024);
    palette.apply_to_ctx_with_perf(&ctx, Some(&perf));
    let mut templates = FrameTemplate::default_presets();
    let mut dbg = DebugViewState::new(std::path::PathBuf::from("session_tab_switch_reg.log"));
    dbg.show_right_drawer = true;
    dbg.conn_type_index = 1; // TCP
    dbg.send_frames = (0..8).map(|_| SendFrameDto::default()).collect();
    let mut term = TerminalWorkspaceState::new(
        2000,
        std::path::PathBuf::from("known_hosts_reg.json"),
        std::path::PathBuf::from("term_logs_reg"),
        Vec::new(),
        None,
    );
    let mut chart = ChartViewState::default();
    let mut tpl_state = TemplateStudioState::default();
    let mut tk_state = ToolkitViewState::from_settings(ToolsSettingsDto::default());

    let mut active_view = AppView::Debug;
    let switch_view = |ctx: &egui::Context,
                       cur: &mut AppView,
                       next: AppView,
                       st: &mut DebugViewState| {
        if *cur == AppView::Debug && next != AppView::Debug {
            st.baud_combo.close();
            st.quick_color_pop.open = false;
            st.filter_help_open = false;
            st.tx_history_open = false;
            snap_scalar(
                ctx,
                egui::Id::NULL.with("debug_right_drawer_t"),
                if st.show_right_drawer { 1.0 } else { 0.0 },
            );
            snap_scalar(
                ctx,
                egui::Id::NULL.with("debug_sidebar_width"),
                if st.sidebar_collapsed { 54.0 } else { 276.0 },
            );
        }
        *cur = next;
    };

    let mut step = |time: f64,
                    view: AppView,
                    win_size: egui::Vec2,
                    pal: &mut Palette52,
                    st: &mut DebugViewState|
     -> (bool, bool) {
        set_animations_enabled(&ctx, true);
        let mut raw = egui::RawInput::default();
        raw.time = Some(time);
        raw.screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, win_size));
        raw.viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(1.5);
        let mut out_anim = false;
        let mut out = ctx.run_ui(raw, |ui| {
            let badge = st.main_link_badge();
            let tb = TitleBarProps {
                ultra_mode: false,
                ultra_slide: 0.,
                device_number: None,
                version_str: "1.9.0-rc.1",
                active_view: view,
                active_flyout: ActiveFlyout::None,
                is_maximized: false,
                is_pinned: false,
                is_connected: false,
                is_connecting: false,
                is_logging: false,
                main_link_badge: &badge,
                show_right_drawer: st.show_right_drawer,
                has_bg_activity: false,
                has_unread_crash: false,
                has_update_available: false,
            };
            let _ = draw_title_bar(ui, pal, &tb);

            egui::CentralPanel::default()
                .frame(egui::Frame::new().inner_margin(egui::Margin::same(0)))
                .show(ui, |ui| {
                    let host_rect = ui.available_rect_before_wrap();
                    let travel = (host_rect.width() * 0.22).clamp(120.0, 260.0);
                    let (view_dx, view_op, view_animating) = animate_directional_switch(
                        &ctx,
                        egui::Id::NULL.with("main_five_view_transition"),
                        view as usize,
                        travel,
                        0.25,
                        0.20,
                    );
                    out_anim = view_animating;
                    let (fixed_r, _) = ui.allocate_exact_size(
                        host_rect.size().max(egui::vec2(1.0, 1.0)),
                        egui::Sense::empty(),
                    );
                    let shifted_rect = if view_animating && view_dx.abs() > 0.05 {
                        fixed_r.translate(egui::vec2(view_dx, 0.0))
                    } else {
                        fixed_r
                    };
                    let opacity = if view_animating { view_op } else { 1.0 };
                    let _ = paint_clipped_child(
                        ui,
                        ("main_view_slot", view as usize),
                        fixed_r,
                        shifted_rect,
                        opacity,
                        false,
                        |ui| match view {
                            AppView::Debug => {
                                st.view_transitioning = view_animating;
                                let _ = draw_debug_view(ui, pal, &perf, st, "设备 1", &templates);
                            }
                            AppView::Terminal => {
                                let _ = draw_terminal_view(ui, pal, &perf, &mut term);
                            }
                            AppView::Chart => {
                                let _ = draw_chart_view(
                                    ui,
                                    pal,
                                    &perf,
                                    &mut chart,
                                    st.baud_combo.baud_value,
                                    st.parse_enabled,
                                    &templates,
                                );
                            }
                            AppView::Template => {
                                let _ = draw_template_studio_view(
                                    ui,
                                    pal,
                                    &mut templates,
                                    &mut tpl_state,
                                );
                            }
                            AppView::Reader => {}
                            AppView::Tools => {
                                let _ = draw_toolkit_view(ui, pal, &mut tk_state);
                            }
                        },
                    );
                });
        });
        out.textures_delta.clear();
        let repainting = out
            .viewport_output
            .values()
            .any(|v| v.repaint_delay.is_zero());
        (out_anim, repainting)
    };

    let win = egui::vec2(1360.0, 820.0);
    let mut t = 1.0;
    for _ in 0..8 {
        t += 0.03;
        let _ = step(t, active_view, win, &mut palette, &mut dbg);
    }
    let base_left_w = dbg.last_left_sidebar_rect.width();
    let base_center_w = dbg.last_center_pane_rect.width();
    let base_right_w = dbg.last_right_drawer_rect.width();
    assert!((base_left_w - 276.0).abs() < 1.0, "expected 276px left sidebar, got {base_left_w}");
    assert!(base_center_w >= 620.0, "expected >=620px center pane at 1360w, got {base_center_w}");
    assert!(
        (base_right_w - 436.0).abs() < 2.0,
        "expected ~436px right drawer card (444px outer), got {base_right_w}"
    );

    // 1. Switch to every other tab (Terminal, Chart, Template, Tools) and back to Debug,
    //    stepping every 16ms across the entire transition and settled state!
    for target_view in [AppView::Terminal, AppView::Chart, AppView::Template, AppView::Tools] {
        switch_view(&ctx, &mut active_view, target_view, &mut dbg);
        for _ in 0..22 {
            t += 0.02;
            let _ = step(t, active_view, win, &mut palette, &mut dbg);
        }
        switch_view(&ctx, &mut active_view, AppView::Debug, &mut dbg);
        for f in 0..24 {
            t += 0.016;
            let _ = step(t, active_view, win, &mut palette, &mut dbg);
            assert!(
                (dbg.right_drawer_width - 444.0).abs() < 0.01,
                "right_drawer_width drifted from {target_view:?} frame {f}: {}",
                dbg.right_drawer_width
            );
            assert!(
                (dbg.last_left_sidebar_rect.width() - base_left_w).abs() < 1.0,
                "left sidebar width drifted from {target_view:?} frame {f}: {} vs {base_left_w}",
                dbg.last_left_sidebar_rect.width()
            );
            assert!(
                (dbg.last_center_pane_rect.width() - base_center_w).abs() < 1.0,
                "center pane width drifted from {target_view:?} frame {f}: {} vs {base_center_w}",
                dbg.last_center_pane_rect.width()
            );
            assert!(
                (dbg.last_right_drawer_rect.width() - base_right_w).abs() < 1.0,
                "right drawer card width drifted from {target_view:?} frame {f}: {} vs {base_right_w}",
                dbg.last_right_drawer_rect.width()
            );
        }
    }

    // 2. Regression for exact PanelState pollution bug: close right drawer, reopen it,
    //    immediately switch to Terminal mid-drawer-open, settle, and switch back to Debug!
    dbg.show_right_drawer = false;
    for _ in 0..22 {
        t += 0.02;
        let _ = step(t, AppView::Debug, win, &mut palette, &mut dbg);
    }
    dbg.show_right_drawer = true;
    for _ in 0..4 {
        t += 0.016;
        let _ = step(t, AppView::Debug, win, &mut palette, &mut dbg);
    }
    switch_view(&ctx, &mut active_view, AppView::Terminal, &mut dbg);
    for _ in 0..22 {
        t += 0.02;
        let _ = step(t, active_view, win, &mut palette, &mut dbg);
    }
    switch_view(&ctx, &mut active_view, AppView::Debug, &mut dbg);
    for f in 0..24 {
        t += 0.016;
        let _ = step(t, active_view, win, &mut palette, &mut dbg);
        assert!(
            (dbg.right_drawer_width - 444.0).abs() < 0.01,
            "mid-open tab switch polluted right_drawer_width at frame {f}: {}",
            dbg.right_drawer_width
        );
        assert!(
            (dbg.last_right_drawer_rect.width() - base_right_w).abs() < 1.0,
            "mid-open tab switch distorted right drawer card at frame {f}: {}",
            dbg.last_right_drawer_rect.width()
        );
        assert!(
            (dbg.last_center_pane_rect.width() - base_center_w).abs() < 1.0,
            "mid-open tab switch distorted center pane at frame {f}: {}",
            dbg.last_center_pane_rect.width()
        );
    }

    // 3. Auto-Reply tab (tab 1) + collapsed left sidebar + tab switch back to Debug
    dbg.right_drawer_tab = 1;
    dbg.sidebar_collapsed = true;
    for _ in 0..22 {
        t += 0.02;
        let _ = step(t, AppView::Debug, win, &mut palette, &mut dbg);
    }
    let collapsed_left_w = dbg.last_left_sidebar_rect.width();
    assert!((collapsed_left_w - 54.0).abs() < 1.0);
    switch_view(&ctx, &mut active_view, AppView::Tools, &mut dbg);
    for _ in 0..20 {
        t += 0.02;
        let _ = step(t, active_view, win, &mut palette, &mut dbg);
    }
    switch_view(&ctx, &mut active_view, AppView::Debug, &mut dbg);
    for f in 0..24 {
        t += 0.016;
        let _ = step(t, active_view, win, &mut palette, &mut dbg);
        assert!((dbg.last_left_sidebar_rect.width() - 54.0).abs() < 1.0, "frame {f}");
        assert!((dbg.last_right_drawer_rect.width() - base_right_w).abs() < 1.0, "frame {f}");
    }

    // 4. Oversized right_drawer_width is dynamically clamped so center pane keeps >= 540px on 1360w
    dbg.sidebar_collapsed = false;
    dbg.right_drawer_width = 700.0;
    for _ in 0..22 {
        t += 0.02;
        let _ = step(t, AppView::Debug, win, &mut palette, &mut dbg);
    }
    assert!(
        dbg.last_center_pane_rect.width() >= 538.0,
        "center pane must remain >= 540px even when right drawer requests 700px, got {}",
        dbg.last_center_pane_rect.width()
    );
    assert!(
        dbg.last_right_drawer_rect.width() <= 540.0,
        "right drawer must be dynamically clamped on 1360px window, got {}",
        dbg.last_right_drawer_rect.width()
    );

    // 5. Right drawer closed + tab switch back keeps center pane full width and zero idle repaints
    dbg.show_right_drawer = false;
    for _ in 0..22 {
        t += 0.02;
        let _ = step(t, AppView::Debug, win, &mut palette, &mut dbg);
    }
    switch_view(&ctx, &mut active_view, AppView::Chart, &mut dbg);
    for _ in 0..20 {
        t += 0.02;
        let _ = step(t, active_view, win, &mut palette, &mut dbg);
    }
    switch_view(&ctx, &mut active_view, AppView::Debug, &mut dbg);
    for _ in 0..24 {
        t += 0.016;
        let _ = step(t, active_view, win, &mut palette, &mut dbg);
    }
    assert!(
        dbg.last_center_pane_rect.width() >= 1070.0,
        "center pane must fill width when drawer closed, got {}",
        dbg.last_center_pane_rect.width()
    );
    for _ in 0..6 {
        t += 0.05;
        let _ = step(t, active_view, win, &mut palette, &mut dbg);
    }
    let (still_anim, repainting) = step(t + 0.1, active_view, win, &mut palette, &mut dbg);
    assert!(!still_anim && !repainting, "must settle with zero idle repaints");
}

#[test]
fn multi_frame_column_resize_drag_clamp_double_click_drawer_and_tab_switch() {
    use crate::debug_view::{
        DebugViewState, MULTI_FRAME_CONTENT_MIN_W, MULTI_FRAME_DEFAULT_CONTENT_WEIGHT,
        MULTI_FRAME_DEFAULT_NOTE_WEIGHT, MULTI_FRAME_NOTE_MIN_W, draw_debug_view,
        resolve_multi_frame_flex_columns,
    };
    use serialtool_core::config::{SendFrameDto, UiSettingsFile};
    use serialtool_ui::{
        PerformanceProfile, animate_directional_switch, paint_clipped_child,
        set_animations_enabled,
    };

    // 1. Pure math invariants: default 1.6:1.0, clamping at 90 / 54, non-finite fallback
    let (def_c, def_n) = resolve_multi_frame_flex_columns(200.0, 1.6, 1.0);
    assert!((def_c + def_n - 200.0).abs() < 0.01);
    assert!((def_c / def_n - 1.6).abs() < 0.02);
    let (min_c, max_n) = resolve_multi_frame_flex_columns(200.0, 0.05, 100.0);
    assert!((min_c - MULTI_FRAME_CONTENT_MIN_W).abs() < 0.01);
    assert!((max_n - 110.0).abs() < 0.01);
    let (max_c, min_n) = resolve_multi_frame_flex_columns(200.0, 100.0, 0.05);
    assert!((min_n - MULTI_FRAME_NOTE_MIN_W).abs() < 0.01);
    assert!((max_c - 146.0).abs() < 0.01);
    let (nan_c, nan_n) = resolve_multi_frame_flex_columns(200.0, f32::NAN, -1.0);
    assert!((nan_c - def_c).abs() < 0.01 && (nan_n - def_n).abs() < 0.01);

    // 2. Headless egui live drag on the 内容/备注 divider
    let ctx = egui::Context::default();
    let mut palette = Palette52::default();
    let perf = PerformanceProfile::for_hardware(2, 8, 16 * 1024 * 1024 * 1024);
    palette.apply_to_ctx_with_perf(&ctx, Some(&perf));
    let templates = FrameTemplate::default_presets();
    let mut dbg = DebugViewState::new(std::path::PathBuf::from("session_mf_col_resize.log"));
    dbg.show_right_drawer = true;
    dbg.send_frames = (0..8).map(|_| SendFrameDto::default()).collect();

    let run_frame = |time: f64,
                     view_idx: usize,
                     events: Vec<egui::Event>,
                     pal: &mut Palette52,
                     st: &mut DebugViewState|
     -> bool {
        set_animations_enabled(&ctx, true);
        let mut raw = egui::RawInput::default();
        raw.time = Some(time);
        raw.events = events;
        raw.screen_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1360.0, 820.0),
        ));
        let mut settings_changed = false;
        let mut out = ctx.run_ui(raw, |ui| {
            egui::CentralPanel::default()
                .frame(egui::Frame::new().inner_margin(egui::Margin::same(0)))
                .show(ui, |ui| {
                    let host_rect = ui.available_rect_before_wrap();
                    let (dx, op, anim) = animate_directional_switch(
                        &ctx,
                        egui::Id::NULL.with("mf_col_test_view_switch"),
                        view_idx,
                        160.0,
                        0.20,
                        0.16,
                    );
                    let (fixed_r, _) = ui.allocate_exact_size(
                        host_rect.size().max(egui::vec2(1.0, 1.0)),
                        egui::Sense::empty(),
                    );
                    let shifted = if anim && dx.abs() > 0.05 {
                        fixed_r.translate(egui::vec2(dx, 0.0))
                    } else {
                        fixed_r
                    };
                    let _ = paint_clipped_child(
                        ui,
                        ("main_view_slot", view_idx),
                        fixed_r,
                        shifted,
                        if anim { op } else { 1.0 },
                        false,
                        |ui| {
                            if view_idx == 0 {
                                st.view_transitioning = anim;
                                let o = draw_debug_view(ui, pal, &perf, st, "设备 1", &templates);
                                settings_changed = o.settings_changed;
                            } else {
                                ui.label("Other tab");
                            }
                        },
                    );
                });
        });
        out.textures_delta.clear();
        settings_changed
    };

    let mut t = 1.0;
    for _ in 0..6 {
        t += 0.03;
        let _ = run_frame(t, 0, vec![], &mut palette, &mut dbg);
    }
    let init_content_w = dbg.last_multi_frame_content_col_w;
    let init_note_w = dbg.last_multi_frame_note_col_w;
    let total_w = init_content_w + init_note_w;
    let div_c = dbg.last_multi_frame_col_divider_rect.center();
    assert!(init_content_w >= MULTI_FRAME_CONTENT_MIN_W);
    assert!(init_note_w >= MULTI_FRAME_NOTE_MIN_W);
    assert!(dbg.last_multi_frame_col_divider_rect.width() >= 6.0);

    // Drag divider RIGHT by +120px -> clamps cleanly at note min width (54px)!
    t += 0.02;
    let _ = run_frame(t, 0, vec![egui::Event::PointerMoved(div_c)], &mut palette, &mut dbg);
    t += 0.02;
    let _ = run_frame(
        t,
        0,
        vec![egui::Event::PointerButton {
            pos: div_c,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        }],
        &mut palette,
        &mut dbg,
    );
    t += 0.02;
    let p_right = egui::pos2(div_c.x + 120.0, div_c.y);
    let changed_r = run_frame(t, 0, vec![egui::Event::PointerMoved(p_right)], &mut palette, &mut dbg);
    t += 0.02;
    let _ = run_frame(
        t,
        0,
        vec![egui::Event::PointerButton {
            pos: p_right,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }],
        &mut palette,
        &mut dbg,
    );
    t += 0.02;
    let _ = run_frame(t, 0, vec![], &mut palette, &mut dbg);
    assert!(changed_r, "dragging column divider must mark settings_changed");
    assert!(dbg.last_multi_frame_content_col_w > init_content_w + 5.0);
    assert!((dbg.last_multi_frame_note_col_w - MULTI_FRAME_NOTE_MIN_W).abs() < 0.5);
    assert!((dbg.last_multi_frame_content_col_w + dbg.last_multi_frame_note_col_w - total_w).abs() < 0.5);

    // Drag divider LEFT by -150px -> clamps cleanly at content min width (90px)!
    let div_after_r = dbg.last_multi_frame_col_divider_rect.center();
    t += 0.02;
    let _ = run_frame(t, 0, vec![egui::Event::PointerMoved(div_after_r)], &mut palette, &mut dbg);
    t += 0.02;
    let _ = run_frame(
        t,
        0,
        vec![egui::Event::PointerButton {
            pos: div_after_r,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        }],
        &mut palette,
        &mut dbg,
    );
    t += 0.02;
    let p_left = egui::pos2(div_after_r.x - 150.0, div_after_r.y);
    let _ = run_frame(t, 0, vec![egui::Event::PointerMoved(p_left)], &mut palette, &mut dbg);
    t += 0.02;
    let _ = run_frame(
        t,
        0,
        vec![egui::Event::PointerButton {
            pos: p_left,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }],
        &mut palette,
        &mut dbg,
    );
    t += 0.02;
    let _ = run_frame(t, 0, vec![], &mut palette, &mut dbg);
    assert!((dbg.last_multi_frame_content_col_w - MULTI_FRAME_CONTENT_MIN_W).abs() < 0.5);
    assert!(dbg.last_multi_frame_note_col_w > init_note_w + 10.0);

    // Dragged ratio survives right drawer resize (444 -> 520 -> 444) & tab switch (0 -> 1 -> 0)!
    let saved_cw = dbg.multi_frame_content_weight;
    let saved_nw = dbg.multi_frame_note_weight;
    dbg.right_drawer_width = 520.0;
    for _ in 0..4 {
        t += 0.02;
        let _ = run_frame(t, 0, vec![], &mut palette, &mut dbg);
    }
    assert!(dbg.last_multi_frame_content_col_w >= MULTI_FRAME_CONTENT_MIN_W);
    assert!(dbg.last_multi_frame_note_col_w >= MULTI_FRAME_NOTE_MIN_W);
    dbg.right_drawer_width = 444.0;
    for _ in 0..16 {
        t += 0.02;
        let _ = run_frame(t, 1, vec![], &mut palette, &mut dbg);
    }
    for _ in 0..18 {
        t += 0.016;
        let _ = run_frame(t, 0, vec![], &mut palette, &mut dbg);
    }
    assert!((dbg.multi_frame_content_weight - saved_cw).abs() < 0.01);
    assert!((dbg.multi_frame_note_weight - saved_nw).abs() < 0.01);

    // Double-click divider -> resets cleanly to default 1.6 : 1.0!
    let div_now = dbg.last_multi_frame_col_divider_rect.center();
    for _ in 0..2 {
        t += 0.03;
        let _ = run_frame(
            t,
            0,
            vec![
                egui::Event::PointerMoved(div_now),
                egui::Event::PointerButton {
                    pos: div_now,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            &mut palette,
            &mut dbg,
        );
        t += 0.02;
        let _ = run_frame(
            t,
            0,
            vec![egui::Event::PointerButton {
                pos: div_now,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
            &mut palette,
            &mut dbg,
        );
    }
    t += 0.02;
    let _ = run_frame(t, 0, vec![], &mut palette, &mut dbg);
    assert!((dbg.multi_frame_content_weight - MULTI_FRAME_DEFAULT_CONTENT_WEIGHT).abs() < 0.01);
    assert!((dbg.multi_frame_note_weight - MULTI_FRAME_DEFAULT_NOTE_WEIGHT).abs() < 0.01);

    // 3. Persistence round-trip with exact v1.8.5 PascalCase JSON field names
    let dto = UiSettingsFile {
        tools_panel_width: Some(488.5),
        composer_height: Some(212.0),
        multi_frame_content_weight: Some(132.5),
        multi_frame_note_weight: Some(65.5),
        ..Default::default()
    };
    let json = serde_json::to_string(&dto).unwrap();
    assert!(json.contains("\"ToolsPanelWidth\":488.5"));
    assert!(json.contains("\"ComposerHeight\":212.0"));
    assert!(json.contains("\"MultiFrameContentWeight\":132.5"));
    assert!(json.contains("\"MultiFrameNoteWeight\":65.5"));
    let parsed: UiSettingsFile = serde_json::from_str(&json).unwrap();
    assert_eq!(parsed.tools_panel_width, Some(488.5));
    assert_eq!(parsed.composer_height, Some(212.0));
    assert_eq!(parsed.multi_frame_content_weight, Some(132.5));
    assert_eq!(parsed.multi_frame_note_weight, Some(65.5));
}

#[test]
fn debug_composer_splitter_clamps_within_v185_bounds() {
    use crate::debug_view::{DebugViewState, draw_debug_view};
    use serialtool_ui::{PerformanceProfile, set_animations_enabled};

    let ctx = egui::Context::default();
    let mut palette = Palette52::default();
    let perf = PerformanceProfile::for_hardware(2, 8, 16 * 1024 * 1024 * 1024);
    palette.apply_to_ctx_with_perf(&ctx, Some(&perf));
    let templates = FrameTemplate::default_presets();
    let mut dbg = DebugViewState::new(std::path::PathBuf::from("session_comp_split.log"));

    let step = |time: f64, pal: &mut Palette52, st: &mut DebugViewState| {
        set_animations_enabled(&ctx, false);
        let mut raw = egui::RawInput::default();
        raw.time = Some(time);
        raw.screen_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1360.0, 820.0),
        ));
        let mut out = ctx.run_ui(raw, |ui| {
            let _ = draw_debug_view(ui, pal, &perf, st, "设备 1", &templates);
        });
        out.textures_delta.clear();
    };

    dbg.composer_height = 60.0; // below 136 min
    step(1.0, &mut palette, &mut dbg);
    assert!(dbg.last_composer_rect.height() >= 135.0);

    dbg.composer_height = 600.0; // above 380 max
    step(1.1, &mut palette, &mut dbg);
    assert!(dbg.last_composer_rect.height() <= 382.0);

    dbg.composer_height = 240.0;
    step(1.2, &mut palette, &mut dbg);
    assert!((dbg.last_composer_rect.height() - 240.0).abs() < 2.0);
}

// ============================================================================
// Manual Connection Interrupt / Abort Regression Tests (Serial / TCP / SSH / Terminal)
// ============================================================================

struct MockAbortTestBackend {
    open: std::sync::atomic::AtomicBool,
    closed: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl serialtool_backends::BusBackend for MockAbortTestBackend {
    fn name(&self) -> &'static str {
        "MockSerial"
    }
    fn is_open(&self) -> bool {
        self.open.load(std::sync::atomic::Ordering::Acquire)
    }
    fn try_write(
        &self,
        _key: serialtool_backends::SessionKey,
        _data: bytes::Bytes,
    ) -> Result<u64, serialtool_backends::BackendError> {
        Ok(1)
    }
    fn close(&self) {
        self.open.store(false, std::sync::atomic::Ordering::SeqCst);
        self.closed.store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

#[test]
fn debug_view_blocked_serial_connect_stays_responsive_and_cancel_button_aborts_immediately() {
    use crate::connect_manager::{EstablishedMainConn, MainConnectManager, MainTransport};
    use crate::debug_view::{DebugViewState, draw_debug_view};
    use serialtool_backends::{BackendError, SessionKey};
    use serialtool_ui::{PerformanceProfile, set_animations_enabled};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    let ctx = egui::Context::default();
    let mut palette = Palette52::default();
    let perf = PerformanceProfile::for_hardware(2, 8, 16 * 1024 * 1024 * 1024);
    palette.apply_to_ctx_with_perf(&ctx, Some(&perf));
    let templates = FrameTemplate::default_presets();
    let mut dbg = DebugViewState::new(std::path::PathBuf::from("session_abort_ui.log"));
    let mut mgr = MainConnectManager::new();
    let mut auto_reconnect_target: Option<String> = Some("COM7".into());

    let worker_entered = Arc::new(AtomicBool::new(false));
    let worker_release = Arc::new(AtomicBool::new(false));
    let cancel_hook_fired = Arc::new(AtomicBool::new(false));

    let entered_w = Arc::clone(&worker_entered);
    let release_w = Arc::clone(&worker_release);
    let (_gen, token) = mgr
        .start_custom_for_test(
            SessionKey { id: 1, generation: 1 },
            "COM7 · 115200".into(),
            Some("COM7".into()),
            move |_key, cancel| {
                let _guard = cancel.register_current_thread()?;
                entered_w.store(true, Ordering::SeqCst);
                while !cancel.is_cancelled() && !release_w.load(Ordering::Acquire) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                if cancel.is_cancelled() {
                    return Err(BackendError::Cancelled);
                }
                let (_tx, rx) = crossbeam_channel::bounded(8);
                let closed = Arc::new(AtomicBool::new(false));
                Ok(EstablishedMainConn {
                    transport: MainTransport::Mock(Arc::new(MockAbortTestBackend {
                        open: AtomicBool::new(true),
                        closed,
                    })),
                    ev_rx: rx,
                    serial_params: None,
                    serial_port_name: Some("COM7".into()),
                })
            },
        )
        .expect("start blocked COM7 connect");

    let hook_c = Arc::clone(&cancel_hook_fired);
    token.set_on_cancel_hook(Arc::new(move || {
        hook_c.store(true, Ordering::SeqCst);
    }));

    while !worker_entered.load(Ordering::Acquire) {
        std::thread::sleep(Duration::from_millis(2));
    }

    // Enter Connecting UI state while worker is blocked on COM7
    dbg.is_connecting = true;
    dbg.is_connected = false;
    dbg.connecting_target = "COM7 · 115200".into();
    dbg.connecting_since = Some(std::time::Instant::now());

    let run_frame = |time: f64,
                     events: Vec<egui::Event>,
                     pal: &mut Palette52,
                     st: &mut DebugViewState| {
        set_animations_enabled(&ctx, false);
        let mut raw = egui::RawInput::default();
        raw.time = Some(time);
        raw.events = events;
        raw.screen_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1360.0, 820.0),
        ));
        let mut dbg_out = None;
        let mut out = ctx.run_ui(raw, |ui| {
            dbg_out = Some(draw_debug_view(ui, pal, &perf, st, "设备 1", &templates));
        });
        out.textures_delta.clear();
        dbg_out.unwrap()
    };

    // UI remains responsive across multiple frames while COM7 worker is blocked!
    for i in 0..4 {
        let out = run_frame(1.0 + i as f64 * 0.016, vec![], &mut palette, &mut dbg);
        assert!(!out.cancel_connect);
        assert!(dbg.is_connecting);
        assert!(dbg.last_conn_btn_rect.width() > 120.0);
        assert!(dbg.last_conn_btn_rect.height() >= 30.0);
    }

    // Click the red `取消连接` button with real pointer events
    let click_pos = dbg.last_conn_btn_rect.center();
    let _ = run_frame(
        1.10,
        vec![
            egui::Event::PointerMoved(click_pos),
            egui::Event::PointerButton {
                pos: click_pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ],
        &mut palette,
        &mut dbg,
    );
    let out_click = run_frame(
        1.12,
        vec![egui::Event::PointerButton {
            pos: click_pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }],
        &mut palette,
        &mut dbg,
    );
    assert!(
        out_click.cancel_connect,
        "clicking `取消连接` while Connecting must emit cancel_connect=true"
    );

    // Apply coordinator cancel handling
    assert_eq!(auto_reconnect_target.as_deref(), Some("COM7"));
    let aborted_label = mgr.cancel_active().expect("active connect cancelled");
    auto_reconnect_target = None;
    dbg.is_connecting = false;
    dbg.is_connected = false;
    dbg.connecting_target.clear();
    dbg.connecting_since = None;
    dbg.hot_hint = Some((format!("已手动取消连接（{aborted_label}）"), false));

    assert!(!mgr.is_connecting());
    assert!(token.is_cancelled());
    assert!(cancel_hook_fired.load(Ordering::Acquire));
    #[cfg(windows)]
    assert!(token.cancel_io_attempts() >= 1);
    assert!(auto_reconnect_target.is_none());
    assert!(!dbg.is_connecting && !dbg.is_connected);
    assert!(
        dbg.hot_hint
            .as_ref()
            .is_some_and(|(m, is_err)| m.contains("已手动取消连接") && !*is_err)
    );
    worker_release.store(true, Ordering::SeqCst);
    let drain_deadline = std::time::Instant::now() + Duration::from_secs(2);
    while mgr.draining_ports().is_draining("COM7") {
        assert!(std::time::Instant::now() < drain_deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn connect_manager_late_stale_ok_closes_handle_without_disturbing_new_port() {
    use crate::connect_manager::{EstablishedMainConn, MainConnectManager, MainTransport};
    use serialtool_backends::SessionKey;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    let mut mgr = MainConnectManager::new();
    let bt_entered = Arc::new(AtomicBool::new(false));
    let bt_release = Arc::new(AtomicBool::new(false));
    let bt_late_closed = Arc::new(AtomicBool::new(false));

    let entered_w = Arc::clone(&bt_entered);
    let release_w = Arc::clone(&bt_release);
    let late_closed_w = Arc::clone(&bt_late_closed);

    // 1. Start stubborn Bluetooth COM7 open that takes extra time even after cancel and resolves Ok late!
    let (_gen1, token1) = mgr
        .start_custom_for_test(
            SessionKey { id: 1, generation: 1 },
            "COM7 · 115200".into(),
            Some("COM7".into()),
            move |_key, _cancel| {
                entered_w.store(true, Ordering::SeqCst);
                while !release_w.load(Ordering::Acquire) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                let (_tx, rx) = crossbeam_channel::bounded(8);
                Ok(EstablishedMainConn {
                    transport: MainTransport::Mock(Arc::new(MockAbortTestBackend {
                        open: AtomicBool::new(true),
                        closed: late_closed_w,
                    })),
                    ev_rx: rx,
                    serial_params: None,
                    serial_port_name: Some("COM7".into()),
                })
            },
        )
        .expect("start COM7");

    while !bt_entered.load(Ordering::Acquire) {
        std::thread::sleep(Duration::from_millis(2));
    }

    // 2. User aborts COM7 manually while driver is still draining
    assert_eq!(mgr.cancel_active().as_deref(), Some("COM7 · 115200"));
    assert!(token1.is_cancelled());
    assert!(mgr.draining_ports().is_draining("COM7"));

    // 3. Re-opening the exact same still-draining COM7 fails fast with non-blocking guard
    let same_port_err = mgr
        .start_custom_for_test(
            SessionKey { id: 1, generation: 2 },
            "COM7 · 115200".into(),
            Some("COM7".into()),
            |_k, _c| Err(serialtool_backends::BackendError::Cancelled),
        )
        .unwrap_err();
    assert!(same_port_err.contains("COM7") && same_port_err.contains("释放"));

    // 4. Switching immediately to COM4 succeeds without waiting for COM7!
    let com4_closed = Arc::new(AtomicBool::new(false));
    let com4_closed_w = Arc::clone(&com4_closed);
    let (_gen2, _token2) = mgr
        .start_custom_for_test(
            SessionKey { id: 1, generation: 3 },
            "COM4 · 115200".into(),
            Some("COM4".into()),
            move |_key, _cancel| {
                let (_tx, rx) = crossbeam_channel::bounded(8);
                Ok(EstablishedMainConn {
                    transport: MainTransport::Mock(Arc::new(MockAbortTestBackend {
                        open: AtomicBool::new(true),
                        closed: com4_closed_w,
                    })),
                    ev_rx: rx,
                    serial_params: None,
                    serial_port_name: Some("COM4".into()),
                })
            },
        )
        .expect("COM4 must connect immediately while COM7 is draining");

    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    let com4_outcome = loop {
        if let Some(o) = mgr.poll() {
            break o;
        }
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    };
    let com4_conn = com4_outcome.result.expect("COM4 connected");
    assert_eq!(com4_conn.serial_port_name.as_deref(), Some("COM4"));
    assert!(!com4_closed.load(Ordering::Acquire));

    // 5. Now release the stubborn COM7 worker -> it resolves Ok(late_handle) AFTER abort!
    bt_release.store(true, Ordering::SeqCst);
    let drain_deadline = std::time::Instant::now() + Duration::from_secs(2);
    while !bt_late_closed.load(Ordering::Acquire) || mgr.draining_ports().is_draining("COM7") {
        assert!(std::time::Instant::now() < drain_deadline);
        std::thread::sleep(Duration::from_millis(5));
    }

    // Late COM7 handle MUST be closed automatically, poll() stays None, and COM4 is undisturbed!
    assert!(bt_late_closed.load(Ordering::Acquire));
    assert!(mgr.poll().is_none());
    assert!(!com4_closed.load(Ordering::Acquire));
    assert!(com4_conn.transport.as_bus().unwrap().is_open());
    com4_conn.transport.close();
}

#[test]
fn connect_manager_late_stale_err_after_abort_is_silently_ignored() {
    use crate::connect_manager::MainConnectManager;
    use serialtool_backends::{BackendError, SessionKey};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    let mut mgr = MainConnectManager::new();
    let entered = Arc::new(AtomicBool::new(false));
    let release = Arc::new(AtomicBool::new(false));
    let entered_w = Arc::clone(&entered);
    let release_w = Arc::clone(&release);

    let (_gen, _tok) = mgr
        .start_custom_for_test(
            SessionKey { id: 1, generation: 1 },
            "COM8 · 115200".into(),
            Some("COM8".into()),
            move |_k, _c| {
                entered_w.store(true, Ordering::SeqCst);
                while !release_w.load(Ordering::Acquire) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(BackendError::Io("semaphore timeout".into()))
            },
        )
        .expect("start COM8");

    while !entered.load(Ordering::Acquire) {
        std::thread::sleep(Duration::from_millis(2));
    }

    assert!(mgr.cancel_active().is_some());
    release.store(true, Ordering::SeqCst);

    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while mgr.draining_ports().is_draining("COM8") {
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        mgr.poll().is_none(),
        "stale late Err after manual abort must be silently dropped"
    );
    assert_eq!(mgr.current_generation(), 2);
}

#[test]
fn terminal_tab_stalled_ssh_connect_manual_abort_cleans_up_immediately() {
    use crate::terminal_view::TerminalWorkspaceState;
    use serialtool_backends::SshConfig;
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_c = Arc::clone(&stop);
    let srv = std::thread::spawn(move || {
        let _ = listener.set_nonblocking(true);
        let mut held = Vec::new();
        while !stop_c.load(Ordering::Acquire) {
            if let Ok((s, _)) = listener.accept() {
                held.push(s);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    });

    let dir = tempfile::tempdir().unwrap();
    let ctx = egui::Context::default();
    let mut ws = TerminalWorkspaceState::new(
        1000,
        dir.path().join("known_hosts.json"),
        dir.path().to_path_buf(),
        Vec::new(),
        None,
    );

    ws.open_ssh_tab(
        SshConfig::with_password("127.0.0.1", port, "tester", "secret"),
        &ctx,
        1000,
    );
    let tab = ws.tabs.last_mut().unwrap();
    assert!(tab.is_connecting);
    assert!(!tab.is_connected);

    std::thread::sleep(Duration::from_millis(40));
    let t0 = std::time::Instant::now();
    assert!(tab.cancel_connecting());
    assert!(t0.elapsed() < Duration::from_millis(200));
    assert!(!tab.is_connecting);
    assert!(!tab.is_connected);
    assert_eq!(tab.disconnect_reason.as_deref(), Some("已手动取消连接"));

    // Pumping afterward must NOT flip back to connected or overwrite reason with timeout
    std::thread::sleep(Duration::from_millis(50));
    let _ = ws.pump_all();
    let tab2 = ws.tabs.last().unwrap();
    assert!(!tab2.is_connecting);
    assert!(!tab2.is_connected);
    assert_eq!(tab2.disconnect_reason.as_deref(), Some("已手动取消连接"));

    stop.store(true, Ordering::SeqCst);
    let _ = srv.join();
}

#[test]
fn top_right_flyouts_display_session_log_dir_when_log_off_and_sync_custom_dir_persistence() {
    use crate::debug_view::DebugViewState;
    use serialtool_core::config::UiSettingsFile;
    use serialtool_ui::{
        PaletteFlyoutState, PerformanceProfile, draw_palette_flyout, set_animations_enabled,
    };

    let ctx = egui::Context::default();
    let mut palette = Palette52::default();
    let mut perf = PerformanceProfile::for_hardware(2, 8, 16 * 1024 * 1024 * 1024);
    palette.apply_to_ctx_with_perf(&ctx, Some(&perf));

    let dir = tempfile::tempdir().unwrap();
    let default_dir = dir.path().join("Logs").join("sessions");
    let custom_dir = dir.path().join("CustomLogs").join("uart_capture");

    // 1. Default path visible in PaletteFlyout & SupportFlyout even while `log_active == false`!
    let mut dbg = DebugViewState::new(default_dir.join("session_test.log"));
    assert!(!dbg.log_active);

    let mut pal_st = PaletteFlyoutState::default();
    pal_st.session_log_dir = default_dir.display().to_string();
    pal_st.session_log_is_default = true;
    pal_st.session_log_active = dbg.log_active;

    let mut sup_st = SupportFlyoutState::new(
        FeedbackSettingsData::default(),
        make_test_diag_cfg(dir.path(), None, None),
        "1.9.0".into(),
    );
    sup_st.session_log_dir = default_dir.display().to_string();
    sup_st.session_log_is_default = true;
    sup_st.session_log_active = dbg.log_active;
    let env_info = sample_env_info();

    let run_palette_frame = |time: f64,
                             events: Vec<egui::Event>,
                             pal: &mut Palette52,
                             pf: &mut PerformanceProfile,
                             st: &mut PaletteFlyoutState| {
        set_animations_enabled(&ctx, false);
        let mut raw = egui::RawInput::default();
        raw.time = Some(time);
        raw.events = events;
        raw.screen_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1360.0, 820.0),
        ));
        let mut pal_out = None;
        let mut out = ctx.run_ui(raw, |ui| {
            pal_out = Some(draw_palette_flyout(ui.ctx(), pal, pf, st));
        });
        out.textures_delta.clear();
        pal_out.unwrap()
    };

    let _ = run_palette_frame(1.0, vec![], &mut palette, &mut perf, &mut pal_st);
    let _ = run_palette_frame(1.02, vec![], &mut palette, &mut perf, &mut pal_st);
    assert!(
        pal_st.last_session_log_section_rect.width() > 280.0
            && pal_st.last_session_log_section_rect.height() >= 68.0,
        "session log directory section must render in PaletteFlyout while log_active=false, got {:?}",
        pal_st.last_session_log_section_rect
    );

    // Click the action buttons (`打开目录`, `选择目录`) using their exact rendered rects
    let open_pos = pal_st.last_open_session_log_btn_rect.center();
    let change_pos = pal_st.last_change_session_log_btn_rect.center();

    let click_at = |t: f64,
                    pos: egui::Pos2,
                    pal: &mut Palette52,
                    pf: &mut PerformanceProfile,
                    st: &mut PaletteFlyoutState| {
        let _ = run_palette_frame(
            t,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            pal,
            pf,
            st,
        );
        run_palette_frame(
            t + 0.02,
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
            pal,
            pf,
            st,
        )
    };

    let out_open = click_at(1.10, open_pos, &mut palette, &mut perf, &mut pal_st);
    assert!(
        out_open.open_session_log_dir,
        "clicking `打开目录` in PaletteFlyout must emit open_session_log_dir=true"
    );

    let out_change = click_at(1.20, change_pos, &mut palette, &mut perf, &mut pal_st);
    assert!(
        out_change.change_session_log_dir,
        "clicking `选择目录` in PaletteFlyout must emit change_session_log_dir=true"
    );

    // 2. Updating the session log directory syncs with DebugView + SupportFlyout & persists via SessionLogDir
    dbg.log_path = custom_dir.join("session_test.log");
    pal_st.session_log_dir = custom_dir.display().to_string();
    pal_st.session_log_is_default = false;
    sup_st.session_log_dir = custom_dir.display().to_string();
    sup_st.session_log_is_default = false;
    assert_eq!(dbg.log_path.parent(), Some(custom_dir.as_path()));

    // Render SupportFlyout cleanly with custom session_log_dir while log_active=false
    let mut raw_sup = egui::RawInput::default();
    raw_sup.time = Some(1.30);
    raw_sup.screen_rect = Some(egui::Rect::from_min_size(
        egui::Pos2::ZERO,
        egui::vec2(1360.0, 820.0),
    ));
    let mut sup_out = ctx.run_ui(raw_sup, |ui| {
        let _ = draw_support_flyout(ui.ctx(), &palette, &mut sup_st, &env_info);
    });
    sup_out.textures_delta.clear();
    assert!(sup_st.last_flyout_rect.is_some());

    // 3. Config persistence round-trip: None omitted (100% v1.8.5 compatible), Some serialized as SessionLogDir
    let def_dto = UiSettingsFile::default();
    let def_json = serde_json::to_string(&def_dto).unwrap();
    assert!(!def_json.contains("SessionLogDir"));

    let custom_dto = UiSettingsFile {
        session_log_dir: Some(custom_dir.display().to_string()),
        ..Default::default()
    };
    let custom_json = serde_json::to_string(&custom_dto).unwrap();
    assert!(custom_json.contains("\"SessionLogDir\""));
    let parsed: UiSettingsFile = serde_json::from_str(&custom_json).unwrap();
    assert_eq!(
        parsed.session_log_dir.as_deref(),
        Some(custom_dir.to_string_lossy().as_ref())
    );
}
