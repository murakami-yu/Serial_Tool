//! Interactive `SupportFlyout` — 1:1 port of v1.8.5 `SupportFlyout.xaml/.cs`.
//!
//! Features:
//! - Dual tabs: 「诊断日志」 & 「意见反馈」.
//! - Collapsible submission server drawer (`feedback_settings.json`, `/api/v1/health` probe, restore default).
//! - Separate checkboxes for app logs / crash logs / session logs / binary `.dmp` dumps:
//!   - `.dmp` defaults UNCHECKED with explicit red/amber non-redacted warning AND a separate explicit
//!     confirmation checkbox before dumps can be included in offline ZIP or direct upload!
//! - Live `PrivacyRedactor` preview, copy summary, open logs directory, offline `.zip` export,
//!   and Cloudflare Worker direct submission (`/api/v1/logs`, `/api/v1/feedback`).
//! - Unread crash detection & acknowledgment clearing the title-bar red dot badge.

use std::path::PathBuf;

use chrono::Utc;
use crossbeam_channel::{Receiver, Sender, bounded};
use egui::{
    Align, CornerRadius, FontFamily, FontId, Id, Layout, Margin, Order, Pos2, Rect, RichText,
    ScrollArea, Stroke, Ui, vec2,
};
use serialtool_core::config::FeedbackSettingsData;
use serialtool_core::diagnostics::{
    DiagnosticEndpointValidator, DiagnosticEnvironmentInfo, DiagnosticReportBuilder,
    DirectSubmissionResult, EndpointHealthResult, FeedbackCategory, FeedbackDraft,
    LogSubmissionDraft, PrivacyRedactionOptions,
};
use serialtool_platform::diagnostic_client::{
    DiagnosticLogInventory, DiagnosticServiceConfig, DiagnosticSupportService, UnreadCrashSummary,
};
use serialtool_ui::{
    Palette52, VectorIcon, icon_button, ios_switch, pill_badge, primary_button, segmented_control,
    subtle_button, tinted_button, idx,
};

const FEEDBACK_CATEGORIES: &[(FeedbackCategory, &str)] = &[
    (FeedbackCategory::FeatureSuggestion, "功能建议"),
    (FeedbackCategory::BugReport, "缺陷反馈"),
    (FeedbackCategory::UiUxImprovement, "体验优化"),
    (FeedbackCategory::PerformanceIssue, "性能问题"),
    (FeedbackCategory::Other, "其他"),
];

#[derive(Debug)]
enum SupportWorkerMsg {
    HealthDone(EndpointHealthResult),
    SubmitLogsDone(DirectSubmissionResult),
    SubmitFeedbackDone(DirectSubmissionResult),
}

/// Persistent & runtime state for `SupportFlyout`.
pub struct SupportFlyoutState {
    pub settings: FeedbackSettingsData,
    pub service_cfg: DiagnosticServiceConfig,
    pub current_version_label: String,
    pub active_tab: usize, // 0 = 诊断日志, 1 = 意见反馈
    pub server_config_open: bool,
    pub endpoint_input: String,
    pub endpoint_test_msg: Option<(String, bool)>,

    // Log inventory & unread crash status
    pub inventory: DiagnosticLogInventory,
    pub unread_crash: Option<UnreadCrashSummary>,

    // Tab 0: Diagnostic Log Submission Draft
    pub log_title: String,
    pub log_desc: String,
    pub log_repro: String,
    pub include_app_logs: bool,
    pub include_crash_logs: bool,
    pub include_session_logs: bool,
    pub include_crash_dumps: bool,      // MUST default false!
    pub confirm_unredacted_dumps: bool, // Separate explicit confirmation for .dmp!
    pub show_redaction_preview: bool,

    // Tab 1: Feedback Draft
    pub fb_category: FeedbackCategory,
    pub fb_title: String,
    pub fb_desc: String,
    pub fb_expected: String,
    pub fb_include_env: bool,

    // Async state & banner feedback
    pub busy_label: Option<String>,
    pub status_banner: Option<(String, bool)>,
    msg_tx: Sender<SupportWorkerMsg>,
    msg_rx: Receiver<SupportWorkerMsg>,
    pub last_flyout_rect: Option<Rect>,
}

