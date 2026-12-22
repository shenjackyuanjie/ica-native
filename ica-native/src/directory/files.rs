//! 群文件：目录浏览（面包屑与返回上级）、文件元信息、上传下载与改名/移动/新建/删除。
//!
//! 写操作一律先落到待确认动作，用户确认后才下发；失败原因优先取 Bridge 回执里的
//! `ack.error`，没有回执原因时由 `commandFailed` 写入同一处提示。

use crate::directory::{Key, group_gin};
use crate::ica::IcaCommand;
use crate::model::Chat;

use chrono::{Local, TimeZone};
use cpui::{FileDialog, FileDialogOutcome, IconName, Theme, Ui};
use serde_json::{Value, json};

use crate::ica::types::files::MessageFile;

/// 群文件列表的一行；目录与文件共用，只显示协议真正给出的字段。
#[derive(Clone, Default)]
pub struct GroupFileEntry {
    pub fid: String,
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    /// Bridge 拼好的上传者「名片(QQ 号)」；协议没给时为空。
    pub uploader: String,
    /// 上传时间（秒）；0 表示协议没给。
    pub uploaded: i64,
    pub downloads: u64,
    /// 目录内的文件数。
    pub files: u64,
}

/// 需要用户确认后才下发的群文件写操作。
#[derive(Clone)]
pub enum FileWrite {
    Mkdir {
        name: String,
    },
    Rename {
        fid: String,
        from: String,
        to: String,
    },
    Move {
        fid: String,
        name: String,
        dir: String,
        dir_name: String,
    },
    Delete {
        fid: String,
        name: String,
    },
}

impl FileWrite {
    /// 确认行上的一句问话，写明对象与目标，避免点错。
    pub fn question(&self) -> String {
        match self {
            Self::Mkdir { name } => format!("在当前目录新建文件夹「{name}」？"),
            Self::Rename { from, to, .. } => format!("把「{from}」重命名为「{to}」？"),
            Self::Move { name, dir_name, .. } if dir_name.is_empty() => {
                format!("把「{name}」移动到根目录？")
            }
            Self::Move { name, dir_name, .. } => format!("把「{name}」移动到「{dir_name}」？"),
            Self::Delete { name, .. } => format!("永久删除「{name}」？该操作不能撤销。"),
        }
    }

    /// 对应的 fileMgr 事件与参数顺序。
    pub fn command(&self) -> (&'static str, Vec<Value>) {
        match self {
            Self::Mkdir { name } => ("mkdir", vec![json!(name)]),
            Self::Rename { fid, to, .. } => ("rename", vec![json!(fid), json!(to)]),
            Self::Move { fid, dir, .. } => ("mv", vec![json!(fid), json!(dir)]),
            Self::Delete { fid, .. } => ("rm", vec![json!(fid)]),
        }
    }
}

#[derive(Default)]
pub struct GroupFilesState {
    /// 当前目录 fid；空字符串表示根目录。
    pub folder_fid: String,
    /// 已进入的目录（fid, 名称），不含根目录。
    pub folder_stack: Vec<(String, String)>,
    pub entries: Vec<GroupFileEntry>,
    pub loading: bool,
    pub uploading: bool,
    pub new_folder: String,
    pub notice: Option<String>,
    pub last_download_url: Option<(String, String)>,
    /// 已校验、等用户确认的写操作。
    pub pending: Option<FileWrite>,
    /// 正在改名的文件（fid, 原名, 输入）。
    pub renaming: Option<(String, String, String)>,
    /// 正在移动的文件（fid, 名称）。
    pub moving: Option<(String, String)>,
    /// 移动目标目录 fid；空字符串表示根目录。
    pub move_to: String,
    /// 加载期间又切了目录：这次回包作废，落下后按当前目录重拉。
    pub reload: bool,
}

impl GroupFilesState {
    /// 面包屑：`(层级, 名称)`，0 为根目录，最后一项是当前目录。
    pub fn crumbs(&self) -> Vec<(usize, String)> {
        let mut crumbs = vec![(0, "根目录".to_owned())];
        crumbs.extend(
            self.folder_stack
                .iter()
                .enumerate()
                .map(|(i, (_, name))| (i + 1, name.clone())),
        );
        crumbs
    }

