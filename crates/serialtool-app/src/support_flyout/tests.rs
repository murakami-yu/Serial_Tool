//! Purely synthetic inputs. No system clipboard, saved profiles or external network.
use super::*;
use crate::m3_tests::{make_test_diag_cfg, sample_env_info};
use egui::{Event, OutputCommand, PointerButton};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::time::{Duration, Instant};

fn environment() -> DiagnosticEnvironmentInfo {
    DiagnosticEnvironmentInfo {
        app_version: env!("SERIALTOOL_RELEASE_LABEL").into(),
        os_version: "Offline OS".into(),
        connection_summary: "未连接".into(),
        ..sample_env_info()
    }
}

fn state(root: &Path) -> SupportFlyoutState {
    let cfg = make_test_diag_cfg(root, Some("http://127.0.0.1:1".into()), None);
    let mut state = SupportFlyoutState::new(
        FeedbackSettingsData::default(),
        cfg,
        environment().app_version,
    );
    state.restore_drafts(&root.join("IsolatedConfig"));
    state
}

fn seed(state: &mut SupportFlyoutState) {
    state.log_title = "甲A｜回放冻结".into();
    state.log_desc = "A舟：回放时停住\n复现：切换波形再返回 A桨".into();
    state.fb_title = "乙B｜导出配色".into();
    state.fb_desc = "B帆：导出图表\n颜色丢失".into();
    state.fb_expected = "B港：保持颜色".into();
    state.fb_category = FeedbackCategory::PerformanceIssue;
    state.sync_drafts();
}

#[cfg(windows)]
#[test]
fn restart_restores_only_text_and_category_with_no_plaintext_or_consent() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("IsolatedConfig/support-drafts.dat");
    let mut first = state(temp.path());
    first.include_session_logs = true;
    first
        .selected_session_log_paths
        .push("unrelated-file.log".into());
    first.include_crash_dumps = true;
    first.confirm_unredacted_dumps = true;
    first.fb_include_env = true;
    first.settings.submission_app_key = Some("synthetic-key".into());
    seed(&mut first);
    drop(first);
    let bytes = fs::read(&path).unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains("回放冻结"));
    let raw = serialtool_platform::local_drafts::load(&path)
        .unwrap()
        .unwrap();
    let saved: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(saved.as_object().unwrap().len(), 6);
    assert!(!saved.to_string().contains("synthetic-key"));
    let mut second = state(temp.path());
    assert_eq!(second.log_title, "甲A｜回放冻结");
    assert_eq!(second.log_desc, "A舟：回放时停住\n复现：切换波形再返回 A桨");
    assert_eq!(second.fb_title, "乙B｜导出配色");
    assert_eq!(second.fb_desc, "B帆：导出图表\n颜色丢失");
    assert_eq!(second.fb_expected, "B港：保持颜色");
    assert_eq!(second.fb_category, FeedbackCategory::PerformanceIssue);
    assert!(!second.include_session_logs && second.selected_session_log_paths.is_empty());
    assert!(
        !second.include_crash_dumps && !second.confirm_unredacted_dumps && !second.fb_include_env
    );
    second.log_title.clear();
    second.log_desc.clear();
    second.sync_drafts();
    let mut third = state(temp.path());
    assert!(third.log_title.is_empty() && third.log_desc.is_empty());
    assert_eq!(third.fb_title, "乙B｜导出配色");
    third.fb_title.clear();
    third.fb_desc.clear();
    third.fb_expected.clear();
    third.fb_category = FeedbackCategory::FeatureSuggestion;
    third.sync_drafts();
    assert!(!path.exists());
    assert!(state(temp.path()).fb_title.is_empty());
    fs::write(&path, b"not a draft").unwrap();
    let mut bad = state(temp.path());
    assert!(bad.status_banner.as_ref().unwrap().1);
    seed(&mut bad);
    assert_eq!(fs::read(&path).unwrap(), b"not a draft");
}

struct Panel {
    ctx: egui::Context,
    state: SupportFlyoutState,
    time: f64,
}

impl Panel {
    fn new(root: &Path) -> Self {
        let ctx = egui::Context::default();
        serialtool_ui::set_animations_enabled(&ctx, false);
        let mut panel = Self {
            ctx,
            state: state(root),
            time: 0.,
        };
        panel.frame(vec![]);
        panel.frame(vec![]);
        panel
    }
    fn frame(&mut self, events: Vec<Event>) -> (egui::FullOutput, SupportFlyoutOutput) {
        self.time += 0.06;
        let input = egui::RawInput {
            time: Some(self.time),
            events,
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360., 1080.))),
            ..Default::default()
        };
        let mut action = SupportFlyoutOutput::default();
        let mut out = self.ctx.run_ui(input, |ui| {
            action = draw_support_flyout(
                ui.ctx(),
                &Palette52::default(),
                &mut self.state,
                &environment(),
            );
        });
        out.textures_delta.clear();
        (out, action)
    }
    fn label(&mut self, label: &str) -> Rect {
        self.frame(vec![]);
        self.frame(vec![])
            .0
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(t) if t.galley.text() == label => {
                    Some(Rect::from_min_size(t.pos, t.galley.size()))
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing rendered label {label}"))
    }
    fn click(&mut self, pos: Pos2) -> (egui::FullOutput, SupportFlyoutOutput) {
        let event = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.frame(vec![Event::PointerMoved(pos)]);
        self.frame(vec![event(true)]);
        self.frame(vec![event(false)])
    }
    fn press(&mut self, label: &str) -> (egui::FullOutput, SupportFlyoutOutput) {
        let pos = self.label(label).center();
        self.click(pos)
    }
    fn tab(&mut self, tab: usize) {
        self.press(if tab == 0 {
            "提交日志"
        } else {
            "意见反馈"
        });
        assert_eq!(self.state.active_tab, tab);
        self.frame(vec![]);
        self.frame(vec![]);
    }
    fn edit(&mut self, name: &str, text: &str) {
        let id = Id::unique(name);
        let pos = self.ctx.read_response(id).unwrap().rect.center();
        self.click(pos);
        assert!(self.ctx.memory(|m| m.has_focus(id)));
        self.frame(vec![Event::Paste(text.into())]);
    }
    fn copy(&mut self, button: &str) -> String {
        self.press(button)
            .0
            .platform_output
            .commands
            .into_iter()
            .find_map(|cmd| match cmd {
                OutputCommand::CopyText(text) => Some(text),
                _ => None,
            })
            .expect("clipboard command")
    }
    fn close_and_reopen(&mut self) {
        let rect = self.state.last_flyout_rect.unwrap();
        let (_, action) = self.click(rect.right_top() + vec2(-28., 28.));
        assert!(action.close_requested);
        self.ctx
            .run_ui(Default::default(), |_| {})
            .textures_delta
            .clear();
        self.frame(vec![]);
        self.frame(vec![]);
    }
}