impl SupportFlyoutState {
    #[must_use]
    pub fn new(
        settings: FeedbackSettingsData,
        service_cfg: DiagnosticServiceConfig,
        current_version_label: String,
    ) -> Self {
        let norm = settings.normalized();
        let endpoint_input = norm.submission_endpoint_url.clone().unwrap_or_default();
        let (inventory, unread_crash) = match DiagnosticSupportService::new(service_cfg.clone()) {
            Ok(svc) => {
                let inv = svc.scan_logs();
                let unread = svc.detect_unread_crash(&norm, Utc::now().timestamp());
                (inv, unread)
            }
            Err(_) => (
                DiagnosticLogInventory {
                    app_logs: Vec::new(),
                    crash_logs: Vec::new(),
                    crash_dumps: Vec::new(),
                    session_logs: Vec::new(),
                },
                None,
            ),
        };
        let (msg_tx, msg_rx) = bounded(16);
        Self {
            settings: norm,
            service_cfg,
            current_version_label,
            active_tab: 0,
            server_config_open: false,
            endpoint_input,
            endpoint_test_msg: None,
            inventory,
            unread_crash,
            log_title: String::new(),
            log_desc: String::new(),
            log_repro: String::new(),
            include_app_logs: true,
            include_crash_logs: true,
            include_session_logs: false,
            include_crash_dumps: false,
            confirm_unredacted_dumps: false,
            show_redaction_preview: false,
            fb_category: FeedbackCategory::FeatureSuggestion,
            fb_title: String::new(),
            fb_desc: String::new(),
            fb_expected: String::new(),
            fb_include_env: true,
            busy_label: None,
            status_banner: None,
            msg_tx,
            msg_rx,
            last_flyout_rect: None,
        }
    }

    pub fn refresh_inventory(&mut self) {
        if let Ok(svc) = DiagnosticSupportService::new(self.service_cfg.clone()) {
            self.inventory = svc.scan_logs();
            self.unread_crash = svc.detect_unread_crash(&self.settings, Utc::now().timestamp());
        }
    }

    #[must_use]
    pub fn has_unread_crash(&self) -> bool {
        self.unread_crash.is_some()
    }

    /// Acknowledge unread crashes so the title-bar red dot clears and persists `LastAcknowledgedCrashUtc`.
    pub fn acknowledge_crashes(&mut self) -> bool {
        if self.unread_crash.is_none() {
            return false;
        }
        self.settings.last_acknowledged_crash_utc = Some(Utc::now().to_rfc3339());
        self.unread_crash = None;
        true
    }

    #[must_use]
    pub fn effective_endpoint(&self) -> Option<String> {
        DiagnosticSupportService::new(self.service_cfg.clone())
            .ok()
            .and_then(|s| s.effective_endpoint(&self.settings))
    }

    #[must_use]
    pub fn build_log_draft(&self) -> LogSubmissionDraft {
        LogSubmissionDraft {
            title: self.log_title.clone(),
            problem_description: self.log_desc.clone(),
            reproduction_steps: self.log_repro.clone(),
            redact_privacy: self.settings.prefer_redact_privacy,
            include_app_logs: self.include_app_logs,
            include_crash_logs: self.include_crash_logs,
            // Enforce double-consent gate for unredacted binary .dmp files!
            include_crash_dumps: self.include_crash_dumps && self.confirm_unredacted_dumps,
            include_session_logs: self.include_session_logs,
            selected_session_log_paths: Vec::new(),
        }
    }

    #[must_use]
    pub fn build_feedback_draft(&self) -> FeedbackDraft {
        FeedbackDraft {
            category: self.fb_category,
            title: self.fb_title.clone(),
            description: self.fb_desc.clone(),
            expected_outcome: self.fb_expected.clone(),
            include_environment_info: self.fb_include_env,
        }
    }

    #[must_use]
    pub fn dumps_need_confirmation(&self) -> bool {
        self.include_crash_dumps && !self.confirm_unredacted_dumps
    }

