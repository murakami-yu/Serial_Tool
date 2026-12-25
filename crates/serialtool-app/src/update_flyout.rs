//! Interactive `UpdateFlyout` — 1:1 visual & functional port of v1.8.5 `Controls/UpdateFlyout.xaml(.cs)`
//! matching `parity_audit/v185/09_update_flyout.png`.

use std::path::PathBuf;
use std::sync::Arc;

use crossbeam_channel::{Receiver, Sender, bounded};
use egui::{
    Align, CornerRadius, FontFamily, FontId, Id, Layout, Margin, Order, Pos2, Rect, RichText,
    ScrollArea, Sense, Stroke, Ui, vec2,
};
use serialtool_core::config::{UpdateSettingsData, UpdateSourceMode};
use serialtool_core::updating::{AppSemVer, ReleaseCandidate};
use serialtool_platform::update_service::{
    DEFAULT_GITHUB_WEB_BASE, DownloadOutcome, UpdateCheckOutcome, UpdateEndpoints,
    UpdateServiceClient,
};
use serialtool_ui::{
    ButtonKind, IconId, Palette52, animate_entrance, borderless_icon_btn, icon_text_button, idx,
    ios_switch_xs, paint_icon, pill_badge, styled_combo,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdatePhase {
    Checking,
    UpToDate,
    Available,
    Downloading,
    ReadyToRestart,
    Error,
}

#[derive(Debug)]
enum UpdateWorkerMsg {
    CheckDone(Result<UpdateCheckOutcome, String>),
    DownloadProgress { downloaded: u64, total: u64 },
    DownloadDone(Result<DownloadOutcome, String>),
}

/// Persistent & runtime state for `UpdateFlyout`.
pub struct UpdateFlyoutState {
    pub settings: UpdateSettingsData,
    pub endpoints: UpdateEndpoints,
    pub staging_dir: PathBuf,
    pub current_version_label: String,
    pub phase: UpdatePhase,
    pub headline: String,
    pub sub_status: String,
    pub error_message: Option<String>,
    pub recovery_notice: Option<String>,
    pub candidate: Option<ReleaseCandidate>,
    pub downgraded_no_auto_replace: bool,
    pub used_source: String,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub staged_outcome: Option<DownloadOutcome>,
    pub restart_confirm_open: bool,
    pub startup_check_triggered: bool,

    msg_tx: Sender<UpdateWorkerMsg>,
    msg_rx: Receiver<UpdateWorkerMsg>,
    pub last_flyout_rect: Option<Rect>,
}

impl UpdateFlyoutState {
    #[must_use]
    pub fn new(
        settings: UpdateSettingsData,
        endpoints: UpdateEndpoints,
        staging_dir: PathBuf,
        current_version_label: String,
        updated_from: Option<&str>,
    ) -> Self {
        let (msg_tx, msg_rx) = bounded(64);
        let recovery_notice = updated_from.map(|from| {
            format!(
                "已从 v{from} 完成原位更新至 v{current_version_label}，首帧确认与配置保护均已通过。"
            )
        });
        let norm = settings.normalized();
        let src_text = match norm.source_mode {
            UpdateSourceMode::Auto => "自动（优先镜像）",
            UpdateSourceMode::OfficialMirror => "官方镜像",
            UpdateSourceMode::GitHub => "GitHub",
        };
        let chan_text = if norm.include_prerelease {
            "预览版"
        } else {
            "正式版"
        };
        Self {
            settings: norm,
            endpoints,
            staging_dir,
            headline: format!("当前已是最新版本 (v{current_version_label})"),
            sub_status: format!("检查源：{src_text} · {chan_text}"),
            current_version_label,
            phase: UpdatePhase::UpToDate,
            error_message: None,
            recovery_notice,
            candidate: None,
            downgraded_no_auto_replace: false,
            used_source: String::new(),
            downloaded_bytes: 0,
            total_bytes: 0,
            staged_outcome: None,
            restart_confirm_open: false,
            startup_check_triggered: false,
            msg_tx,
            msg_rx,
            last_flyout_rect: None,
        }
    }

    #[must_use]
    pub fn has_update_badge(&self) -> bool {
        matches!(
            self.phase,
            UpdatePhase::Available | UpdatePhase::ReadyToRestart
        )
    }

    /// Trigger an asynchronous dual-source update check.
    pub fn trigger_check(&mut self, ctx: &egui::Context, is_manual: bool) {
        if self.phase == UpdatePhase::Checking || self.phase == UpdatePhase::Downloading {
            return;
        }
        self.phase = UpdatePhase::Checking;
        self.error_message = None;
        self.restart_confirm_open = false;
        self.headline = "正在检查更新…".into();
        self.sub_status = match self.settings.source_mode {
            UpdateSourceMode::Auto => "优先检测官方高速镜像，不可用时自动回退 GitHub".into(),
            UpdateSourceMode::OfficialMirror => "正在连接官方高速镜像…".into(),
            UpdateSourceMode::GitHub => "正在连接 GitHub Releases API…".into(),
        };

        let cur_ver = AppSemVer::try_parse(Some(&self.current_version_label))
            .unwrap_or_else(|| AppSemVer::try_parse(Some("1.9.0")).expect("valid semver"));
        let endpoints = self.endpoints.clone();
        let settings = self.settings.clone();
        let last_epoch = settings
            .last_checked_utc
            .as_deref()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .map(|dt| dt.timestamp().max(0) as u64);
        let tx = self.msg_tx.clone();
        let wake = ctx.clone();

        std::thread::Builder::new()
            .name("UpdateCheckWorker".into())
            .spawn(move || {
                let res = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|e| format!("创建异步运行时失败: {e}"))
                    .and_then(|rt| {
                        let client = UpdateServiceClient::new(cur_ver, endpoints)?;
                        rt.block_on(client.check_for_updates(&settings, is_manual, last_epoch))
                    });
                let _ = tx.send(UpdateWorkerMsg::CheckDone(res));
                wake.request_repaint();
            })
            .ok();
    }

    /// Trigger streaming download + strict SHA-256 + PE64 verification for the current candidate.
    pub fn trigger_download(&mut self, ctx: &egui::Context) {
        let Some(cand) = self.candidate.clone() else {
            return;
        };
        if self.phase == UpdatePhase::Downloading {
            return;
        }
        self.phase = UpdatePhase::Downloading;
        self.error_message = None;
        self.downloaded_bytes = 0;
        self.total_bytes = cand.asset_size;
        self.headline = format!("正在下载 {}…", cand.tag_name);
        self.sub_status = "流式下载并单遍校验 SHA-256 与 PE64 头".into();

        let cur_ver = AppSemVer::try_parse(Some(&self.current_version_label))
            .unwrap_or_else(|| AppSemVer::try_parse(Some("1.9.0")).expect("valid semver"));
        let endpoints = self.endpoints.clone();
        let dest = self.staging_dir.join(format!(
            "SerialTool_{}.exe",
            cand.version.to_normalized_string()
        ));
        let tx = self.msg_tx.clone();
        let wake = ctx.clone();

        std::thread::Builder::new()
            .name("UpdateDownloadWorker".into())
            .spawn(move || {
                let tx_prog = tx.clone();
                let wake_prog = wake.clone();
                let progress_cb = Arc::new(move |dl: u64, tot: u64| {
                    let _ = tx_prog.try_send(UpdateWorkerMsg::DownloadProgress {
                        downloaded: dl,
                        total: tot,
                    });
                    wake_prog.request_repaint();
                });

                let res = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|e| format!("创建异步运行时失败: {e}"))
                    .and_then(|rt| {
                        let client = UpdateServiceClient::new(cur_ver, endpoints)?;
                        rt.block_on(client.download_and_verify_with_progress(
                            &cand,
                            &dest,
                            Some(progress_cb),
                        ))
                    });
                let _ = tx.send(UpdateWorkerMsg::DownloadDone(res));
                wake.request_repaint();
            })
            .ok();
    }

    /// Poll async check/download worker messages. Returns `(need_repaint, settings_dirty)`.
    pub fn pump(&mut self, ctx: &egui::Context) -> (bool, bool) {
        let mut any = false;
        let mut settings_dirty = false;
        while let Ok(msg) = self.msg_rx.try_recv() {
            any = true;
            match msg {
                UpdateWorkerMsg::CheckDone(Ok(outcome)) => {
                    self.settings = outcome.updated_settings;
                    settings_dirty = true;
                    self.used_source = outcome.used_source;
                    self.downgraded_no_auto_replace = outcome.downgraded_no_auto_replace;
                    let chan = if self.settings.include_prerelease {
                        "预览版"
                    } else {
                        "正式版"
                    };
                    if outcome.skipped_by_cooldown {
                        self.phase = UpdatePhase::UpToDate;
                        self.headline = format!("当前已是最新版本 (v{})", self.current_version_label);
                        self.sub_status = format!("30 分钟冷却期内已跳过 · {chan}");
                    } else if let Some(cand) = outcome.candidate {
                        self.headline = format!("发现新版本 {}", cand.tag_name);
                        self.sub_status = if outcome.downgraded_no_auto_replace {
                            "GitHub 限流降级（无 SHA-256 摘要，仅支持手动下载）".into()
                        } else {
                            format!("来源：{} · 已提供 SHA-256 校验", self.used_source)
                        };
                        let auto_dl = self.settings.auto_download_in_background
                            && !outcome.downgraded_no_auto_replace
                            && cand.sha256_hex.is_some();
                        self.candidate = Some(cand);
                        self.phase = UpdatePhase::Available;
                        if auto_dl {
                            self.trigger_download(ctx);
                        }
                    } else {
                        self.candidate = None;
                        self.phase = UpdatePhase::UpToDate;
                        self.headline = format!("当前已是最新版本 (v{})", self.current_version_label);
                        self.sub_status =
                            format!("上次检查：刚刚 · {} · {chan}", self.used_source);
                    }
                }
                UpdateWorkerMsg::CheckDone(Err(err)) => {
                    self.phase = UpdatePhase::Error;
                    self.headline = "检查更新失败".into();
                    self.sub_status = "请检查网络连接或切换更新源".into();
                    self.error_message = Some(err);
                }
                UpdateWorkerMsg::DownloadProgress { downloaded, total } => {
                    self.downloaded_bytes = downloaded;
                    if total > 0 {
                        self.total_bytes = total;
                    }
                }
                UpdateWorkerMsg::DownloadDone(Ok(dl)) => {
                    self.downloaded_bytes = dl.total_bytes;
                    self.total_bytes = dl.total_bytes;
                    self.staged_outcome = Some(dl);
                    self.phase = UpdatePhase::ReadyToRestart;
                    self.headline = "新版已下载并校验通过".into();
                    self.sub_status =
                        "SHA-256 与 PE64 头校验完成，点击「重启更新」立即原位替换".into();
                }
                UpdateWorkerMsg::DownloadDone(Err(err)) => {
                    self.phase = UpdatePhase::Error;
                    self.headline = "下载或校验失败".into();
                    self.sub_status = "已自动清理受损临时文件，旧版未受影响".into();
                    self.error_message = Some(err);
                }
            }
        }
        (any, settings_dirty)
    }
}

