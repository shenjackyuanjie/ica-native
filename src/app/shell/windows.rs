//! 各功能窗口与独立 viewport 的统一渲染入口。
//!
//! 主窗口每帧调用 `render_windows`，由它按 `open_page` 上的开关决定绘制哪些
//! 窗口：定制聊天界面以独立 viewport 打开（改动经共享状态回传），在线状态、
//! 验证消息、Socket.IO 状态、分组管理与各工具页直接以 `egui::Window` 绘制。
//! 每帧先回收独立窗口的“关闭通知”开关，再把定制聊天界面窗口的草稿变更应用
//! 到主状态；跨窗口通信有两种手段：`open_page` 布尔开关决定窗口是否存在，
//! `Arc<AtomicBool>` / `Arc<Mutex<..>>` 让独立 viewport 反向通知主视口
//! （关闭、草稿变脏）。窗口内的编辑同样遵循“先记录意图、闭包结束后统一
//! 提交”的约定。

use crate::app::IcaApp;
use crate::app::online_mode::OnlineMode;
use crate::app::settings::ChatAppearanceSettingsUi as _;
use crate::config::ReEditDraftConflictMode;
use std::sync::atomic::Ordering;

impl IcaApp {
    /// 把定制聊天界面窗口的草稿变更应用到主状态与配置。
    ///
    /// 草稿未标记 `dirty` 时直接返回；应用时逐项与旧值比较，只对真正变化
    /// 的项调用对应的 setter（内部负责持久化），避免无谓写盘。隐藏分组
    /// 导航栏时同时把各 bridge 的选中分组复位为“所有聊天”，防止筛选条件
    /// 指向一个用户再也看不到的分组。
    fn apply_chat_appearance_viewport_changes(&mut self) {
        let pending = {
            let mut viewport = self.chat_appearance_viewport.lock().unwrap();
            if !std::mem::take(&mut viewport.dirty) {
                return;
            }
            (
                viewport.custom_chat.clone(),
                viewport.clear_search_on_room_select,
                viewport.auto_fetch_history_on_room_select,
                viewport.scroll_to_bottom_after_send,
                viewport.reedit_draft_conflict_mode,
            )
        };
        let (
            custom_chat,
            clear_search_on_room_select,
            auto_fetch_history_on_room_select,
            scroll_to_bottom_after_send,
            reedit_draft_conflict_mode,
        ) = pending;
        let custom_chat_before = self.custom_chat.clone();
        let chat_group_sidebar_hidden_changed =
            custom_chat.hide_chat_group_sidebar != custom_chat_before.hide_chat_group_sidebar;
        self.custom_chat = custom_chat;

        if clear_search_on_room_select != self.clear_search_on_room_select {
            self.set_clear_search_on_room_select(clear_search_on_room_select);
        }
        if auto_fetch_history_on_room_select != self.auto_fetch_history_on_room_select {
            self.set_auto_fetch_history_on_room_select(auto_fetch_history_on_room_select);
        }
        if scroll_to_bottom_after_send != self.scroll_to_bottom_after_send {
            self.set_scroll_to_bottom_after_send(scroll_to_bottom_after_send);
        }
        if reedit_draft_conflict_mode != self.reedit_draft_conflict_mode {
            self.set_reedit_draft_conflict_mode(reedit_draft_conflict_mode);
        }
        if self.custom_chat != custom_chat_before {
            let custom_chat = self.custom_chat.clone();
            self.update_config(|cfg| {
                cfg.custom_chat = custom_chat;
            });
        }
        if chat_group_sidebar_hidden_changed && self.custom_chat.hide_chat_group_sidebar {
            // 隐藏分组导航后不保留不可见的筛选条件，确保会话列表仍展示全部会话。
            for bridge_state in &mut self.bridge_states {
                bridge_state.selected_chat_group = crate::app::SelectedChatGroup::All;
                bridge_state.invalidate_visible_room_indices();
            }
        }
    }

