//! Interactive `SupportFlyout` — 1:1 visual & functional port of v1.8.5 `Controls/SupportFlyout.xaml(.cs)`
//! matching `parity_audit/v185/10_support_flyout.png`.

mod drafts;
#[cfg(test)]
mod tests;

use std::path::PathBuf;

use chrono::Utc;
use crossbeam_channel::{Receiver, TryRecvError, bounded};
use egui::{
    Align, Align2, CornerRadius, FontFamily, FontId, Id, Layout, Margin, Order, Pos2, Rect,
    RichText, ScrollArea, Sense, Stroke, Ui, vec2,
};
use serialtool_core::config::FeedbackSettingsData;
use serialtool_core::diagnostics::{
    DiagnosticEndpointValidator, DiagnosticEnvironmentInfo, DiagnosticReportBuilder,
    DirectSubmissionResult, EndpointHealthResult, FeedbackCategory, FeedbackDraft,
    LogSubmissionDraft,
};
use serialtool_platform::diagnostic_client::{
    DiagnosticLogInventory, DiagnosticSelection, DiagnosticServiceConfig, DiagnosticSupportService,
    LOGS_UNSUPPORTED, PRIVATE_FEEDBACK_URL, UnreadCrashSummary,
};
use serialtool_ui::{
    ButtonKind, EaseKind, IconId, Palette52, animate_entrance, animate_scalar, borderless_icon_btn,
    icon_text_button, idx, ios_switch_xs, paint_clipped_child, paint_icon, pill_badge,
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
struct HealthRequest {
    generation: u64,
    tab: usize,
    target: String,
    pending: bool,
}

#[derive(Debug)]
enum SupportWorkerMsg {
    HealthDone(HealthRequest, EndpointHealthResult),
    SubmitLogsDone(u64, LogSubmissionDraft, DirectSubmissionResult),
    SubmitFeedbackDone(u64, FeedbackDraft, DirectSubmissionResult),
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
    probe_generation: u64,
    logs_unsupported_url: Option<String>,

    // Log inventory & unread crash status
    pub inventory: DiagnosticLogInventory,
    pub unread_crash: Option<UnreadCrashSummary>,

    // Tab 0: Diagnostic Log Submission Draft
    pub log_title: String,
    pub log_desc: String,
    drafts: drafts::DraftStore,
    pub selected_session_log_paths: Vec<String>,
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
    worker: Option<Receiver<Result<SupportWorkerMsg, String>>>,
    pub last_flyout_rect: Option<Rect>,
    last_inventory_check: Option<std::time::Instant>,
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
        let unread_crash = DiagnosticSupportService::new(service_cfg.clone())
            .ok()
            .and_then(|svc| svc.detect_unread_crash(&norm, Utc::now().timestamp()));
        Self {
            settings: norm,
            service_cfg,
            current_version_label,
            active_tab: 0,
            server_config_open: false,
            endpoint_input,
            endpoint_test_msg: None,
            probe_generation: 0,
            logs_unsupported_url: None,
            inventory: DiagnosticLogInventory::default(),
            unread_crash,
            log_title: String::new(),
            log_desc: String::new(),
            drafts: drafts::DraftStore::default(),
            selected_session_log_paths: Vec::new(),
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
            fb_include_env: false,
            session_log_dir: String::new(),
            session_log_is_default: true,
            session_log_active: false,
            copied_session_dir_until: None,
            busy_label: None,
            status_banner: None,
            worker: None,
            last_flyout_rect: None,
            last_inventory_check: None,
        }
    }

    fn selection(&self) -> DiagnosticSelection {
        self.inventory.select(&self.build_log_draft())
    }

    fn prune_unavailable(&mut self) {
        self.inventory.retain_readable();
        self.selected_session_log_paths.retain(|p| {
            self.inventory
                .session_logs
                .iter()
                .any(|f| &f.file_path == p)
        });
        self.include_session_logs &= !self.selected_session_log_paths.is_empty();
        if self.inventory.crash_dumps.is_empty() {
            self.include_crash_dumps = false;
            self.confirm_unredacted_dumps = false;
        }
        self.last_inventory_check = Some(std::time::Instant::now());
    }

    pub fn refresh_inventory(&mut self) {
        if let Ok(svc) = DiagnosticSupportService::new(self.service_cfg.clone()) {
            let next = svc.scan_logs();
            if self.inventory.crash_dumps != next.crash_dumps {
                self.include_crash_dumps = false;
                self.confirm_unredacted_dumps = false;
            }
            self.selected_session_log_paths
                .retain(|p| next.session_logs.iter().any(|f| &f.file_path == p));
            self.include_session_logs &= !self.selected_session_log_paths.is_empty();
            self.inventory = next;
            self.unread_crash = DiagnosticSupportService::unread_from_logs(
                &self.inventory.crash_logs,
                &self.settings,
                Utc::now().timestamp(),
            );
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
        self.endpoint_for_tab(self.active_tab)
    }

    fn endpoint_for_tab(&self, tab: usize) -> Option<String> {
        self.resolve_endpoint(tab, &self.settings)
    }

    fn resolve_endpoint(&self, tab: usize, settings: &FeedbackSettingsData) -> Option<String> {
        DiagnosticSupportService::new(self.service_cfg.clone())
            .ok()
            .and_then(|s| {
                if tab == 1 {
                    s.feedback_endpoint(settings)
                } else {
                    s.effective_endpoint(settings)
                }
            })
    }

    fn endpoint_pending(&self) -> bool {
        self.endpoint_input.trim()
            != self
                .settings
                .submission_endpoint_url
                .as_deref()
                .unwrap_or_default()
    }

    fn probe_endpoint(&self) -> Result<String, String> {
        if self.endpoint_input.trim().is_empty() {
            let target = if self.endpoint_pending() {
                self.resolve_endpoint(self.active_tab, &FeedbackSettingsData::default())
            } else {
                self.effective_endpoint()
            };
            target.ok_or_else(|| "尚未配置有效的提交服务器地址。".into())
        } else {
            DiagnosticEndpointValidator::try_normalize(Some(&self.endpoint_input))
        }
    }

    fn invalidate_probe(&mut self) {
        self.probe_generation = self.probe_generation.wrapping_add(1);
        self.endpoint_test_msg = None;
    }

    fn logs_unsupported(&self, target: &str) -> bool {
        self.service_cfg.dedicated_feedback(target)
            || self.logs_unsupported_url.as_deref() == Some(target)
    }

    #[must_use]
    pub fn build_log_draft(&self) -> LogSubmissionDraft {
        LogSubmissionDraft {
            title: self.log_title.clone(),
            problem_description: self.log_desc.clone(),
            // The single description editor holds the complete reproduction text.
            reproduction_steps: String::new(),
            redact_privacy: self.settings.prefer_redact_privacy,
            include_app_logs: self.include_app_logs,
            include_crash_logs: self.include_crash_logs,
            // Enforce double-consent gate for unredacted binary .dmp files!
            include_crash_dumps: self.include_crash_dumps && self.confirm_unredacted_dumps,
            include_session_logs: self.include_session_logs
                && !self.selected_session_log_paths.is_empty(),
            selected_session_log_paths: if self.include_session_logs {
                self.selected_session_log_paths.clone()
            } else {
                Vec::new()
            },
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

    // Exactly one operation is in flight. A detached sender cannot leave the
    // panel busy forever, even if the worker fails to start or exits early.
    fn start_worker(
        &mut self,
        ctx: &egui::Context,
        label: &str,
        job: impl FnOnce(tokio::runtime::Runtime, DiagnosticSupportService) -> SupportWorkerMsg
        + Send
        + 'static,
    ) {
        if self.worker.is_some() {
            return;
        }
        let (tx, rx) = bounded(1);
        let cfg = self.service_cfg.clone();
        let wake = ctx.clone();
        self.status_banner = None;
        match std::thread::Builder::new()
            .name("SupportRequest".into())
            .spawn(move || {
                let result = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|_| "无法初始化提交服务，请重试。".to_owned())
                    .and_then(|rt| DiagnosticSupportService::new(cfg).map(|svc| job(rt, svc)));
                let _ = tx.send(result);
                wake.request_repaint();
            }) {
            Ok(_) => {
                self.busy_label = Some(label.to_owned());
                self.worker = Some(rx);
                ctx.request_repaint_after(std::time::Duration::from_millis(200));
            }
            Err(_) => self.status_banner = Some(("无法启动提交任务，请重试。".into(), true)),
        }
    }

    pub fn trigger_health_check(&mut self, ctx: &egui::Context) {
        if self.worker.is_some() {
            return;
        }
        self.invalidate_probe();
        let target = match self.probe_endpoint() {
            Ok(url) => url,
            Err(message) => {
                self.endpoint_test_msg = Some((message, true));
                return;
            }
        };
        let request = HealthRequest {
            generation: self.probe_generation,
            tab: self.active_tab,
            target,
            pending: self.endpoint_pending(),
        };
        let settings = self.settings.clone();
        let ver = self.current_version_label.clone();
        self.start_worker(
            ctx,
            "正在测试提交服务器连通性…",
            move |rt, svc| {
                let health = rt.block_on(svc.test_endpoint(&settings, Some(&request.target), &ver));
                SupportWorkerMsg::HealthDone(request, health)
            },
        );
    }

    fn ready_to_submit(&mut self, tab: usize) -> bool {
        if self.worker.is_some() {
            return false;
        }
        let target = self.endpoint_for_tab(tab);
        if self.endpoint_pending() || target.is_none() {
            self.server_config_open = true;
            self.endpoint_test_msg =
                Some(("请先保存有效的提交地址，或选择恢复默认。".into(), true));
            return false;
        }
        if tab == 0 && target.is_some_and(|url| self.logs_unsupported(&url)) {
            self.server_config_open = true;
            self.endpoint_test_msg = Some((LOGS_UNSUPPORTED.into(), true));
            return false;
        }
        self.sync_drafts();
        true
    }

    pub fn trigger_submit_logs(&mut self, ctx: &egui::Context, env: DiagnosticEnvironmentInfo) {
        if !self.ready_to_submit(0) {
            return;
        }
        if self.dumps_need_confirmation() {
            self.status_banner = Some(("请先确认 .dmp 文件不会脱敏。".into(), true));
            return;
        }
        let settings = self.settings.clone();
        let draft = self.build_log_draft();
        let revision = self.drafts.revision[0];
        let inventory = self.inventory.clone();
        self.start_worker(
            ctx,
            "正在打包并上传诊断日志…",
            move |rt, svc| {
                let result = rt.block_on(
                    svc.with_inventory(inventory)
                        .submit_logs_direct(&settings, &draft, &env),
                );
                SupportWorkerMsg::SubmitLogsDone(revision, draft, result)
            },
        );
    }

    pub fn trigger_submit_feedback(&mut self, ctx: &egui::Context, env: DiagnosticEnvironmentInfo) {
        if !self.ready_to_submit(1) {
            return;
        }
        let settings = self.settings.clone();
        let draft = self.build_feedback_draft();
        let revision = self.drafts.revision[1];
        let id = self.feedback_request_id(&env);
        self.start_worker(ctx, "正在提交意见反馈…", move |rt, svc| {
            let result = rt.block_on(svc.submit_feedback_with_id(&settings, &draft, &env, id));
            SupportWorkerMsg::SubmitFeedbackDone(revision, draft, result)
        });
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
                let res = svc
                    .with_inventory(self.inventory.clone())
                    .export_diagnostic_zip(&draft, env, zip_path);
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
                    self.status_banner =
                        Some((res.error_message.unwrap_or_else(|| "导出失败".into()), true));
                }
            }
            Err(err) => self.status_banner = Some((err, true)),
        }
    }

    pub fn pump(&mut self) -> bool {
        let Some(rx) = &self.worker else {
            return false;
        };
        let msg = match rx.try_recv() {
            Ok(msg) => msg,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Err("提交任务异常中断，草稿已保留。".into()),
        };
        self.worker = None;
        self.busy_label = None;
        match msg {
            Err(message) => self.status_banner = Some((message, true)),
            Ok(SupportWorkerMsg::HealthDone(request, h)) => {
                if request.generation == self.probe_generation
                    && request.tab == self.active_tab
                    && request.pending == self.endpoint_pending()
                    && self.probe_endpoint().as_ref() == Ok(&request.target)
                {
                    if h.supports_logs == Some(false) {
                        self.logs_unsupported_url = Some(request.target.clone());
                    } else if h.is_reachable
                        && self.logs_unsupported_url.as_ref() == Some(&request.target)
                    {
                        self.logs_unsupported_url = None;
                    }
                    let page = if request.tab == 1 {
                        "意见反馈"
                    } else {
                        "提交日志"
                    };
                    let pending = if request.pending {
                        "（地址未保存）"
                    } else {
                        ""
                    };
                    let error = match request.tab {
                        0 if self.logs_unsupported(&request.target) => Some(LOGS_UNSUPPORTED),
                        1 if h.supports_feedback == Some(false) => Some("此地址不支持意见反馈。"),
                        _ => None,
                    };
                    let message = error.unwrap_or(&h.message);
                    self.endpoint_test_msg = Some((
                        format!("{page}{pending} · {message}"),
                        error.is_some() || !h.is_reachable,
                    ));
                }
            }
            Ok(SupportWorkerMsg::SubmitLogsDone(version, sent, res)) => {
                let unchanged =
                    self.drafts.revision[0] == version && self.build_log_draft() == sent;
                self.status_banner = Some(submission_status(res.message, res.success, unchanged));
                if res.success && unchanged {
                    self.log_title.clear();
                    self.log_desc.clear();
                    self.include_session_logs = false;
                    self.selected_session_log_paths.clear();
                    self.include_crash_dumps = false;
                    self.confirm_unredacted_dumps = false;
                }
            }
            Ok(SupportWorkerMsg::SubmitFeedbackDone(version, sent, res)) => {
                if res.success || res.http_status_code == 409 {
                    self.forget_feedback_id();
                }
                let unchanged =
                    self.drafts.revision[1] == version && self.build_feedback_draft() == sent;
                self.status_banner = Some(submission_status(res.message, res.success, unchanged));
                if res.success && unchanged {
                    self.fb_title.clear();
                    self.fb_desc.clear();
                    self.fb_expected.clear();
                    self.fb_category = FeedbackCategory::FeatureSuggestion;
                    self.fb_include_env = false;
                }
            }
        }
        self.sync_drafts();
        true
    }
}