    /// 当前目录名，用于空目录提示与移动目标的默认显示。
    pub fn folder_name(&self) -> &str {
        self.folder_stack
            .last()
            .map_or("根目录", |(_, name)| name.as_str())
    }

    /// 进入子目录；`fid` 或名称为空、已在同一目录时不写面包屑。
    pub fn enter(&mut self, fid: &str, name: &str) -> bool {
        let (fid, name) = (fid.trim(), name.trim());
        if fid.is_empty() || name.is_empty() || self.folder_fid == fid {
            return false;
        }
        self.folder_stack.push((fid.to_owned(), name.to_owned()));
        self.folder_fid = fid.to_owned();
        self.close_editors();
        true
    }

    /// 回到第 `level` 层（0 为根目录）；越界时不动。
    pub fn jump(&mut self, level: usize) -> bool {
        if level > self.folder_stack.len() {
            return false;
        }
        self.folder_stack.truncate(level);
        self.folder_fid = self
            .folder_stack
            .last()
            .map_or_else(String::new, |(fid, _)| fid.clone());
        self.close_editors();
        true
    }

    /// 返回上一级；已在根目录时返回 false。
    pub fn up(&mut self) -> bool {
        match self.folder_stack.len() {
            0 => false,
            len => self.jump(len - 1),
        }
    }

    /// 目录变了：旧目录的条目、编辑与待确认动作一起作废，绝不让它们留在新目录下。
    pub fn close_editors(&mut self) {
        self.entries.clear();
        self.renaming = None;
        self.moving = None;
        self.move_to.clear();
        self.pending = None;
    }
}

/// 目录加载期间既不渲染条目也不允许写操作：新面包屑配旧条目的瞬间最容易点错目标。
pub fn rows_visible(st: &GroupFilesState) -> bool {
    !st.loading
}

/// 目录列表里的 `fid` 参数：根目录在协议侧写作 `/`。
pub fn dir_arg(folder_fid: &str) -> &str {
    if folder_fid.is_empty() {
        "/"
    } else {
        folder_fid
    }
}

/// 群文件名称的本地校验：先挡掉空名与协议不接受的字符，避免白跑一次网络往返。
pub fn validate_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("名称不能为空".into());
    }
    if name == "." || name == ".." {
        return Err("名称不能是 . 或 ..".into());
    }
    if name.chars().count() > 100 {
        return Err("名称最多 100 个字符".into());
    }
    if let Some(bad) = name
        .chars()
        .find(|c| c.is_control() || "/\\:*?\"<>|".contains(*c))
    {
        return Err(format!("名称不能包含 {bad:?}"));
    }
    Ok(name.to_owned())
}

/// 人类可读大小；0 视为协议没给，由调用方决定是否显示。
pub fn size_text(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MiB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{} KiB", bytes.div_ceil(1024))
    } else {
        format!("{bytes} 字节")
    }
}

/// 上传时间按本地时区显示；缺失或越界返回 None。
pub fn upload_time_text(seconds: i64) -> Option<String> {
    if seconds <= 0 {
        return None;
    }
    let at = Local.timestamp_opt(seconds, 0).single()?;
    Some(at.format("%Y-%m-%d %H:%M").to_string())
}

/// 下发一条已确认的写操作；一律按会话定位连接，账号离线或会话消失时直接报错。
///
/// 按账号槽位派发，避免同 UIN 多条连接或离线回退造成群文件操作串号。
pub fn submit(chat: &mut Chat, key: Key, write: FileWrite) -> Result<(), String> {
    let index = guard(chat, key)?;
    let (event, args) = write.command();
    chat.dispatch(index, move |remote_id| IcaCommand::FileManagerCall {
        gin: remote_id.abs(),
        event: event.into(),
        args,
        expect_ack: true,
    })
    .map_err(|error| format!("群文件命令未提交：{error}"))
}