    // 将所有窗口渲染相关的独立函数合并到一个功能块里（内部分支式处理每个窗口）
    /// 渲染全部功能窗口与独立 viewport。
    ///
    /// 顺序大致为：回收独立窗口关闭信号、应用定制界面草稿、两个定制聊天
    /// 界面 viewport、各 bridge 的聊天窗口、在线状态、验证消息、关于、
    /// Socket.IO 状态、各类工具窗口、聊天分组编辑器、配置文件编辑、
    /// Noticer 设置、通知等级说明与图片查看器。
    pub fn render_windows(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        if self
            .custom_chat_ica_viewport_closed
            .swap(false, Ordering::Relaxed)
        {
            self.open_page.custom_chat_ica = false;
        }
        if self
            .custom_chat_extra_viewport_closed
            .swap(false, Ordering::Relaxed)
        {
            self.open_page.custom_chat_extra = false;
        }
        self.apply_chat_appearance_viewport_changes();
        self.render_settings_center(&ctx);
        let parent_viewport_id = ctx.viewport_id();

        // 定制聊天界面 (ica)
        if self.open_page.custom_chat_ica {
            let viewport_state = self.chat_appearance_viewport.clone();
            let closed = self.custom_chat_ica_viewport_closed.clone();
            ctx.show_viewport_deferred(
                egui::ViewportId::from_hash_of("custom_chat_ica"),
                egui::ViewportBuilder::default()
                    .with_title("定制聊天界面 (ica)")
                    .with_inner_size([500.0, 680.0])
                    .with_min_inner_size([380.0, 420.0]),
                move |viewport_ctx, _class| {
                    if viewport_ctx.input(|input| input.viewport().close_requested()) {
                        closed.store(true, Ordering::Relaxed);
                        viewport_ctx.request_repaint_of(parent_viewport_id);
                        return;
                    }
                    egui::CentralPanel::default().show(viewport_ctx, |ui| {
                        let mut state = viewport_state.lock().unwrap();
                        let custom_chat_before = state.custom_chat.clone();
                        egui::ScrollArea::vertical().show(ui, |ui| {
                            state.custom_chat.show_ica_ui(ui);
                        });
                        state.dirty |= state.custom_chat != custom_chat_before;
                    });
                    if viewport_state.lock().unwrap().dirty {
                        viewport_ctx.request_repaint_of(parent_viewport_id);
                    }
                },
            );
        }

        // 定制聊天界面 (extra)
        if self.open_page.custom_chat_extra {
            let viewport_state = self.chat_appearance_viewport.clone();
            let closed = self.custom_chat_extra_viewport_closed.clone();
            ctx.show_viewport_deferred(
                egui::ViewportId::from_hash_of("custom_chat_extra"),
                egui::ViewportBuilder::default()
                    .with_title("定制聊天界面 (extra)")
                    .with_inner_size([500.0, 620.0])
                    .with_min_inner_size([380.0, 380.0]),
                move |viewport_ctx, _class| {
                    if viewport_ctx.input(|input| input.viewport().close_requested()) {
                        closed.store(true, Ordering::Relaxed);
                        viewport_ctx.request_repaint_of(parent_viewport_id);
                        return;
                    }
                    egui::CentralPanel::default().show(viewport_ctx, |ui| {
                        let mut state = viewport_state.lock().unwrap();
                        let custom_chat_before = state.custom_chat.clone();
                        let clear_on_select_before = state.clear_search_on_room_select;
                        let auto_fetch_history_on_select_before =
                            state.auto_fetch_history_on_room_select;
                        let scroll_on_send_before = state.scroll_to_bottom_after_send;
                        let reedit_mode_before = state.reedit_draft_conflict_mode;
                        let mut custom_chat = custom_chat_before.clone();
                        let mut clear_search_on_room_select = clear_on_select_before;
                        let mut auto_fetch_history_on_room_select =
                            auto_fetch_history_on_select_before;
                        let mut scroll_to_bottom_after_send = scroll_on_send_before;
                        let mut reedit_draft_conflict_mode = reedit_mode_before;
                        egui::ScrollArea::vertical().show(ui, |ui| {
                            custom_chat.show_extra_ui(
                                ui,
                                &mut clear_search_on_room_select,
                                &mut auto_fetch_history_on_room_select,
                                &mut scroll_to_bottom_after_send,
                            );
                            ui.separator();
                            ui.label("重新编辑草稿冲突处理");
                            ui.horizontal_wrapped(|ui| {
                                ui.selectable_value(
                                    &mut reedit_draft_conflict_mode,
                                    ReEditDraftConflictMode::Overwrite,
                                    "覆盖",
                                );
                                ui.selectable_value(
                                    &mut reedit_draft_conflict_mode,
                                    ReEditDraftConflictMode::Append,
                                    "追加",
                                );
                                ui.selectable_value(
                                    &mut reedit_draft_conflict_mode,
                                    ReEditDraftConflictMode::SkipIfNonEmpty,
                                    "草稿非空时不执行",
                                );
                            });
                        });
                        state.dirty |= custom_chat != custom_chat_before
                            || clear_search_on_room_select != clear_on_select_before
                            || auto_fetch_history_on_room_select
                                != auto_fetch_history_on_select_before
                            || scroll_to_bottom_after_send != scroll_on_send_before
                            || reedit_draft_conflict_mode != reedit_mode_before;
                        state.custom_chat = custom_chat;
                        state.clear_search_on_room_select = clear_search_on_room_select;
                        state.auto_fetch_history_on_room_select = auto_fetch_history_on_room_select;
                        state.scroll_to_bottom_after_send = scroll_to_bottom_after_send;
                        state.reedit_draft_conflict_mode = reedit_draft_conflict_mode;
                    });
                    if viewport_state.lock().unwrap().dirty {
                        viewport_ctx.request_repaint_of(parent_viewport_id);
                    }
                },
            );
        }

        let active_bridge = self.active_bridge_idx;
        for bridge_idx in 0..self.bridge_states.len() {
            self.active_bridge_idx = Some(bridge_idx);
            self.render_bridge_chat_windows(&ctx);
        }
        self.active_bridge_idx = active_bridge;
        self.render_group_files_window(&ctx);

        // 在线状态
        let mut online_status_open = self.open_page.online_status;
        let mut apply_online_status = false;
        let active_bridge_info = self.active_bridge_state().map(|state| {
            (
                state.bridge_key.clone(),
                state.online_data.qqid,
                state.online_data.nick.clone(),
                state.online_data.online,
            )
        });
        egui::Window::new("在线状态")
            .open(&mut online_status_open)
            .resizable(false)
            .show(&ctx, |ui| {
                ui.heading("在线状态");
                if let Some((bridge_key, qqid, nick, online)) = &active_bridge_info {
                    ui.label(format!("当前 bridge: {}", bridge_key));
                    ui.label(format!("QQ: {}", qqid));
                    ui.label(format!("昵称: {}", nick));
                    ui.label(format!("在线: {}", if *online { "是" } else { "否" }));
                    ui.separator();
                }
                ui.label("选择在线状态");
                let _ = ui.selectable_value(&mut self.online_mode, OnlineMode::Online, "在线");
                let _ = ui.selectable_value(&mut self.online_mode, OnlineMode::Left, "离开");
                let _ = ui.selectable_value(&mut self.online_mode, OnlineMode::Hidden, "隐身");
                let _ = ui.selectable_value(&mut self.online_mode, OnlineMode::Busy, "忙碌");
                let _ = ui.selectable_value(&mut self.online_mode, OnlineMode::PingMe, "Q我吧");
                let _ = ui.selectable_value(
                    &mut self.online_mode,
                    OnlineMode::DoNotDisturb,
                    "请勿打扰",
                );
                ui.add_space(6.0);
                if ui.button("应用到 bridge").clicked() {
                    apply_online_status = true;
                }
            });
        self.open_page.online_status = online_status_open;
        if apply_online_status {
            self.apply_online_status();
        }

        let verify_message_data = self
            .active_bridge_state()
            .map(|state| (state.bridge_key.clone(), state.join_requests.clone()));
        let mut pending_request_action = None;
        let mut refresh_system_messages = false;

        // 验证消息
        egui::Window::new("验证消息")
            .default_size(egui::vec2(400.0, 300.0))
            .open(&mut self.open_page.verify_message)
            .show(&ctx, |ui| {
                let Some((bridge_key, join_requests)) = &verify_message_data else {
                    ui.heading("验证消息");
                    ui.weak("当前没有启用的 bridge");
                    return;
                };

                ui.horizontal(|ui| {
                    ui.heading(format!("{} 的验证消息", bridge_key));
                    if ui.button("刷新").clicked() {
                        refresh_system_messages = true;
                    }
                });
                ui.label(format!("当前共 {} 条", join_requests.len()));
                ui.separator();

                if join_requests.is_empty() {
                    ui.weak("当前没有收到新的验证消息");
                    ui.weak("打开窗口或点击刷新后，会主动执行 getSystemMsg。后端推送 handleRequest 后也会显示在这里。");
                    return;
                }

                egui::ScrollArea::vertical().show(ui, |ui| {
                    for request in join_requests {
                        egui::Frame::group(ui.style()).show(ui, |ui| {
                            if request.request_type == "group" {
                                ui.horizontal(|ui| {
                                    let title = if request.sub_type == "invite" {
                                        "邀请加入群"
                                    } else {
                                        "申请加入群"
                                    };
                                    ui.strong(title);
                                    if !request.group_name.is_empty() {
                                        ui.separator();
                                        ui.label(&request.group_name);
                                    }
                                    if let Some(group_id) = request.group_id {
                                        ui.label(format!("({})", group_id));
                                    }
                                });
                            } else {
                                ui.strong("好友请求");
                            }

                            ui.label(format!("申请人: {} ({})", request.nickname, request.user_id));
                            if request.request_type == "friend" && !request.source.trim().is_empty() {
                                ui.label(format!("来源: {}", request.source));
                            }
                            ui.label(format!("类型: {}/{}", request.request_type, request.sub_type));
                            if !request.comment.trim().is_empty() {
                                ui.label(format!("附言: {}", request.comment));
                            }
                            if !request.tips.trim().is_empty() {
                                ui.weak(format!("提示: {}", request.tips));
                            }
                            ui.monospace(format!("flag: {}", request.flag));
                            ui.horizontal(|ui| {
                                if ui.button("同意").clicked() {
                                    pending_request_action = Some((
                                        request.request_type.clone(),
                                        request.flag.clone(),
                                        true,
                                    ));
                                }
                                if ui.button("拒绝").clicked() {
                                    pending_request_action = Some((
                                        request.request_type.clone(),
                                        request.flag.clone(),
                                        false,
                                    ));
                                }
                            });
                        });
                        ui.add_space(6.0);
                    }
                });
            });

        if let Some((request_type, flag, accept)) = pending_request_action {
            self.handle_join_request(request_type, flag, accept);
        }

        if refresh_system_messages && let Some(active_bridge_idx) = self.active_bridge_idx {
            self.request_system_messages(active_bridge_idx);
        }

        self.render_about_window(&ctx);

        // Socket.IO 状态
        let mut socketio_status_open = self.open_page.socketio_status;
        let mut send_socket_api = false;
        egui::Window::new("Socket.IO 状态")
            .open(&mut socketio_status_open)
            .collapsible(true)
            .show(&ctx, |ui| {
                ui.heading("Socket.IO 状态");
                if self.bridge_states.is_empty() {
                    ui.weak("当前没有启用的 bridge");
                    return;
                }

                for state in &self.bridge_states {
                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.strong(&state.bridge_key);
                            ui.separator();
                            ui.label(format!("连接状态：{}", state.socket_state));
                            ui.label(format!("认证: {}", state.auth_state));
                        });
                        ui.label(format!("房间数: {}", state.rooms.len()));
                        if let Some(version) = &state.bridge_version {
                            ui.label(format!(
                                "Bridge: {} / 协议 {}",
                                version,
                                state
                                    .bridge_protocol_version
                                    .as_deref()
                                    .unwrap_or("unknown")
                            ));
                        }
                        ui.label(format!("已缓存会话: {}", state.conversations.len()));
                        ui.label(format!("验证消息: {}", state.join_requests.len()));
                        ui.label(format!("QQ: {}", state.online_data.qqid));
                        ui.label(format!(
                            "禁言: {}",
                            if state.is_shut_up { "是" } else { "否" }
                        ));
                        if let Some(last_event) = &state.last_event {
                            ui.label(format!("最近事件: {}", last_event));
                        }
                        if let Some(last_notice) = &state.last_notice {
                            ui.weak(format!("最近提示: {}", last_notice));
                        }
                        if let Some(last_error) = &state.last_error {
                            ui.colored_label(egui::Color32::LIGHT_RED, last_error);
                        }
                        if let Some(setup_requested) = &state.setup_requested {
                            ui.collapsing("登录/初始化请求", |ui| {
                                ui.monospace(setup_requested);
                            });
                        }
                        if let Some(fatal_error) = &state.fatal_error {
                            ui.colored_label(
                                egui::Color32::LIGHT_RED,
                                format!("致命错误: {}", fatal_error),
                            );
                        }
                    });
                    ui.add_space(6.0);
                }

                ui.separator();
                ui.collapsing("高级 Socket API", |ui| {
                    let presets = Self::socket_api_presets();
                    let selected_label = presets
                        .get(self.socket_api_preset_idx)
                        .map(|preset| preset.label)
                        .unwrap_or("自定义");
                    let mut selected_preset = self.socket_api_preset_idx;
                    egui::ComboBox::from_label("预设")
                        .selected_text(selected_label)
                        .show_ui(ui, |ui| {
                            for (idx, preset) in presets.iter().enumerate() {
                                ui.selectable_value(&mut selected_preset, idx, preset.label);
                            }
                        });
                    if selected_preset != self.socket_api_preset_idx {
                        self.apply_socket_api_preset(selected_preset);
                    }
                    if let Some(preset) = presets.get(self.socket_api_preset_idx)
                        && !preset.note.is_empty()
                    {
                        ui.weak(preset.note);
                    }
                    ui.add_sized(
                        [ui.available_width(), 0.0],
                        egui::TextEdit::singleline(&mut self.socket_api_event)
                            .hint_text("事件名，例如 getGroupMembers"),
                    );
                    ui.add_sized(
                        [ui.available_width(), 96.0],
                        egui::TextEdit::multiline(&mut self.socket_api_args)
                            .hint_text("JSON 参数数组，例如 [123456]"),
                    );
                    ui.checkbox(&mut self.socket_api_expect_ack, "等待 ack");
                    if ui.button("发送").clicked() {
                        send_socket_api = true;
                    }
                    // 资源回执只在用户查看该类事件时展示；复制也要由用户主动触发。
                    let response = self.active_bridge_state().and_then(|active| {
                        match self.socket_api_event.trim() {
                            "favoritesRequest" | "flashTransferRequest" => {
                                active.last_resource_api_response.as_ref()
                            }
                            _ => active.last_socket_api_response.as_ref(),
                        }
                    });
                    if let Some(response) = response {
                        ui.separator();
                        ui.horizontal(|ui| {
                            ui.label("最近响应");
                            if ui.button("复制响应").clicked() {
                                ui.ctx().copy_text(response.clone());
                            }
                        });
                        egui::ScrollArea::vertical()
                            .max_height(200.0)
                            .show(ui, |ui| {
                                ui.monospace(response);
                            });
                    }
                });
            });
        self.open_page.socketio_status = socketio_status_open;
        if send_socket_api {
            self.send_socket_api_call();
        }

        self.render_group_tools_window(&ctx);
        self.render_contacts_window(&ctx);
        self.render_account_tools_window(&ctx);
        self.render_file_tools_window(&ctx);
        self.render_resource_browser(&ctx);
        self.render_message_tools_window(&ctx);
        self.render_room_tools_window(&ctx);
        self.render_auto_sign_window(&ctx);
        self.render_relation_network_window(&ctx);

        // 聊天分组编辑器
        let chat_group_editor_open = self.open_page.chat_group_editor;
        let mut chat_group_editor_is_open = chat_group_editor_open;
        let groups_before = self
            .active_bridge_state()
            .map(|state| state.chat_groups.clone())
            .unwrap_or_default();
        let mut groups_clone = groups_before.clone();
        let rooms_for_editor = self
            .active_bridge_state()
            .map(|state| state.rooms.clone())
            .unwrap_or_default();
        let mut dirty = false;
        egui::Window::new("聊天分组管理")
            .open(&mut chat_group_editor_is_open)
            .default_size(egui::vec2(420.0, 500.0))
            .min_size(egui::vec2(260.0, 180.0))
            .resizable(true)
            .collapsible(false)
            .show(&ctx, |ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                dirty = self
                    .chat_group_editor
                    .ui(ui, &mut groups_clone, &rooms_for_editor);
            });
        self.open_page.chat_group_editor = chat_group_editor_is_open;
        if dirty {
            if let Some(state) = self.active_bridge_state_mut() {
                state.chat_groups = groups_clone;
                state.invalidate_visible_room_indices();
            }
            if let Some(bridge_idx) = self.active_bridge_idx {
                self.sync_chat_groups_to_bridge(bridge_idx, &groups_before);
            }
        }
        // 如果删除分组导致当前选中失效
        if chat_group_editor_open && !self.open_page.chat_group_editor {
            self.ensure_selected_chat_group_valid();
        }

        // 配置文件编辑
        let config_store = self.config.clone();
        let mut raw_config_open = self.open_page.raw_config;
        egui::Window::new("配置文件编辑")
            .open(&mut raw_config_open)
            .collapsible(true)
            .show(&ctx, |ui| {
                self.config_editor.ui(ui, &config_store);
            });
        self.open_page.raw_config = raw_config_open;

        // Noticer 配置：与原始 TOML 编辑器分开，方便查看和调整常用选项。
        let config_store = self.config.clone();
        let mut noticer_settings_open = self.open_page.noticer_settings;
        let mut noticer_config_to_apply = None;
        egui::Window::new("Noticer 设置")
            .open(&mut noticer_settings_open)
            .default_size(egui::vec2(620.0, 720.0))
            .min_size(egui::vec2(460.0, 420.0))
            .resizable(true)
            .show(&ctx, |ui| {
                noticer_config_to_apply = self.noticer_editor.ui_with_apply(ui, &config_store);
            });
        self.open_page.noticer_settings = noticer_settings_open;
        if let Some(config) = noticer_config_to_apply {
            self.runtime.apply_noticer_config(config);
        }

        // 通知等级说明（以窗口方式展示图片）
        if self.open_page.notify_level {
            // 在新页面展示一张图
            let size = ctx.content_rect();
            egui::Window::new("通知等级说明")
                .open(&mut self.open_page.notify_level)
                .collapsible(false)
                .default_size((size.width() / 2.0, size.height() / 2.0))
                .resizable(true)
                .show(&ctx, |ui| {
                    ui.image(crate::assets::webp::NOTIFICATION);
                });
            // todo
            // 这里应该新开一个页面的
            // egui::Context::show_viewport_deferred(&self, new_viewport_id, viewport_builder, viewport_ui_cb);
            // ctx.show_viewport_deferred("info", viewport_builder, viewport_ui_cb);
        }

        self.render_image_viewer(&ctx);
    }
}

