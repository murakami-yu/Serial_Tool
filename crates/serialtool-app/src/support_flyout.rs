//! Interactive `SupportFlyout` — 1:1 visual & functional port of v1.8.5 `Controls/SupportFlyout.xaml(.cs)`
//! matching `parity_audit/v185/10_support_flyout.png`.

use std::path::PathBuf;

use chrono::Utc;
use crossbeam_channel::{Receiver, Sender, bounded};
use egui::{
    Align, Align2, CornerRadius, FontFamily, FontId, Id, Layout, Margin, Order, Pos2, Rect,
    RichText, ScrollArea, Sense, Stroke, Ui, vec2,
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
    ButtonKind, IconId, Palette52, animate_directional_switch, animate_entrance,
    borderless_icon_btn, icon_text_button, idx, ios_switch_xs, paint_icon, pill_badge,
    rounded_checkbox, segmented_control_icons,
};

const FEEDBACK_CATEGORIES: &[(FeedbackCategory, &str)] = &[
    (FeedbackCategory::FeatureSuggestion, "功能建议"),
    (FeedbackCategory::BugReport, "缺陷反馈"),
    (FeedbackCategory::UiUxImprovement, "界面与体验"),
    (FeedbackCategory::PerformanceIssue, "性能优化"),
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
    pub active_tab: usize, // 0 = 提交日志, 1 = 意见反馈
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
    pub session_log_dir: String,
    pub session_log_is_default: bool,
    pub session_log_active: bool,
    pub copied_session_dir_until: Option<f64>,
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
            session_log_dir: String::new(),
            session_log_is_default: true,
            session_log_active: false,
            copied_session_dir_until: None,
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
        self.busy_label = Some("正在测试提交服务器连通性…".into());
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
                        let cand_opt = if cand.is_empty() {
                            None
                        } else {
                            Some(cand.as_str())
                        };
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
                "您勾选了二进制内存转储 (.dmp)，请先勾选下方的「我已了解转储文件不会脱敏」确认项。"
                    .into(),
                true,
            ));
            return;
        }
        if self.effective_endpoint().is_none() {
            self.server_config_open = true;
            self.status_banner = Some((
                "尚未配置提交服务器地址，请先填写服务器地址或使用「导出诊断包 (.zip)」。".into(),
                true,
            ));
            return;
        }

        self.busy_label = Some("正在脱敏打包并上传诊断日志…".into());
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
        self.busy_label = Some("正在提交意见反馈…".into());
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

    pub fn export_offline_zip(&mut self, env: &DiagnosticEnvironmentInfo, zip_path: &PathBuf) {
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
    pub open_session_log_dir: bool,
    pub export_zip_requested: bool,
    pub submit_logs_requested: bool,
    pub submit_feedback_requested: bool,
    pub test_health_requested: bool,
    pub close_requested: bool,
}

