//! 独立桌面入口。无参尝试连接默认配置，显式 --offline 进入离线体验。

pub use crate::{app, bridge, chat, directory, features, media, model, preferences};
pub use ica_config::chat_groups;
pub use ica_core as ica;
pub use ica_core::StopGetter;

use app::startup::Startup;

use bridge::Bridge;
use cpui::{AppControl, Appearance, Locale, Options, Ui, Window};
use model::Chat;
use preferences::DisplayUi as _;
use std::time::Instant;

#[derive(Default)]
pub struct App {
    pub(crate) chat: Chat,
    pub(crate) config_editor: preferences::config_editor::ConfigEditor,
    pub(crate) feed: app::demo::Feed,
    pub(crate) connect: Option<Startup>,
    pub(crate) socket: app::socket::SocketUi,
    pub(crate) account: app::account::Account,
    pub(crate) lock: app::lock::Lock,
    /// OpenHarmony 壳的单条 Bridge 配置；用于连接耗尽后的手动重建。
    #[cfg(target_env = "ohos")]
    pub(crate) ohos_bridge_config: Option<ica_core::BridgeConfig>,
}

impl App {
    /// OpenHarmony 无内置配置时进入与桌面端一致的配置选择页。
    #[cfg(target_env = "ohos")]
    pub fn from_ohos_welcome() -> Self {
        Self {
            chat: Chat::connecting(),
            connect: Some(Startup::Welcome),
            ohos_bridge_config: None,
            ..Self::default()
        }
    }

    /// OpenHarmony 使用与桌面端相同的 Chat、Bridge 和 CPUI 视图，只省略磁盘配置页。
    #[cfg(target_env = "ohos")]
    pub fn from_ohos_bridge(config: ica_core::BridgeConfig) -> Result<Self, &'static str> {
        let bridge = Bridge::connect_single(config.clone(), || {})?;
        Ok(Self {
            chat: Chat::new(Some(bridge)),
            ohos_bridge_config: Some(config),
            ..Self::default()
        })
    }

    /// 在绘制线程之外重建 OpenHarmony 的单条 Bridge，避免旧监督任务耗尽后页面无从恢复。
    #[cfg(target_env = "ohos")]
    fn reconnect_ohos_bridge(&mut self, app: &mut AppControl<'_>) {
        let Some(config) = self.ohos_bridge_config.clone() else {
            self.chat.status = "缺少 Bridge 配置，无法重试连接".into();
            return;
        };
        let wake = app.waker();
        match Bridge::connect_single(config, move || wake.wake()) {
            Ok(bridge) => {
                if let Some(old) = self.chat.bridge.as_mut() {
                    old.shutdown();
                }
                let preferences = std::mem::take(&mut self.chat.preferences);
                self.chat = Chat::new(Some(bridge));
                self.chat.preferences = preferences;
                self.chat.status = "正在重新连接…".into();
                tracing::info!("用户请求重新创建 OpenHarmony Bridge 连接");
            }
            Err(error) => {
                self.chat.status = format!("重试连接失败：{error}");
                tracing::error!(error, "重新创建 OpenHarmony Bridge 连接失败");
            }
        }
        app.waker().wake();
    }

    /// 保存当前窗口相关的易失状态。
    ///
    /// 草稿和查看器几何都可能在没有经过统一关闭回调的路径结束（例如系统销毁主窗），
    /// 因此所有退出分支必须先调用同一个辅助函数，避免新增退出入口时漏写其中一项。
    fn persist_runtime_state(chat: &mut Chat) {
        chat.viewer.persist_observed_window(&mut chat.preferences);
        chat::composer::drafts::flush(chat);
    }

    /// 保存窗口状态、草稿和本地历史镜像，供真正退出或重建 Chat 前使用。
    fn persist_before_shutdown(chat: &mut Chat) {
        let started = Instant::now();
        let runtime_started = started;
        Self::persist_runtime_state(chat);
        tracing::debug!(
            elapsed_ms = runtime_started.elapsed().as_millis() as u64,
            "退出：运行时状态已持久化"
        );
        let storage_started = Instant::now();
        crate::app::storage::sync(chat);
        if let Some(bridge) = &mut chat.bridge {
            bridge.shutdown();
        }
        tracing::info!(
            runtime_ms = storage_started.duration_since(started).as_millis() as u64,
            storage_ms = storage_started.elapsed().as_millis() as u64,
            total_ms = started.elapsed().as_millis() as u64,
            "退出：持久化完成"
        );
    }
}

