//! 独立桌面入口。无参尝试连接默认配置，显式 --offline 进入离线体验。

mod auto_sign;
mod bridge;
// 复用主 crate 源码：CPUI 只用其中一部分，告警按主 crate 的配置检查。
#[allow(dead_code, clippy::pedantic)]
#[path = "../../src/config/chat_groups.rs"]
mod chat_groups;
mod composer;
mod config_editor;
mod demo;
mod desktop;
mod directory;
// 复用主 crate 源码：CPUI 只用其中一部分，告警按主 crate 的配置检查。
#[allow(dead_code, clippy::pedantic)]
#[path = "../../src/face_data.rs"]
mod face_data;
mod forward;
mod gallery;
mod group_editor;
mod groups;
mod history;
mod i18n;
// 复用主 crate 源码：CPUI 只用其中一部分，告警按主 crate 的配置检查。
#[allow(dead_code, unused_imports, clippy::pedantic)]
#[path = "../../src/ica/mod.rs"]
mod ica;
mod lookup;
mod media;
mod message_ops;
mod model;
mod preferences;
mod resources;
mod shell;
mod socket;
mod startup;
#[cfg(test)]
mod tests;
mod topic;
mod transfers;
mod viewer;
mod voice;
mod windows;

use startup::Startup;

use bridge::{Bridge, config};
use cpui::{AppControl, Appearance, Locale, Options, Ui, Window};
use model::Chat;

pub type StopGetter = tokio::sync::oneshot::Receiver<()>;

#[derive(Default)]
struct App {
    chat: Chat,
    config_editor: config_editor::ConfigEditor,
    feed: demo::Feed,
    connect: Option<Startup>,
    socket: socket::SocketUi,
}

impl cpui::App for App {
    fn update(&mut self, app: &mut AppControl<'_>) {
        if !app.windows().contains(&Window::MAIN) {
            app.quit();
            return;
        }
        let chat = &mut self.chat;
        // 签到靠它把定时任务叫醒：主窗隐藏后没有重绘，只剩这条唤醒路径。
        chat.auto_sign.waker = Some(app.waker());
        chat.viewer.update(app);
        chat.windows.retain(app.windows());
        chat.forward.retain(app.windows());
        chat.gallery.update(app);
        chat.resources.update(app);
        chat.transfers.update(app);
        chat.voice.update(app);
        chat.desktop.update(app);
        if let Some(Startup::Pending(path)) = &self.connect {
            let waker = app.waker();
            match Bridge::connect(path, move || waker.wake()) {
                Ok(bridge) => {
                    self.connect = None;
                    *chat = Chat::new(Some(bridge));
                    preferences::load(chat, true);
                }
                Err(error) => self.connect = Some(Startup::Failed(path.clone(), error)),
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
        let quit_on_close = self.chat.preferences.committed_reading().quit_on_close;
        self.chat.desktop.close_requested(window, quit_on_close)
    }

    fn ui(&mut self, ui: &mut Ui<'_>) {
        ui.set_toast_position(cpui::ToastPosition::TopCenter);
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
        if self.chat.bridge.is_none() && !self.chat.rooms.is_empty() {
            let waker = ui.waker();
            self.feed.poll(&mut self.chat, move || waker.wake());
        }
        shell::show(ui, &mut self.chat, &mut self.socket);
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

fn options() -> Options {
    let mut options = Options::new("Icalingua · CPUI")
        .size(1180, 780)
        .min_size(380, 480)
        .centered()
        .appearance(Appearance::System)
        .locale(Locale::zh_cn())
        .themes(shell::theme(false), shell::theme(true));
    options.icon = startup::icon();
    options
}

/// 启动首帧就按已保存的外观注册主题：高对比度不必等第一次 sync 才生效。
fn startup_options(app: &App) -> Options {
    let (light, dark) = app.chat.preferences.display.themes();
    options().themes(light, dark)
}

fn main() -> anyhow::Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let app = startup::launch(&args)?;
    let options = startup_options(&app);
    cpui::run(options, app).map_err(|error| anyhow::anyhow!("窗口启动失败：{error}"))
}
