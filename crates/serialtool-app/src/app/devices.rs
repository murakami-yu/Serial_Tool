//! Session routing shared by the main window and the native Ultra viewport.
use super::*;
use serialtool_platform::paths::{backup_corrupt, write_text_atomic};

impl SerialToolApp {
    pub(super) fn session_id(&self) -> u64 {
        self.device.slot as u64 + 1
    }

    pub(super) fn sessions(&self) -> impl Iterator<Item = &DeviceSession> {
        std::iter::once(self.device.as_ref()).chain(self.parked.iter().map(|p| p.session.as_ref()))
    }

    // Keep the pinned terminal with its transport. No handle is reopened and no buffer is copied.
    fn swap_device(&mut self, parked: usize) {
        let other = &mut self.parked[parked];
        std::mem::swap(&mut self.device, &mut other.session);
        std::mem::swap(&mut self.terminal.tabs[0], &mut *other.monitor);
    }

    pub(super) fn for_each_device(&mut self, mut f: impl FnMut(&mut Self)) {
        f(self);
        for i in 0..self.parked.len() {
            self.swap_device(i);
            f(self);
            self.swap_device(i);
        }
    }

    fn device_settings(&self, d: &DeviceSession, s: &mut UiSettingsFile) {
        let dir = d
            .debug
            .log_path
            .parent()
            .filter(|dir| !self.is_default_session_log_dir(dir));
        d.store_settings(s, dir.map(|dir| dir.display().to_string()));
    }

    pub(super) fn save_devices(&mut self) {
        let primary = self.sessions().find(|d| d.slot == 0).unwrap();
        let mut s = self.ui_settings_raw.clone();
        self.palette.write_to_ui_settings(&mut s);
        s.performance_mode = Some(format_mode(self.perf.mode()).to_owned());
        self.device_settings(primary, &mut s);
        let _ = self.storage.save_ui_settings(&s);
        if self.dirty_frames_since.is_some() {
            let _ = self.storage.save_send_frames(&primary.debug.send_frames);
        }
        if self.dirty_replies_since.is_some() {
            let _ = self.storage.save_auto_replies(&primary.debug.auto_replies);
        }
        if self.dirty_plots_since.is_some() {
            let _ = self.storage.save_field_plots(&primary.chart.field_plots);
        }
        if !self.parked.is_empty() {
            let mut workspace = SavedWorkspace {
                layout: self.ultra.layout.clone(),
                ..Default::default()
            };
            let mut devices: Vec<_> = self.sessions().collect();
            devices.sort_by_key(|d| d.slot);
            for d in devices {
                workspace.aliases.push(d.alias.clone());
                if d.slot == 0 {
                    continue;
                }
                let mut settings = UiSettingsFile::default();
                self.device_settings(d, &mut settings);
                workspace.extra.push(SavedDevice {
                    settings,
                    frames: d.debug.send_frames.clone(),
                    replies: d.debug.auto_replies.clone(),
                    plots: d.chart.field_plots.clone(),
                });
            }
            if let Ok(text) = serde_json::to_string_pretty(&workspace)
                && let Err(err) = write_text_atomic(&self.storage.write_path(ULTRA_FILE), &text)
            {
                self.device.debug.hot_hint = Some((format!("监控配置保存失败：{err}"), true));
            }
        }
        self.ui_settings_raw = s;
    }

    fn init_slots(&mut self) {
        if !self.parked.is_empty() {
            return;
        }
        let path = self.storage.read_path(ULTRA_FILE);
        let mut cfg = std::fs::read(&path)
            .ok()
            .and_then(|raw| {
                let parsed = serde_json::from_slice::<SavedWorkspace>(&raw).ok();
                if parsed.is_none() {
                    let _ = backup_corrupt(&path);
                }
                parsed
            })
            .unwrap_or_default();
        cfg.layout.validate();
        self.ultra.layout = cfg.layout;
        self.device.alias = cfg.aliases.first().cloned().unwrap_or_default();
        let mut profiles = cfg.extra.into_iter();
        for slot in 1..4 {
            let profile = profiles.next().unwrap_or_else(|| {
                let mut profile = SavedDevice {
                    frames: serialtool_core::config::default_send_frames(),
                    replies: serialtool_core::config::default_auto_replies(),
                    plots: serialtool_core::config::default_field_plots(),
                    ..Default::default()
                };
                profile.settings.session_log_dir =
                    Some(self.resolved_session_log_dir().display().to_string());
                profile.settings.selected_port_name = self
                    .device
                    .debug
                    .ports
                    .iter()
                    .find(|port| {
                        !self.sessions().any(|d| {
                            d.debug
                                .selected_port_name
                                .eq_ignore_ascii_case(&port.port_name)
                        })
                    })
                    .map(|port| port.port_name.clone());
                profile
            });
            let mut session = DeviceSession::new(
                slot,
                &profile.settings,
                profile.frames,
                profile.replies,
                profile.plots,
                &self.templates,
                &self.storage.roots().logs_dir,
                self.device.debug.ports.clone(),
                self.device.connect_mgr.sharing_ports(),
            );
            session.alias = cfg.aliases.get(slot).cloned().unwrap_or_default();
            let mut monitor = Box::new(TerminalSessionTab::new_main_monitor(
                self.perf.terminal_scrollback(),
            ));
            monitor.id = slot as u64 + 1;
            self.parked.push(ParkedDevice { session, monitor });
        }
    }