#[test]
fn real_fields_tabs_close_and_title_only_clipboard_are_independent() {
    let temp = tempfile::tempdir().unwrap();
    let mut panel = Panel::new(temp.path());
    panel.edit("support_log_title", "甲日志 DEV-WORKSTATION");
    let md = panel.copy("复制摘要");
    assert_eq!(md.matches("甲日志").count(), 1);
    assert!(!md.contains("DEV-WORKSTATION"));
    panel.tab(1);
    panel.edit("support_fb_title", "乙反馈 DEV-WORKSTATION");
    let md = panel.copy("复制 Markdown");
    assert_eq!(md.matches("乙反馈").count(), 1);
    assert!(
        !md.contains("甲日志") && !md.contains("DEV-WORKSTATION") && !md.contains("Offline OS")
    );
    panel.edit("support_fb_desc", "保留\n换行");
    panel.edit("support_fb_expected", "期望文字");
    for &(cat, name) in FEEDBACK_CATEGORIES {
        panel.press(name);
        assert_eq!(panel.state.fb_category, cat);
        let feedback = panel.copy("复制 Markdown");
        assert!(feedback.contains(name) && feedback.contains("期望文字"));
        panel.tab(0);
        panel.close_and_reopen();
        panel.tab(1);
    }
    panel.close_and_reopen();
    panel.tab(0);
    panel.edit("support_log_desc", "现象\n复现步骤");
    let md = panel.copy("复制摘要");
    assert!(md.contains("现象\n复现步骤") && !md.contains("期望文字"));
    assert_eq!(panel.state.fb_desc, "保留\n换行");
    assert_eq!(panel.state.fb_expected, "期望文字");
    assert!(panel.state.worker.is_none());
}

const TIMEOUT: Duration = Duration::from_secs(10);

fn probe_panel(root: &Path) -> (Panel, TcpListener) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let mut panel = Panel::new(root);
    let url = format!("http://{}/inbox", listener.local_addr().unwrap());
    panel.state.settings.submission_endpoint_url = Some(url.clone());
    panel.state.endpoint_input = url;
    panel.state.server_config_open = true;
    (panel, listener)
}

// Hold responses until after the edit, save or page switch. Only record request
// lines, never print the body's contents or authorization headers.
fn drive_probe(panel: &mut Panel, listener: &TcpListener, body: &str) -> Vec<String> {
    serve_requests(panel, listener, |_, keyed| {
        assert!(!keyed, "unexpected app key");
        (200, body)
    })
}