impl cpui::App for App {
    fn update(&mut self, app: &mut AppControl<'_>) {
        if !app.windows().contains(&Window::MAIN) {
            // 主窗被系统销毁时可能没有经过 close_requested，这里补最后一次落盘。
            Self::persist_runtime_state(&mut self.chat);
            tracing::info!("主窗口已关闭，应用退出");
            app.quit();
            return;
        }
        #[cfg(target_env = "ohos")]
        if self.chat.shell.take_reconnect_requested() {
            self.reconnect_ohos_bridge(app);
        }
        let chat = &mut self.chat;
        let mode = chat.mode();
        if chat
            .preferences
            .install_update_if_requested(!self.lock.is_locked(), mode)
        {
            Self::persist_before_shutdown(chat);
            app.quit();
            return;
        }
        // 账号注销重建 Chat 后，旧账号留下的独立窗口在本次更新统一关闭。
        if self.account.take_reset_windows() {
            let open = app.windows().to_vec();
            for window in open {
                if window != Window::MAIN {
                    app.close_window(window);
                }
            }
        }
        // 签到靠它把定时任务叫醒：主窗隐藏后没有重绘，只剩这条唤醒路径。
        chat.auto_sign.waker = Some(app.waker());
        chat.viewer.update(app, &mut chat.preferences);
        if chat.windows.retain(app.windows()) {
            // 独立聊天窗合并回主窗或被直接关掉时，先把它的草稿写完。
            chat::composer::drafts::flush(chat);
        }
        chat.transfers.update(app);
        media::voice::maintain(chat);
        chat.voice.poll_tasks();
        // 锁定先于托盘与通知处理：上锁即撤气泡与托盘摘要，锁定期间不投递新通知。
        chat.desktop.set_locked(self.lock.is_locked());
        if chat.desktop.update(app) {
            Self::persist_before_shutdown(chat);
            app.quit();
            return;
        }
        // 锁定期间除主窗外的窗口先隐藏，解锁后恢复，避免旧画面留在桌面。
        self.lock.sync_windows(app);
        if let Some(Startup::Pending(path)) = &self.connect {
            let path = path.clone();
            let waker = app.waker();
            // 只读取一次源文本：完整配置、账号快照与偏好存储来自同一份内容。
            match app::startup::read_config(path.clone()) {
                Ok(loaded) => {
                    let bridge_count = loaded.bridges.len();
                    let snapshot = app::account::Snapshot::from_source(&loaded.source);
                    let store = loaded.store.clone();
                    let source = loaded.source.clone();
                    match Bridge::connect_loaded(&loaded, move || waker.wake()) {
                        Ok(bridge) => {
                            tracing::info!(bridges = bridge_count, "Bridge 配置加载成功，开始连接");
                            // 绑定发生在偏好迁移/保存之前，后续同文件写入不影响注销。
                            self.account.bind_snapshot(path.clone(), snapshot);
                            self.connect = None;
                            let updater = std::mem::take(&mut chat.preferences.updater);
                            *chat = Chat::new(Some(bridge));
                            chat.preferences.updater = updater;
                            preferences::load_connected(chat, store, source, true);
                            // Noticer 配置/端口错误作为诊断提示，不阻止连接与聊天。
                            if let Some(bridge) = &chat.bridge
                                && let crate::bridge::noticer::NoticerStatus::InvalidConfig(message)
                                | crate::bridge::noticer::NoticerStatus::Failed(message) =
                                    bridge.noticer_status()
                            {
                                chat.status = format!("Noticer 未启动：{message}");
                            }
                            // 只有用户打开 G14 偏好时才把 Bridge 数据镜像进本地历史库；失败只提示，不影响聊天。
                            if chat.preferences.committed_reading().local_database_mirror
                                && let Err(error) = app::storage::enable(chat)
                            {
                                tracing::warn!(error = %error, "本地历史同步未启用");
                                chat.status = format!("本地历史同步未启用：{error}");
                            }
                        }
                        Err(error) => {
                            tracing::error!(
                                stage = "connect",
                                error = %error,
                                "Bridge 连接初始化失败"
                            );
                            self.account.unbind();
                            self.connect = Some(Startup::Failed(path, error));
                        }
                    }
                }
                Err(issue) => {
                    if let Startup::Failed(_, error) = &issue {
                        tracing::error!(
                            stage = "load_config",
                            error = %error,
                            "Bridge 配置加载失败"
                        );
                    }
                    self.account.unbind();
                    self.connect = Some(issue);
                }
            }
        }
        let previous = chat.rooms.get(chat.selected).map(|room| room.id);
        let media_changed = chat.bridge.as_mut().is_some_and(|bridge| {
            bridge.poll(
                &mut chat.rooms,
                &mut chat.selected,
                &mut chat.status,
                &mut chat.groups,
            )
        });
        if previous != chat.rooms.get(chat.selected).map(|room| room.id) {
            chat.focus_composer = false;
        }
        chat.favorites.stickers.waker = Some(app.waker());
        chat.route_updates();
        if let Some(bridge) = &mut chat.bridge {
            bridge.publish_large_images(&mut chat.rooms, chat.preferences.committed_reading());
        }
        media::original_save::update(chat, app.windows());
        chat::message_ops::poll_repeats(chat);
        chat::forward::update(chat, app);
        let changed = chat
            .bridge
            .as_mut()
            .is_some_and(bridge::Bridge::take_media_change);
        if media_changed || changed {
            chat.viewer.sync(app, |source| {
                source.uses_chat().then_some(chat.rooms.as_slice())
            });
        }
        crate::media::gallery::update(chat, app);
        // 独立关系网窗口被系统关闭时停止加载调度；打开时按账号同步数据并刷新图。
        crate::features::relation::sync_window(
            chat,
            app.windows().contains(&features::relation::window()),
        );
        crate::features::relation::tick(chat);
        // 登录/重连完成后为最近会话补拉历史；事件已在 route_updates 中回流。
        // 每个请求要挂超时唤醒，后台没有新帧时也能结算。
        chat.history.auto.waker = Some(app.waker());
        crate::chat::history::auto_fetch::tick(chat);
        // 签到按账号推进：放在这里与哪个窗口在绘制无关，隐藏全部窗口时随帧一起暂停。
        crate::features::auto_sign::tick(chat);
        app::desktop::refresh(chat);
        chat.thumbnails.prune();
        if chat
            .bridge
            .as_ref()
            .is_some_and(|bridge| bridge.refresh_windows)
        {
            for &window in app.windows() {
                if window != Window::MAIN
                    && let Some(index) = app::windows::index(chat, window)
                {
                    chat.fetch(index, false);
                }
            }
        }
    }

