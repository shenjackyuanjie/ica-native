//! 独立桌面入口。无参尝试连接默认配置，显式 --offline 进入离线体验。

pub use ica_config::chat_groups;
pub use ica_core as ica;
pub use ica_core::StopGetter;

mod account;
mod auto_sign;
mod bridge;
mod composer;
mod config_editor;
mod demo;
mod desktop;
mod directory;
mod face_data;
mod forward;
mod gallery;
mod group_editor;
mod groups;
mod history;
mod i18n;
mod lock;
mod lookup;
mod media;
mod message_ops;
mod model;
mod noticer;
mod preferences;
mod relation;
mod resources;
mod shell;
mod socket;
mod startup;
mod storage;
mod superface;
#[cfg(test)]
mod tests;
mod topic;
mod transfers;
mod viewer;
mod voice;
mod windows;

use startup::Startup;

use bridge::Bridge;
use cpui::{AppControl, Appearance, Locale, Options, Ui, Window};
use model::Chat;
use preferences::DisplayUi as _;

#[derive(Default)]
struct App {
    chat: Chat,
    config_editor: config_editor::ConfigEditor,
    feed: demo::Feed,
    connect: Option<Startup>,
    socket: socket::SocketUi,
    account: account::Account,
    lock: lock::Lock,
}

impl cpui::App for App {
    fn update(&mut self, app: &mut AppControl<'_>) {
        if !app.windows().contains(&Window::MAIN) {
            // 主窗被系统销毁或托盘退出时没有经过 close_requested，这里补最后一次落盘。
            composer::drafts::flush(&mut self.chat);
            app.quit();
            return;
        }
        let chat = &mut self.chat;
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
        chat.viewer.update(app);
        if chat.windows.retain(app.windows()) {
            // 独立聊天窗合并回主窗或被直接关掉时，先把它的草稿写完。
            composer::drafts::flush(chat);
        }
        chat.forward.retain(app.windows());
        chat.gallery.update(app);
        chat.resources.update(app);
        chat.transfers.update(app);
        chat.voice.update(app);
        // 锁定先于托盘与通知处理：上锁即撤气泡与托盘摘要，锁定期间不投递新通知。
        chat.desktop.set_locked(self.lock.is_locked());
        chat.desktop.update(app);
        // 锁定期间除主窗外的窗口先隐藏，解锁后恢复，避免旧画面留在桌面。
        self.lock.sync_windows(app);
        if let Some(Startup::Pending(path)) = &self.connect {
            let path = path.clone();
            let waker = app.waker();
            // 只读取一次源文本：完整配置、账号快照与偏好存储来自同一份内容。
            match bridge::config::load(&path) {
                Ok(loaded) => {
                    let snapshot = account::Snapshot::from_source(&loaded.source);
                    let store = loaded.store.clone();
                    let source = loaded.source.clone();
                    match Bridge::connect_loaded(&loaded, move || waker.wake()) {
                        Ok(bridge) => {
                            // 绑定发生在偏好迁移/保存之前，后续同文件写入不影响注销。
                            self.account.bind_snapshot(path.clone(), snapshot);
                            self.connect = None;
                            *chat = Chat::new(Some(bridge));
                            preferences::load_connected(chat, store, source, true);
                            // Noticer 配置/端口错误只显示在状态行，不阻止连接与聊天。
                            if let Some(bridge) = &chat.bridge
                                && let crate::noticer::NoticerStatus::InvalidConfig(message)
                                | crate::noticer::NoticerStatus::Failed(message) =
                                    bridge.noticer_status()
                            {
                                chat.status = format!("Noticer 未启动：{message}");
                            }
                            // 只有真实连接才把 Bridge 数据镜像进本地历史库；失败只提示，不影响聊天。
                            if let Err(error) = storage::enable(chat) {
                                chat.status = format!("本地历史同步未启用：{error}");
                            }
                        }
                        Err(error) => {
                            self.account.unbind();
                            self.connect = Some(Startup::Failed(path, error));
                        }
                    }
                }
                Err(error) => {
                    self.account.unbind();
                    self.connect = Some(Startup::Failed(path, error));
                }
            }
        }
        let previous = chat.rooms.get(chat.selected).map(|room| room.id);
        if let Some(bridge) = &mut chat.bridge
            && bridge.poll(
                &mut chat.rooms,
                &mut chat.selected,
                &mut chat.status,
                &mut chat.groups,
            )
        {
            chat.viewer.sync(app, &chat.rooms);
        }
        if previous != chat.rooms.get(chat.selected).map(|room| room.id) {
            chat.focus_composer = false;
        }
        chat.route_updates();
        // 独立关系网窗口被系统关闭时停止加载调度；打开时按账号同步数据并刷新图。
        crate::relation::sync_window(chat, app.windows().contains(&relation::window()));
        crate::relation::tick(chat);
        // 登录/重连完成后为最近会话补拉历史；事件已在 route_updates 中回流。
        // 每个请求要挂超时唤醒，后台没有新帧时也能结算。
        chat.history.auto.waker = Some(app.waker());
        crate::history::auto_fetch::tick(chat);
        // 签到按账号推进：放在这里与哪个窗口在绘制无关，隐藏全部窗口时随帧一起暂停。
        crate::auto_sign::tick(chat);
        desktop::refresh(chat);
        chat.thumbnails.prune();
        if chat
            .bridge
            .as_ref()
            .is_some_and(|bridge| bridge.refresh_windows)
        {
            for &window in app.windows() {
                if window != Window::MAIN
                    && let Some(index) = windows::index(chat, window)
                {
                    chat.fetch(index, false);
                }
            }
        }
    }