fn serve_requests<'a>(
    panel: &mut Panel,
    listener: &TcpListener,
    mut reply: impl FnMut(&str, bool) -> (u16, &'a str),
) -> Vec<String> {
    let deadline = Instant::now() + TIMEOUT;
    let mut seen = vec![];
    while panel.state.worker.is_some() && !panel.state.pump() {
        assert!(Instant::now() < deadline);
        if let Ok((mut socket, _)) = listener.accept() {
            socket.set_nonblocking(false).unwrap();
            socket.set_read_timeout(Some(TIMEOUT)).unwrap();
            let mut buf = [0; 8192];
            let mut request = Vec::new();
            let head = loop {
                let n = socket.read(&mut buf).unwrap();
                assert_ne!(n, 0);
                request.extend_from_slice(&buf[..n]);
                if let Some(end) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = std::str::from_utf8(&request[..end]).unwrap();
                    let len: usize = head
                        .to_ascii_lowercase()
                        .lines()
                        .find_map(|line| line.strip_prefix("content-length: ")?.parse().ok())
                        .unwrap_or_default();
                    if request.len() >= end + 4 + len {
                        break head;
                    }
                }
            };
            let line = head.lines().next().unwrap();
            seen.push(line.to_owned());
            let lower = head.to_ascii_lowercase();
            let keyed = lower.contains("x-serialtool-app-key:");
            assert!(!keyed || lower.contains("x-serialtool-app-key: synthetic-test-key"));
            let (status, body) = reply(line, keyed);
            let _ = write!(
                socket,
                "HTTP/1.1 {status} Test\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    seen
}

const FEEDBACK_ONLY: &str =
    r#"{"ok":true,"service":"serialtool-feedback","supportsLogs":false,"supportsFeedback":true}"#;
const BOTH: &str = r#"{"ok":true,"service":"serialtool-intake"}"#;

#[test]
fn probe_keyed_legacy_and_post_only_custom_servers_still_accept_logs() {
    let tmp = tempfile::tempdir().unwrap();
    for health in [401, 404, 405] {
        let (mut panel, listener) = probe_panel(tmp.path());
        panel.state.settings.submission_app_key = Some("synthetic-test-key".into());
        seed(&mut panel.state);
        assert!(panel.press("保存").1.settings_changed);
        let legacy = |line: &str, keyed: bool| {
            if line.starts_with("GET ") {
                if health == 401 && keyed {
                    (200, BOTH)
                } else {
                    (health, "{}")
                }
            } else {
                assert!(keyed && line.starts_with("POST /inbox/api/v1/logs "));
                (201, r#"{"ok":true,"issueNumber":17,"bundleUploaded":true}"#)
            }
        };
        panel.state.trigger_submit_logs(&panel.ctx, environment());
        let seen = serve_requests(&mut panel, &listener, legacy);
        assert_eq!(
            seen.iter().filter(|line| line.starts_with("POST ")).count(),
            1,
            "{health}: {seen:?}"
        );
        assert!(panel.state.log_title.is_empty());
        panel.state.trigger_health_check(&panel.ctx);
        serve_requests(&mut panel, &listener, legacy);
        assert_eq!(
            panel.state.endpoint_test_msg.as_ref().unwrap().1,
            health != 401
        );
    }
}

#[test]
fn probe_saved_key_is_not_sent_to_an_edited_target_or_feedback_receiver() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut panel, listener) = probe_panel(tmp.path());
    panel.state.settings.submission_app_key = Some("synthetic-test-key".into());
    seed(&mut panel.state);
    panel.state.endpoint_input.push_str("/other");
    panel.state.trigger_health_check(&panel.ctx);
    let seen = serve_requests(&mut panel, &listener, |_, keyed| {
        assert!(!keyed);
        (401, "{}")
    });
    assert_eq!(seen, ["GET /inbox/other/api/v1/health HTTP/1.1"]);
    assert!(
        panel
            .state
            .endpoint_test_msg
            .as_ref()
            .unwrap()
            .0
            .contains("未保存")
    );
    panel.state.trigger_submit_logs(&panel.ctx, environment());
    assert!(panel.state.worker.is_none());
    panel.state.endpoint_input = panel
        .state
        .settings
        .submission_endpoint_url
        .clone()
        .unwrap();
    panel.state.trigger_submit_logs(&panel.ctx, environment());
    assert_eq!(
        drive_probe(&mut panel, &listener, FEEDBACK_ONLY),
        ["GET /inbox/api/v1/health HTTP/1.1"]
    );
    assert!(!panel.state.log_desc.is_empty());
}

#[test]
fn probe_late_result_cannot_replace_newly_saved_address_or_cross_tabs() {
    let tmp = tempfile::tempdir().unwrap();
    for change in ["save", "switch", "restore", "edit", "undo-edit"] {
        let (mut panel, listener) = probe_panel(tmp.path());
        panel.tab(1);
        panel.state.trigger_health_check(&panel.ctx);
        match change {
            "save" => {
                panel.state.endpoint_input = "http://127.0.0.1:2/b".into();
                assert!(panel.press("保存").1.settings_changed);
            }
            "switch" => {
                panel.tab(0);
                panel.tab(1);
            }
            "restore" => {
                assert!(panel.press("恢复默认").1.settings_changed);
            }
            "undo-edit" => {
                let previous = panel.state.endpoint_input.clone();
                panel.edit("support_endpoint_input", "x");
                assert_ne!(panel.state.endpoint_input, previous);
                panel.state.endpoint_input = previous;
            }
            _ => panel.state.endpoint_input.push_str("/changed"),
        }
        let before = panel.state.endpoint_test_msg.clone();
        drive_probe(&mut panel, &listener, BOTH);
        assert_eq!(panel.state.endpoint_test_msg, before, "{change}");
    }
}

#[test]
fn probe_named_or_explicit_feedback_only_blocks_logs_before_any_submission() {
    let tmp = tempfile::tempdir().unwrap();
    for health in [
        r#"{"ok":true,"service":"serialtool-feedback"}"#,
        r#"{"ok":true,"supportsLogs":false}"#,
    ] {
        let (mut panel, listener) = probe_panel(tmp.path());
        seed(&mut panel.state);
        panel.state.trigger_submit_logs(&panel.ctx, environment());
        assert_eq!(
            drive_probe(&mut panel, &listener, health),
            ["GET /inbox/api/v1/health HTTP/1.1"]
        );
        assert!(
            panel
                .state
                .status_banner
                .as_ref()
                .unwrap()
                .0
                .contains("不支持")
        );
        assert!(!panel.state.log_desc.is_empty());
    }
}

#[test]
fn probe_default_and_custom_routes_keep_their_own_credentials_and_capabilities() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut panel, listener) = probe_panel(tmp.path());
    let addr = listener.local_addr().unwrap();
    panel.state.service_cfg.built_in_endpoint_url = Some(format!("http://{addr}/logs"));
    panel.state.service_cfg.built_in_feedback_url = Some(format!("http://{addr}/feedback/"));
    panel.state.service_cfg.built_in_app_key = Some("synthetic-test-key".into());
    panel.state.settings.submission_app_key = Some("synthetic-test-key".into());
    assert!(panel.press("恢复默认").1.settings_changed);
    assert!(panel.state.settings.submission_app_key.is_none());
    seed(&mut panel.state);
    panel.tab(1);
    panel.state.trigger_health_check(&panel.ctx);
    assert_eq!(
        drive_probe(&mut panel, &listener, FEEDBACK_ONLY),
        ["GET /feedback/api/v1/health HTTP/1.1"]
    );
    assert!(!panel.state.endpoint_test_msg.as_ref().unwrap().1);
    panel.tab(0);
    assert!(panel.state.endpoint_test_msg.is_none());
    panel.state.trigger_submit_logs(&panel.ctx, environment());
    let seen = serve_requests(&mut panel, &listener, |_, keyed| {
        assert!(keyed);
        (201, r#"{"ok":true,"issueNumber":17,"bundleUploaded":true}"#)
    });
    assert_eq!(seen, ["POST /logs/api/v1/logs HTTP/1.1"]);
    assert!(panel.state.log_title.is_empty() && !panel.state.fb_title.is_empty());
    panel.state.endpoint_input = format!("http://{addr}/feedback");
    assert!(panel.press("保存").1.settings_changed);
    panel.state.trigger_submit_logs(&panel.ctx, environment());
    assert!(panel.state.worker.is_none());
    assert!(
        panel
            .state
            .endpoint_test_msg
            .as_ref()
            .unwrap()
            .0
            .contains("不支持")
    );
    assert!(listener.accept().is_err());
    // The official target is recognized statically. Do not open a network connection.
    let cfg = &panel.state.service_cfg;
    let url = DiagnosticEndpointValidator::try_normalize(Some(
        "https://APP.COR2M4TES.COM:443/serial-tool-feedback/",
    ))
    .unwrap();
    assert!(cfg.dedicated_feedback(&url));
}