    /// 关闭主窗口时按偏好留在托盘；独立偏好窗口只回滚自己的草稿。
    fn close_requested(&mut self, window: Window) -> bool {
        // 系统标题栏关闭不会经过查看器自己的按钮：先保存最后一帧记住的正常尺寸/最大化。
        self.chat.viewer.close(window, &mut self.chat.preferences);
        if window == preferences::cache_overview::window() {
            self.chat.preferences.cache_overview = Default::default();
            return true;
        }
        if window == preferences::window() {
            self.chat.preferences.discard();
            return true;
        }
        if window == features::auto_sign::view::window() {
            features::auto_sign::view::dismiss_panel(&mut self.chat);
            return true;
        }
        if let Some(tool) = features::resources::Tool::for_window(window) {
            features::resources::close(&mut self.chat, tool);
            return true;
        }
        // 主窗隐藏到托盘或独立聊天窗关闭都先落盘草稿；偏好窗只回滚自己的编辑。
        chat::composer::drafts::flush(&mut self.chat);
        let quit_on_close = self.chat.preferences.committed_reading().quit_on_close;
        self.chat.desktop.close_requested(window, quit_on_close)
    }

    fn ui(&mut self, ui: &mut Ui<'_>) {
        #[cfg(target_env = "ohos")]
        ui.request_repaint_after(std::time::Duration::from_millis(250));
        if ui.window() == Window::MAIN {
            self.chat
                .viewer
                .remember_main_work_area(ui.window_monitor().map(|monitor| monitor.work_area));
        } else {
            // 在应用任何新外观之前，用与当前 renderer 一致的界面倍率采样。
            self.chat.viewer.observe_window(ui);
        }
        // Ctrl+W / Cmd+W 与标题栏关闭走同一回调，保留主窗驻留托盘和各独立窗的收尾。
        if ui.window_focused() && ui.shortcut_pressed(cpui::Shortcut::command('w')) {
            ui.request_close();
            return;
        }
        // Ctrl+Q / Cmd+Q 是显式完全退出，不受主窗关闭后驻留托盘影响。
        if !self.chat.preferences.disable_quit_shortcut
            && ui.shortcut_pressed(cpui::Shortcut::command('q'))
        {
            Self::persist_before_shutdown(&mut self.chat);
            ui.quit();
            return;
        }
        preferences::sync_font_rendering(ui, &self.chat);
        ui.set_toast_position(cpui::ToastPosition::TopCenter);
        let main_window = ui.window() == Window::MAIN;
        // 只有实际绘制主窗应用顶栏时才下移提示条；启动、锁定、等待与空会话没有这层工具栏。
        let topbar = main_window
            && !preferences::dialog_open(ui)
            && self.connect.is_none()
            && !self.chat.rooms.is_empty()
            && !(self.chat.bridge.is_some() && self.chat.room().account == 0);
        if topbar {
            ui.set_toast_insets(cpui::Edges {
                top: chat::shell::topbar::height(),
                ..cpui::Edges::default()
            });
        } else {
            ui.set_toast_insets(cpui::Edges::default());
        }
        app::lock::shortcut(ui, &mut self.lock);
        self.chat.desktop.set_locked(self.lock.is_locked());
        // 锁定页先于一切业务绘制：启动、主窗、独立聊天窗与查看器都只显示解锁界面。
        if self.lock.is_locked() {
            if main_window {
                ui.set_title("Icalingua++");
            }
            app::lock::screen(ui, &mut self.lock);
            return;
        }
        // 设置框只在发起它的那个窗口绘制；其它窗口调用会直接返回。
        app::lock::settings(ui, &mut self.lock);
        if self.connect.is_some() {
            // 启动页不驻留托盘，关闭主窗口直接退出。
            if main_window {
                ui.set_title("Icalingua++");
            }
            app::desktop::show(ui, &mut self.chat);
            app::startup::show(ui, self);
            return;
        }
        preferences::sync(ui, &mut self.chat);
        if ui.window() == preferences::cache_overview::window() {
            self.chat.preferences.cache_overview.show(ui);
            return;
        }
        let update_check = self.chat.preferences.update_check;
        self.chat
            .preferences
            .updater
            .start_if_enabled(ui, update_check);
        if let Some(notice) = self.chat.preferences.updater.take_startup_notice() {
            ui.toast(notice).success();
        }
        media::original_save::show(ui, &mut self.chat);
        chat::message_ops::show_repeats(ui, &mut self.chat);
        app::desktop::show(ui, &mut self.chat);
        chat::upload::show(ui, &self.chat);
        // 推进在 `update` 里做；这里只保证运行中的任务有帧可跑。
        if self.chat.auto_sign.running {
            ui.request_repaint_after(crate::features::auto_sign::REPAINT);
        }
        if self.chat.viewer.get(ui.window()).is_some() {
            media::viewer::show(ui, &mut self.chat, ui.window());
            return;
        }
        if let Some(&key) = self.chat.windows.searches.get(&ui.window()) {
            chat::lookup::show_window(ui, &mut self.chat, key);
            return;
        }
        if ui.window() == preferences::window() {
            preferences::show_window(ui, &mut self.chat);
            return;
        }
        if ui.window() == features::relation::window() {
            features::relation::show(ui, &mut self.chat);
            return;
        }
        if ui.window() == features::auto_sign::view::window() {
            features::auto_sign::view::show_window(ui, &mut self.chat);
            return;
        }
        if let Some(tool) = features::resources::Tool::for_window(ui.window()) {
            features::resources::show(ui, &mut self.chat, tool);
            return;
        }
        if chat::forward::show(ui, &mut self.chat) {
            return;
        }
        if ui.window() != Window::MAIN {
            app::windows::show(ui, &mut self.chat);
            directory::show(ui, &mut self.chat);
            media::gallery::show(ui, &mut self.chat);
            media::transfers::show(ui, &mut self.chat);
            return;
        }
        if app::startup::waiting(ui, self) {
            if main_window {
                ui.set_title("Icalingua++");
            }
            return;
        }
        // 只读历史库沿用无桥接的界面，但不能被离线演示的定时来信写入。
        if self.chat.is_demo() && !self.chat.rooms.is_empty() {
            let waker = ui.waker();
            self.feed.poll(&mut self.chat, move || waker.wake());
        }
        let mut host = chat::shell::Host {
            account: &mut self.account,
            lock: &mut self.lock,
        };
        let composing = self
            .chat
            .main_room_index()
            .is_some_and(|index| self.chat.rooms[index].draft.composing());
        chat::shell::show(ui, &mut self.chat, &mut self.socket, &mut host);
        // 注销成功后断开全部旧连接：还有账号就按已清理的配置重连，全部注销则回启动页选配置。
        if let Some(restart) = app::account::confirm(ui, &mut self.account, &mut self.chat) {
            // 注销会丢掉当前 Chat：重建前按原账号身份把全部账号尚未落盘的草稿与本地快照写完。
            Self::persist_before_shutdown(&mut self.chat);
            let updater = std::mem::take(&mut self.chat.preferences.updater);
            self.chat = Chat::connecting();
            self.chat.preferences.updater = updater;
            self.socket = app::socket::SocketUi::default();
            self.connect = Some(match restart {
                app::account::Restart::Reconnect(path) => Startup::Pending(path),
                app::account::Restart::Welcome => Startup::Welcome,
            });
            if main_window {
                ui.set_title("Icalingua++");
            }
            // 旧 Bridge 已随 Chat 丢弃：必须唤醒宿主 update，否则不会重连或切到启动页。
            ui.request_repaint();
            ui.waker().wake();
            return;
        }
        app::socket::show(ui, &mut self.chat, &mut self.socket);
        directory::show(ui, &mut self.chat);
        chat::group_editor::show(ui, &mut self.chat);
        media::gallery::show(ui, &mut self.chat);
        media::transfers::show(ui, &mut self.chat);
        chat::shell::escape(ui, &mut self.chat, composing);
        if main_window {
            ui.set_title(if self.lock.is_locked() {
                "Icalingua++".to_owned()
            } else {
                chat::shell::window_title(&self.chat)
            });
        }
    }
}