    pub fn trigger_health_check(&mut self, ctx: &egui::Context) {
        self.busy_label = Some("正在测试提交服务器连通性...".into());
        self.endpoint_test_msg = None;
        let cfg = self.service_cfg.clone();
        let settings = self.settings.clone();
        let cand = self.endpoint_input.trim().to_owned();
        let ver = self.current_version_label.clone();
        let tx = self.msg_tx.clone();
        let wake = ctx.clone();

        std::thread::Builder::new()
            .name("SupportHealthCheck".into())
            .spawn(move || {
                let res = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|e| format!("初始化运行时失败: {e}"))
                    .and_then(|rt| {
                        let svc = DiagnosticSupportService::new(cfg)?;
                        let cand_opt = if cand.is_empty() { None } else { Some(cand.as_str()) };
                        Ok(rt.block_on(svc.test_endpoint(&settings, cand_opt, &ver)))
                    })
                    .unwrap_or_else(|e| EndpointHealthResult {
                        is_reachable: false,
                        service_name: None,
                        service_version: None,
                        max_upload_bytes: None,
                        message: e,
                    });
                let _ = tx.send(SupportWorkerMsg::HealthDone(res));
                wake.request_repaint();
            })
            .ok();
    }

    pub fn trigger_submit_logs(&mut self, ctx: &egui::Context, env: DiagnosticEnvironmentInfo) {
        if self.dumps_need_confirmation() {
            self.status_banner = Some((
                "您勾选了二进制内存转储 (.dmp)，请先勾选下方的「我已了解转储文件不会脱敏」确认项。".into(),
                true,
            ));
            return;
        }
        if self.effective_endpoint().is_none() {
            self.server_config_open = true;
            self.status_banner = Some((
                "尚未配置提交服务器地址，请先填写服务器地址或使用「离线导出 ZIP」。".into(),
                true,
            ));
            return;
        }

        self.busy_label = Some("正在脱敏打包并上传诊断日志...".into());
        self.status_banner = None;
        let cfg = self.service_cfg.clone();
        let settings = self.settings.clone();
        let draft = self.build_log_draft();
        let tx = self.msg_tx.clone();
        let wake = ctx.clone();

        std::thread::Builder::new()
            .name("SupportLogUpload".into())
            .spawn(move || {
                let res = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|e| format!("初始化运行时失败: {e}"))
                    .and_then(|rt| {
                        let svc = DiagnosticSupportService::new(cfg)?;
                        Ok(rt.block_on(svc.submit_logs_direct(&settings, &draft, &env)))
                    })
                    .unwrap_or_else(|e| DirectSubmissionResult {
                        success: false,
                        submission_id: None,
                        issue_number: None,
                        bundle_uploaded: false,
                        http_status_code: 0,
                        message: e,
                        error_detail: None,
                    });
                let _ = tx.send(SupportWorkerMsg::SubmitLogsDone(res));
                wake.request_repaint();
            })
            .ok();
    }

    pub fn trigger_submit_feedback(&mut self, ctx: &egui::Context, env: DiagnosticEnvironmentInfo) {
        if self.effective_endpoint().is_none() {
            self.server_config_open = true;
            self.status_banner = Some((
                "尚未配置提交服务器地址，请先配置服务器或点击「复制 Markdown」。".into(),
                true,
            ));
            return;
        }
        self.busy_label = Some("正在提交意见反馈...".into());
        self.status_banner = None;
        let cfg = self.service_cfg.clone();
        let settings = self.settings.clone();
        let draft = self.build_feedback_draft();
        let tx = self.msg_tx.clone();
        let wake = ctx.clone();

        std::thread::Builder::new()
            .name("SupportFeedbackUpload".into())
            .spawn(move || {
                let res = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|e| format!("初始化运行时失败: {e}"))
                    .and_then(|rt| {
                        let svc = DiagnosticSupportService::new(cfg)?;
                        Ok(rt.block_on(svc.submit_feedback_direct(&settings, &draft, &env)))
                    })
                    .unwrap_or_else(|e| DirectSubmissionResult {
                        success: false,
                        submission_id: None,
                        issue_number: None,
                        bundle_uploaded: false,
                        http_status_code: 0,
                        message: e,
                        error_detail: None,
                    });
                let _ = tx.send(SupportWorkerMsg::SubmitFeedbackDone(res));
                wake.request_repaint();
            })
            .ok();
    }

    /// Export sanitized diagnostic `.zip` offline to `zip_path`.
    pub fn export_offline_zip(
        &mut self,
        env: &DiagnosticEnvironmentInfo,
        zip_path: &PathBuf,
    ) {
        if self.dumps_need_confirmation() {
            self.status_banner = Some((
                "请先勾选「我已了解转储文件不会脱敏」确认项再导出含 .dmp 的诊断包。".into(),
                true,
            ));
            return;
        }
        match DiagnosticSupportService::new(self.service_cfg.clone()) {
            Ok(svc) => {
                let draft = self.build_log_draft();
                let res = svc.export_diagnostic_zip(&draft, env, zip_path);
                if res.success {
                    self.status_banner = Some((
                        format!(
                            "已导出离线诊断包（{} 个文件，脱敏 {} 处）：{}",
                            res.packaged_file_count,
                            res.redaction_count,
                            zip_path.display()
                        ),
                        false,
                    ));
                } else {
                    self.status_banner = Some((
                        res.error_message.unwrap_or_else(|| "导出失败".into()),
                        true,
                    ));
                }
            }
            Err(err) => self.status_banner = Some((err, true)),
        }
    }

    pub fn pump(&mut self) -> bool {
        let mut any = false;
        while let Ok(msg) = self.msg_rx.try_recv() {
            any = true;
            self.busy_label = None;
            match msg {
                SupportWorkerMsg::HealthDone(h) => {
                    self.endpoint_test_msg = Some((h.message, !h.is_reachable));
                }
                SupportWorkerMsg::SubmitLogsDone(res) => {
                    self.status_banner = Some((res.message, !res.success));
                    if res.success {
                        self.log_title.clear();
                        self.log_desc.clear();
                        self.log_repro.clear();
                    }
                }
                SupportWorkerMsg::SubmitFeedbackDone(res) => {
                    self.status_banner = Some((res.message, !res.success));
                    if res.success {
                        self.fb_title.clear();
                        self.fb_desc.clear();
                        self.fb_expected.clear();
                    }
                }
            }
        }
        any
    }
}