#[test]
fn probe_feedback_only_never_receives_a_log_post() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut panel, listener) = probe_panel(tmp.path());
    seed(&mut panel.state);
    panel.state.trigger_health_check(&panel.ctx);
    drive_probe(&mut panel, &listener, FEEDBACK_ONLY);
    let log_health = panel.state.endpoint_test_msg.clone().unwrap();
    panel.state.trigger_submit_logs(&panel.ctx, environment());
    let seen = drive_probe(&mut panel, &listener, FEEDBACK_ONLY);
    assert!(seen.iter().all(|line| line.starts_with("GET ")), "{seen:?}");
    assert!(
        log_health.1 && log_health.0.contains("不支持"),
        "{log_health:?}"
    );
    assert!(!panel.state.log_title.is_empty());
    panel.tab(1);
    panel.state.trigger_health_check(&panel.ctx);
    drive_probe(&mut panel, &listener, FEEDBACK_ONLY);
    assert!(!panel.state.endpoint_test_msg.as_ref().unwrap().1);
}

#[test]
fn probe_unsaved_clear_tests_default_but_cannot_submit() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut panel, listener) = probe_panel(tmp.path());
    seed(&mut panel.state);
    panel.tab(1);
    panel.state.service_cfg.built_in_feedback_url =
        Some(format!("http://{}/default", listener.local_addr().unwrap()));
    panel.state.endpoint_input.clear();
    panel.state.trigger_health_check(&panel.ctx);
    let seen = drive_probe(&mut panel, &listener, FEEDBACK_ONLY);
    assert_eq!(seen, ["GET /default/api/v1/health HTTP/1.1"]);
    assert!(
        panel
            .state
            .endpoint_test_msg
            .as_ref()
            .unwrap()
            .0
            .contains("未保存")
    );
    panel
        .state
        .trigger_submit_feedback(&panel.ctx, environment());
    assert!(panel.state.worker.is_none());
    assert!(!panel.state.fb_desc.is_empty());
}

// Hold the response until the caller has edited the actual form. Bind the
// socket ourselves and supply no other destination or authentication.
fn begin(panel: &mut Panel, tab: usize) -> (Vec<u8>, crossbeam_channel::Sender<u16>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    assert!(addr.ip().is_loopback());
    let endpoint = format!("http://{addr}");
    panel.state.settings.submission_endpoint_url = Some(endpoint.clone());
    panel.state.endpoint_input = endpoint.clone();
    assert_eq!(panel.state.effective_endpoint(), Some(endpoint));
    let (captured, request) = bounded(1);
    let (send, status) = bounded(1);
    let worker = std::thread::spawn(move || {
        if tab == 0 {
            let (mut stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(TIMEOUT)).unwrap();
            let mut buf = [0; 4096];
            let n = stream.read(&mut buf).unwrap();
            let health = String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
            assert!(health.starts_with("get /api/v1/health "));
            assert!(!health.contains("x-serialtool-app-key"));
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{BOTH}",
                BOTH.len()
            )
            .unwrap();
        }
        let (mut stream, _) = listener.accept().unwrap();
        stream.set_read_timeout(Some(TIMEOUT)).unwrap();
        let mut buf = [0; 8192];
        let mut data = Vec::new();
        loop {
            let n = stream.read(&mut buf).unwrap();
            assert_ne!(n, 0);
            data.extend_from_slice(&buf[..n]);
            if let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                let head = std::str::from_utf8(&data[..end]).unwrap().to_lowercase();
                assert!(!head.contains("x-serialtool-app-key"));
                let len: usize = head
                    .lines()
                    .find_map(|s| s.strip_prefix("content-length: "))
                    .unwrap()
                    .parse()
                    .unwrap();
                if data.len() >= end + 4 + len {
                    break;
                }
            }
        }
        captured.send(data).unwrap();
        let code = status.recv_timeout(TIMEOUT).unwrap();
        let body = match code {
            201 => r#"{"ok":true,"issueNumber":17,"bundleUploaded":true}"#,
            202 => r#"{"ok":true,"issueNumber":17,"bundleUploaded":false}"#,
            200 => r#"{"message":"ambiguous"}"#,
            _ => r#"{"ok":false,"message":"稍后再试"}"#,
        };
        write!(stream, "HTTP/1.1 {code} Test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
    });
    panel.tab(tab);
    let action = panel
        .press(if tab == 0 {
            "一键提交日志"
        } else {
            "提交反馈"
        })
        .1;
    assert_eq!(
        (
            action.submit_logs_requested,
            action.submit_feedback_requested
        ),
        (tab == 0, tab == 1)
    );
    if tab == 0 {
        panel.state.trigger_submit_logs(&panel.ctx, environment());
    } else {
        panel
            .state
            .trigger_submit_feedback(&panel.ctx, environment());
    }
    let wire = request.recv_timeout(TIMEOUT).unwrap();
    assert!(wire.starts_with(if tab == 0 {
        b"POST /api/v1/logs "
    } else {
        b"POST /api/v1/feedback "
    }));
    drop(worker);
    (wire, send)
}