fn submission_status(mut message: String, success: bool, unchanged: bool) -> (String, bool) {
    if success && !unchanged {
        message.push_str(" 提交后编辑的内容已保留。");
    }
    (message, !success)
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

    if state.busy_label.is_some() {
        ctx.request_repaint_after(std::time::Duration::from_millis(200));
    }
    if state.active_tab == 0
        && state
            .last_inventory_check
            .is_none_or(|t| t.elapsed().as_secs() >= 1)
    {
        state.prune_unavailable();
    }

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
                    let previous_tab = state.active_tab;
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
                    if previous_tab != state.active_tab {
                        state.invalidate_probe();
                    }
                    ui.add_space(9.0);

                    // Both pages share a single position, including their footers. Reversing
                    // a slide keeps the two pages adjacent and the outer frame stationary.
                    let pos = animate_scalar(
                        ui.ctx(),
                        ui.scope_id().with("support_tab_position"),
                        state.active_tab as f32,
                        0.24,
                        EaseKind::CubicOut,
                    );
                    let moving = pos != state.active_tab as f32;
                    let height = ui.available_height().clamp(158.0, 680.0);
                    let (viewport, _) =
                        ui.allocate_exact_size(vec2(inner_w, height), Sense::hover());
                    let dpi = ui.ctx().pixels_per_point();
                    let stride = inner_w + 12.0;
                    let opacity = ui.opacity();
                    for tab in 0..=1 {
                        let dx = ((tab as f32 - pos) * stride * dpi).round() / dpi;
                        let page = viewport.translate(vec2(dx, 0.0));
                        let clip = viewport.intersect(page);
                        if !clip.is_positive() {
                            continue;
                        }
                        let _ = paint_clipped_child(
                            ui,
                            ("support_page", tab),
                            clip,
                            page,
                            1.0,
                            moving,
                            |ui| {
                                // Keep moving controls inert without dimming their contents.
                                ui.set_opacity(opacity);
                                egui::Panel::bottom("support_actions")
                                    .frame(egui::Frame::NONE)
                                    .show_separator_line(false)
                                    .show(ui, |ui| {
                                        draw_support_actions(
                                            ui, palette, state, env, tab, &mut out,
                                        );
                                    });
                                ScrollArea::vertical()
                                    .id_salt("support_body_scroll")
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        if tab == 0 {
                                            draw_logs_tab(ui, palette, state, env, &mut out);
                                        } else {
                                            draw_feedback_tab(ui, palette, state);
                                        }
                                    });
                            },
                        );
                    }
                });
        });

    state.sync_drafts();
    state.last_flyout_rect = Some(area_resp.response.rect);
    out
}