/// 派发前的公共检查：会话仍在列表、确实是群聊、连接可用；返回会话下标供按会话派发。
fn guard(chat: &Chat, key: Key) -> Result<usize, String> {
    let index = key
        .index(chat)
        .ok_or("会话已不在列表中，群文件操作未提交")?;
    if group_gin(key.remote).is_none() {
        return Err("仅群聊支持群文件操作".into());
    }
    if !chat.is_live() {
        let reason = if chat.is_read_only() {
            "只读历史库不连接群文件服务"
        } else {
            "离线演示不连接群文件服务"
        };
        return Err(reason.into());
    }
    Ok(index)
}

/// 写操作回执的一句话结论：失败带上 Bridge 给的原因，成功给中性提示。
pub fn write_notice(event: &str, ack: &Value) -> String {
    let label = match event {
        "mkdir" => "新建文件夹",
        "rename" => "重命名",
        "mv" => "移动",
        "rm" => "删除",
        _ => "目录操作",
    };
    let first = ack.as_array().and_then(|a| a.first()).unwrap_or(ack);
    match first
        .get("error")
        .or_else(|| first.get("message"))
        .and_then(Value::as_str)
        .map(str::trim)
    {
        Some(reason) if !reason.is_empty() => format!("{label}失败：{reason}"),
        _ => format!("{label}已完成"),
    }
}

pub fn fetch_files(chat: &mut Chat, key: Key) {
    let Some(index) = key.index(chat) else {
        return;
    };
    if chat.is_demo() {
        let st = chat.directory.extras.files.entry(key).or_default();
        st.loading = false;
        if !st.folder_fid.is_empty() {
            st.entries = if st.folder_fid == "demo-folder" {
                vec![GroupFileEntry {
                    fid: "demo-notes".into(),
                    name: "路线备忘.txt".into(),
                    size: 114,
                    uploader: "林栀(10002)".into(),
                    ..Default::default()
                }]
            } else {
                Vec::new()
            };
            return;
        }
        st.entries = vec![
            GroupFileEntry {
                fid: "demo-folder".into(),
                name: "共享资料".into(),
                is_dir: true,
                files: 1,
                uploader: "我(10001)".into(),
                ..Default::default()
            },
            GroupFileEntry {
                fid: "demo-empty".into(),
                name: "待归档".into(),
                is_dir: true,
                ..Default::default()
            },
            GroupFileEntry {
                fid: "demo-readme".into(),
                name: "群规说明.pdf".into(),
                size: 256 * 1024,
                uploader: "我(10001)".into(),
                uploaded: 1_700_000_000,
                downloads: 3,
                ..Default::default()
            },
        ];
        return;
    }
    if group_gin(key.remote).is_none() {
        return;
    }
    let dir_fid = {
        let st = chat.directory.extras.files.entry(key).or_default();
        if st.loading {
            // 单飞：这次请求还没落下，先记下要重拉，回包到了再换当前目录。
            st.reload = true;
            return;
        }
        st.loading = true;
        st.reload = false;
        st.entries.clear();
        st.notice = None;
        st.folder_fid.clone()
    };
    let arg = dir_arg(&dir_fid).to_owned();
    if let Err(error) = chat.dispatch(index, move |remote_id| IcaCommand::FileManagerCall {
        gin: remote_id.abs(),
        event: "ls".into(),
        args: vec![json!(arg), json!(0)],
        expect_ack: true,
    }) {
        let st = chat.directory.extras.files.entry(key).or_default();
        st.loading = false;
        st.entries.clear();
        st.notice = Some(format!("目录加载失败：{error}"));
    }
}