fn finish(panel: &mut Panel, send: crossbeam_channel::Sender<u16>, status: u16) {
    send.send(status).unwrap();
    let deadline = Instant::now() + TIMEOUT;
    while !panel.state.pump() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(panel.state.busy_label.is_none());
    assert_eq!(panel.state.status_banner.as_ref().unwrap().1, status != 201);
}

#[test]
fn delayed_reply_both_pages_keep_new_text_and_retry_only_clears_unchanged_page() {
    let temp = tempfile::tempdir().unwrap();
    for tab in [0, 1] {
        for status in [503, 201] {
            let mut panel = Panel::new(temp.path());
            seed(&mut panel.state);
            let (wire, reply) = begin(&mut panel, tab);
            let raw = String::from_utf8_lossy(&wire);
            assert!(raw.contains(if tab == 0 { "A桨" } else { "B港" }));
            assert!(!raw.contains(if tab == 0 { "B港" } else { "A桨" }));
            assert!(!raw.contains("后写"));
            panel.state.trigger_health_check(&panel.ctx);
            panel
                .state
                .trigger_submit_feedback(&panel.ctx, environment());
            panel.close_and_reopen();
            panel.tab(1 - tab);
            panel.tab(tab);
            let field = if tab == 0 {
                "support_log_desc"
            } else {
                "support_fb_desc"
            };
            panel.edit(field, "后写");
            panel.tab(1 - tab);
            assert!(panel.state.busy_label.is_some());
            std::thread::sleep(Duration::from_millis(505));
            finish(&mut panel, reply, status);
            let current = &panel.state;
            let desc = if tab == 0 {
                &current.log_desc
            } else {
                &current.fb_desc
            };
            assert!(desc.contains("后写"));
            assert!(current.log_title.contains("甲A") && current.fb_title.contains("乙B"));
            #[cfg(windows)]
            {
                let disk = state(temp.path());
                assert_eq!(disk.log_desc, current.log_desc);
                assert_eq!(disk.fb_desc, current.fb_desc);
            }
            let (retry, reply) = begin(&mut panel, tab);
            assert!(String::from_utf8_lossy(&retry).contains("后写"));
            panel.tab(1 - tab);
            finish(&mut panel, reply, 201);
            assert_eq!(panel.state.log_title.is_empty(), tab == 0);
            assert_eq!(panel.state.fb_title.is_empty(), tab == 1);
            #[cfg(windows)]
            {
                let disk = state(temp.path());
                assert_eq!(disk.log_title.is_empty(), tab == 0);
                assert_eq!(disk.fb_title.is_empty(), tab == 1);
            }
        }
    }
}

#[test]
fn edited_then_undone_ambiguous_http_and_disconnected_workers_do_not_erase_drafts() {
    let temp = tempfile::tempdir().unwrap();
    let mut panel = Panel::new(temp.path());
    seed(&mut panel.state);
    let (_, reply) = begin(&mut panel, 0);
    let original = panel.state.log_desc.clone();
    panel.state.log_desc.clear();
    panel.state.sync_drafts();
    panel.state.log_desc.clone_from(&original);
    panel.state.sync_drafts();
    finish(&mut panel, reply, 201);
    assert_eq!(panel.state.log_desc, original);
    let (_, reply) = begin(&mut panel, 1);
    finish(&mut panel, reply, 200);
    assert!(!panel.state.fb_desc.is_empty());
    panel.state.worker = Some(bounded(1).1);
    panel.state.busy_label = Some("busy".into());
    assert!(panel.state.pump() && panel.state.busy_label.is_none());
    panel.state.settings.submission_endpoint_url = Some("invalid".into());
    panel.state.endpoint_input = "invalid".into();
    assert_eq!(panel.state.effective_endpoint(), None);
    panel
        .state
        .trigger_submit_feedback(&panel.ctx, environment());
    assert!(panel.state.worker.is_none() && !panel.state.fb_desc.is_empty());
}

fn save_sample(name: &str, raw: &[u8]) {
    // Optional offline interoperability fixtures, never generated by ordinary tests.
    if let Some(dir) = std::env::var_os("SERIALTOOL_SYNTHETIC_REQUEST_DIR") {
        let path = PathBuf::from(dir);
        assert!(path.is_absolute());
        fs::File::create_new(path.join(format!("{name}.http")))
            .unwrap()
            .write_all(raw)
            .unwrap();
    }
}