/// 依赖当前活跃 bridge 的聊天相关窗口（转发目标选择、转发查看、群公告等）。
///
/// 这些窗口的内容随活跃 bridge 变化，`render_windows` 会为每个 bridge
/// 临时切换 `active_bridge_idx` 后调用，因此内部一律显式使用当前下标。
impl IcaApp {
    /// 渲染转发目标选择窗口及依赖当前 bridge 的聊天子窗口。
    ///
    /// 仅在存在待转发消息且选择器打开时绘制目标列表；Escape 关闭与
    /// “发送到 N 个会话”在闭包结束后统一生效。
    pub fn render_bridge_chat_windows(&mut self, ctx: &egui::Context) {
        if let Some(active_bridge_idx) = self.active_bridge_idx {
            let picker_state = self.bridge_states.get(active_bridge_idx).and_then(|state| {
                let source_room_id = state.forward_room_id?;
                if !state.forward_target_picker_open
                    || state.forward_selected_message_ids.is_empty()
                {
                    return None;
                }
                Some((
                    source_room_id,
                    state.forward_selected_message_ids.len(),
                    state.rooms.clone(),
                ))
            });

            if let Some((source_room_id, selected_count, rooms)) = picker_state {
                let source_room_name = rooms
                    .iter()
                    .find(|room| room.room_id == source_room_id)
                    .map(|room| room.room_name.clone())
                    .filter(|name| !name.is_empty())
                    .unwrap_or_else(|| source_room_id.to_string());
                let mut picker_open =
                    self.bridge_states[active_bridge_idx].forward_target_picker_open;
                let mut target_room_ids = None;

                let picker_id = egui::Id::new(("forward_target_window", active_bridge_idx));
                if !self.ime_composing
                    && !self.ime_event_this_frame
                    && ctx.input(|input| input.focused && input.viewport().focused.unwrap_or(true))
                    && !Self::chat_escape_blocked_by_window(
                        ctx,
                        Some(egui::LayerId::new(egui::Order::Middle, picker_id)),
                    )
                    && ctx.input_mut(|input| {
                        input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
                    })
                {
                    self.bridge_states[active_bridge_idx].forward_target_picker_open = false;
                    return;
                }

                egui::Window::new("选择转发目标")
                    .id(egui::Id::new(("forward_target_window", active_bridge_idx)))
                    .open(&mut picker_open)
                    .default_size(egui::vec2(360.0, 420.0))
                    .show(ctx, |ui| {
                        ui.label(format!("来源会话: {}", source_room_name));
                        ui.label(format!("已选 {} 条消息", selected_count));
                        ui.horizontal(|ui| {
                            ui.label("发送方式");
                            ui.selectable_value(
                                &mut self.bridge_states[active_bridge_idx].forward_target_as_merged,
                                true,
                                "合并转发",
                            );
                            ui.selectable_value(
                                &mut self.bridge_states[active_bridge_idx].forward_target_as_merged,
                                false,
                                "逐条转发",
                            );
                        });
                        ui.add_space(6.0);
                        ui.add_sized(
                            [ui.available_width(), 0.0],
                            egui::TextEdit::singleline(
                                &mut self.bridge_states[active_bridge_idx]
                                    .forward_target_search_query,
                            )
                            .hint_text("搜索会话名或 QQ/群号"),
                        );
                        ui.separator();

                        let query = self.bridge_states[active_bridge_idx]
                            .forward_target_search_query
                            .trim()
                            .to_uppercase();
                        let visible_room_ids = rooms
                            .iter()
                            .filter(|room| {
                                query.is_empty()
                                    || room.room_name.to_uppercase().contains(&query)
                                    || room.room_id.to_string().contains(query.as_str())
                            })
                            .map(|room| room.room_id)
                            .collect::<Vec<_>>();
                        ui.horizontal_wrapped(|ui| {
                            if ui.button("全选当前结果").clicked() {
                                self.bridge_states[active_bridge_idx]
                                    .add_forward_targets(visible_room_ids.iter().copied());
                            }
                            if ui.button("清空目标").clicked() {
                                self.bridge_states[active_bridge_idx]
                                    .forward_target_room_ids
                                    .clear();
                            }
                            ui.weak(format!(
                                "已选 {} 个会话",
                                self.bridge_states[active_bridge_idx]
                                    .forward_target_room_ids
                                    .len()
                            ));
                        });
                        egui::ScrollArea::vertical()
                            .max_height(300.0)
                            .show(ui, |ui| {
                                for room in &rooms {
                                    if !visible_room_ids.contains(&room.room_id) {
                                        continue;
                                    }

                                    let title = if room.room_name.is_empty() {
                                        room.room_id.to_string()
                                    } else if room.room_id == source_room_id {
                                        format!("{} (当前会话)", room.room_name)
                                    } else {
                                        room.room_name.clone()
                                    };

                                    let mut selected = self.bridge_states[active_bridge_idx]
                                        .forward_target_room_ids
                                        .contains(&room.room_id);
                                    if ui.checkbox(&mut selected, title).changed() {
                                        self.bridge_states[active_bridge_idx]
                                            .set_forward_target_selected(room.room_id, selected);
                                    }
                                }
                            });
                        ui.separator();
                        ui.horizontal(|ui| {
                            let selected_count = self.bridge_states[active_bridge_idx]
                                .forward_target_room_ids
                                .len();
                            if ui
                                .add_enabled(
                                    selected_count > 0,
                                    egui::Button::new(format!("发送到 {selected_count} 个会话")),
                                )
                                .clicked()
                            {
                                target_room_ids = Some(
                                    self.bridge_states[active_bridge_idx]
                                        .forward_target_room_ids
                                        .clone(),
                                );
                            }
                            if ui.button("取消").clicked() {
                                ui.close();
                            }
                        });
                    });

                self.bridge_states[active_bridge_idx].forward_target_picker_open = picker_open;
                if let Some(target_room_ids) = target_room_ids {
                    self.forward_selected_messages_to_rooms(target_room_ids);
                }
            }
        }

        self.render_forward_viewer_window(ctx);
        self.render_group_announcements_window(ctx);
        self.render_member_history_window(ctx);

        self.render_message_search_window(ctx);
    }
}