/// 目录列表回执：切目录前发出的那次请求按 `reload` 作废，避免迟到回包把新目录覆盖成旧目录。
pub fn apply_list(chat: &mut Chat, key: Key, ack: &Value) {
    let reload = {
        let st = chat.directory.extras.files.entry(key).or_default();
        st.loading = false;
        let reload = std::mem::take(&mut st.reload);
        if reload {
            st.entries.clear();
        } else {
            st.entries = parse_file_list(ack);
        }
        reload
    };
    if reload {
        fetch_files(chat, key);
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

fn text_of(item: &Value, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|key| {
        item.get(*key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    })
}

/// 数字字段在不同适配器里可能是数字或数字字符串，两种都收。
fn number_of(item: &Value, keys: &[&str]) -> Option<u64> {
    keys.iter().find_map(|key| {
        let value = item.get(*key)?;
        value
            .as_u64()
            .or_else(|| value.as_i64().and_then(|n| u64::try_from(n).ok()))
            .or_else(|| value.as_str()?.trim().parse().ok())
    })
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
            let fid = text_of(item, &["fid", "id"]).unwrap_or_default();
            let name = text_of(item, &["name"]).unwrap_or_else(|| "未命名".into());
            let is_dir = item
                .get("is_dir")
                .or_else(|| item.get("isDir"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let size = number_of(item, &["size", "file_size"]).unwrap_or(0);
            // Bridge 的 ls 回执会给每行补 `user_name`；缺失时退回上传者号码。
            let uploader = text_of(item, &["user_name", "username"]).unwrap_or_else(|| {
                number_of(item, &["user_id", "uploader"])
                    .map_or_else(String::new, |id| id.to_string())
            });
            let uploaded = number_of(
                item,
                &["create_time", "upload_time", "uploaded_time", "time"],
            )
            .map_or(0, |seconds| i64::try_from(seconds).unwrap_or(i64::MAX));
            let downloads = number_of(item, &["download_times"]).unwrap_or(0);
            let files = number_of(item, &["file_count"]).unwrap_or(0);
            (!fid.is_empty() || !name.is_empty()).then_some(GroupFileEntry {
                fid,
                name,
                is_dir,
                size,
                uploader,
                uploaded,
                downloads,
                files,
            })
        })
        .collect()
}

/// 一行的次要信息：能取到的元数据都写在这，取不到的字段不占位。
fn entry_meta(entry: &GroupFileEntry) -> String {
    let mut meta = Vec::new();
    if entry.is_dir {
        if entry.files > 0 {
            meta.push(format!("{} 个文件", entry.files));
        }
    } else if entry.size > 0 {
        meta.push(size_text(entry.size));
    }
    if !entry.uploader.is_empty() {
        meta.push(format!("{} 上传", entry.uploader));
    }
    if let Some(time) = upload_time_text(entry.uploaded) {
        meta.push(time);
    }
    if entry.downloads > 0 {
        meta.push(format!("下载 {} 次", entry.downloads));
    }
    meta.join(" · ")
}

/// 本帧收集到的用户意图，闭包结束后统一下发，避免渲染中借用 `chat`。
#[derive(Default)]
struct Frame {
    upload: bool,
    refresh: bool,
    up: bool,
    go: Option<usize>,
    enter: Option<(String, String)>,
    download: Option<(String, String, u64)>,
    rename: Option<(String, String)>,
    moving: Option<(String, String)>,
    ask: Option<FileWrite>,
    confirm: bool,
    cancel: bool,
    submit_edit: bool,
    close_edit: bool,
    mkdir: bool,
}

pub fn show_files_tab(ui: &mut Ui<'_>, chat: &mut Chat, key: Key) {
    let mut frame = Frame::default();
    let demo = chat.is_demo();
    {
        let theme = ui.theme();
        let st = chat.directory.extras.files.entry(key).or_default();
        breadcrumb(ui, st, &mut frame);
        if demo {
            ui.text("仅浏览演示目录；下载、上传和文件管理需要在线连接")
                .text_sm()
                .muted();
        } else {
            toolbar(ui, st, &mut frame);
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
        // 目录还在加载时不渲染条目：新面包屑配旧条目的瞬间不能让人点到写操作。
        if rows_visible(st) {
            editors(ui, st, &mut frame);
            confirm_row(ui, st, &mut frame);
            entry_list(ui, &theme, st, &mut frame, demo);
        }
    }
    apply(ui, chat, key, frame);
}

fn breadcrumb(ui: &mut Ui<'_>, st: &mut GroupFilesState, frame: &mut Frame) {
    ui.flow().w_fill().gap(2).items_center().children(|ui| {
        let crumbs = st.crumbs();
        let last = crumbs.len() - 1;
        for (level, name) in crumbs {
            if level > 0 {
                ui.text("/").text_sm().muted();
            }
            if level == last {
                ui.text(name).text_sm().font_semibold().truncate();
            } else if ui.button(name).ghost().small().clicked() {
                frame.go = Some(level);
            }
        }
        ui.spacer();
        if !st.folder_stack.is_empty() && ui.button("上一级").ghost().small().clicked() {
            frame.up = true;
        }
        if ui
            .button("刷新")
            .ghost()
            .small()
            .disabled(st.loading)
            .clicked()
        {
            frame.refresh = true;
        }
    });
}

fn toolbar(ui: &mut Ui<'_>, st: &mut GroupFilesState, frame: &mut Frame) {
    ui.row().w_fill().gap(6).items_center().children(|ui| {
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
            frame.upload = true;
        }
    });
    ui.row().w_fill().gap(6).items_center().children(|ui| {
        let inp = ui
            .text_input(&mut st.new_folder)
            .placeholder("新建文件夹名称")
            .aria_label("群文件新建文件夹")
            .w_fill()
            .response();
        let clicked = ui
            .button("新建文件夹")
            .outline()
            .small()
            .disabled(st.loading)
            .clicked();
        if (inp.submitted() || clicked) && rows_visible(st) {
            frame.mkdir = true;
        }
    });
    if let Some(notice) = &st.notice {
        ui.text(notice).text_sm().muted().selectable();
    }
}

/// 改名/移动的编辑行：目标目录既能手填 fid，也能点当前目录下的子目录。
fn editors(ui: &mut Ui<'_>, st: &mut GroupFilesState, frame: &mut Frame) {
    if let Some((_, name, input)) = &mut st.renaming {
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            ui.text(format!("重命名「{name}」")).text_sm().truncate();
            let resp = ui
                .text_input(input)
                .aria_label("群文件新名称")
                .w_fill()
                .response();
            if resp.submitted() {
                frame.submit_edit = true;
            }
            if ui.button("取消").ghost().small().clicked() {
                frame.close_edit = true;
            }
            if ui.button("确定").outline().small().clicked() {
                frame.submit_edit = true;
            }
        });
    }
    if let Some((_, name)) = &st.moving {
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            ui.text(format!("移动「{name}」到")).text_sm().truncate();
            ui.text_input(&mut st.move_to)
                .aria_label("移动目标目录 fid")
                .placeholder("目标目录 fid，留空为根目录")
                .w_fill();
            if ui.button("根目录").ghost().small().clicked() {
                st.move_to.clear();
            }
            if ui.button("确定").outline().small().clicked() {
                frame.submit_edit = true;
            }
        });
        let dirs: Vec<(String, String)> = st
            .entries
            .iter()
            .filter(|entry| entry.is_dir)
            .map(|entry| (entry.fid.clone(), entry.name.clone()))
            .collect();
        if !dirs.is_empty() {
            ui.flow().w_fill().gap(4).children(|ui| {
                for (fid, name) in dirs {
                    if ui.button(name).ghost().small().clicked() {
                        st.move_to = fid;
                    }
                }
            });
        }
    }
}