/// Draw the anchored 456px `SupportFlyout` matching `10_support_flyout.png` 1:1.
pub fn draw_support_flyout(
    ctx: &egui::Context,
    palette: &Palette52,
    state: &mut SupportFlyoutState,
    env: &DiagnosticEnvironmentInfo,
) -> SupportFlyoutOutput {
    let mut out = SupportFlyoutOutput::default();
    let screen = ctx.content_rect();
    let w = 456.0_f32.min((screen.width() - 24.0).max(340.0));
    let x = (screen.right() - w - 154.0).max(12.0);
    let y = 46.0;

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

    let (ent_op, ent_y) = animate_entrance(
        ctx,
        Id::NULL.with("support_flyout_entrance"),
        true,
        -6.0,
        0.14,
        0.16,
    );

    let area_resp = egui::Area::new(Id::NULL.with("support_flyout_area"))
        .order(Order::Foreground)
        .fade_in(false)
        .fixed_pos(Pos2::new(x, y + ent_y))
        .show(ctx, |ui| {
            ui.multiply_opacity(ent_op);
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
                    let inner_w = w - 28.0;
                    ui.set_width(inner_w);
                    let max_h = (screen.height() - 78.0).max(400.0);
                    ui.set_max_height(max_h);

                    // Top bar: blue `IconId::Feedback` + `反馈与诊断日志` + `v1.9.0` | right `IconId::Server` + `IconId::Xmark`
                    ui.horizontal(|ui| {
                        let (ir, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                        paint_icon(
                            ui,
                            ir.center(),
                            15.5,
                            IconId::Feedback,
                            palette.color32(idx::TINT_TEXT),
                        );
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
                            ui.spacing_mut().item_spacing.x = 2.0;
                            if borderless_icon_btn(
                                ui,
                                palette,
                                IconId::Xmark,
                                26.0,
                                12.0,
                                "关闭 (Esc)",
                                false,
                                false,
                            )
                            .clicked()
                            {
                                out.close_requested = true;
                            }
                            if borderless_icon_btn(
                                ui,
                                palette,
                                IconId::Server,
                                26.0,
                                13.5,
                                "提交服务器设置",
                                state.server_config_open,
                                false,
                            )
                            .clicked()
                            {
                                state.server_config_open = !state.server_config_open;
                            }
                        });
                    });

                    // Collapsible server settings drawer
                    if state.server_config_open {
                        ui.add_space(7.0);
                        draw_server_config_drawer(ui, palette, state, &mut out);
                    }

                    ui.add_space(9.0);

                    // Dual tab switcher with exact icons (`提交日志` | `意见反馈`)
                    let tab_w = ((inner_w - 6.0) * 0.5).max(120.0);
                    segmented_control_icons(
                        ui,
                        palette,
                        "support_main_tab",
                        &[
                            (Some(IconId::Log), "提交日志"),
                            (Some(IconId::PaperPlane), "意见反馈"),
                        ],
                        &mut state.active_tab,
                        30.0,
                        tab_w,
                        true,
                    );
                    ui.add_space(9.0);

                    // Scrollable body
                    let footer_reserve = if state.active_tab == 0 { 104.0 } else { 58.0 };
                    ScrollArea::vertical()
                        .id_salt("support_body_scroll")
                        .max_height((max_h - footer_reserve - 88.0).max(200.0))
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            let (_tab_dx, tab_op, _) = animate_directional_switch(
                                ui.ctx(),
                                Id::NULL.with("support_tab_transition"),
                                state.active_tab,
                                20.0,
                                0.18,
                                0.16,
                            );
                            ui.multiply_opacity(tab_op);
                            if state.active_tab == 0 {
                                draw_logs_tab(ui, palette, state, &preview_md, redact_cnt, &mut out);
                            } else {
                                draw_feedback_tab(ui, palette, state);
                            }
                        });

                    // Inline busy or result status banner
                    if let Some(ref busy) = state.busy_label {
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(busy)
                                .size(11.5)
                                .color(palette.color32(idx::TINT_TEXT)),
                        );
                    } else if let Some((ref msg, is_err)) = state.status_banner {
                        ui.add_space(6.0);
                        egui::Frame::new()
                            .fill(palette.color32(if is_err {
                                idx::DANGER_BG
                            } else {
                                idx::OK_BG
                            }))
                            .corner_radius(CornerRadius::same(9))
                            .inner_margin(Margin::symmetric(9, 6))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    let (ir, _) =
                                        ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                                    paint_icon(
                                        ui,
                                        ir.center(),
                                        13.5,
                                        if is_err {
                                            IconId::Warn
                                        } else {
                                            IconId::CheckCircle
                                        },
                                        palette.color32(if is_err { idx::ERR } else { idx::OK }),
                                    );
                                    ui.label(
                                        RichText::new(msg).size(11.5).color(if is_err {
                                            palette.color32(idx::ERR)
                                        } else {
                                            palette.ok_text_color()
                                        }),
                                    );
                                });
                            });
                    }

                    // Fixed bottom divider & action footer matching `10_support_flyout.png` 1:1
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(7.0);

                    if state.active_tab == 0 {
                        // Row 1: Secondary ghost links (`复制摘要` | `打开日志目录`)
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            if icon_text_button(
                                ui,
                                palette,
                                ButtonKind::Ghost,
                                Some(IconId::Copy),
                                "复制摘要",
                                vec2(82.0, 26.0),
                            )
                            .clicked()
                            {
                                ui.ctx().copy_text(preview_md.clone());
                                state.status_banner =
                                    Some(("已复制脱敏诊断摘要到剪贴板".into(), false));
                            }
                            if icon_text_button(
                                ui,
                                palette,
                                ButtonKind::Ghost,
                                Some(IconId::Folder),
                                "打开日志目录",
                                vec2(104.0, 26.0),
                            )
                            .clicked()
                            {
                                out.open_logs_dir = true;
                            }
                        });
                        ui.add_space(6.0);
                        // Row 2: 50/50 split (`导出诊断包 (.zip)` Subtle | `一键提交日志` Primary)
                        let half_w = ((inner_w - 8.0) * 0.5).max(120.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            if icon_text_button(
                                ui,
                                palette,
                                ButtonKind::Subtle,
                                Some(IconId::Export),
                                "导出诊断包 (.zip)",
                                vec2(half_w, 32.0),
                            )
                            .clicked()
                            {
                                out.export_zip_requested = true;
                            }
                            if icon_text_button(
                                ui,
                                palette,
                                ButtonKind::Primary,
                                Some(IconId::PaperPlane),
                                "一键提交日志",
                                vec2(half_w, 32.0),
                            )
                            .clicked()
                            {
                                out.submit_logs_requested = true;
                            }
                        });
                    } else {
                        ui.horizontal(|ui| {
                            if icon_text_button(
                                ui,
                                palette,
                                ButtonKind::Ghost,
                                Some(IconId::Copy),
                                "复制 Markdown",
                                vec2(118.0, 30.0),
                            )
                            .clicked()
                            {
                                let fb_draft = state.build_feedback_draft();
                                let (md, _) = DiagnosticReportBuilder::build_feedback_markdown(
                                    &fb_draft,
                                    env,
                                    Some(&PrivacyRedactionOptions::default()),
                                );
                                ui.ctx().copy_text(md);
                                state.status_banner =
                                    Some(("已复制反馈 Markdown 到剪贴板".into(), false));
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if icon_text_button(
                                    ui,
                                    palette,
                                    ButtonKind::Primary,
                                    Some(IconId::PaperPlane),
                                    "提交反馈",
                                    vec2(108.0, 31.0),
                                )
                                .clicked()
                                {
                                    out.submit_feedback_requested = true;
                                }
                            });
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
    palette
        .subcard_frame()
        .inner_margin(Margin::symmetric(11, 9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new("提交服务器地址").size(11.5).strong());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let (txt, bg, fg) = if eff.is_some() {
                        ("已配置直传", palette.color32(idx::OK_BG), palette.ok_text_color())
                    } else {
                        ("未配置提交服务器", palette.color32(idx::WARN_BG), palette.color32(idx::WARN))
                    };
                    pill_badge(ui, txt, bg, fg);
                });
            });
            ui.add_space(5.0);
            ui.add_sized(
                vec2(ui.available_width(), 28.0),
                egui::TextEdit::singleline(&mut state.endpoint_input)
                    .align(Align2::LEFT_CENTER)
                    .hint_text("https://serialtool-intake.cor2m4tes.workers.dev"),
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if icon_text_button(ui, palette, ButtonKind::Tinted, None, "保存", vec2(54.0, 25.0))
                    .clicked()
                {
                    let trimmed = state.endpoint_input.trim();
                    if trimmed.is_empty() {
                        state.settings.submission_endpoint_url = None;
                        state.endpoint_test_msg =
                            Some(("已清除自定义地址，恢复默认策略".into(), false));
                        out.settings_changed = true;
                    } else {
                        match DiagnosticEndpointValidator::try_normalize(Some(trimmed)) {
                            Ok(norm) => {
                                state.endpoint_input = norm.clone();
                                state.settings.submission_endpoint_url = Some(norm);
                                state.endpoint_test_msg =
                                    Some(("已保存提交服务器地址".into(), false));
                                out.settings_changed = true;
                            }
                            Err(err) => {
                                state.endpoint_test_msg = Some((err, true));
                            }
                        }
                    }
                }
                if icon_text_button(
                    ui,
                    palette,
                    ButtonKind::Subtle,
                    None,
                    "测试连接",
                    vec2(68.0, 25.0),
                )
                .clicked()
                {
                    out.test_health_requested = true;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if icon_text_button(
                        ui,
                        palette,
                        ButtonKind::Ghost,
                        None,
                        "恢复默认",
                        vec2(64.0, 25.0),
                    )
                    .clicked()
                    {
                        state.endpoint_input.clear();
                        state.settings.submission_endpoint_url = None;
                        state.settings.submission_app_key = None;
                        state.endpoint_test_msg =
                            Some(("已恢复内置默认提交服务器配置".into(), false));
                        out.settings_changed = true;
                    }
                });
            });
            if let Some((ref msg, is_err)) = state.endpoint_test_msg {
                ui.add_space(5.0);
                ui.label(
                    RichText::new(msg).size(11.0).color(if is_err {
                        palette.color32(idx::ERR)
                    } else {
                        palette.ok_text_color()
                    }),
                );
            }
            ui.add_space(4.0);
            ui.label(
                RichText::new(
                    "配置 Cloudflare Workers 中转地址后即可免登录一键直传；断网时仍可使用下方离线导出。",
                )
                .size(10.8)
                .color(palette.color32(idx::MUTED)),
            );
        });
}

