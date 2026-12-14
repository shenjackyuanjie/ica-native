//! 群文件：目录浏览、上传、下载链接与文件列表解析（E10）。

use crate::directory::{Key, group_gin};
use crate::ica::IcaCommand;
use crate::model::Chat;

use cpui::{FileDialog, FileDialogOutcome, IconName, Ui};
use serde_json::{Value, json};

use crate::ica::types::files::MessageFile;

#[derive(Clone)]
pub struct GroupFileEntry {
    pub fid: String,
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
}

#[derive(Default)]
pub struct GroupFilesState {
    pub folder_fid: String,
    pub folder_stack: Vec<(String, String)>,
    pub entries: Vec<GroupFileEntry>,
    pub loading: bool,
    pub uploading: bool,
    pub new_folder: String,
    pub notice: Option<String>,
    pub last_download_url: Option<(String, String)>,
}

pub fn fetch_files(chat: &mut Chat, key: Key) {
    let Some(index) = key.index(chat) else {
        return;
    };
    if chat.bridge.is_none() {
        let st = chat.directory.extras.files.entry(key).or_default();
        st.loading = false;
        st.entries = vec![
            GroupFileEntry {
                fid: "demo-folder".into(),
                name: "共享资料".into(),
                is_dir: true,
                size: 0,
            },
            GroupFileEntry {
                fid: "demo-readme".into(),
                name: "群规说明.pdf".into(),
                is_dir: false,
                size: 256 * 1024,
            },
        ];
        return;
    }
    let Some(gin) = group_gin(key.remote) else {
        return;
    };
    let dir_fid = chat
        .directory
        .extras
        .files
        .entry(key)
        .or_default()
        .folder_fid
        .clone();
    let dir_arg = if dir_fid.is_empty() {
        "/"
    } else {
        dir_fid.as_str()
    };
    let uid = chat.account_uid(chat.rooms[index].account);
    if chat.send_command(
        uid,
        IcaCommand::FileManagerCall {
            gin,
            event: "ls".into(),
            args: vec![json!(dir_arg), json!(0)],
            expect_ack: true,
        },
    ) {
        let st = chat.directory.extras.files.entry(key).or_default();
        st.loading = true;
        st.notice = None;
    }
}

pub fn extract_first_string(val: &Value) -> Option<String> {
    if let Some(s) = val.as_str() {
        let trimmed = s.trim();
        return (!trimmed.is_empty() && trimmed != "error").then(|| trimmed.to_owned());
    }
    if let Some(arr) = val.as_array() {
        for v in arr {
            if let Some(found) = extract_first_string(v) {
                return Some(found);
            }
        }
    }
    if let Some(obj) = val.as_object() {
        for k in ["url", "downloadUrl"] {
            if let Some(found) = obj.get(k).and_then(extract_first_string) {
                return Some(found);
            }
        }
    }
    None
}

pub fn extract_download_error(val: &Value) -> Option<String> {
    let first = val.as_array().and_then(|a| a.first()).unwrap_or(val);
    if first.get("url").and_then(Value::as_str) == Some("error") {
        return first
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
    }
    None
}