fn confirm_row(ui: &mut Ui<'_>, st: &mut GroupFilesState, frame: &mut Frame) {
    let Some(write) = &st.pending else {
        return;
    };
    ui.row().w_fill().gap(6).items_center().children(|ui| {
        ui.text(write.question())
            .text_sm()
            .font_semibold()
            .truncate();
        ui.spacer();
        if ui.button("取消").small().clicked() {
            frame.cancel = true;
        }
        if ui.button("确认操作").primary().small().clicked() {
            frame.confirm = true;
        }
    });
}

fn entry_list(
    ui: &mut Ui<'_>,
    theme: &Theme,
    st: &mut GroupFilesState,
    frame: &mut Frame,
    demo: bool,
) {
    let entries = st.entries.clone();
    ui.scroll().fill().gap(6).children(|ui| {
        if entries.is_empty() {
            ui.text(format!("「{}」里没有文件", st.folder_name()))
                .muted();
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
                            let meta = entry_meta(entry);
                            if !meta.is_empty() {
                                ui.text(meta).text_size(11).muted().truncate();
                            }
                        });
                        if entry.is_dir {
                            if ui.button("打开").outline().small().clicked() {
                                frame.enter = Some((entry.fid.clone(), entry.name.clone()));
                            }
                        } else if ui.button("下载").outline().small().disabled(demo).clicked() {
                            frame.download =
                                Some((entry.fid.clone(), entry.name.clone(), entry.size));
                        }
                        if demo {
                            return;
                        }
                        let more = ui.button("更多").ghost().small().response();
                        ui.dropdown_menu(&more).children(|ui| {
                            if ui.menu_item("重命名").clicked() {
                                frame.rename = Some((entry.fid.clone(), entry.name.clone()));
                            }
                            if ui.menu_item("移动").clicked() {
                                frame.moving = Some((entry.fid.clone(), entry.name.clone()));
                            }
                            if ui.menu_item("删除").clicked() {
                                frame.ask = Some(FileWrite::Delete {
                                    fid: entry.fid.clone(),
                                    name: entry.name.clone(),
                                });
                            }
                        });
                    });
            });
        }
    });
}