    pub(super) fn open_ultra(&mut self, ctx: &Context) {
        self.init_slots();
        self.ultra.open = true;
        self.ultra.layout.count = self.ultra.layout.count.max(self.device.slot + 1);
        self.ultra.focus = true;
        self.mark_ui_dirty();
        ctx.request_repaint();
    }

    fn select_device(&mut self, ctx: &Context, slot: usize) {
        if let Some(i) = self.parked.iter().position(|d| d.session.slot == slot) {
            let debug = &mut self.device.debug;
            debug.baud_combo.close();
            debug.quick_color_pop.open = false;
            debug.filter_help_open = false;
            debug.tx_history_open = false;
            self.terminal.pending_multiline_paste = None;
            self.swap_device(i);
            self.ultra.renaming = false;
            ctx.memory_mut(|m| m.stop_text_input());
        }
        self.flyout_ctrl.close_all();
        self.set_active_view(ctx, AppView::Debug);
        ctx.request_repaint();
    }

    pub(super) fn device_bar(&mut self, ui: &mut Ui) {
        if self.parked.is_empty() || self.active_view != AppView::Debug {
            return;
        }
        let ctx = ui.ctx().clone();
        let mut selected = None;
        egui::Panel::top("device_selector")
            .exact_size(37.)
            .frame(
                egui::Frame::new()
                    .fill(self.palette.color32(idx::MAIN_BG))
                    .inner_margin(Margin::symmetric(12, 3)),
            )
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    let w = ((ui.available_width() - 218.) / 4.).clamp(96., 248.);
                    for slot in 0..4 {
                        let d = self.sessions().find(|d| d.slot == slot).unwrap();
                        let dot = if d.debug.is_connected {
                            "●"
                        } else if d.debug.is_connecting {
                            "…"
                        } else {
                            "○"
                        };
                        let name = d.title();
                        let text = format!("{dot}  {name}");
                        if ui
                            .add_sized(
                                [w, 28.],
                                egui::Button::new(text)
                                    .selected(self.device.slot == slot)
                                    .truncate(),
                            )
                            .on_hover_text(d.description())
                            .clicked()
                        {
                            selected = Some(slot);
                        }
                    }
                    let rename = ui.button("设备名称").clicked();
                    if rename {
                        self.ultra.renaming = !self.ultra.renaming;
                    }
                    if self.ultra.renaming {
                        let edit = ui.add(
                            egui::TextEdit::singleline(&mut self.device.alias)
                                .desired_width(95.)
                                .hint_text("自定义名称")
                                .char_limit(18),
                        );
                        if rename {
                            edit.request_focus();
                        }
                        if edit.changed() {
                            self.mark_ui_dirty()
                        }
                        if edit.lost_focus() {
                            self.ultra.renaming = false;
                        }
                    }
                })
            });
        if let Some(slot) = selected {
            self.select_device(&ctx, slot);
        }
    }

    pub(super) fn show_ultra(&mut self, ctx: &Context) {
        if !self.ultra.open {
            return;
        }
        let id = egui::ViewportId::from_hash_of("serial-tool-ultra");
        let active = self.device.slot;
        let mut slots: Vec<_> = std::iter::once(self.device.as_mut())
            .chain(self.parked.iter_mut().map(|p| p.session.as_mut()))
            .collect();
        slots.sort_by_key(|s| s.slot);
        let screen = ctx
            .input(|i| i.viewport().monitor_size)
            .unwrap_or(egui::vec2(1360., 960.));
        let action = ctx.show_viewport_immediate(
            id,
            egui::ViewportBuilder::default()
                .with_title(format!(
                    "Ultra Mode · Serial Tool v{}",
                    env!("SERIALTOOL_RELEASE_LABEL")
                ))
                .with_inner_size([
                    (screen.x - 80.).clamp(620., 1160.),
                    (screen.y - 110.).clamp(540., 820.),
                ])
                .with_min_inner_size([620., 540.]),
            |ui, _| {
                if ui.input(|i| i.viewport().close_requested()) {
                    return UltraAction::Close;
                }
                self.ultra.show(ui, &self.palette, &mut slots, active)
            },
        );
        if std::mem::take(&mut self.ultra.focus) {
            ctx.send_viewport_cmd_to(id, ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd_to(id, ViewportCommand::Focus);
        }
        if std::mem::take(&mut self.ultra.dirty) {
            self.mark_ui_dirty();
        }
        self.handle_ultra_action(ctx, action);
    }

    fn handle_ultra_action(&mut self, ctx: &Context, action: UltraAction) {
        match action {
            UltraAction::None => {}
            UltraAction::Close => {
                self.ultra.close();
                ctx.request_repaint();
            }
            UltraAction::Debug(slot) => {
                self.select_device(ctx, slot);
                ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, ViewportCommand::Focus);
            }
            UltraAction::Send(slot) => {
                let parked = self.parked.iter().position(|d| d.session.slot == slot);
                if let Some(i) = parked {
                    self.swap_device(i);
                }
                if self.device.slot == slot && self.device.debug.is_connected {
                    self.send_composer();
                }
                if let Some(i) = parked {
                    self.swap_device(i);
                }
                ctx.request_repaint();
            }
        }
    }

    pub(super) fn shutdown_devices(&mut self) {
        self.for_each_device(|app| {
            if let Some(logger) = app.device.session_logger.take() {
                let _ = logger.close();
                app.device.debug.log_active = false;
            }
            app.disconnect_main(true);
            app.terminal.tabs[0].stop_live_log();
        });
    }
}