/// Output actions emitted by `draw_support_flyout`.
#[derive(Debug, Clone, Default)]
pub struct SupportFlyoutOutput {
    pub settings_changed: bool,
    pub open_logs_dir: bool,
    pub export_zip_requested: bool,
    pub submit_logs_requested: bool,
    pub submit_feedback_requested: bool,
    pub test_health_requested: bool,
    pub close_requested: bool,
}

/// Draw the anchored `SupportFlyout` popup.
pub fn draw_support_flyout(
    ctx: &egui::Context,
    palette: &Palette52,
    state: &mut SupportFlyoutState,
    env: &DiagnosticEnvironmentInfo,
) -> SupportFlyoutOutput {
    let mut out = SupportFlyoutOutput::default();
    let screen = ctx.content_rect();
    let w = 452.0_f32.min((screen.width() - 24.0).max(340.0));
    let x = (screen.right() - w - 58.0).max(12.0);
    let y = 46.0;

    let area_resp = egui::Area::new(Id::NULL.with("support_flyout_area"))
        .order(Order::Foreground)
        .fade_in(false)
        .fixed_pos(Pos2::new(x, y))
        .show(ctx, |ui| {
            ui.style_mut().text_styles.insert(
                egui::TextStyle::Body,
                FontId::new(13.0, FontFamily::Proportional),
            );
            egui::Frame::new()
                .fill(palette.color32(idx::POP_BG))
                .stroke(Stroke::new(1.0, palette.color32(idx::BORDER)))
                .corner_radius(CornerRadius::same(16))
                .inner_margin(Margin::same(14))
                .shadow(ui.style().visuals.popup_shadow)
                .show(ui, |ui| {
                    ui.set_width(w - 28.0);
                    let max_h = (screen.height() - 78.0).max(400.0);
                    ui.set_max_height(max_h);

                    // Top bar
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("反馈与诊断日志")
                                .size(13.5)
                                .strong()
                                .color(palette.color32(idx::TEXT)),
                        );
                        pill_badge(
                            ui,
                            &format!("v{}", state.current_version_label),
                            palette.color32(idx::FILL),
                            palette.color32(idx::MUTED),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if icon_button(ui, palette, VectorIcon::Close, "关闭 (Esc)", false, false)
                                .clicked()
                            {
                                out.close_requested = true;
                            }
                            if subtle_button(
                                ui,
                                palette,
                                if state.server_config_open { "收起服务器" } else { "服务器设置" },
                                vec2(74.0, 24.0),
                            )
                            .clicked()
                            {
                                state.server_config_open = !state.server_config_open;
                            }
                        });
                    });

                    // Collapsible server settings drawer
                    if state.server_config_open {
                        ui.add_space(6.0);
                        draw_server_config_drawer(ui, palette, state, &mut out);
                    }

                    ui.add_space(8.0);

                    // Dual tab switcher: 诊断日志 | 意见反馈
                    let tab_w = ((ui.available_width() - 10.0) * 0.5).max(120.0);
                    segmented_control(
                        ui,
                        palette,
                        "support_main_tab",
                        &["诊断日志", "意见反馈"],
                        &mut state.active_tab,
                        28.0,
                        tab_w,
                    );
                    ui.add_space(8.0);

                    ScrollArea::vertical()
                        .id_salt("support_body_scroll")
                        .max_height((max_h - 140.0).max(200.0))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            if state.active_tab == 0 {
                                draw_logs_tab(ui, palette, state, env, &mut out);
                            } else {
                                draw_feedback_tab(ui, palette, state, env, &mut out);
                            }
                        });

                    // Busy or status banner
                    if let Some(ref busy) = state.busy_label {
                        ui.add_space(6.0);
                        ui.label(RichText::new(busy).size(11.5).color(palette.color32(idx::TINT_TEXT)));
                    } else if let Some((ref msg, is_err)) = state.status_banner {
                        ui.add_space(6.0);
                        egui::Frame::new()
                            .fill(palette.color32(if is_err { idx::DANGER_BG } else { idx::OK_BG }))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::symmetric(8, 5))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(
                                    RichText::new(msg)
                                        .size(11.5)
                                        .color(palette.color32(if is_err { idx::ERR } else { idx::OK })),
                                );
                            });
                    }
                });
        });

    state.last_flyout_rect = Some(area_resp.response.rect);
    out
}