fn draw_support_actions(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut SupportFlyoutState,
    env: &DiagnosticEnvironmentInfo,
    tab: usize,
    out: &mut SupportFlyoutOutput,
) {
    let inner_w = ui.available_width();
    // These actions share one worker. Editing, copying and changing tabs remain available.
    let idle = state.worker.is_none();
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
            .fill(palette.color32(if is_err { idx::DANGER_BG } else { idx::OK_BG }))
            .corner_radius(CornerRadius::same(9))
            .inner_margin(Margin::symmetric(9, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let (ir, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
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
                    ui.label(RichText::new(msg).size(11.5).color(if is_err {
                        palette.color32(idx::ERR)
                    } else {
                        palette.ok_text_color()
                    }));
                });
            });
    }

    // Fixed bottom divider & action footer matching `10_support_flyout.png` 1:1
    ui.add_space(8.0);
    ui.separator();
    ui.add_space(7.0);

    if tab == 0 {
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
                state.prune_unavailable();
                let (md, _) = state.selection().summary(
                    env,
                    &state.service_cfg.redaction_options,
                    None,
                    true,
                );
                ui.ctx().copy_text(md);
                state.status_banner = Some(("已复制诊断摘要到剪贴板".into(), false));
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
            if ui
                .add_enabled_ui(idle, |ui| {
                    icon_text_button(
                        ui,
                        palette,
                        ButtonKind::Primary,
                        Some(IconId::PaperPlane),
                        "一键提交日志",
                        vec2(half_w, 32.0),
                    )
                    .clicked()
                })
                .inner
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
                    Some(&state.service_cfg.redaction_options),
                );
                ui.ctx().copy_text(md);
                state.status_banner = Some(("已复制反馈 Markdown 到剪贴板".into(), false));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add_enabled_ui(idle, |ui| {
                        icon_text_button(
                            ui,
                            palette,
                            ButtonKind::Primary,
                            Some(IconId::PaperPlane),
                            "提交反馈",
                            vec2(108.0, 31.0),
                        )
                        .clicked()
                    })
                    .inner
                {
                    out.submit_feedback_requested = true;
                }
            });
        });
    }
}

