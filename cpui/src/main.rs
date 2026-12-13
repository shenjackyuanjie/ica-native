//! 独立桌面入口。默认只用离线消息，分组覆盖独立存储；显式指定 --bridge 和路径才启用协议。

mod bridge;
#[allow(dead_code)]
#[path = "../../src/config/chat_groups.rs"]
mod chat_groups;
mod composer;
mod demo;
mod desktop;
mod directory;
#[allow(dead_code)]
#[path = "../../src/face_data.rs"]
mod face_data;
mod forward;
mod gallery;
mod group_editor;
mod groups;
mod history;
mod i18n;
#[allow(dead_code, unused_imports)]
#[path = "../../src/ica/mod.rs"]
mod ica;
mod lookup;
mod media;
mod message_ops;
mod model;
mod preferences;
mod resources;
mod shell;
#[cfg(test)]
mod tests;
mod transfers;
mod viewer;
mod voice;
mod windows;

use std::path::PathBuf;

use bridge::{Bridge, config};
use cpui::{AppControl, Appearance, Bitmap, Locale, Options, Ui, Window};
use model::Chat;

pub type StopGetter = tokio::sync::oneshot::Receiver<()>;

#[derive(Default)]
struct App {
    chat: Chat,
    feed: demo::Feed,
    connect: Option<PathBuf>,
}

impl cpui::App for App {
    fn update(&mut self, app: &mut AppControl<'_>) {
        if !app.windows().contains(&Window::MAIN) {
            app.quit();
            return;
        }
        let chat = &mut self.chat;
        chat.viewer.update(app);
        chat.windows.retain(app.windows());
        chat.forward.retain(app.windows());
        chat.gallery.update(app);
        chat.resources.update(app);
        chat.transfers.update(app);
        chat.voice.update(app);
        chat.desktop.update(app);
        if let Some(path) = self.connect.take() {
            let waker = app.waker();
            match Bridge::connect(&path, move || waker.wake()) {
                Ok(bridge) => {
                    *chat = Chat::new(Some(bridge));
                    preferences::load(chat, true);
                }
                Err(error) => chat.status = error.into(),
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
            chat.history.invalidate_images();
        }
        if previous != chat.rooms.get(chat.selected).map(|room| room.id) {
            chat.focus_composer = false;
        }
        chat.route_updates();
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

    fn ui(&mut self, ui: &mut Ui<'_>) {
        ui.set_toast_position(cpui::ToastPosition::TopCenter);
        preferences::sync(ui, &mut self.chat);
        if ui.window() == viewer::window() {
            self.chat.viewer.show(ui, &self.chat.rooms);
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
        if self.chat.bridge.is_none() && !self.chat.rooms.is_empty() {
            let waker = ui.waker();
            self.feed.poll(&mut self.chat, move || waker.wake());
        }
        shell::show(ui, &mut self.chat);
        forward::show(ui, &mut self.chat);
        directory::show(ui, &mut self.chat);
        group_editor::show(ui, &mut self.chat);
        gallery::show(ui, &mut self.chat);
        resources::show(ui, &mut self.chat);
        transfers::show(ui, &mut self.chat);
        voice::show(ui, &mut self.chat);
        desktop::show(ui, &mut self.chat);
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
    if let Ok(icon) = image::load_from_memory(include_bytes!("../../assets/png/icon_512x512.png")) {
        let rgba = icon.into_rgba8();
        options.icon = Bitmap::from_rgba(rgba.width(), rgba.height(), rgba.into_raw());
    }
    options
}

fn main() -> anyhow::Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let mut app = match args.as_slice() {
        [] => App::default(),
        [mode] if mode == "--demo" => App::default(),
        [mode, path] if mode == "--bridge" && !path.is_empty() => App {
            chat: Chat::connecting(),
            connect: Some(path.into()),
            feed: Default::default(),
        },
        _ => anyhow::bail!("用法：ica-cpui [--demo | --bridge <配置文件路径>]"),
    };
    if app.connect.is_none()
        && let Err(error) = app.chat.groups.load_local(0, "demo")
    {
        app.chat.status = error;
    }
    if app.connect.is_none() {
        preferences::load(&mut app.chat, false);
    }
    cpui::run(options(), app).map_err(|error| anyhow::anyhow!("窗口启动失败：{error}"))
}