fn apply(ui: &mut Ui<'_>, chat: &mut Chat, key: Key, frame: Frame) {
    if frame.up {
        let st = chat.directory.extras.files.entry(key).or_default();
        if st.up() {
            fetch_files(chat, key);
        }
        return;
    }
    if let Some(level) = frame.go {
        let st = chat.directory.extras.files.entry(key).or_default();
        if st.jump(level) {
            fetch_files(chat, key);
        }
        return;
    }
    if let Some((fid, name)) = frame.enter {
        let st = chat.directory.extras.files.entry(key).or_default();
        if st.enter(&fid, &name) {
            fetch_files(chat, key);
        }
        return;
    }
    if frame.refresh {
        fetch_files(chat, key);
    }
    if frame.upload {
        chat.directory.extras.pending_upload = Some(key);
        ui.show_file_dialog(
            ("dir-upload-gfile", key.remote),
            FileDialog::open_file().title("选择上传到群文件的本地文件"),
        );
    }
    if frame.close_edit {
        let st = chat.directory.extras.files.entry(key).or_default();
        st.renaming = None;
        st.moving = None;
        st.move_to.clear();
    }
    if let Some((fid, name)) = frame.rename {
        let st = chat.directory.extras.files.entry(key).or_default();
        st.moving = None;
        st.renaming = Some((fid, name.clone(), name));
    }
    if let Some((fid, name)) = frame.moving {
        let st = chat.directory.extras.files.entry(key).or_default();
        st.renaming = None;
        st.move_to.clear();
        st.moving = Some((fid, name));
    }
    if frame.mkdir {
        let st = chat.directory.extras.files.entry(key).or_default();
        let input = st.new_folder.clone();
        match validate_name(&input) {
            Ok(name) => st.pending = Some(FileWrite::Mkdir { name }),
            Err(error) => st.notice = Some(error),
        }
    }
    if frame.submit_edit {
        submit_edit(chat, key);
    }
    if frame.cancel {
        chat.directory.extras.files.entry(key).or_default().pending = None;
    }
    if let Some(write) = frame.ask {
        chat.directory.extras.files.entry(key).or_default().pending = Some(write);
    }
    if frame.confirm {
        confirm(ui, chat, key);
    }
    if let Some((fid, name, size)) = frame.download
        && let Some(index) = key.index(chat)
    {
        let file = MessageFile {
            file_type: "file".into(),
            url: String::new(),
            size: i64::try_from(size).ok(),
            name: Some(name),
            fid: Some(fid),
            ..Default::default()
        };
        crate::media::transfers::start_download(ui, chat, index, &file, None, false);
    }
    if chat.directory.extras.pending_upload == Some(key) {
        apply_upload(ui, chat, key);
    }
}