fn read_part<'a>(data: &'a [u8], field: &str) -> &'a [u8] {
    let find = |bytes: &[u8], needle: &[u8]| {
        bytes
            .windows(needle.len())
            .position(|w| w == needle)
            .unwrap()
    };
    let part = &data[find(data, format!("name=\"{field}\"").as_bytes())..];
    let body = &part[find(part, b"\r\n\r\n") + 4..];
    &body[..find(body, b"\r\n--")]
}

fn inspect_zip(data: &[u8]) -> (Vec<String>, String, String) {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(data)).unwrap();
    let mut files = vec![];
    let mut summary = String::new();
    let mut logs = String::new();
    for i in 0..zip.len() {
        let mut file = zip.by_index(i).unwrap();
        if file.name() == "summary.md" {
            file.read_to_string(&mut summary).unwrap();
        } else {
            files.push(file.name().to_owned());
            file.read_to_string(&mut logs).unwrap();
        }
    }
    assert!(!summary.is_empty());
    (files, summary, logs)
}

#[test]
fn loopback_manifest_and_zip_follow_real_session_selection() {
    let temp = tempfile::tempdir().unwrap();
    let mut p = Panel::new(temp.path());
    let cfg = &mut p.state.service_cfg;
    let sessions = cfg.session_log_dirs[0].clone();
    let extra = temp.path().join("other");
    fs::create_dir_all(&extra).unwrap();
    cfg.session_log_dirs
        .extend([extra.clone(), sessions.clone()]);
    fs::write(
        cfg.app_log_dir.join("app_offline.log"),
        format!("APP_A_END 192.168.7.6 config={}", temp.path().display()),
    )
    .unwrap();
    fs::write(cfg.crash_log_dir.join("crash_offline.log"), "CRASH_A_END").unwrap();
    fs::write(
        cfg.crash_log_dir.join("crash_offline.dmp"),
        "SYNTHETIC_DUMP",
    )
    .unwrap();
    fs::write(sessions.join("serial.log"), "SESSION_ONE").unwrap();
    fs::write(extra.join("serial.log"), "SESSION_TWO").unwrap();
    fs::write(sessions.join("alice.log"), "SESSION_THREE").unwrap();
    fs::write(sessions.join("skip.log"), "EXCLUDED").unwrap();
    fs::write(sessions.join("gone.log"), "MISSING").unwrap();
    p.state.refresh_inventory();
    p.state.acknowledge_crashes();
    assert_eq!(p.state.inventory.session_logs.len(), 5);
    p.state.include_app_logs = true;
    p.state.include_crash_logs = true;
    for (session_count, case) in [(0, "logs"), (3, "logs-with-session")] {
        seed(&mut p.state);
        if session_count != 0 {
            let pos = p.label("附带串口/终端收发日志").left_center() - vec2(15., 0.);
            p.click(pos);
            assert!(p.state.include_session_logs);
            let pos = p.label("session_logs/skip.log").left_center() - vec2(15., 0.);
            p.click(pos);
            assert!(
                !p.state
                    .selected_session_log_paths
                    .iter()
                    .any(|f| f.ends_with("skip.log"))
            );
            fs::remove_file(sessions.join("gone.log")).unwrap();
            fs::write(sessions.join("new.log"), "NOT_APPROVED").unwrap();
        }
        let clipboard = p.copy("复制摘要");
        let offline = temp.path().join("offline.zip");
        p.state.export_offline_zip(&environment(), &offline);
        let (offline_files, offline_md, offline_logs) = inspect_zip(&fs::read(offline).unwrap());
        let (raw, reply) = begin(&mut p, 0);
        finish(&mut p, reply, 201);
        let meta: serde_json::Value = serde_json::from_slice(read_part(&raw, "metadata")).unwrap();
        assert_eq!(meta["sessionLogCount"], session_count);
        assert_eq!(meta["packagedFileCount"], session_count + 3);
        assert_eq!(meta["includeSessionLogs"], session_count != 0);
        assert_eq!(meta["includeCrashDumps"], false);
        assert_eq!(
            meta["problemDescription"],
            "A舟：回放时停住\n复现：切换波形再返回 A桨"
        );
        assert_eq!(meta["reproductionSteps"], "");
        let (files, md, logs) = inspect_zip(read_part(&raw, "bundle"));
        assert_eq!(files, offline_files);
        assert_eq!(logs, offline_logs);
        assert!(logs.contains("config=<config>"));
        assert!(!logs.contains(&temp.path().display().to_string()));
        assert_eq!(meta["attachments"], serde_json::json!(files));
        assert_eq!(files.len(), session_count + 2);
        assert!(logs.contains("APP_A_END") && logs.contains("CRASH_A_END"));
        assert_eq!(logs.matches("SESSION_").count(), session_count);
        for forbidden in [
            "EXCLUDED",
            "MISSING",
            "NOT_APPROVED",
            "192.168.7.6",
            "SYNTHETIC_DUMP",
        ] {
            assert!(!logs.contains(forbidden));
        }
        let wire_md = meta["markdown"].as_str().unwrap();
        assert!(!wire_md.contains("甲A") && !wire_md.contains("APP_A_END"));
        assert_eq!(md.matches("甲A").count(), 1);
        for text in [&*md, &*clipboard, &*offline_md, wire_md] {
            for name in &files {
                assert!(text.contains(name));
            }
            assert!(text.contains(&format!("已选 {session_count} 份")));
            assert!(text.contains(if session_count == 0 {
                "[ ] 串口"
            } else {
                "[x] 串口"
            }));
            for forbidden in [
                "B港",
                "乙B",
                "skip.log",
                "gone.log",
                "new.log",
                "alice",
                "192.168.7.6",
                &temp.path().display().to_string(),
            ] {
                assert!(!text.contains(forbidden));
            }
        }
        save_sample(case, &raw);
    }

    // Removing all allowed files must not silently revert to all sessions.
    p.state.include_session_logs = true;
    p.state.selected_session_log_paths = vec!["no-longer-available.log".into()];
    p.state.include_app_logs = false;
    p.state.include_crash_logs = false;
    p.state.include_crash_dumps = true;
    let blocked = temp.path().join("blocked.zip");
    p.state.export_offline_zip(&environment(), &blocked);
    assert!(!blocked.exists());
    p.state.include_crash_dumps = false;
    p.state.export_offline_zip(&environment(), &blocked);
    let (files, md, _) = inspect_zip(&fs::read(blocked).unwrap());
    assert!(files.is_empty() && md.contains("[ ] 运行") && md.contains("[ ] 崩溃"));
    assert!(!md.contains("APP_A_END") && !md.contains("CRASH_A_END"));
}

