//! 一个窗口一张资料卡，命令发送前再次校验来源窗口与会话。

mod contacts;
mod files;
mod members;
mod tabs;

use cpui::{FileDialogOutcome, Ui, Window};
use serde_json::json;

use crate::app::windows;
use crate::directory::manage::Action;
use crate::directory::{Key, avatar_url, demo, export, members as group_members};
use crate::ica::IcaCommand;
use crate::model::Chat;

const DIALOG: &str = "ica-directory";

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub enum GroupTab {
    #[default]
    Members,
    Notices,
    Files,
    Essence,
    Honor,
}

#[derive(Default)]
pub struct Panel {
    pub account: usize,
    key: Option<Key>,
    selected: Option<i64>,
    opening: bool,
    groups: bool,
    tab: GroupTab,
    query: String,
    page: usize,
    remark_input: String,
    nick_input: String,
    error: Option<String>,
    confirm: Option<Action>,
}

pub fn open(chat: &mut Chat) {
    let accounts = chat.accounts();
    let account = chat
        .rooms
        .get(chat.selected)
        .map(|r| r.account)
        .filter(|a| accounts.contains(a))
        .or_else(|| accounts.first().copied())
        .unwrap_or_default();
    let mut panel = Panel {
        account,
        opening: true,
        ..Default::default()
    };
    panel.fetch(chat, false);
    chat.directory.panels.insert(Window::MAIN, panel);
}

pub fn request_user_profile(chat: &mut Chat, account: usize, remote_id: i64) {
    if chat.bridge.is_some() && remote_id > 0 {
        let _ = chat.dispatch_account(
            account,
            IcaCommand::SocketApiCall {
                event: "getUserProfile".into(),
                args: vec![json!(remote_id)],
                expect_ack: true,
            },
        );
    }
}

pub fn details(ui: &Ui<'_>, chat: &mut Chat, index: usize) {
    open_tab(ui, chat, index, GroupTab::Members);
}

pub fn open_tab(ui: &Ui<'_>, chat: &mut Chat, index: usize, tab: GroupTab) {
    if windows::index(chat, ui.window()) != Some(index) {
        return;
    }
    let room = &chat.rooms[index];
    let account = room.account;
    let remote_id = room.remote_id;
    let is_group = room.group;
    let mut panel = Panel {
        account,
        key: Some(Key::of(room)),
        opening: true,
        ..Default::default()
    };
    if is_group {
        panel.switch_tab(chat, index, tab);
    } else {
        panel.fetch(chat, false);
        request_user_profile(chat, account, remote_id);
    }
    chat.directory.panels.insert(ui.window(), panel);
}

pub fn profile(ui: &Ui<'_>, chat: &mut Chat, index: usize, user_id: i64) {
    details(ui, chat, index);
    if let Some(p) = chat.directory.panels.get_mut(&ui.window())
        && user_id > 1
    {
        p.selected = Some(user_id);
    }
}

pub fn show(ui: &mut Ui<'_>, chat: &mut Chat) {
    let window = ui.window();
    let Some(mut panel) = chat.directory.panels.remove(&window) else {
        if ui.is_dialog_open(DIALOG) {
            ui.close_dialog(DIALOG);
        }
        return;
    };
    if let Some(key) = panel.key
        && (key.index(chat).is_none() || key.index(chat) != windows::index(chat, window))
    {
        ui.close_dialog(DIALOG);
        return;
    }
    if std::mem::take(&mut panel.opening) {
        ui.open_dialog(DIALOG);
    }

    handle_file_dialogs(ui, chat);

    let mut keep = false;
    let title = if panel.key.is_some() {
        "会话资料"
    } else {
        "通讯录"
    };
    ui.dialog(DIALOG).title(title).children(|ui| {
        let height = (ui.window_size().1 - 144.).clamp(280., 580.);
        ui.column().w_fill().h(height).gap(6).children(|ui| {
            let close = ui.row().w_fill().gap(6).items_center().children(|ui| {
                if let Some(key) = panel.key {
                    if let Some(index) = key.index(chat) {
                        ui.text(&chat.rooms[index].name).font_semibold().truncate();
                    }
                } else {
                    panel.accounts(ui, chat);
                }
                ui.spacer();
                ui.button("关闭").small().ghost().clicked()
            });
            if let Some(msg) = &panel.error {
                ui.text(msg).text_sm().muted();
            }
            if close || panel.content(ui, chat) {
                ui.close_dialog(DIALOG);
            } else {
                keep = true;
            }
        });
    });
    if keep {
        chat.directory.panels.insert(window, panel);
    }
}