pub fn options_with(geometry: bridge::config::WindowGeometry) -> Options {
    let mut options = app::windows::options("Icalingua++")
        .size(geometry.width, geometry.height)
        .min_size(380, 480)
        .appearance(Appearance::System)
        .keymap(chat::composer::window_keymap())
        .locale(Locale::zh_cn())
        .themes(chat::shell::theme(false), chat::shell::theme(true));
    if geometry.centered {
        options = options.centered();
    }
    options
}

/// 启动首帧就按已保存的外观注册主题：高对比度不必等第一次 sync 才生效。
pub fn startup_options(app: &App) -> Options {
    let (light, dark) = app.chat.preferences.display.themes();
    let geometry = match &app.connect {
        Some(Startup::Pending(path) | Startup::Selected(path) | Startup::Failed(path, _)) => {
            bridge::config::peek_window(path)
        }
        _ => app.chat.preferences.window_geometry,
    };
    options_with(geometry).themes(light, dark)
}

/// 读取可执行文件的短文件名、字节数和修改时间 Unix 秒，用于区分同名同版本的本地构建产物。
/// 只读取元数据，不记录所在目录、完整路径或元数据错误文本。
fn executable_identity() -> (String, Option<u64>, Option<u64>) {
    let Ok(path) = std::env::current_exe() else {
        return ("unknown".into(), None, None);
    };
    let name = path.file_name().map_or_else(
        || "unknown".into(),
        |name| name.to_string_lossy().into_owned(),
    );
    let metadata = std::fs::metadata(&path).ok();
    let bytes = metadata.as_ref().map(|data| data.len());
    let modified = metadata
        .and_then(|data| data.modified().ok())
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_secs());
    (name, bytes, modified)
}

#[cfg(not(target_env = "ohos"))]
pub fn main() -> anyhow::Result<()> {
    let log_guard = app::logging::init();
    let (exe, exe_bytes, exe_mtime_unix) = executable_identity();
    let profile = if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    };
    tracing::info!(
        version = app::build_info::VERSION,
        build_channel = ?app::build_info::channel(),
        exe = %exe,
        exe_bytes = ?exe_bytes,
        exe_mtime_unix = ?exe_mtime_unix,
        profile,
        os = std::env::consts::OS,
        arch = std::env::consts::ARCH,
        "ica-native 启动"
    );
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let app = match app::startup::launch(&args) {
        Ok(app) => app,
        Err(error) => {
            tracing::error!(error = %error, "启动参数或初始化失败");
            return Err(error);
        }
    };
    let options = startup_options(&app);
    let result = cpui::run(options, app).map_err(|error| anyhow::anyhow!("窗口启动失败：{error}"));
    let result = result.and(app::updater::restart());
    match &result {
        Ok(()) => tracing::info!("ica-native 正常退出"),
        Err(error) => tracing::error!(error = %error, "ica-native 退出异常"),
    }
    drop(log_guard);
    result
}