pub fn parse_file_list(val: &Value) -> Vec<GroupFileEntry> {
    let arr = val.as_array().and_then(|a| {
        if a.len() == 1 && a[0].is_array() {
            a[0].as_array()
        } else {
            Some(a)
        }
    });
    let Some(items) = arr else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let fid = item
                .get("fid")
                .or_else(|| item.get("id"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let name = item
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("未命名")
                .to_owned();
            let is_dir = item
                .get("is_dir")
                .or_else(|| item.get("isDir"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let size = item.get("size").and_then(Value::as_u64).unwrap_or(0);
            (!fid.is_empty() || !name.is_empty()).then_some(GroupFileEntry {
                fid,
                name,
                is_dir,
                size,
            })
        })
        .collect()
}

pub fn show_files_tab(ui: &mut Ui<'_>, chat: &mut Chat, key: Key) {
    let mut upload_click = false;
    let mut refresh_click = false;
    let mut mkdir_click = false;
    let mut go_up = false;
    let mut enter_dir: Option<(String, String)> = None;
    let mut dl_entry: Option<(String, String, u64)> = None;
    let mut del_fid: Option<String> = None;

    {
        let theme = ui.theme();
        let st = chat.directory.extras.files.entry(key).or_default();
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            let folder_name = st.folder_stack.last().map_or("根目录", |(_, n)| n.as_str());
            ui.text(format!("目录：{folder_name}"))
                .text_sm()
                .font_semibold();
            if !st.folder_stack.is_empty() && ui.button("上一级").ghost().small().clicked() {
                go_up = true;
            }
            ui.spacer();
            if let Some((_, url)) = &st.last_download_url
                && ui.button("复制下载链接").ghost().small().clicked()
            {
                ui.copy_text(url);
                ui.toast("已复制群文件下载链接");
            }
            if ui
                .button("上传文件")
                .outline()
                .small()
                .disabled(st.uploading)
                .clicked()
            {
                upload_click = true;
            }
            if ui
                .button("刷新")
                .ghost()
                .small()
                .disabled(st.loading)
                .clicked()
            {
                refresh_click = true;
            }
        });
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            let inp = ui
                .text_input(&mut st.new_folder)
                .placeholder("新建文件夹名称")
                .aria_label("群文件新建文件夹")
                .w_fill()
                .response();
            if (inp.submitted() || ui.button("新建文件夹").outline().small().clicked())
                && !st.new_folder.trim().is_empty()
            {
                mkdir_click = true;
            }
        });
        if let Some(n) = &st.notice {
            ui.text(n).text_sm().muted().selectable();
        }
        if st.loading || st.uploading {
            ui.row().gap(6).items_center().children(|ui| {
                ui.spinner();
                ui.text(if st.uploading {
                    "正在上传群文件…"
                } else {
                    "正在加载群文件…"
                })
                .text_sm()
                .muted();
            });
        }
        let entries = st.entries.clone();
        ui.scroll().fill().gap(6).children(|ui| {
            if entries.is_empty() && !st.loading {
                ui.text("当前目录为空").muted();
                return;
            }
            for (i, entry) in entries.iter().enumerate() {
                ui.key(("gfile", i, &entry.fid), |ui| {
                    ui.row()
                        .w_fill()
                        .p(6)
                        .gap(8)
                        .rounded(6)
                        .bg(theme.muted)
                        .items_center()
                        .children(|ui| {
                            ui.icon(if entry.is_dir {
                                IconName::Folder
                            } else {
                                IconName::File
                            })
                            .size(18)
                            .text_color(theme.accent);
                            ui.column().w_fill().gap(2).children(|ui| {
                                ui.text(&entry.name).font_medium().truncate();
                                if !entry.is_dir {
                                    ui.text(format!("{} KiB", entry.size.div_ceil(1024)))
                                        .text_size(11)
                                        .muted();
                                }
                            });
                            if entry.is_dir {
                                if ui.button("打开").outline().small().clicked() {
                                    enter_dir = Some((entry.fid.clone(), entry.name.clone()));
                                }
                            } else {
                                if ui.button("下载").outline().small().clicked() {
                                    dl_entry =
                                        Some((entry.fid.clone(), entry.name.clone(), entry.size));
                                }
                                if ui.button("删除").ghost().small().danger().clicked() {
                                    del_fid = Some(entry.fid.clone());
                                }
                            }
                        });
                });
            }
        });
    }

    if go_up {
        let st = chat.directory.extras.files.entry(key).or_default();
        st.folder_stack.pop();
        st.folder_fid = st
            .folder_stack
            .last()
            .map_or_else(String::new, |(id, _)| id.clone());
        fetch_files(chat, key);
    } else if let Some((fid, name)) = enter_dir {
        if !name.is_empty() {
            let st = chat.directory.extras.files.entry(key).or_default();
            st.folder_stack.push((fid.clone(), name));
            st.folder_fid = fid;
        }
        fetch_files(chat, key);
    } else if refresh_click {
        fetch_files(chat, key);
    }
    if mkdir_click {
        let name = chat
            .directory
            .extras
            .files
            .entry(key)
            .or_default()
            .new_folder
            .trim()
            .to_owned();
        if !name.is_empty()
            && chat.bridge.is_some()
            && let Some(gin) = group_gin(key.remote)
        {
            let uid = chat.account_uid(key.account);
            let _ = chat.send_command(
                uid,
                IcaCommand::FileManagerCall {
                    gin,
                    event: "mkdir".into(),
                    args: vec![json!(name)],
                    expect_ack: true,
                },
            );
            chat.directory
                .extras
                .files
                .entry(key)
                .or_default()
                .new_folder
                .clear();
        }
    }
    if upload_click {
        chat.directory.extras.pending_upload = Some(key);
        ui.show_file_dialog(
            ("dir-upload-gfile", key.remote),
            FileDialog::open_file().title("选择上传到群文件的本地文件"),
        );
    }
    if let Some((fid, name, size)) = dl_entry
        && let Some(index) = key.index(chat)
    {
        let mf = MessageFile {
            file_type: "file".into(),
            url: String::new(),
            size: i64::try_from(size).ok(),
            name: Some(name),
            fid: Some(fid),
        };
        crate::transfers::start_download(ui, chat, index, &mf, None, false);
    }
    if let Some(fid) = del_fid
        && chat.bridge.is_some()
        && let Some(gin) = group_gin(key.remote)
    {
        let uid = chat.account_uid(key.account);
        let _ = chat.send_command(
            uid,
            IcaCommand::FileManagerCall {
                gin,
                event: "rm".into(),
                args: vec![json!(fid)],
                expect_ack: true,
            },
        );
    }

    if chat.directory.extras.pending_upload == Some(key) {
        match ui.file_dialog_outcome(("dir-upload-gfile", key.remote)) {
            Some(FileDialogOutcome::Chosen(paths)) => {
                chat.directory.extras.pending_upload = None;
                if let Some(path) = paths.first() {
                    match crate::transfers::storage::source(path).and_then(|(n, sz)| {
                        crate::transfers::storage::load(path, sz).map(|d| (n.to_owned(), d))
                    }) {
                        Ok((name, data)) => {
                            let parent_id = chat
                                .directory
                                .extras
                                .files
                                .entry(key)
                                .or_default()
                                .folder_fid
                                .clone();
                            let uid = chat.account_uid(key.account);
                            if chat.bridge.is_some()
                                && let Some(gin) = group_gin(key.remote)
                            {
                                chat.directory
                                    .extras
                                    .files
                                    .entry(key)
                                    .or_default()
                                    .uploading = true;
                                let _ = chat.send_command(
                                    uid,
                                    IcaCommand::UploadGroupFile {
                                        group_id: gin,
                                        parent_id,
                                        file_name: name,
                                        file_data: data,
                                    },
                                );
                            } else {
                                ui.toast("已模拟上传群文件");
                            }
                        }
                        Err(e) => {
                            chat.directory.extras.files.entry(key).or_default().notice =
                                Some(e.to_owned());
                        }
                    }
                }
            }
            Some(FileDialogOutcome::Cancelled | FileDialogOutcome::Unavailable) => {
                chat.directory.extras.pending_upload = None;
            }
            Some(_) | None => {}
        }
    }
}