#[test]
fn five_categories_on_loopback_use_public_feedback_only() {
    let temp = tempfile::tempdir().unwrap();
    let mut p = Panel::new(temp.path());
    for &(category, label) in FEEDBACK_CATEGORIES {
        seed(&mut p.state);
        p.tab(1);
        p.press(label);
        assert_eq!(p.state.fb_category, category);
        let with_env = category == FeedbackCategory::PerformanceIssue;
        p.state.fb_include_env = with_env;
        p.state.fb_title = format!("{label}样例乙B");
        if category == FeedbackCategory::Other {
            p.state.fb_desc.clear();
            p.state.fb_expected.clear();
        }
        let md = p.copy("复制 Markdown");
        assert_eq!(md.matches("样例乙B").count(), 1);
        let (request, reply) = begin(&mut p, 1);
        finish(&mut p, reply, 201);
        let start = request.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
        let json: serde_json::Value = serde_json::from_slice(&request[start..]).unwrap();
        assert_eq!(json["category"], format!("{category:?}"));
        assert_eq!(json["categoryLabel"], label);
        assert_eq!(json["includeEnvironmentInfo"], with_env);
        assert_eq!(json["osVersion"], if with_env { "Offline OS" } else { "" });
        assert!(!json["markdown"].as_str().unwrap().contains("样例乙B"));
        assert_eq!(
            json["markdown"].as_str().unwrap().contains("运行环境"),
            with_env
        );
        assert!(!json.to_string().contains("甲A") && !json.to_string().contains("A桨"));
        assert!(!p.state.log_title.is_empty() && p.state.fb_title.is_empty());
        save_sample(&format!("feedback-{category:?}"), &request);
    }
}

#[cfg(windows)]
#[test]
fn separate_process_restore_and_clear() {
    use std::os::windows::process::CommandExt;
    const KEY: &str = "SERIALTOOL_CHILD_TEST_DRAFT_DIR";
    if let Some(root) = std::env::var_os(KEY) {
        let root = PathBuf::from(root);
        assert!(root.is_absolute() && root.starts_with(std::env::temp_dir()));
        let mut restored = state(&root);
        assert_eq!(restored.log_title, "甲A｜回放冻结");
        assert!(restored.log_desc.contains("复现"));
        assert_eq!(restored.fb_category, FeedbackCategory::PerformanceIssue);
        assert_eq!(restored.fb_title, "乙B｜导出配色");
        assert!(restored.fb_desc.contains("B帆") && restored.fb_expected.contains("B港"));
        assert!(!restored.include_app_logs && !restored.include_crash_logs);
        restored.log_title.clear();
        restored.log_desc.clear();
        restored.sync_drafts();
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    seed(&mut state(temp.path()));
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "support_flyout::tests::separate_process_restore_and_clear",
        ])
        .env(KEY, temp.path())
        .creation_flags(0x08000000)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    let persisted = state(temp.path());
    assert!(persisted.log_desc.is_empty() && persisted.log_title.is_empty());
    assert!(persisted.fb_desc.contains("B帆"));
}

#[test]
fn redaction_switch_and_archive_failure_respect_the_selected_privacy_scope() {
    let tmp = tempfile::tempdir().unwrap();
    let mut p = Panel::new(tmp.path());
    p.state.log_title = "示例 DEV-WORKSTATION".into();
    p.state.fb_title = "乙 DEV-WORKSTATION".into();
    for enabled in [true, false] {
        p.state.settings.prefer_redact_privacy = enabled;
        let md = p.copy("复制摘要");
        assert_eq!(md.contains("DEV-WORKSTATION"), !enabled);
        let file = tmp.path().join("private.zip");
        p.state.export_offline_zip(&environment(), &file);
        let (_, summary, _) = inspect_zip(&fs::read(file).unwrap());
        assert_eq!(summary.contains("DEV-WORKSTATION"), !enabled);
        p.tab(1);
        assert!(!p.copy("复制 Markdown").contains("DEV-WORKSTATION"));
        p.tab(0);
    }
    let (_, reply) = begin(&mut p, 0);
    finish(&mut p, reply, 202);
    assert!(!p.state.log_title.is_empty());
}