fn draw_server_config_drawer(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut SupportFlyoutState,
    out: &mut SupportFlyoutOutput,
) {
    let eff = state.effective_endpoint();
    palette.subcard_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(RichText::new("提交服务器地址").size(11.5).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (txt, bg, fg) = if eff.is_some() {
                    ("已配置", palette.color32(idx::OK_BG), palette.color32(idx::OK))
                } else {
                    ("未配置", palette.color32(idx::WARN_BG), palette.color32(idx::WARN))
                };
                pill_badge(ui, txt, bg, fg);
            });
        });
        ui.add_space(4.0);
        ui.add(
            egui::TextEdit::singleline(&mut state.endpoint_input)
                .desired_width(ui.available_width())
                .hint_text("https://serialtool-intake.cor2m4tes.workers.dev"),
        );
        ui.add_space(5.0);
        ui.horizontal(|ui| {
            if tinted_button(ui, palette, "保存", vec2(54.0, 24.0)).clicked() {
                let trimmed = state.endpoint_input.trim();
                if trimmed.is_empty() {
                    state.settings.submission_endpoint_url = None;
                    state.endpoint_test_msg = Some(("已清除自定义地址，恢复默认策略".into(), false));
                    out.settings_changed = true;
                } else {
                    match DiagnosticEndpointValidator::try_normalize(Some(trimmed)) {
                        Ok(norm) => {
                            state.endpoint_input = norm.clone();
                            state.settings.submission_endpoint_url = Some(norm);
                            state.endpoint_test_msg = Some(("已保存提交服务器地址".into(), false));
                            out.settings_changed = true;
                        }
                        Err(err) => {
                            state.endpoint_test_msg = Some((err, true));
                        }
                    }
                }
            }
            if subtle_button(ui, palette, "测试连接", vec2(68.0, 24.0)).clicked() {
                out.test_health_requested = true;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if subtle_button(ui, palette, "恢复默认", vec2(66.0, 24.0)).clicked() {
                    state.endpoint_input.clear();
                    state.settings.submission_endpoint_url = None;
                    state.settings.submission_app_key = None;
                    state.endpoint_test_msg = Some(("已恢复内置默认提交服务器配置".into(), false));
                    out.settings_changed = true;
                }
            });
        });
        if let Some((ref msg, is_err)) = state.endpoint_test_msg {
            ui.add_space(4.0);
            ui.label(
                RichText::new(msg)
                    .size(11.0)
                    .color(palette.color32(if is_err { idx::ERR } else { idx::OK })),
            );
        }
    });
}