fn draw_server_config_drawer(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut SupportFlyoutState,
    out: &mut SupportFlyoutOutput,
) {
    let eff = state.probe_endpoint().ok();
    palette
        .subcard_frame()
        .inner_margin(Margin::symmetric(11, 9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let heading = if state.active_tab == 1 { "意见反馈服务" } else { "诊断日志服务" };
                ui.label(RichText::new(heading).size(11.5).strong());
                serialtool_ui::widgets::help_button(
                    ui,
                    palette,
                    "提交服务器",
                    "自定义地址对两页生效。测试使用当前输入，留空时测试本页默认地址。修改后请先保存再提交。",
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let (txt, bg, fg) = if state.endpoint_pending() {
                        ("地址未保存", palette.color32(idx::WARN_BG), palette.color32(idx::WARN))
                    } else if state.active_tab == 0 && eff.as_deref().is_some_and(|url| state.logs_unsupported(url)) {
                        ("不支持日志", palette.color32(idx::WARN_BG), palette.color32(idx::WARN))
                    } else if eff.is_some() {
                        (
                            "已配置直传",
                            palette.color32(idx::OK_BG),
                            palette.ok_text_color(),
                        )
                    } else {
                        (
                            "未配置提交服务器",
                            palette.color32(idx::WARN_BG),
                            palette.color32(idx::WARN),
                        )
                    };
                    pill_badge(ui, txt, bg, fg);
                });
            });
            ui.add_space(5.0);
            if ui.add_sized(
                vec2(ui.available_width(), 28.0),
                egui::TextEdit::singleline(&mut state.endpoint_input)
                    .id(Id::unique("support_endpoint_input"))
                    .align(Align2::LEFT_CENTER)
                    .hint_text(
                        eff.as_deref().unwrap_or("https://…"),
                    ),
            ).changed() {
                state.invalidate_probe();
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if icon_text_button(
                    ui,
                    palette,
                    ButtonKind::Tinted,
                    None,
                    "保存",
                    vec2(54.0, 28.0),
                )
                .clicked()
                {
                    state.invalidate_probe();
                    let trimmed = state.endpoint_input.trim();
                    if trimmed.is_empty() {
                        state.settings.submission_endpoint_url = None;
                        state.settings.submission_app_key = None;
                        state.endpoint_test_msg =
                            Some(("已清除自定义地址，恢复默认策略".into(), false));
                        out.settings_changed = true;
                    } else {
                        match DiagnosticEndpointValidator::try_normalize(Some(trimmed)) {
                            Ok(norm) => {
                                if DiagnosticEndpointValidator::try_normalize(
                                    state.settings.submission_endpoint_url.as_deref(),
                                ).as_ref() != Ok(&norm)
                                {
                                    state.settings.submission_app_key = None;
                                }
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
                if ui
                    .add_enabled_ui(state.worker.is_none(), |ui| {
                        icon_text_button(
                            ui,
                            palette,
                            ButtonKind::Subtle,
                            None,
                            "测试连接",
                            vec2(68.0, 28.0),
                        )
                        .clicked()
                    })
                    .inner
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
                        vec2(64.0, 28.0),
                    )
                    .clicked()
                    {
                        state.invalidate_probe();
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
                ui.label(RichText::new(msg).size(11.0).color(if is_err {
                    palette.color32(idx::ERR)
                } else {
                    palette.ok_text_color()
                }));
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
    if state.endpoint_pending() {
        ui.colored_label(
            palette.color32(idx::WARN),
            "提交地址尚未保存，请先保存或恢复默认。",
        );
    } else if state
        .endpoint_for_tab(0)
        .as_deref()
        .is_some_and(|url| state.logs_unsupported(url))
    {
        ui.colored_label(palette.color32(idx::WARN), LOGS_UNSUPPORTED);
    }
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
                            RichText::new(format!("异常与卡顿日志 · {} 份", uc.crash_count))
                                .size(12.0)
                                .strong()
                                .color(palette.color32(idx::WARN)),
                        );
                        if state.include_crash_logs {
                            ui.label(
                                RichText::new("已勾选崩溃日志")
                                    .size(11.0)
                                    .color(palette.color32(idx::MUTED)),
                            );
                        }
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
        serialtool_ui::widgets::help_button(ui, palette, "问题标题", "标题留空时自动生成。描述中可写明发生问题的操作和复现步骤，例如高频接收时切换 HEX 显示出现卡顿。");
    });
    ui.add_space(3.0);
    ui.add_sized(
        vec2(ui.available_width(), 30.0),
        egui::TextEdit::singleline(&mut state.log_title)
            .id(Id::unique("support_log_title"))
            .align(Align2::LEFT_CENTER)
            .margin(Margin::symmetric(9, 4))
            .hint_text("选填"),
    );

    ui.add_space(8.0);
    ui.label(
        RichText::new("问题描述")
            .size(11.5)
            .strong()
            .color(palette.color32(idx::MUTED)),
    );
    ui.add_space(3.0);
    ui.add(
        egui::TextEdit::multiline(&mut state.log_desc)
            .id(Id::unique("support_log_desc"))
            .desired_width(ui.available_width())
            .desired_rows(3)
            .margin(Margin::symmetric(9, 7))
            .hint_text("现象与复现步骤"),
    );

    ui.add_space(9.0);

    // 诊断日志范围与隐私 SubCard (`10_support_flyout.png`)
    let (app_n, app_sz) = sum_files(&state.inventory.app_logs);
    let (crash_n, crash_sz) = sum_files(&state.inventory.crash_logs);
    let (dmp_n, dmp_sz) = sum_files(&state.inventory.crash_dumps);
    let (sess_n, sess_sz) = sum_files(&state.inventory.session_logs);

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

            state.include_app_logs &= app_n > 0;
            state.include_crash_logs &= crash_n > 0;
            draw_log_scope_row(
                ui,
                palette,
                &mut state.include_app_logs,
                app_n > 0,
                "运行日志",
                format_count_size(app_n, app_sz, "暂无运行日志"),
            );
            draw_log_scope_row(
                ui,
                palette,
                &mut state.include_crash_logs,
                crash_n > 0,
                "崩溃与卡顿日志",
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

            let session_count = if state.include_session_logs {
                format!("已选 {} / {sess_n} 份", state.selected_session_log_paths.len())
            } else { format_count_size(sess_n, sess_sz, "暂无收发日志") };
            if draw_log_scope_row(
                ui, palette, &mut state.include_session_logs, sess_n > 0,
                "附带串口/终端收发日志", session_count,
            ) {
                state.selected_session_log_paths.clear();
                if state.include_session_logs {
                    state.selected_session_log_paths.extend(state.inventory.session_logs.iter().map(|f| f.file_path.clone()));
                }
            }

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
                for f in &state.inventory.session_logs {
                    let mut checked = state.selected_session_log_paths.contains(&f.file_path);
                    if draw_log_scope_row(ui, palette, &mut checked, true, &f.archive_entry_path, format_bytes(f.size_bytes)) {
                        if checked {
                            state.selected_session_log_paths.push(f.file_path.clone());
                        } else {
                            state.selected_session_log_paths.retain(|p| *p != f.file_path);
                        }
                    }
                }
                state.include_session_logs = !state.selected_session_log_paths.is_empty();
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
                    serialtool_ui::widgets::help_button(ui, palette, "自动隐私脱敏", "隐藏用户名路径、主机名、IP、SSH 账号与 J-Link 序列号。内存转储无法脱敏。");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ios_switch_xs(ui, palette, &mut state.settings.prefer_redact_privacy)
                        .changed()
                    {
                        out.settings_changed = true;
                    }
                });
            });
        });

    let selected = state.selection();
    let (sel_files, sel_bytes) = sum_files(&selected.files);
    let (preview_md, redact_cnt) =
        selected.summary(env, &state.service_cfg.redaction_options, None, true);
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
        "预览诊断摘要",
        FontId::new(12.0, FontFamily::Proportional),
        palette.color32(idx::TEXT),
    );
    let stats_txt = format!("附件 {sel_files} 份 · {}", format_bytes(sel_bytes));
    let stats_fid = FontId::new(10.5, FontFamily::Monospace);
    let stats_w = ui.fonts_mut(|f| {
        f.layout_no_wrap(
            stats_txt.clone(),
            stats_fid.clone(),
            palette.color32(idx::MUTED),
        )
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
    let pill_txt = if state.settings.prefer_redact_privacy {
        format!("摘要脱敏 {redact_cnt} 处")
    } else {
        "脱敏已关闭".into()
    };
    let pill_fid = FontId::new(10.5, FontFamily::Proportional);
    let pill_tw = ui.fonts_mut(|f| {
        f.layout_no_wrap(
            pill_txt.clone(),
            pill_fid.clone(),
            palette.color32(idx::TINT_TEXT),
        )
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
    ui.painter()
        .rect_filled(pill_r, CornerRadius::same(9), palette.color32(idx::TINT_BG));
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
            ui.add(
                egui::Label::new(RichText::new(label).size(12.0).color(if enabled {
                    palette.color32(idx::TEXT)
                } else {
                    palette.color32(idx::MUTED)
                }))
                .truncate(),
            )
            .on_hover_text(label);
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
    let notice = match state.endpoint_for_tab(1).as_deref() {
        _ if state.endpoint_pending() => "提交地址尚未保存，请先保存或恢复默认，再提交反馈。",
        Some(PRIVATE_FEEDBACK_URL) =>
            "反馈私密保存在官方 VPS，默认保留 30 天。请勿填写敏感信息。",
        Some("https://serialtool-intake.cor2m4tes.workers.dev") =>
            "此地址会公开发布反馈，请勿填写私密信息。",
        Some(_) => "反馈将发往自定义服务，可能公开。请勿填写私密信息。",
        None => "请先配置反馈服务，或复制 Markdown 离线保存。",
    };
    ui.label(
        RichText::new(notice)
            .size(11.5)
            .color(palette.color32(idx::WARN)),
    );
    ui.add_space(4.0);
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
    ui.horizontal(|ui| {
        ui.label(RichText::new("反馈标题").size(11.5).strong().color(palette.color32(idx::MUTED)));
        serialtool_ui::widgets::help_button(ui, palette, "问题反馈", "简要概括问题或建议，在详细描述中补充操作场景和改进想法。例如，希望导出图表时保留通道配色和时间范围。");
    });
    ui.add_space(3.0);
    ui.add_sized(
        vec2(ui.available_width(), 30.0),
        egui::TextEdit::singleline(&mut state.fb_title)
            .id(Id::unique("support_fb_title"))
            .align(Align2::LEFT_CENTER)
            .margin(Margin::symmetric(9, 4)),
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
            .id(Id::unique("support_fb_desc"))
            .desired_width(ui.available_width())
            .desired_rows(4)
            .margin(Margin::symmetric(9, 7)),
    );

    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("期望效果与场景")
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
            .id(Id::unique("support_fb_expected"))
            .desired_width(ui.available_width())
            .desired_rows(2)
            .margin(Margin::symmetric(9, 7)),
    );

    ui.add_space(9.0);
    palette
        .subcard_frame()
        .inner_margin(Margin::symmetric(11, 9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("附带脱敏环境信息")
                        .size(12.0)
                        .strong()
                        .color(palette.color32(idx::TEXT)),
                );
                serialtool_ui::widgets::help_button(
                    ui,
                    palette,
                    "附带脱敏环境信息",
                    "附加应用版本、系统与运行环境、性能档位及当前视图。",
                );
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
        format!("{bytes} 字节")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}