#[test]
fn old_shared_settings_and_separate_receivers_do_not_fall_back_to_each_other() {
    let tmp = tempfile::tempdir().unwrap();
    let mut panel = state(tmp.path());
    panel.settings = FeedbackSettingsData::from_json_str(r#"{"SubmissionEndpointUrl":null}"#).unwrap();
    panel.service_cfg.built_in_feedback_url = Some("http://127.0.0.1:2/serial-tool-feedback".into());
    assert_eq!(panel.endpoint_for_tab(0).unwrap(), "http://127.0.0.1:1");
    assert_eq!(panel.endpoint_for_tab(1).unwrap(), "http://127.0.0.1:2/serial-tool-feedback");
    panel.settings.submission_endpoint_url = Some("http://127.0.0.1:3/".into());
    for tab in 0..=1 {
        assert_eq!(panel.endpoint_for_tab(tab).unwrap(), "http://127.0.0.1:3");
    }
    panel.settings.submission_endpoint_url = Some("invalid".into());
    assert!(panel.endpoint_for_tab(0).is_none() && panel.endpoint_for_tab(1).is_none());
    panel.settings.submission_endpoint_url = None;
    panel.service_cfg.built_in_feedback_url = Some("invalid".into());
    assert!(panel.endpoint_for_tab(1).is_none());
    assert!(panel.endpoint_for_tab(0).is_some());
}

#[cfg(windows)]
#[test]
fn retry_remembers_only_unchanged_intent_even_across_restart() {
    let tmp = tempfile::tempdir().unwrap();
    let mut first = state(tmp.path());
    seed(&mut first);
    let id = first.feedback_request_id(&environment());
    drop(first);
    let mut restored = state(tmp.path());
    restored.log_desc.push('!');
    restored.sync_drafts();
    assert_eq!(restored.feedback_request_id(&environment()), id);
    restored.fb_include_env = true;
    let with_env = restored.feedback_request_id(&environment());
    assert_ne!(with_env, id);
    let mut restored = state(tmp.path());
    assert!(!restored.fb_include_env);
    let before = restored.feedback_request_id(&environment());
    assert_ne!(before, with_env);
    restored.fb_title.push('!');
    restored.sync_drafts();
    let changed = restored.feedback_request_id(&environment());
    assert_ne!(before, changed);
    restored.settings.submission_endpoint_url = Some("http://127.0.0.1:2".into());
    assert_ne!(restored.feedback_request_id(&environment()), changed);
}

// The Python integration fixture owns the only permitted port. Reader credentials
// stay in the fixture. No remote URL can be supplied to this test.
#[test]
#[ignore = "run server/vps-feedback/test_inbox.py --rust to start the isolated receiver"]
fn vps_feedback_loopback_only() {
    let port = std::env::var("SERIALTOOL_TEST_INBOX_PORT")
        .unwrap()
        .parse::<u16>()
        .unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let mut panel = Panel::new(tmp.path());
    panel.state.service_cfg.built_in_feedback_url =
        Some(format!("http://127.0.0.1:{port}/serial-tool-feedback"));
    panel.state.service_cfg.built_in_app_key = Some("synthetic-worker-key".into());
    panel.state.settings.submission_app_key = Some("synthetic-legacy-key".into());
    panel.tab(1);
    panel.state.trigger_health_check(&panel.ctx);
    let wait = |panel: &mut Panel| {
        let deadline = Instant::now() + TIMEOUT;
        while !panel.state.pump() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    wait(&mut panel);
    let health = panel.state.endpoint_test_msg.as_ref().unwrap();
    assert!(!health.1 && health.0.contains("serialtool-feedback"));
    for (i, &(category, _)) in FEEDBACK_CATEGORIES.iter().enumerate() {
        seed(&mut panel.state);
        panel.state.fb_category = category;
        panel.state.fb_include_env = i % 2 == 1;
        panel
            .state
            .fb_desc
            .push_str(" DEV-WORKSTATION 192.168.20.30");
        if i == 0 {
            panel.state.fb_title.clear();
            panel.state.fb_expected.clear();
            panel.state.fb_desc = r"打开 C:\Temp\demo.txt 后串口断开，发送键失效。".into();
        } else if i == 1 {
            panel.state.fb_desc = r"打开 C:\Temp\demo.txt 后 RX/TX 计数停止更新。".into();
        } else if i == 2 {
            panel.state.fb_desc = r"打开 D:\tmp\demo.txt 后点击发送/接收按钮会崩溃。".into();
        } else if i == 4 {
            // A custom alias with a leftover key. The receiver must see neither a
            // keyed request nor a log POST, even with no manual capability test.
            let alias = panel
                .state
                .service_cfg
                .built_in_feedback_url
                .take()
                .unwrap();
            panel.state.settings.submission_endpoint_url = Some(alias.clone());
            panel.state.endpoint_input = alias;
            panel.state.settings.submission_app_key = Some("synthetic-legacy-key".into());
            panel.state.trigger_submit_logs(&panel.ctx, environment());
            wait(&mut panel);
            assert!(
                panel
                    .state
                    .status_banner
                    .as_ref()
                    .unwrap()
                    .0
                    .contains("不支持")
            );
            assert!(!panel.state.log_desc.is_empty());
        }
        panel
            .state
            .trigger_submit_feedback(&panel.ctx, environment());
        wait(&mut panel);
        if i == 0 {
            // The harness simulates a lost response after the first commit.
            assert!(panel.state.status_banner.as_ref().unwrap().1);
            assert!(!panel.state.fb_desc.is_empty());
            let cfg = panel.state.service_cfg.clone();
            drop(panel);
            panel = Panel::new(tmp.path());
            panel.state.service_cfg = cfg;
            panel.tab(1);
            assert_eq!(
                panel.state.fb_desc,
                r"打开 C:\Temp\demo.txt 后串口断开，发送键失效。"
            );
            panel
                .state
                .trigger_submit_feedback(&panel.ctx, environment());
            wait(&mut panel);
        }
        assert!(!panel.state.status_banner.as_ref().unwrap().1);
        assert!(
            panel.state.fb_title.is_empty()
                && panel.state.fb_desc.is_empty()
                && !panel.state.log_title.is_empty()
        );
    }
}