fn draw_logs_tab(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut SupportFlyoutState,
    preview_md: &str,
    redact_cnt: usize,
    out: &mut SupportFlyoutOutput,
) {
    // Conditional unread crash banner
    if let Some(ref uc) = state.unread_crash.clone() {
        egui::Frame::new()
            .fill(palette.color32(idx::WARN_BG))
            .stroke(Stroke::new(0.8, palette.color32(idx::WARN)))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let (ir, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                    paint_icon(
                        ui,
                        ir.center(),
                        15.0,
                        IconId::Warn,
                        palette.color32(idx::WARN),
                    );
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new(format!(
                                "检测到上次异常/卡顿日志（{} 份）",
                                uc.crash_count
                            ))
                            .size(12.0)
                            .strong()
                            .color(palette.color32(idx::WARN)),
                        );
                        ui.label(
                            RichText::new("已默认勾选崩溃日志，可一键直接提交或离线导出诊断包排查")
                                .size(11.0)
                                .color(palette.color32(idx::MUTED)),
                        );
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icon_text_button(
                            ui,
                            palette,
                            ButtonKind::Subtle,
                            None,
                            "知道了",
                            vec2(54.0, 24.0),
                        )
                        .clicked()
                            && state.acknowledge_crashes()
                        {
                            out.settings_changed = true;
                        }
                    });
                });
            });
        ui.add_space(8.0);
    }

    // 问题标题
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("问题标题")
                .size(11.5)
                .strong()
                .color(palette.color32(idx::MUTED)),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new("选填，留空将自动生成摘要标题")
                    .size(10.5)
                    .color(palette.color32(idx::MUTED)),
            );
        });
    });
    ui.add_space(3.0);
    ui.add_sized(
        vec2(ui.available_width(), 30.0),
        egui::TextEdit::singleline(&mut state.log_title)
            .align(Align2::LEFT_CENTER)
            .margin(Margin::symmetric(9, 4))
            .hint_text("例如：高频接收时切换 HEX 模式偶发卡顿"),
    );

    ui.add_space(8.0);
    ui.label(
        RichText::new("问题描述与复现步骤")
            .size(11.5)
            .strong()
            .color(palette.color32(idx::MUTED)),
    );
    ui.add_space(3.0);
    ui.add(
        egui::TextEdit::multiline(&mut state.log_desc)
            .desired_width(ui.available_width())
            .desired_rows(3)
            .margin(Margin::symmetric(9, 7))
            .hint_text("描述遇到的现象、触发条件与复现步骤（例如：1. 打开 COM3 115200bps；2. 开启接收过滤后…）"),
    );

    ui.add_space(9.0);

    // 诊断日志范围与隐私 SubCard (`10_support_flyout.png`)
    let (app_n, app_sz) = sum_files(&state.inventory.app_logs);
    let (crash_n, crash_sz) = sum_files(&state.inventory.crash_logs);
    let (dmp_n, dmp_sz) = sum_files(&state.inventory.crash_dumps);
    let (sess_n, sess_sz) = sum_files(&state.inventory.session_logs);

    let mut sel_files = 0usize;
    let mut sel_bytes = 0u64;
    if state.include_app_logs {
        sel_files += app_n;
        sel_bytes += app_sz;
    }
    if state.include_crash_logs {
        sel_files += crash_n;
        sel_bytes += crash_sz;
    }
    if state.include_crash_dumps && state.confirm_unredacted_dumps {
        sel_files += dmp_n;
        sel_bytes += dmp_sz;
    }
    if state.include_session_logs {
        sel_files += sess_n;
        sel_bytes += sess_sz;
    }

    palette
        .subcard_frame()
        .inner_margin(Margin::symmetric(11, 9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("诊断日志范围与隐私")
                        .size(11.5)
                        .strong()
                        .color(palette.color32(idx::TEXT)),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if icon_text_button(
                        ui,
                        palette,
                        ButtonKind::Ghost,
                        Some(IconId::Refresh),
                        "刷新",
                        vec2(54.0, 22.0),
                    )
                    .clicked()
                    {
                        state.refresh_inventory();
                    }
                });
            });
            ui.add_space(5.0);

            draw_log_scope_row(
                ui,
                palette,
                &mut state.include_app_logs,
                true,
                "运行日志 (AppLog)",
                format_count_size(app_n, app_sz, "暂无运行日志"),
            );
            draw_log_scope_row(
                ui,
                palette,
                &mut state.include_crash_logs,
                true,
                "崩溃与卡顿日志 (CrashLogger)",
                format_count_size(crash_n, crash_sz, "暂无崩溃记录"),
            );
            let dmp_enabled = dmp_n > 0 || state.include_crash_dumps;
            let dmp_changed = draw_log_scope_row(
                ui,
                palette,
                &mut state.include_crash_dumps,
                dmp_enabled,
                "内存转储 (.dmp)",
                format_count_size(dmp_n, dmp_sz, "暂无转储"),
            );
            if dmp_changed && !state.include_crash_dumps {
                state.confirm_unredacted_dumps = false;
            }

            // Explicit double-consent warning when .dmp is checked!
            if state.include_crash_dumps {
                ui.add_space(4.0);
                egui::Frame::new()
                    .fill(palette.color32(idx::DANGER_BG))
                    .stroke(Stroke::new(0.8, palette.color32(idx::ERR)))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::symmetric(8, 6))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            RichText::new(
                                "二进制 .dmp 内存转储文件无法执行文本隐私脱敏，可能包含内存中的密码、SSH 私钥或原始串口报文！",
                            )
                            .size(11.0)
                            .color(palette.color32(idx::ERR)),
                        );
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            rounded_checkbox(ui, palette, &mut state.confirm_unredacted_dumps);
                            ui.label(
                                RichText::new("我已了解 .dmp 不会脱敏，确认附带上传/导出")
                                    .size(11.3)
                                    .strong()
                                    .color(palette.color32(idx::TEXT)),
                            );
                        });
                    });
                ui.add_space(4.0);
            }

            draw_log_scope_row(
                ui,
                palette,
                &mut state.include_session_logs,
                true,
                "附带串口/终端收发日志",
                format_count_size(sess_n, sess_sz, "暂无收发日志"),
            );

            if !state.session_log_dir.trim().is_empty() {
                ui.add_space(5.0);
                let path_full = state.session_log_dir.clone();
                let now = ui.ctx().input(|i| i.time);
                let copied = state
                    .copied_session_dir_until
                    .is_some_and(|until| now < until);
                if copied {
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(200));
                } else {
                    state.copied_session_dir_until = None;
                }
                egui::Frame::new()
                    .fill(palette.color32(idx::FILL))
                    .corner_radius(CornerRadius::same(7))
                    .inner_margin(Margin::symmetric(8, 5))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;
                            ui.label(
                                RichText::new(if state.session_log_is_default {
                                    "会话日志目录 (默认)"
                                } else {
                                    "会话日志目录"
                                })
                                .size(10.8)
                                .strong()
                                .color(palette.color32(idx::MUTED)),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 4.0;
                                if icon_text_button(
                                    ui,
                                    palette,
                                    ButtonKind::Ghost,
                                    Some(IconId::Folder),
                                    "打开目录",
                                    vec2(72.0, 20.0),
                                )
                                .clicked()
                                {
                                    out.open_session_log_dir = true;
                                }
                                if icon_text_button(
                                    ui,
                                    palette,
                                    ButtonKind::Ghost,
                                    Some(if copied { IconId::Check } else { IconId::Copy }),
                                    if copied { "已复制" } else { "复制" },
                                    vec2(52.0, 20.0),
                                )
                                .clicked()
                                {
                                    ui.ctx().copy_text(path_full.clone());
                                    state.copied_session_dir_until = Some(now + 1.5);
                                }
                            });
                        });
                        ui.add_space(2.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(&path_full)
                                    .monospace()
                                    .size(10.8)
                                    .color(palette.color32(idx::TEXT)),
                            )
                            .truncate(),
                        )
                        .on_hover_text(path_full);
                    });
            }

            if state.include_session_logs {
                ui.add_space(4.0);
                egui::Frame::new()
                    .fill(palette.color32(idx::WARN_BG))
                    .corner_radius(CornerRadius::same(7))
                    .inner_margin(Margin::symmetric(8, 5))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            let (ir, _) = ui.allocate_exact_size(vec2(13.0, 13.0), Sense::hover());
                            paint_icon(
                                ui,
                                ir.center(),
                                12.5,
                                IconId::Warn,
                                palette.color32(idx::WARN),
                            );
                            ui.label(
                                RichText::new("串口/终端日志可能包含设备敏感数据，请确认后再附加")
                                    .size(11.0)
                                    .color(palette.color32(idx::WARN)),
                            );
                        });
                    });
            }

            // Divider + 自动隐私脱敏 switch (`10_support_flyout.png`)
            ui.add_space(6.0);
            ui.separator();
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 5.0;
                        let (ir, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                        paint_icon(
                            ui,
                            ir.center(),
                            13.5,
                            IconId::Shield,
                            palette.color32(idx::TINT_TEXT),
                        );
                        ui.label(
                            RichText::new("自动隐私脱敏")
                                .size(12.0)
                                .strong()
                                .color(palette.color32(idx::TEXT)),
                        );
                    });
                    ui.label(
                        RichText::new("隐藏用户名路径、主机名、IP、SSH 账号与 J-Link 序列号")
                            .size(10.8)
                            .color(palette.color32(idx::MUTED)),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ios_switch_xs(ui, palette, &mut state.settings.prefer_redact_privacy)
                        .changed()
                    {
                        out.settings_changed = true;
                    }
                });
            });
        });

    // Collapsible `预览脱敏摘要` bar (`10_support_flyout.png`)
    ui.add_space(8.0);
    let bar_w = ui.available_width();
    let (bar_r, bar_resp) = ui.allocate_exact_size(vec2(bar_w, 32.0), Sense::click());
    let bar_bg = if bar_resp.hovered() {
        palette.color32(idx::FILL)
    } else {
        palette.color32(idx::SUB_CARD)
    };
    ui.painter()
        .rect_filled(bar_r, CornerRadius::same(9), bar_bg);
    ui.painter().rect_stroke(
        bar_r,
        CornerRadius::same(9),
        Stroke::new(0.8, palette.color32(idx::SEPARATOR)),
        egui::StrokeKind::Inside,
    );
    paint_icon(
        ui,
        Pos2::new(bar_r.left() + 14.0, bar_r.center().y),
        11.5,
        if state.show_redaction_preview {
            IconId::ChevronDown
        } else {
            IconId::ChevronRight
        },
        palette.color32(idx::MUTED),
    );
    ui.painter().text(
        Pos2::new(bar_r.left() + 26.0, bar_r.center().y),
        Align2::LEFT_CENTER,
        "预览脱敏摘要",
        FontId::new(12.0, FontFamily::Proportional),
        palette.color32(idx::TEXT),
    );
    let stats_txt = format!("{sel_files} 份 · {}", format_bytes(sel_bytes));
    let stats_fid = FontId::new(10.5, FontFamily::Monospace);
    let stats_w = ui.fonts_mut(|f| {
        f.layout_no_wrap(stats_txt.clone(), stats_fid.clone(), palette.color32(idx::MUTED))
            .size()
            .x
    });
    ui.painter().text(
        Pos2::new(bar_r.right() - 10.0, bar_r.center().y),
        Align2::RIGHT_CENTER,
        stats_txt,
        stats_fid,
        palette.color32(idx::MUTED),
    );
    let pill_txt = format!("已脱敏 {redact_cnt} 处");
    let pill_fid = FontId::new(10.5, FontFamily::Proportional);
    let pill_tw = ui.fonts_mut(|f| {
        f.layout_no_wrap(pill_txt.clone(), pill_fid.clone(), palette.color32(idx::TINT_TEXT))
            .size()
            .x
    });
    let pill_w = pill_tw + 14.0;
    let pill_r = Rect::from_min_size(
        Pos2::new(
            bar_r.right() - 10.0 - stats_w - 8.0 - pill_w,
            bar_r.center().y - 9.0,
        ),
        vec2(pill_w, 18.0),
    );
    ui.painter().rect_filled(
        pill_r,
        CornerRadius::same(9),
        palette.color32(idx::TINT_BG),
    );
    ui.painter().text(
        pill_r.center(),
        Align2::CENTER_CENTER,
        pill_txt,
        pill_fid,
        palette.color32(idx::TINT_TEXT),
    );

    if bar_resp.clicked() {
        state.show_redaction_preview = !state.show_redaction_preview;
    }

    if state.show_redaction_preview {
        ui.add_space(6.0);
        egui::Frame::new()
            .fill(palette.color32(idx::INPUT_BG))
            .stroke(Stroke::new(0.8, palette.color32(idx::SEPARATOR)))
            .corner_radius(CornerRadius::same(9))
            .inner_margin(Margin::symmetric(9, 7))
            .show(ui, |ui| {
                ScrollArea::vertical()
                    .id_salt("support_redact_preview")
                    .max_height(130.0)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            RichText::new(preview_md)
                                .monospace()
                                .size(11.0)
                                .color(palette.color32(idx::TEXT)),
                        );
                    });
            });
    }
}