fn handle_file_dialogs(ui: &mut Ui<'_>, chat: &mut Chat) {
    if let Some((account, group)) = chat.directory.extras.pending_export_contacts {
        match ui.file_dialog_outcome("dir-export-contacts") {
            Some(FileDialogOutcome::Chosen(paths)) => {
                chat.directory.extras.pending_export_contacts = None;
                if let Some(path) = paths.first()
                    && let Some(book) = chat.directory.contacts.get(&account)
                {
                    let rows = &book.part(group).rows;
                    match export::export_contacts_to(path, rows, group) {
                        Ok(()) => {
                            ui.toast("已导出通讯录").success();
                        }
                        Err(e) => {
                            ui.toast(e).warning();
                        }
                    }
                }
            }
            Some(FileDialogOutcome::Cancelled | FileDialogOutcome::Unavailable) => {
                chat.directory.extras.pending_export_contacts = None;
            }
            Some(_) | None => {}
        }
    }

    if let Some(key) = chat.directory.extras.pending_export_members {
        match ui.file_dialog_outcome(("dir-export-members", key.remote)) {
            Some(FileDialogOutcome::Chosen(paths)) => {
                chat.directory.extras.pending_export_members = None;
                if let Some(path) = paths.first()
                    && let Some(index) = key.index(chat)
                {
                    let list = group_members(chat, index);
                    match export::export_members_to(path, list) {
                        Ok(()) => {
                            ui.toast("已导出群成员列表").success();
                        }
                        Err(e) => {
                            ui.toast(e).warning();
                        }
                    }
                }
            }
            Some(FileDialogOutcome::Cancelled | FileDialogOutcome::Unavailable) => {
                chat.directory.extras.pending_export_members = None;
            }
            Some(_) | None => {}
        }
    }

    if let Some((_name, remote, is_group)) = chat.directory.extras.pending_save_avatar.clone() {
        match ui.file_dialog_outcome(("dir-save-avatar", remote)) {
            Some(FileDialogOutcome::Chosen(paths)) => {
                chat.directory.extras.pending_save_avatar = None;
                if let Some(path) = paths.first() {
                    if chat.is_demo() {
                        match demo::save_avatar(path, remote, is_group) {
                            Ok(()) => ui.toast("已保存本地演示头像").success(),
                            Err(error) => ui.toast(error).warning(),
                        };
                        return;
                    }
                    let url = avatar_url(remote, is_group);
                    let dest = path.clone();
                    let waker = ui.waker();
                    let host = if is_group {
                        "p.qlogo.cn"
                    } else {
                        "q1.qlogo.cn"
                    };
                    let kind = if is_group { "group" } else { "user" };
                    std::thread::spawn(move || {
                        let result = (|| -> Result<Vec<u8>, String> {
                            let parsed =
                                reqwest::Url::parse(&url).map_err(|_| "头像地址无效".to_owned())?;
                            let rt = tokio::runtime::Builder::new_current_thread()
                                .enable_all()
                                .build()
                                .map_err(|_| "无法启动头像下载运行时".to_owned())?;
                            rt.block_on(async {
                                let client = reqwest::Client::builder()
                                    .timeout(std::time::Duration::from_secs(15))
                                    .build()
                                    .map_err(crate::app::logging::request_error)?;
                                let response = client
                                    .get(parsed)
                                    .send()
                                    .await
                                    .map_err(crate::app::logging::request_error)?;
                                let status = response.status();
                                if !status.is_success() {
                                    return Err(format!("HTTP {}", status.as_u16()));
                                }
                                let bytes = response
                                    .bytes()
                                    .await
                                    .map_err(crate::app::logging::request_error)?;
                                if bytes.is_empty() {
                                    return Err("头像响应为空".to_owned());
                                }
                                Ok(bytes.to_vec())
                            })
                        })();
                        match result {
                            Ok(bytes) => match std::fs::write(&dest, &bytes) {
                                Ok(()) => tracing::info!(
                                    host,
                                    kind,
                                    bytes = bytes.len(),
                                    "头像已保存到本地"
                                ),
                                Err(error) => tracing::warn!(
                                    host,
                                    kind,
                                    error = %error,
                                    "头像保存写入失败"
                                ),
                            },
                            Err(error) => tracing::warn!(
                                host,
                                kind,
                                error = %error,
                                "保存头像下载失败"
                            ),
                        }
                        waker.wake();
                    });
                    ui.toast("已开始保存头像到本地");
                }
            }
            Some(FileDialogOutcome::Cancelled | FileDialogOutcome::Unavailable) => {
                chat.directory.extras.pending_save_avatar = None;
            }
            Some(_) | None => {}
        }
    }
}

pub fn pages(ui: &mut Ui<'_>, page: &mut usize, len: usize, size: usize) -> std::ops::Range<usize> {
    let count = len.div_ceil(size).max(1);
    *page = (*page).min(count - 1);
    if count > 1 {
        ui.row().w_fill().items_center().gap(6).children(|ui| {
            if ui.button("上一页").small().disabled(*page == 0).clicked() {
                *page = page.saturating_sub(1);
            }
            ui.spacer();
            ui.text(format!("{} / {count} · {len} 条", *page + 1))
                .text_sm()
                .muted();
            ui.spacer();
            if ui
                .button("下一页")
                .small()
                .disabled(*page + 1 >= count)
                .clicked()
            {
                *page += 1;
            }
        });
    }
    let start = *page * size;
    start..len.min(start + size)
}

impl Panel {
    pub fn search(&mut self, ui: &mut Ui<'_>, hint: &str) -> String {
        if ui
            .text_input(&mut self.query)
            .aria_label(hint)
            .placeholder(hint)
            .clearable()
            .w_fill()
            .changed()
        {
            self.page = 0;
        }
        self.query.trim().to_lowercase()
    }
}

pub fn short(name: &str) -> String {
    name.chars().filter(|c| !c.is_control()).take(10).collect()
}