/// 编辑框提交：只做本地校验，校验通过才进待确认队列。
fn submit_edit(chat: &mut Chat, key: Key) {
    let st = chat.directory.extras.files.entry(key).or_default();
    if let Some((fid, from, input)) = st.renaming.clone() {
        match validate_name(&input) {
            Ok(to) if to == from => st.notice = Some("新名称与原名称相同".into()),
            Ok(to) => st.pending = Some(FileWrite::Rename { fid, from, to }),
            Err(error) => st.notice = Some(error),
        }
        return;
    }
    let Some((fid, name)) = st.moving.clone() else {
        return;
    };
    let target = st.move_to.trim().to_owned();
    if target == st.folder_fid {
        st.notice = Some("目标目录就是当前目录".into());
        return;
    }
    let dir_name = if target.is_empty() {
        String::new()
    } else {
        st.entries
            .iter()
            .find(|entry| entry.fid == target)
            .map_or_else(|| target.clone(), |entry| entry.name.clone())
    };
    st.pending = Some(FileWrite::Move {
        fid,
        name,
        dir: target,
        dir_name,
    });
}

/// 用户点了确认：清掉待确认动作后立即下发，失败原因写回同一处提示。
fn confirm(ui: &mut Ui<'_>, chat: &mut Chat, key: Key) {
    let Some(write) = chat
        .directory
        .extras
        .files
        .entry(key)
        .or_default()
        .pending
        .take()
    else {
        return;
    };
    let question = write.question();
    match submit(chat, key, write) {
        Ok(()) => {
            let st = chat.directory.extras.files.entry(key).or_default();
            st.renaming = None;
            st.moving = None;
            st.move_to.clear();
            st.new_folder.clear();
            st.notice = Some(format!("已提交：{question}"));
        }
        Err(error) => {
            chat.directory.extras.files.entry(key).or_default().notice =
                Some(format!("{question} 未提交：{error}"));
            ui.toast(error).warning();
        }
    }
}

/// 上传选择完成后由文件对话框回填；失败只写提示，不改列表。
fn apply_upload(ui: &mut Ui<'_>, chat: &mut Chat, key: Key) {
    match ui.file_dialog_outcome(("dir-upload-gfile", key.remote)) {
        Some(FileDialogOutcome::Chosen(paths)) => {
            chat.directory.extras.pending_upload = None;
            let Some(path) = paths.first() else {
                return;
            };
            match crate::media::transfers::storage::source(path).and_then(|(n, sz)| {
                crate::media::transfers::storage::load(path, sz).map(|d| (n.to_owned(), d))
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
                    // 同样按会话定位连接；入队成功后才显示“上传中”，失败不留假象。
                    let Some(index) = key.index(chat) else {
                        chat.directory.extras.files.entry(key).or_default().notice =
                            Some("会话已不在列表中，上传未提交".into());
                        return;
                    };
                    let Some(gin) = group_gin(key.remote) else {
                        chat.directory.extras.files.entry(key).or_default().notice =
                            Some("仅群聊支持群文件操作".into());
                        return;
                    };
                    match chat.dispatch(index, move |_| IcaCommand::UploadGroupFile {
                        group_id: gin,
                        parent_id,
                        file_name: name,
                        file_data: data,
                    }) {
                        Ok(()) => {
                            chat.directory
                                .extras
                                .files
                                .entry(key)
                                .or_default()
                                .uploading = true;
                        }
                        Err(error) => {
                            chat.directory.extras.files.entry(key).or_default().notice =
                                Some(format!("上传未提交：{error}"));
                            ui.toast(error).warning();
                        }
                    }
                }
                Err(error) => {
                    chat.directory.extras.files.entry(key).or_default().notice =
                        Some(error.to_owned());
                }
            }
        }
        Some(FileDialogOutcome::Cancelled | FileDialogOutcome::Unavailable) => {
            chat.directory.extras.pending_upload = None;
        }
        Some(_) | None => {}
    }
}
