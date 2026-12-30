//! Session routing shared by the main window and the native Ultra viewport.
use super::*;
use serialtool_platform::paths::{backup_corrupt, write_text_atomic};

impl SavedWorkspace {
    pub(super) fn load(storage: &ConfigStorage) -> Self {
        let path = storage.read_path(ULTRA_FILE);
        let mut cfg = std::fs::read(&path)
            .ok()
            .and_then(|raw| {
                let parsed = serde_json::from_slice::<Self>(&raw).ok();
                if parsed.is_none() {
                    let _ = backup_corrupt(&path);
                }
                parsed
            })
            .unwrap_or_default();
        cfg.layout.validate();
        cfg
    }

    fn update_alias(&mut self, slot: usize, alias: &str) {
        self.aliases
            .resize_with(self.aliases.len().max(slot + 1), String::new);
        self.aliases[slot] = alias.to_owned();
    }

    fn set_extra(&mut self, slot: usize, profile: SavedDevice) {
        self.extra
            .resize_with(self.extra.len().max(slot), Default::default);
        self.extra[slot - 1] = profile;
    }
}

impl SerialToolApp {
    pub(super) fn session_id(&self) -> u64 {
        // The monitor follows its transport, even if the device takes over slot zero.
        self.terminal.tabs[0].id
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

    pub(super) fn service_devices(&mut self, ctx: &Context) -> bool {
        // Swapping a parked device into self.device must not promote it to foreground.
        let foreground = (!self.ultra.open).then_some(self.device.slot);
        let policy = self.palette_flyout_state.resources;
        // Observe the active tab across both independent and main SSH pumps.
        // A failed login or an exit in a background session must not navigate.
        let watching_ssh = !self.ultra.open
            && self.active_view == AppView::Terminal
            && self.terminal.active_ssh_connected();
        let mut repaint = self.terminal.pump_all();
        self.for_each_device(|app| {
            let visible = foreground == Some(app.device.slot);
            let monitor_visible = visible
                && app.active_view == AppView::Terminal
                && app.terminal.active_tab_idx == 0;
            repaint |= app.terminal.tabs[0].pump_monitor(monitor_visible || policy.terminal_continuous);
            let device = &mut app.device;
            device.wave_visible = visible && app.active_view == AppView::Chart
                && device.chart.active_tab == 0;
            if device.wave_visible || !device.chart.has_wave_cache() {
                device.wave_hidden_since = None;
            } else {
                let since = device.wave_hidden_since.get_or_insert_with(Instant::now);
                match policy.wave_cache {
                    WaveCacheLifetime::Keep => {}
                    WaveCacheLifetime::AfterMinute if since.elapsed() < Duration::from_secs(60) => {
                        ctx.request_repaint_after(Duration::from_secs(60).saturating_sub(since.elapsed()));
                    }
                    _ => {
                        device.chart.release_wave_cache();
                        device.wave_hidden_since = None;
                    }
                }
            }
            let connecting_here = visible && app.active_view == AppView::Debug
                && device.debug.is_connecting;
            repaint |= app.tick_device(ctx);
            if connecting_here && app.device.debug.is_connected
                && matches!(app.device.main_transport, MainTransport::Ssh(_))
            {
                app.set_active_view(ctx, AppView::Terminal);
                app.terminal.focus_main_ssh(ctx);
            }
        });
        if watching_ssh && !self.terminal.active_ssh_connected() {
            self.terminal.pending_multiline_paste = None;
            self.set_active_view(ctx, AppView::Debug);
            repaint = true;
        }
        repaint
    }

    pub(super) fn resource_usage(&self) -> serialtool_ui::palette_flyout::ResourceUsage {
        serialtool_ui::palette_flyout::ResourceUsage {
            devices: 1 + self.parked.len(),
            monitors: usize::from(self.terminal.tabs[0].engine_loaded())
                + self.parked.iter().filter(|d| d.monitor.engine_loaded()).count(),
            waves: self.sessions().filter(|d| d.chart.has_wave_cache()).count(),
            parsers: self.sessions().filter(|d| d.frame_parser.is_some()).count(),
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
        s.ultra_transition = Some(self.palette_flyout_state.ultra_effect.key().to_owned());
        let policy = self.palette_flyout_state.resources;
        s.resource_settings = (policy != Default::default()).then_some(policy);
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
        if !self.parked.is_empty()
            || !primary.alias.is_empty()
            || !self.saved_workspace.aliases.is_empty()
            || self.saved_workspace.sidebar.is_some()
        {
            // Overwrite only active profiles. A previous four-pane workspace may
            // still contain settings for devices the user hasn't enabled today.
            let mut workspace = std::mem::take(&mut self.saved_workspace);
            workspace.layout = self.ultra.layout.clone();
            for d in self.sessions() {
                workspace.update_alias(d.slot, &d.alias);
                if d.slot > 0 {
                    let mut settings = UiSettingsFile::default();
                    self.device_settings(d, &mut settings);
                    workspace.set_extra(
                        d.slot,
                        SavedDevice {
                            settings,
                            frames: d.debug.send_frames.clone(),
                            replies: d.debug.auto_replies.clone(),
                            plots: d.chart.field_plots.clone(),
                        },
                    );
                }
            }
            if let Ok(text) = serde_json::to_string_pretty(&workspace)
                && let Err(err) = write_text_atomic(&self.storage.write_path(ULTRA_FILE), &text)
            {
                self.device.debug.hot_hint = Some((format!("监控配置保存失败：{err}"), true));
            }
            self.saved_workspace = workspace;
        }
        self.ui_settings_raw = s;
    }

    fn fresh_profile(&self) -> SavedDevice {
        let mut profile = SavedDevice {
            frames: serialtool_core::config::default_send_frames(),
            replies: serialtool_core::config::default_auto_replies(),
            plots: serialtool_core::config::default_field_plots(),
            ..Default::default()
        };
        profile.settings.session_log_dir =
            Some(self.resolved_session_log_dir().display().to_string());
        profile
    }

    pub(super) fn add_device(&mut self, ctx: &Context) {
        let Some(slot) = (1..MAX_DEVICES).find(|&i| !self.sessions().any(|d| d.slot == i)) else {
            return;
        };
        let profile = self
            .saved_workspace
            .extra
            .get_mut(slot - 1)
            .map(std::mem::take)
            .unwrap_or_else(|| self.fresh_profile());
        let mut session = DeviceSession::new(
            slot,
            &profile.settings,
            profile.frames,
            profile.replies,
            profile.plots,
            &self.storage.roots().logs_dir,
            self.device.debug.ports.clone(),
            self.device.connect_mgr.sharing_ports(),
        );
        session.alias = self
            .saved_workspace
            .aliases
            .get(slot)
            .cloned()
            .unwrap_or_default();
        let mut monitor = Box::new(TerminalSessionTab::new_main_monitor(
            self.perf.terminal_scrollback(),
        ));
        monitor.id = (1..=MAX_DEVICES as u64)
            .find(|&id| id != self.session_id() && self.parked.iter().all(|p| p.monitor.id != id))
            .expect("a free device slot has a free monitor ID");
        self.parked.push(ParkedDevice { session, monitor });
        self.ultra.show_count(self.parked.len() + 1);
        if self.ultra.open {
            self.select_ultra_device(ctx, slot);
        } else {
            self.select_device(ctx, slot);
        }
        self.mark_ui_dirty();
    }

    fn remove_device(&mut self, ctx: &Context, slot: usize) {
        if self.parked.is_empty() {
            return;
        }
        if self.ultra.open && self.ultra.selected == slot {
            self.close_ultra_editor(ctx);
            self.ultra.selected = 0;
        }
        let replacement = self
            .sessions()
            .map(|s| s.slot)
            .filter(|&s| s != slot)
            .min()
            .unwrap();
        if self.device.slot == slot {
            self.select_device(ctx, replacement);
        }
        let Some(i) = self.parked.iter().position(|p| p.session.slot == slot) else {
            return;
        };
        // Run the normal teardown with the matching monitor and connection selected.
        self.swap_device(i);
        self.shutdown_device();
        self.swap_device(i);
        self.parked.swap_remove(i);

        // Only the persisted slot changes. Leave the live monitor, session key,
        // pending notices, drafts and all other devices' slot numbers intact.
        let slot = if slot == 0 {
            self.with_device(replacement, |app| app.device.slot = 0);
            if self.ultra.selected == replacement {
                self.ultra.selected = 0;
            }
            let now = Instant::now();
            self.dirty_frames_since = Some(now);
            self.dirty_replies_since = Some(now);
            self.dirty_plots_since = Some(now);
            replacement
        } else {
            slot
        };
        if self.saved_workspace.extra.len() > slot
            || self.saved_workspace.aliases.len() > slot + 1
            || self.sessions().any(|s| s.slot > slot)
        {
            self.saved_workspace.update_alias(slot, "");
            self.saved_workspace.set_extra(slot, self.fresh_profile());
        } else {
            self.saved_workspace.aliases.truncate(slot);
            self.saved_workspace.extra.truncate(slot - 1);
        }
        self.ultra
            .show_count(self.ultra.layout.count.min(self.parked.len() + 1));
        self.mark_ui_dirty();
        ctx.request_repaint();
    }

    pub(super) fn change_mode(&mut self, ctx: &Context, enter: bool) {
        self.device.debug.reader.close();
        self.flyout_ctrl.close_all();
        egui::Popup::close_all(ctx);
        ctx.memory_mut(|m| m.stop_text_input());
        self.pending_device_removal = None;
        if enter {
            self.terminal.cancel_preedit();
            self.open_ultra(ctx);
        } else {
            self.close_ultra_editor(ctx);
            self.ultra.close();
            self.sync_dwm_colors();
            ctx.request_repaint();
        }
    }

    pub(super) fn open_ultra(&mut self, ctx: &Context) {
        if self.ultra.open {
            return;
        }
        self.dismiss_session_controls();
        self.ultra.open = true;
        self.ultra.selected = self.device.slot;
        self.ultra.sidebar = self.saved_workspace.sidebar.unwrap_or(Sidebar::Expanded);
        snap_scalar(
            ctx,
            egui::Id::NULL.with("ultra_sidebar_width"),
            if self.ultra.sidebar == Sidebar::Collapsed { 54. } else { 276. },
        );
        // Match show_ultra's pane order, including gaps left by removed devices.
        let mut slots: Vec<_> = self.sessions().map(|s| s.slot).collect();
        slots.sort_unstable();
        let position = slots.partition_point(|&slot| slot < self.device.slot);
        if position >= self.ultra.layout.count {
            self.ultra.show_count(position + 1);
        }
        // Only on entry. Screenshot and benchmark runs must never open local ports.
        if self.qa_runner.is_none() && self.bench_phase == BenchPhase::None {
            for slot in slots.into_iter().take(self.ultra.layout.count) {
                self.with_device(slot, |app| app.connect_ultra_serial(ctx));
            }
        }
        self.sync_dwm_colors();
        ctx.request_repaint();
    }

    fn connect_ultra_serial(&mut self, ctx: &Context) {
        let d = &self.device.debug;
        if d.conn_type_index != 0 || d.is_connected || d.is_connecting {
            return;
        }
        // Use the same live port list as the selector. Never substitute another COM port.
        if d.ports
            .iter()
            .any(|p| p.port_name.eq_ignore_ascii_case(&d.selected_port_name))
        {
            self.connect_main(ctx);
        } else if !d.selected_port_name.trim().is_empty() {
            self.report_connect_failure(
                Some(d.selected_port_name.clone()),
                "设备不在端口列表中，请检查连接并刷新端口列表".into(),
            );
        }
    }

    fn select_device(&mut self, ctx: &Context, slot: usize) {
        if let Some(i) = self.parked.iter().position(|d| d.session.slot == slot) {
            let debug = &mut self.device.debug;
            debug.reader.close();
            debug.baud_combo.close();
            debug.quick_color_pop.open = false;
            debug.filter_help_open = false;
            debug.tx_history_open = false;
            self.terminal.pending_multiline_paste = None;
            self.swap_device(i);
            ctx.memory_mut(|m| m.stop_text_input());
        }
        self.flyout_ctrl.close_all();
        if !self.ultra.open {
            self.set_active_view(ctx, AppView::Debug);
        }
        ctx.request_repaint();
    }

    // None while waiting, Some(false) on cancellation, Some(true) only on explicit confirmation.
    fn removal_prompt(&self, ui: &mut Ui, d: &DeviceSession) -> Option<bool> {
        ui.strong(format!("删除设备 {}？", d.slot + 1));
        ui.label(d.title());
        if d.debug.is_connected || d.debug.is_connecting {
            ui.colored_label(self.palette.color32(idx::ERR), "该设备的连接将立即断开。");
        }
        ui.label("将清除配置和草稿，保留已保存的日志。");
        ui.add_space(4.);
        ui.horizontal(|ui| {
            if serialtool_ui::widgets::danger_button(
                ui,
                &self.palette,
                "确认删除",
                egui::vec2(98., 30.),
            )
            .clicked()
            {
                Some(true)
            } else if serialtool_ui::subtle_button(ui, &self.palette, "取消", egui::vec2(98., 30.))
                .clicked()
            {
                Some(false)
            } else {
                None
            }
        })
        .inner
    }

    fn ultra_removal_prompt(&mut self, ctx: &Context, slot: usize) {
        let response = egui::Modal::new(egui::Id::unique(("ultra_remove", slot)))
            .frame(
                egui::Frame::popup(&ctx.global_style())
                    .fill(self.palette.get(idx::POP_BG).opaque().to_color32())
                    .inner_margin(Margin::same(18))
                    .corner_radius(12),
            )
            .show(ctx, |ui| {
                ui.set_width(302.);
                ui.spacing_mut().item_spacing.y = 8.;
                let Some(device) = self
                    .sessions()
                    .find(|d| d.slot == slot && !self.parked.is_empty())
                else {
                    return Some(false);
                };
                self.removal_prompt(ui, device)
            });
        if response.inner.is_some() || response.should_close() {
            self.pending_device_removal = None;
            if response.inner == Some(true) {
                self.remove_device(ctx, slot);
            }
            ctx.request_repaint();
        }
    }

    pub(super) fn device_menu(&mut self, anchor: &egui::Response) {
        if anchor.clicked() {
            self.flyout_ctrl.close_all();
            self.pending_device_removal = None;
        }
        let mut picked = None;
        let mut add = false;
        let mut remove = None;
        let mut pending = self.pending_device_removal;
        let frame = egui::Frame::menu(&anchor.ctx.global_style())
            .fill(self.palette.get(idx::POP_BG).opaque().to_color32())
            .inner_margin(Margin::same(8));
        // Line up the menu with the connection card, including when the rail is narrow.
        let left = self.device.debug.last_left_sidebar_rect.left() + 8.;
        let dropdown = serialtool_ui::widgets::Dropdown::menu(anchor);
        let popup = egui::Popup::menu(anchor)
            .anchor(anchor.rect.with_min_x(left))
            .frame(egui::Frame::NONE)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .gap(6.0)
            .width(262.)
            .show(dropdown.frame(frame, false, |ui| {
                ui.spacing_mut().item_spacing.y = 4.;
                ui.spacing_mut().button_padding.x = 7.;
                if let Some(slot) = pending
                    && let Some(d) = self.sessions().find(|d| d.slot == slot)
                {
                    if let Some(confirmed) = self.removal_prompt(ui, d) {
                        pending = None;
                        if confirmed {
                            remove = Some(slot);
                            ui.close();
                        }
                    }
                    return;
                }
                let count = self.parked.len() + 1;
                let mut sessions: Vec<_> = self.sessions().collect();
                sessions.sort_by_key(|d| d.slot);
                for d in sessions {
                    let (color, state) = if d.debug.is_connected {
                        (idx::OK, "已连接")
                    } else if d.debug.is_connecting {
                        (idx::WARN, "连接中")
                    } else {
                        (idx::MUTED, "未连接")
                    };
                    let selected = d.slot == self.device.slot;
                    let label =
                        egui::RichText::new(d.title()).color(self.palette.color32(idx::TEXT));
                    ui.horizontal(|ui| {
                        let remove_size = egui::vec2(44., 32.);
                        let button_width =
                            ui.available_width() - ui.spacing().item_spacing.x - remove_size.x;
                        let response = ui
                            .add_sized(
                                [button_width, 32.],
                                egui::Button::new(label)
                                    .right_text(
                                        egui::RichText::new(state)
                                            .size(11.5)
                                            .color(self.palette.color32(color)),
                                    )
                                    .selected(selected)
                                    .truncate(),
                            )
                            .on_hover_text(format!("设备 {}\n{}", d.slot + 1, d.description()));
                        if response.clicked() {
                            picked = Some(d.slot);
                            ui.close();
                        }
                        let delete = egui::Button::new(
                            egui::RichText::new("删除")
                                .size(12.)
                                .color(self.palette.color32(idx::ERR)),
                        )
                        .min_size(remove_size)
                        .frame(false);
                        if ui
                            .add_enabled(count > 1, delete)
                            .on_disabled_hover_text("至少保留一台设备")
                            .on_hover_text(format!("删除设备 {}", d.slot + 1))
                            .clicked()
                        {
                            pending = Some(d.slot);
                        }
                    });
                }
                ui.separator();
                if count < MAX_DEVICES {
                    if ui
                        .button(
                            egui::RichText::new("＋  添加设备")
                                .color(self.palette.color32(idx::ACCENT)),
                        )
                        .clicked()
                    {
                        add = true;
                        ui.close();
                    }
                } else {
                    ui.weak("已启用 4 台设备");
                }
                ui.separator();
                ui.label(format!("设备 {} 的名称", self.device.slot + 1));
                let edit = ui.add(
                    serialtool_ui::input::centered_text(&mut self.device.alias)
                        .id_salt(("device-name", self.device.slot))
                        .hint_text("自定义名称")
                        .char_limit(18),
                );
                if edit.changed() {
                    self.mark_ui_dirty();
                }
                if edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    ui.close();
                }
            }));
        self.pending_device_removal = popup.and(pending);
        if let Some(slot) = remove {
            self.remove_device(&anchor.ctx, slot);
        } else if add {
            self.add_device(&anchor.ctx);
        } else if let Some(slot) = picked {
            self.select_device(&anchor.ctx, slot);
        }
    }

    // Temporarily bind the target to the existing connection and send handlers.
    // The main view's selection and its pinned terminal are restored before drawing.
    fn with_device(&mut self, slot: usize, f: impl FnOnce(&mut Self)) {
        if slot == self.device.slot {
            f(self);
        } else if let Some(i) = self.parked.iter().position(|d| d.session.slot == slot) {
            self.swap_device(i);
            f(self);
            self.swap_device(i);
        }
    }

    fn dismiss_session_controls(&mut self) {
        let debug = &mut self.device.debug;
        debug.tx_history_open = false;
        debug.baud_combo.close();
        debug.quick_color_pop.open = false;
        debug.card_drag.reset_all();
        debug.sidebar_anim_initialized = false;
        debug.pending_rail_scroll_card = None;
    }

    fn set_ultra_sidebar(&mut self, sidebar: Sidebar) {
        self.ultra.sidebar = sidebar;
        if self.saved_workspace.sidebar != Some(sidebar) {
            self.saved_workspace.sidebar = Some(sidebar);
            self.mark_ui_dirty();
        }
    }

    pub(super) fn close_ultra_editor(&mut self, ctx: &Context) {
        self.with_device(self.ultra.selected, Self::dismiss_session_controls);
        self.ultra.sidebar = Sidebar::Hidden;
        snap_scalar(ctx, egui::Id::NULL.with("ultra_sidebar_width"), 276.);
        ctx.memory_mut(|m| m.stop_text_input());
        ctx.request_repaint();
    }

    fn select_ultra_device(&mut self, ctx: &Context, slot: usize) {
        // The new pane's composer may already have focus. Only dismiss the previous controls.
        if self.ultra.selected != slot {
            self.with_device(self.ultra.selected, Self::dismiss_session_controls);
            self.ultra.selected = slot;
        }
        ctx.request_repaint();
    }

    pub(super) fn escape_ultra_editor(&mut self, ctx: &Context) {
        if self.sessions().any(|s| s.debug.tx_history_open) {
            self.for_each_device(|app| app.device.debug.tx_history_open = false);
            return;
        }
        let slot = self.ultra.selected;
        let Some((popup, connecting)) = self.sessions().find(|s| s.slot == slot).map(|s| {
            let d = &s.debug;
            (d.quick_color_pop.open || d.baud_combo.is_open, d.is_connecting)
        }) else {
            return;
        };
        if popup {
            // The popup handles Escape on its own.
            return;
        }
        if !self.ultra.clear_selection() && !self.ultra.close_find() {
            if connecting {
                self.with_device(slot, Self::cancel_pending_connect);
            } else if self.ultra.sidebar != Sidebar::Hidden {
                self.close_ultra_editor(ctx);
                self.set_ultra_sidebar(Sidebar::Hidden);
            }
        }
    }

    fn ultra_editor(&mut self, ui: &mut Ui) {
        use crate::debug_view::{DebugViewOutput, SidebarHost, draw_session_sidebar};
        let mut out = DebugViewOutput::default();
        let device = &mut *self.device;
        let mut collapsed = self.ultra.sidebar == Sidebar::Collapsed;
        draw_session_sidebar(
            ui,
            &mut self.palette,
            &mut device.debug,
            &self.templates,
            SidebarHost::Ultra {
                slot: device.slot,
                alias: &mut device.alias,
                collapsed: &mut collapsed,
            },
            &mut out,
        );
        let sidebar = if collapsed {
            Sidebar::Collapsed
        } else {
            Sidebar::Expanded
        };
        if sidebar != self.ultra.sidebar {
            self.set_ultra_sidebar(sidebar);
        }
        self.handle_debug_output(ui.ctx(), out);
    }

    pub(super) fn show_ultra(&mut self, ui: &mut Ui, body: Option<&mut transition::Body>) {
        if self.ultra.sidebar != Sidebar::Hidden {
            self.with_device(self.ultra.selected, |app| app.ultra_editor(ui));
        }
        let mut slots: Vec<_> = std::iter::once(self.device.as_mut())
            .chain(self.parked.iter_mut().map(|p| p.session.as_mut()))
            .collect();
        slots.sort_by_key(|s| s.slot);
        let action = self.ultra.show(ui, &self.palette, &mut slots, body);
        if !slots
            .iter()
            .take(self.ultra.layout.count)
            .any(|d| d.slot == self.ultra.selected)
        {
            self.close_ultra_editor(ui.ctx());
            self.ultra.selected = 0;
        }
        if std::mem::take(&mut self.ultra.dirty) {
            self.mark_ui_dirty();
        }
        self.handle_ultra_action(ui.ctx(), action);
        if let Some(slot) = self.pending_device_removal {
            self.ultra_removal_prompt(ui.ctx(), slot);
        }
    }

    fn handle_ultra_action(&mut self, ctx: &Context, action: UltraAction) {
        match action {
            UltraAction::None => {}
            UltraAction::Add => self.add_device(ctx),
            UltraAction::Select(slot) => self.select_ultra_device(ctx, slot),
            UltraAction::Configure(slot) => {
                self.select_ultra_device(ctx, slot);
                self.set_ultra_sidebar(Sidebar::Expanded);
            }
            UltraAction::Remove(slot) => {
                self.flyout_ctrl.close_all();
                egui::Popup::close_all(ctx);
                ctx.memory_mut(|m| m.stop_text_input());
                self.pending_device_removal = Some(slot);
                ctx.request_repaint();
            }
            UltraAction::Send(slot) => {
                if ctx.input(|i| i.pointer.primary_clicked()) {
                    self.select_ultra_device(ctx, slot);
                }
                self.with_device(slot, |app| {
                    if app.device.debug.is_connected {
                        app.send_composer();
                    }
                });
                ctx.request_repaint();
            }
        }
    }

    fn shutdown_device(&mut self) {
        if let Some(logger) = self.device.session_logger.take() {
            let _ = logger.close();
            self.device.debug.log_active = false;
        }
        self.disconnect_main(true);
        self.terminal.tabs[0].stop_live_log();
    }

    pub(super) fn shutdown_devices(&mut self) {
        self.for_each_device(Self::shutdown_device);
    }
}

#[cfg(test)]
mod tests;