fn draw_logs_tab(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut SupportFlyoutState,
    env: &DiagnosticEnvironmentInfo,
    out: &mut SupportFlyoutOutput,
) {
    // Unread crash highlight banner
    if let Some(ref uc) = state.unread_crash.clone() {
        egui::Frame::new()
            .fill(palette.color32(idx::DANGER_BG))
            .stroke(Stroke::new(0.8, palette.color32(idx::ERR)))
            .corner_radius(CornerRadius::same(9))
            .inner_margin(Margin::symmetric(10, 7))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "检测到 {} 份未读崩溃报告（最新：{}）",
                            uc.crash_count, uc.latest_crash_file_name
                        ))
                        .size(11.5)
                        .strong()
                        .color(palette.color32(idx::ERR)),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if subtle_button(ui, palette, "标为已读", vec2(66.0, 22.0)).clicked()
                            && state.acknowledge_crashes()
                        {
                            out.settings_changed = true;
                        }
                    });
                });
            });
        ui.add_space(6.0);
    }

    // Separate file-type checkboxes
    palette.subcard_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new("选择包含的诊断文件").size(12.0).strong());
        ui.add_space(4.0);
        ui.checkbox(
            &mut state.include_app_logs,
            format!("运行日志 app_*.log（{} 个）", state.inventory.app_logs.len()),
        );
        ui.checkbox(
            &mut state.include_crash_logs,
            format!("崩溃报告 crash_*.log（{} 个）", state.inventory.crash_logs.len()),
        );
        ui.checkbox(
            &mut state.include_session_logs,
            format!("串口/终端会话日志（{} 个，默认不勾选）", state.inventory.session_logs.len()),
        );
        if ui
            .checkbox(
                &mut state.include_crash_dumps,
                format!(
                    "二进制内存转储 .dmp（{} 个，默认不勾选）",
                    state.inventory.crash_dumps.len()
                ),
            )
            .changed()
            && !state.include_crash_dumps
        {
            state.confirm_unredacted_dumps = false;
        }

        // Explicit unredacted binary dump warning + separate confirmation checkbox!
        if state.include_crash_dumps {
            ui.add_space(4.0);
            egui::Frame::new()
                .fill(palette.color32(idx::DANGER_BG))
                .stroke(Stroke::new(0.8, palette.color32(idx::ERR)))
                .corner_radius(CornerRadius::same(7))
                .inner_margin(Margin::symmetric(8, 6))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new(
                            "[隐私提醒] 二进制 .dmp 内存转储文件无法执行文本隐私脱敏，可能包含内存中的密码、SSH 私钥或串口原始报文！",
                        )
                        .size(11.0)
                        .color(palette.color32(idx::ERR)),
                    );
                    ui.checkbox(
                        &mut state.confirm_unredacted_dumps,
                        RichText::new("我已了解 .dmp 不会脱敏，确认附带上传/导出")
                            .size(11.5)
                            .strong(),
                    );
                });
        }

        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("自动隐私脱敏（路径/IP/凭据/探针序列号）").size(11.5));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ios_switch(ui, palette, &mut state.settings.prefer_redact_privacy).changed() {
                    out.settings_changed = true;
                }
            });
        });
    });

    ui.add_space(6.0);
    ui.label(RichText::new("问题描述（可选）").size(11.5).color(palette.color32(idx::MUTED)));
    ui.add(
        egui::TextEdit::multiline(&mut state.log_desc)
            .desired_width(ui.available_width())
            .desired_rows(3)
            .hint_text("简要描述触发步骤、连接的设备型号或异常现象..."),
    );

    // Live redaction preview toggle
    ui.add_space(6.0);
    let draft = state.build_log_draft();
    let opts = PrivacyRedactionOptions::default();
    let (preview_md, redact_cnt) = DiagnosticReportBuilder::build_log_submission_markdown(
        &draft,
        env,
        None,
        None,
        None,
        Some(&opts),
    );
    ui.horizontal(|ui| {
        if subtle_button(
            ui,
            palette,
            if state.show_redaction_preview { "收起脱敏预览" } else { "查看实时脱敏预览" },
            vec2(120.0, 24.0),
        )
        .clicked()
        {
            state.show_redaction_preview = !state.show_redaction_preview;
        }
        pill_badge(
            ui,
            &format!("已脱敏 {redact_cnt} 处"),
            palette.color32(idx::TINT_BG),
            palette.color32(idx::TINT_TEXT),
        );
    });
    if state.show_redaction_preview {
        ui.add_space(4.0);
        egui::Frame::new()
            .fill(palette.color32(idx::INPUT_BG))
            .stroke(Stroke::new(0.8, palette.color32(idx::SEPARATOR)))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::same(8))
            .show(ui, |ui| {
                ScrollArea::vertical()
                    .id_salt("support_redact_preview")
                    .max_height(110.0)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(&preview_md).monospace().size(11.0));
                    });
            });
    }

    ui.add_space(8.0);
    ui.horizontal_wrapped(|ui| {
        if subtle_button(ui, palette, "复制摘要", vec2(72.0, 27.0)).clicked() {
            ui.ctx().copy_text(preview_md);
            state.status_banner = Some(("已复制脱敏诊断摘要到剪贴板".into(), false));
        }
        if subtle_button(ui, palette, "打开日志目录", vec2(92.0, 27.0)).clicked() {
            out.open_logs_dir = true;
        }
        if tinted_button(ui, palette, "离线导出 ZIP", vec2(92.0, 27.0)).clicked() {
            out.export_zip_requested = true;
        }
        if primary_button(ui, palette, "直接提交", vec2(84.0, 27.0)).clicked() {
            out.submit_logs_requested = true;
        }
    });
}