    /// 关闭主窗口时按偏好留在托盘；独立偏好窗口只回滚自己的草稿。
    fn close_requested(&mut self, window: Window) -> bool {
        if window == preferences::window() {
            self.chat.preferences.discard();
            return true;
        }
        // 主窗隐藏到托盘或独立聊天窗关闭都先落盘草稿；偏好窗只回滚自己的编辑。
        composer::drafts::flush(&mut self.chat);
        let quit_on_close = self.chat.preferences.committed_reading().quit_on_close;
        self.chat.desktop.close_requested(window, quit_on_close)
    }

    fn ui(&mut self, ui: &mut Ui<'_>) {
        // Ctrl+Q / Cmd+Q 是显式完全退出，不受主窗关闭后驻留托盘影响。
        if ui.shortcut_pressed(cpui::Shortcut::command('q')) {
            composer::drafts::flush(&mut self.chat);
            crate::storage::sync(&mut self.chat);
            ui.quit();
            return;
        }
        ui.set_toast_position(cpui::ToastPosition::TopCenter);
        lock::shortcut(ui, &mut self.lock);
        self.chat.desktop.set_locked(self.lock.is_locked());
        // 锁定页先于一切业务绘制：启动、主窗、独立聊天窗与查看器都只显示解锁界面。
        if self.lock.is_locked() {
            lock::screen(ui, &mut self.lock);
            return;
        }
        // 设置框只在发起它的那个窗口绘制；其它窗口调用会直接返回。
        lock::settings(ui, &mut self.lock);
        if self.connect.is_some() {
            // 启动页不驻留托盘，关闭主窗口直接退出。
            desktop::show(ui, &mut self.chat);
            startup::show(ui, self);
            return;
        }
        preferences::sync(ui, &mut self.chat);
        desktop::show(ui, &mut self.chat);
        // 推进在 `update` 里做；这里只保证运行中的任务有帧可跑。
        if self.chat.auto_sign.running {
            ui.request_repaint_after(crate::auto_sign::REPAINT);
        }
        if ui.window() == viewer::window() {
            viewer::show(ui, &mut self.chat);
            return;
        }
        if let Some(&key) = self.chat.windows.searches.get(&ui.window()) {
            lookup::show_window(ui, &mut self.chat, key);
            return;
        }
        if ui.window() == preferences::window() {
            preferences::show_window(ui, &mut self.chat);
            return;
        }
        if ui.window() == relation::window() {
            relation::show(ui, &mut self.chat);
            return;
        }
        if ui.window() != Window::MAIN {
            windows::show(ui, &mut self.chat);
            forward::show(ui, &mut self.chat);
            directory::show(ui, &mut self.chat);
            gallery::show(ui, &mut self.chat);
            transfers::show(ui, &mut self.chat);
            voice::show(ui, &mut self.chat);
            return;
        }
        if startup::waiting(ui, self) {
            return;
        }
        // 只读历史库沿用无桥接的界面，但不能被离线演示的定时来信写入。
        if self.chat.is_demo() && !self.chat.rooms.is_empty() {
            let waker = ui.waker();
            self.feed.poll(&mut self.chat, move || waker.wake());
        }
        let mut host = shell::Host {
            account: &mut self.account,
            lock: &mut self.lock,
        };
        shell::show(ui, &mut self.chat, &mut self.socket, &mut host);
        // 注销成功后断开全部旧连接：还有账号就按已清理的配置重连，全部注销则回启动页选配置。
        if let Some(restart) = account::confirm(ui, &mut self.account, &mut self.chat) {
            // 注销会丢掉当前 Chat：重建前按原账号身份把全部账号尚未落盘的草稿与本地快照写完。
            composer::drafts::flush(&mut self.chat);
            crate::storage::sync(&mut self.chat);
            self.chat = Chat::connecting();
            self.socket = socket::SocketUi::default();
            self.connect = Some(match restart {
                account::Restart::Reconnect(path) => Startup::Pending(path),
                account::Restart::Welcome => Startup::Welcome,
            });
            // 旧 Bridge 已随 Chat 丢弃：必须唤醒宿主 update，否则不会重连或切到启动页。
            ui.request_repaint();
            ui.waker().wake();
            return;
        }
        socket::show(ui, &mut self.chat, &mut self.socket);
        forward::show(ui, &mut self.chat);
        directory::show(ui, &mut self.chat);
        group_editor::show(ui, &mut self.chat);
        gallery::show(ui, &mut self.chat);
        resources::show(ui, &mut self.chat);
        transfers::show(ui, &mut self.chat);
        voice::show(ui, &mut self.chat);
    }
}

fn options_with(geometry: bridge::config::WindowGeometry) -> Options {
    let mut options = Options::new("Icalingua · CPUI")
        .size(geometry.width, geometry.height)
        .min_size(380, 480)
        .appearance(Appearance::System)
        .locale(Locale::zh_cn())
        .themes(shell::theme(false), shell::theme(true));
    if geometry.centered {
        options = options.centered();
    }
    options.icon = startup::icon();
    options
}

#[cfg(test)]
fn options() -> Options {
    options_with(bridge::config::WindowGeometry::default())
}

/// 启动首帧就按已保存的外观注册主题：高对比度不必等第一次 sync 才生效。
fn startup_options(app: &App) -> Options {
    let (light, dark) = app.chat.preferences.display.themes();
    let geometry = match &app.connect {
        Some(Startup::Pending(path) | Startup::Selected(path) | Startup::Failed(path, _)) => {
            bridge::config::peek_window(path)
        }
        _ => app.chat.preferences.window_geometry,
    };
    options_with(geometry).themes(light, dark)
}

fn main() -> anyhow::Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let app = startup::launch(&args)?;
    let options = startup_options(&app);
    cpui::run(options, app).map_err(|error| anyhow::anyhow!("窗口启动失败：{error}"))
}