fn draw_log_scope_row(
    ui: &mut Ui,
    palette: &Palette52,
    checked: &mut bool,
    enabled: bool,
    label: &str,
    meta: String,
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 7.0;
        ui.add_enabled_ui(enabled, |ui| {
            if rounded_checkbox(ui, palette, checked).changed() {
                changed = true;
            }
            ui.label(
                RichText::new(label).size(12.0).color(if enabled {
                    palette.color32(idx::TEXT)
                } else {
                    palette.color32(idx::MUTED)
                }),
            );
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new(meta)
                    .monospace()
                    .size(10.8)
                    .color(palette.color32(idx::MUTED)),
            );
        });
    });
    ui.add_space(4.0);
    changed
}

fn draw_feedback_tab(ui: &mut Ui, palette: &Palette52, state: &mut SupportFlyoutState) {
    ui.label(
        RichText::new("反馈类型")
            .size(11.5)
            .strong()
            .color(palette.color32(idx::MUTED)),
    );
    ui.add_space(5.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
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
            .corner_radius(CornerRadius::same(13))
            .min_size(vec2(68.0, 26.0));
            if ui.add(btn).clicked() {
                state.fb_category = cat;
            }
        }
    });

    ui.add_space(9.0);
    ui.label(
        RichText::new("反馈标题")
            .size(11.5)
            .strong()
            .color(palette.color32(idx::MUTED)),
    );
    ui.add_space(3.0);
    ui.add_sized(
        vec2(ui.available_width(), 30.0),
        egui::TextEdit::singleline(&mut state.fb_title)
            .align(Align2::LEFT_CENTER)
            .margin(Margin::symmetric(9, 4))
            .hint_text("简明概括您的建议或遇到的问题"),
    );

    ui.add_space(8.0);
    ui.label(
        RichText::new("详细描述")
            .size(11.5)
            .strong()
            .color(palette.color32(idx::MUTED)),
    );
    ui.add_space(3.0);
    ui.add(
        egui::TextEdit::multiline(&mut state.fb_desc)
            .desired_width(ui.available_width())
            .desired_rows(4)
            .margin(Margin::symmetric(9, 7))
            .hint_text("请描述具体场景、痛点或改进想法…"),
    );

    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("期望效果 / 使用场景")
                .size(11.5)
                .strong()
                .color(palette.color32(idx::MUTED)),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new("选填")
                    .size(10.5)
                    .color(palette.color32(idx::MUTED)),
            );
        });
    });
    ui.add_space(3.0);
    ui.add(
        egui::TextEdit::multiline(&mut state.fb_expected)
            .desired_width(ui.available_width())
            .desired_rows(2)
            .margin(Margin::symmetric(9, 7))
            .hint_text("例如：期望在图表导出时保留自定义通道配色与时间范围"),
    );

    ui.add_space(9.0);
    palette
        .subcard_frame()
        .inner_margin(Margin::symmetric(11, 9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(
                        RichText::new("附带脱敏环境信息")
                            .size(12.0)
                            .strong()
                            .color(palette.color32(idx::TEXT)),
                    );
                    ui.label(
                        RichText::new("附加版本号、系统与运行环境、性能档位及当前视图（自动脱敏）")
                            .size(10.8)
                            .color(palette.color32(idx::MUTED)),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ios_switch_xs(ui, palette, &mut state.fb_include_env);
                });
            });
        });
}

fn sum_files(files: &[serialtool_core::diagnostics::DiagnosticLogFileItem]) -> (usize, u64) {
    let total: u64 = files.iter().map(|f| f.size_bytes.max(0) as u64).sum();
    (files.len(), total)
}

fn format_count_size(count: usize, bytes: u64, empty_label: &str) -> String {
    if count == 0 {
        empty_label.to_owned()
    } else {
        format!("{count} 份 · {}", format_bytes(bytes))
    }
}

fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}