fn draw_feedback_tab(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut SupportFlyoutState,
    env: &DiagnosticEnvironmentInfo,
    out: &mut SupportFlyoutOutput,
) {
    ui.label(RichText::new("反馈分类").size(11.5).color(palette.color32(idx::MUTED)));
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 5.0);
        for &(cat, label) in FEEDBACK_CATEGORIES {
            let active = state.fb_category == cat;
            let btn = egui::Button::new(RichText::new(label).size(11.5).color(if active {
                palette.color32(idx::TINT_TEXT)
            } else {
                palette.color32(idx::TEXT)
            }))
            .fill(if active {
                palette.color32(idx::TINT_BG)
            } else {
                palette.color32(idx::FILL)
            })
            .stroke(if active {
                Stroke::new(1.0, palette.color32(idx::ACCENT))
            } else {
                Stroke::NONE
            })
            .corner_radius(CornerRadius::same(12))
            .min_size(vec2(66.0, 24.0));
            if ui.add(btn).clicked() {
                state.fb_category = cat;
            }
        }
    });

    ui.add_space(8.0);
    ui.label(RichText::new("标题").size(11.5).color(palette.color32(idx::MUTED)));
    ui.add(
        egui::TextEdit::singleline(&mut state.fb_title)
            .desired_width(ui.available_width())
            .hint_text("一句话概括您的建议或问题"),
    );

    ui.add_space(6.0);
    ui.label(RichText::new("详细描述").size(11.5).color(palette.color32(idx::MUTED)));
    ui.add(
        egui::TextEdit::multiline(&mut state.fb_desc)
            .desired_width(ui.available_width())
            .desired_rows(3)
            .hint_text("请描述使用场景、遇到的问题或建议方案"),
    );

    ui.add_space(6.0);
    ui.label(RichText::new("期望结果（可选）").size(11.5).color(palette.color32(idx::MUTED)));
    ui.add(
        egui::TextEdit::singleline(&mut state.fb_expected)
            .desired_width(ui.available_width())
            .hint_text("希望软件如何响应或改进"),
    );

    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new("附带基础环境信息（版本号 / 系统版本 / 性能档位）").size(11.5));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ios_switch(ui, palette, &mut state.fb_include_env);
        });
    });

    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if subtle_button(ui, palette, "复制 Markdown", vec2(104.0, 27.0)).clicked() {
            let draft = state.build_feedback_draft();
            let (md, _) = DiagnosticReportBuilder::build_feedback_markdown(
                &draft,
                env,
                Some(&PrivacyRedactionOptions::default()),
            );
            ui.ctx().copy_text(md);
            state.status_banner = Some(("已复制反馈 Markdown 到剪贴板".into(), false));
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if primary_button(ui, palette, "提交意见反馈", vec2(110.0, 27.0)).clicked() {
                out.submit_feedback_requested = true;
            }
        });
    });
}