/// Active-session summary passed into `draw_update_flyout` for restart confirmation.
#[derive(Debug, Clone, Default)]
pub struct ActiveSessionSummary {
    pub main_connected: bool,
    pub main_link_label: String,
    pub main_logging: bool,
    pub active_cyclic_timers: usize,
    pub active_terminal_count: usize,
    pub active_terminal_log_count: usize,
}

impl ActiveSessionSummary {
    #[must_use]
    pub fn has_any_activity(&self) -> bool {
        self.main_connected
            || self.main_logging
            || self.active_cyclic_timers > 0
            || self.active_terminal_count > 0
            || self.active_terminal_log_count > 0
    }

    #[must_use]
    pub fn warning_text(&self) -> String {
        let mut parts = Vec::new();
        if self.main_connected {
            parts.push(format!("主连接（{}）", self.main_link_label));
        }
        if self.active_cyclic_timers > 0 {
            parts.push(format!("{} 个定时发送任务", self.active_cyclic_timers));
        }
        if self.main_logging {
            parts.push("调试会话日志录制".into());
        }
        if self.active_terminal_count > 0 {
            parts.push(format!("{} 个活跃终端会话", self.active_terminal_count));
        }
        if self.active_terminal_log_count > 0 {
            parts.push(format!("{} 路终端实时日志", self.active_terminal_log_count));
        }
        format!(
            "当前存在活跃任务：{}。重启更新将先刷盘保存日志并断开上述会话；若暂不中断可取消。",
            parts.join("、")
        )
    }
}

/// Output actions emitted by `draw_update_flyout`.
#[derive(Debug, Clone, Default)]
pub struct UpdateFlyoutOutput {
    pub settings_changed: bool,
    pub trigger_check: bool,
    pub trigger_download: bool,
    pub confirm_restart_update: bool,
    pub open_release_url: Option<String>,
    pub close_requested: bool,
}

/// Draw the anchored 396px `UpdateFlyout` matching `09_update_flyout.png` 1:1.
pub fn draw_update_flyout(
    ctx: &egui::Context,
    palette: &Palette52,
    state: &mut UpdateFlyoutState,
    activity: &ActiveSessionSummary,
) -> UpdateFlyoutOutput {
    let mut out = UpdateFlyoutOutput::default();
    let screen = ctx.content_rect();
    let w = 396.0_f32.min((screen.width() - 24.0).max(320.0));
    let x = (screen.right() - w - 128.0).max(12.0);
    let y = 46.0;
    let (ent_op, ent_y) = animate_entrance(
        ctx,
        Id::NULL.with("update_flyout_entrance"),
        true,
        -6.0,
        0.14,
        0.16,
    );

    let area_resp = egui::Area::new(Id::NULL.with("update_flyout_area"))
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
                    ui.set_width(w - 28.0);
                    let max_h = (screen.height() - 78.0).max(340.0);
                    ui.set_max_height(max_h);

                    // Top header: blue `IconId::Update` + `版本与在线更新` + mono `v1.9.0` pill + `×`
                    ui.horizontal(|ui| {
                        let (ir, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                        paint_icon(
                            ui,
                            ir.center(),
                            15.5,
                            IconId::Update,
                            palette.color32(idx::TINT_TEXT),
                        );
                        ui.label(
                            RichText::new("版本与在线更新")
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
                        });
                    });
                    ui.add_space(10.0);

                    // Recovery banner if recently upgraded
                    if let Some(ref notice) = state.recovery_notice {
                        egui::Frame::new()
                            .fill(palette.color32(idx::OK_BG))
                            .corner_radius(CornerRadius::same(9))
                            .inner_margin(Margin::symmetric(10, 6))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(
                                    RichText::new(notice)
                                        .size(11.5)
                                        .color(palette.ok_text_color()),
                                );
                            });
                        ui.add_space(8.0);
                    }

                    // Main Status SubCard (`09_update_flyout.png`)
                    palette
                        .subcard_frame()
                        .inner_margin(Margin::symmetric(12, 10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            let (ico, ico_col) = match state.phase {
                                UpdatePhase::Error => (IconId::Warn, palette.color32(idx::ERR)),
                                UpdatePhase::ReadyToRestart | UpdatePhase::UpToDate => {
                                    (IconId::CheckCircle, palette.color32(idx::OK))
                                }
                                UpdatePhase::Available
                                | UpdatePhase::Downloading
                                | UpdatePhase::Checking => {
                                    (IconId::Update, palette.color32(idx::TINT_TEXT))
                                }
                            };
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                let (ir, _) =
                                    ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                                paint_icon(ui, ir.center(), 16.0, ico, ico_col);
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 2.0;
                                    ui.label(
                                        RichText::new(&state.headline)
                                            .size(12.8)
                                            .strong()
                                            .color(palette.color32(idx::TEXT)),
                                    );
                                    ui.label(
                                        RichText::new(&state.sub_status)
                                            .size(11.3)
                                            .color(palette.color32(idx::MUTED)),
                                    );
                                });
                            });

                            // Candidate details + Release notes
                            if let Some(ref cand) = state.candidate {
                                ui.add_space(8.0);
                                ui.horizontal_wrapped(|ui| {
                                    pill_badge(
                                        ui,
                                        &format!("v{}", state.current_version_label),
                                        palette.color32(idx::FILL),
                                        palette.color32(idx::MUTED),
                                    );
                                    ui.label(
                                        RichText::new("→").color(palette.color32(idx::MUTED)),
                                    );
                                    pill_badge(
                                        ui,
                                        &cand.tag_name,
                                        palette.color32(idx::TINT_BG),
                                        palette.color32(idx::TINT_TEXT),
                                    );
                                    if cand.is_prerelease {
                                        pill_badge(
                                            ui,
                                            "Preview",
                                            palette.color32(idx::WARN_BG),
                                            palette.color32(idx::WARN),
                                        );
                                    }
                                    if cand.asset_size > 0 {
                                        let mb = cand.asset_size as f64 / (1024.0 * 1024.0);
                                        ui.label(
                                            RichText::new(format!("{mb:.1} MB · SHA-256"))
                                                .size(11.0)
                                                .color(palette.color32(idx::MUTED)),
                                        );
                                    }
                                });
                                if !cand.title.trim().is_empty() {
                                    ui.add_space(4.0);
                                    ui.label(RichText::new(&cand.title).size(12.0).strong());
                                }
                                if !cand.release_notes.trim().is_empty() {
                                    ui.add_space(5.0);
                                    egui::Frame::new()
                                        .fill(palette.color32(idx::INPUT_BG))
                                        .stroke(Stroke::new(0.8, palette.color32(idx::SEPARATOR)))
                                        .corner_radius(CornerRadius::same(8))
                                        .inner_margin(Margin::same(8))
                                        .show(ui, |ui| {
                                            ScrollArea::vertical()
                                                .id_salt("update_notes_scroll")
                                                .max_height(104.0)
                                                .show(ui, |ui| {
                                                    ui.set_width(ui.available_width());
                                                    ui.label(
                                                        RichText::new(&cand.release_notes)
                                                            .size(11.5)
                                                            .color(palette.color32(idx::TEXT)),
                                                    );
                                                });
                                        });
                                }
                            }

                            // Download progress bar
                            if state.phase == UpdatePhase::Downloading {
                                ui.add_space(8.0);
                                let frac = if state.total_bytes > 0 {
                                    (state.downloaded_bytes as f32 / state.total_bytes as f32)
                                        .clamp(0.0, 1.0)
                                } else {
                                    0.0
                                };
                                ui.add(
                                    egui::ProgressBar::new(frac)
                                        .desired_height(6.0)
                                        .fill(palette.color32(idx::ACCENT)),
                                );
                                let dl_mb = state.downloaded_bytes as f64 / (1024.0 * 1024.0);
                                let tot_mb = state.total_bytes as f64 / (1024.0 * 1024.0);
                                ui.label(
                                    RichText::new(format!(
                                        "{dl_mb:.2} / {tot_mb:.2} MB ({:.0}%)",
                                        frac * 100.0
                                    ))
                                    .monospace()
                                    .size(11.0)
                                    .color(palette.color32(idx::MUTED)),
                                );
                            }

                            // Error banner
                            if let Some(ref err) = state.error_message {
                                ui.add_space(6.0);
                                egui::Frame::new()
                                    .fill(palette.color32(idx::DANGER_BG))
                                    .corner_radius(CornerRadius::same(8))
                                    .inner_margin(Margin::symmetric(8, 6))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.label(
                                            RichText::new(err)
                                                .size(11.5)
                                                .color(palette.color32(idx::ERR)),
                                        );
                                    });
                            }

                            // Active-session interruption confirmation banner
                            if state.restart_confirm_open {
                                ui.add_space(8.0);
                                egui::Frame::new()
                                    .fill(palette.color32(idx::WARN_BG))
                                    .stroke(Stroke::new(0.8, palette.color32(idx::WARN)))
                                    .corner_radius(CornerRadius::same(8))
                                    .inner_margin(Margin::same(9))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.label(
                                            RichText::new(activity.warning_text())
                                                .size(11.5)
                                                .color(palette.color32(idx::TEXT)),
                                        );
                                        ui.add_space(6.0);
                                        ui.horizontal(|ui| {
                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    ui.spacing_mut().item_spacing.x = 6.0;
                                                    if icon_text_button(
                                                        ui,
                                                        palette,
                                                        ButtonKind::Primary,
                                                        None,
                                                        "确认断开并重启",
                                                        vec2(114.0, 26.0),
                                                    )
                                                    .clicked()
                                                    {
                                                        state.restart_confirm_open = false;
                                                        out.confirm_restart_update = true;
                                                    }
                                                    if icon_text_button(
                                                        ui,
                                                        palette,
                                                        ButtonKind::Subtle,
                                                        None,
                                                        "稍后手动重启",
                                                        vec2(96.0, 26.0),
                                                    )
                                                    .clicked()
                                                    {
                                                        state.restart_confirm_open = false;
                                                    }
                                                },
                                            );
                                        });
                                    });
                            }
                        });

                    ui.add_space(10.0);

                    // Action row: left `GitHub 页面 ↗` (+ conditional `跳过此版`) | right `检查更新` / `立即下载` / `重启更新`
                    ui.horizontal(|ui| {
                        let page_url = state
                            .candidate
                            .as_ref()
                            .filter(|c| !c.html_url.is_empty())
                            .map(|c| c.html_url.clone())
                            .unwrap_or_else(|| format!("{DEFAULT_GITHUB_WEB_BASE}/releases"));
                        if ghost_trailing_icon_btn(ui, palette, "GitHub 页面", IconId::External)
                            .on_hover_text("在浏览器中打开 GitHub Releases 页面")
                            .clicked()
                        {
                            out.open_release_url = Some(page_url);
                        }
                        if let Some(ref cand) = state.candidate
                            && matches!(
                                state.phase,
                                UpdatePhase::Available | UpdatePhase::ReadyToRestart
                            )
                            && icon_text_button(
                                ui,
                                palette,
                                ButtonKind::Ghost,
                                None,
                                "跳过此版",
                                vec2(60.0, 28.0),
                            )
                            .clicked()
                        {
                            state.settings.skipped_version = cand.version.to_normalized_string();
                            state.candidate = None;
                            state.phase = UpdatePhase::UpToDate;
                            state.headline = "已跳过该版本提醒".into();
                            state.sub_status = "检测到更高版本时将自动恢复提醒".into();
                            out.settings_changed = true;
                        }

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            match state.phase {
                                UpdatePhase::ReadyToRestart => {
                                    if icon_text_button(
                                        ui,
                                        palette,
                                        ButtonKind::Primary,
                                        Some(IconId::Refresh),
                                        "重启更新",
                                        vec2(92.0, 30.0),
                                    )
                                    .clicked()
                                    {
                                        if activity.has_any_activity() {
                                            state.restart_confirm_open = true;
                                        } else {
                                            out.confirm_restart_update = true;
                                        }
                                    }
                                }
                                UpdatePhase::Available => {
                                    if !state.downgraded_no_auto_replace {
                                        if icon_text_button(
                                            ui,
                                            palette,
                                            ButtonKind::Primary,
                                            Some(IconId::Update),
                                            "立即下载",
                                            vec2(92.0, 30.0),
                                        )
                                        .clicked()
                                        {
                                            out.trigger_download = true;
                                        }
                                    }
                                    if icon_text_button(
                                        ui,
                                        palette,
                                        ButtonKind::Subtle,
                                        None,
                                        "重新检查",
                                        vec2(72.0, 30.0),
                                    )
                                    .clicked()
                                    {
                                        out.trigger_check = true;
                                    }
                                }
                                UpdatePhase::Checking | UpdatePhase::Downloading => {
                                    ui.label(
                                        RichText::new("处理中…")
                                            .size(11.5)
                                            .color(palette.color32(idx::MUTED)),
                                    );
                                }
                                _ => {
                                    if icon_text_button(
                                        ui,
                                        palette,
                                        ButtonKind::Tinted,
                                        Some(IconId::Refresh),
                                        "检查更新",
                                        vec2(92.0, 30.0),
                                    )
                                    .clicked()
                                    {
                                        out.trigger_check = true;
                                    }
                                }
                            }
                        });
                    });

                    ui.add_space(10.0);
                    ui.separator();
                    ui.add_space(9.0);

                    // Bottom 4 preference rows matching `09_update_flyout.png` 1:1
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        ui.label(
                            RichText::new("更新下载源")
                                .size(12.0)
                                .color(palette.color32(idx::TEXT)),
                        );
                        ui.label(
                            RichText::new(" · 镜像 / GitHub")
                                .size(11.0)
                                .color(palette.color32(idx::MUTED)),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let src_opts = [
                                "自动（优先镜像）",
                                "官方镜像 (cor2m4tes)",
                                "GitHub Releases",
                            ];
                            let mut src_idx = match state.settings.source_mode {
                                UpdateSourceMode::OfficialMirror => 1,
                                UpdateSourceMode::GitHub => 2,
                                UpdateSourceMode::Auto => 0,
                            };
                            if styled_combo(
                                ui,
                                palette,
                                "update_source_combo",
                                src_opts[src_idx],
                                "自动（优先镜像）",
                                &src_opts,
                                &mut src_idx,
                                168.0,
                                26.0,
                                true,
                            ) {
                                state.settings.source_mode = match src_idx {
                                    1 => UpdateSourceMode::OfficialMirror,
                                    2 => UpdateSourceMode::GitHub,
                                    _ => UpdateSourceMode::Auto,
                                };
                                out.settings_changed = true;
                            }
                        });
                    });

                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("启动时自动检查更新")
                                .size(12.0)
                                .color(palette.color32(idx::TEXT)),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ios_switch_xs(
                                ui,
                                palette,
                                &mut state.settings.auto_check_on_startup,
                            )
                            .changed()
                            {
                                out.settings_changed = true;
                            }
                        });
                    });

                    ui.add_space(7.0);
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("发现新版后台自动下载")
                                .size(12.0)
                                .color(palette.color32(idx::TEXT)),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ios_switch_xs(
                                ui,
                                palette,
                                &mut state.settings.auto_download_in_background,
                            )
                            .changed()
                            {
                                out.settings_changed = true;
                            }
                        });
                    });

                    ui.add_space(7.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        ui.label(
                            RichText::new("接收预览版 (Preview)")
                                .size(12.0)
                                .color(palette.color32(idx::TEXT)),
                        );
                        ui.label(
                            RichText::new(" · 尝鲜测试通道")
                                .size(11.0)
                                .color(palette.color32(idx::MUTED)),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ios_switch_xs(ui, palette, &mut state.settings.include_prerelease)
                                .changed()
                            {
                                out.settings_changed = true;
                            }
                        });
                    });
                });
        });

    state.last_flyout_rect = Some(area_resp.response.rect);
    out
}

fn ghost_trailing_icon_btn(
    ui: &mut Ui,
    palette: &Palette52,
    label: &str,
    icon: IconId,
) -> egui::Response {
    let font_id = FontId::new(11.5, FontFamily::Proportional);
    let fg = palette.color32(idx::MUTED);
    let tw = ui.fonts_mut(|f| {
        f.layout_no_wrap(label.to_owned(), font_id.clone(), fg)
            .size()
            .x
    });
    let (rect, resp) = ui.allocate_exact_size(vec2(tw + 28.0, 28.0), Sense::click());
    if resp.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(7), palette.color32(idx::HOVER));
    }
    let col = if resp.hovered() {
        palette.color32(idx::TEXT)
    } else {
        fg
    };
    ui.painter().text(
        Pos2::new(rect.left() + 6.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        font_id,
        col,
    );
    paint_icon(
        ui,
        Pos2::new(rect.right() - 10.0, rect.center().y),
        12.0,
        icon,
        col,
    );
    resp
}
