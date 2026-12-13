//! 群扩展能力：群文件（E10）、群精华（E12/E13）、群荣誉（E16）与导出工具（B17/E14）。

use std::collections::HashMap;
use std::path::Path;

use cpui::{FileDialog, FileDialogOutcome, IconName, Ui};
use serde_json::{Value, json};

use super::*;
use crate::ica::{IcaCommand, types::files::MessageFile};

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

#[derive(Clone)]
pub struct EssenceItem {
    pub msg_id: String,
    pub msg_seq: Option<i64>,
    pub sender_nick: String,
    pub sender_uin: i64,
    pub content: String,
    pub time_label: String,
}

#[derive(Default)]
pub struct EssenceState {
    pub items: Vec<EssenceItem>,
    pub page: usize,
    pub is_end: bool,
    pub loading: bool,
    pub manual_msg_id: String,
    pub notice: Option<String>,
}

#[derive(Default)]
pub struct HonorState {
    pub loaded: bool,
    pub loading: bool,
    pub rows: Vec<(String, String, String)>,
    pub notice: Option<String>,
}

#[derive(Default)]
pub struct GroupExtras {
    pub files: HashMap<Key, GroupFilesState>,
    pub essence: HashMap<Key, EssenceState>,
    pub honor: HashMap<Key, HonorState>,
    pub profiles: HashMap<(usize, i64), Value>,
    pub pending_upload: Option<Key>,
    pub pending_export_members: Option<Key>,
    pub pending_export_contacts: Option<(usize, bool)>,
    pub pending_save_avatar: Option<(String, i64, bool)>,
    pub pending_essence_refresh: Option<Key>,
}

impl GroupExtras {
    pub fn reset(&mut self, account: usize) {
        self.files.retain(|k, _| k.account != account);
        self.essence.retain(|k, _| k.account != account);
        self.honor.retain(|k, _| k.account != account);
        self.profiles.retain(|(acc, _), _| *acc != account);
        if self
            .pending_essence_refresh
            .is_some_and(|k| k.account == account)
        {
            self.pending_essence_refresh = None;
        }
    }
}

pub fn avatar_url(remote_id: i64, group: bool) -> String {
    let abs = remote_id.unsigned_abs();
    if group {
        format!("https://p.qlogo.cn/gh/{abs}/{abs}/0/")
    } else {
        format!("https://q1.qlogo.cn/g?b=qq&nk={abs}&s=0")
    }
}

pub fn escape_csv(field: &str) -> String {
    let safe = if field.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        format!("'{field}")
    } else {
        field.to_owned()
    };
    if safe.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", safe.replace('"', "\"\""))
    } else {
        safe
    }
}

pub fn export_contacts_to(
    path: &Path,
    rows: &[super::contacts::Contact],
    group: bool,
) -> Result<(), &'static str> {
    let ext_json = path
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("json"));
    let data = if ext_json {
        let items: Vec<Value> = rows
            .iter()
            .map(|c| {
                json!({
                    "id": c.remote.unsigned_abs(),
                    "kind": if group { "group" } else { "friend" },
                    "name": c.name,
                    "original": c.original,
                    "remark": c.remark,
                })
            })
            .collect();
        serde_json::to_vec_pretty(&items).map_err(|_| "编码导出数据失败")?
    } else {
        let mut csv = String::from("id,kind,name,original,remark\n");
        let kind = if group { "group" } else { "friend" };
        for c in rows {
            csv.push_str(&format!(
                "{},{},{},{},{}\n",
                c.remote.unsigned_abs(),
                kind,
                escape_csv(&c.name),
                escape_csv(&c.original),
                escape_csv(&c.remark),
            ));
        }
        csv.into_bytes()
    };
    std::fs::write(path, data).map_err(|_| "写入导出文件失败，请检查权限")
}

pub fn export_members_to(path: &Path, members: &[Member]) -> Result<(), &'static str> {
    let ext_json = path
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("json"));
    let data = if ext_json {
        let items: Vec<Value> = members
            .iter()
            .map(|m| {
                json!({
                    "user_id": m.id,
                    "name": m.name(),
                    "nickname": m.nickname,
                    "card": m.card,
                    "remark": m.remark,
                    "role": m.role,
                    "title": m.title,
                    "level": m.level,
                })
            })
            .collect();
        serde_json::to_vec_pretty(&items).map_err(|_| "编码成员列表失败")?
    } else {
        let mut csv = String::from("user_id,name,nickname,card,remark,role,title,level\n");
        for m in members {
            csv.push_str(&format!(
                "{},{},{},{},{},{},{},{}\n",
                m.id,
                escape_csv(m.name()),
                escape_csv(&m.nickname),
                escape_csv(&m.card),
                escape_csv(&m.remark),
                escape_csv(&m.role),
                escape_csv(&m.title),
                escape_csv(&m.level),
            ));
        }
        csv.into_bytes()
    };
    std::fs::write(path, data).map_err(|_| "写入成员文件失败，请检查权限")
}

fn group_gin(remote: i64) -> Option<i64> {
    remote.checked_abs().filter(|&n| remote < 0 && n > 0)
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

pub fn fetch_essence(chat: &mut Chat, key: Key, page: usize) {
    let Some(index) = key.index(chat) else {
        return;
    };
    if chat.bridge.is_none() {
        let st = chat.directory.extras.essence.entry(key).or_default();
        st.loading = false;
        st.is_end = true;
        st.items = vec![EssenceItem {
            msg_id: "demo-ess-1".into(),
            msg_seq: None,
            sender_nick: "群主".into(),
            sender_uin: 10001,
            content: "欢迎查阅本群精华汇总消息。".into(),
            time_label: "示例时间".into(),
        }];
        return;
    }
    let Some(gin) = group_gin(key.remote) else {
        return;
    };
    let uid = chat.account_uid(chat.rooms[index].account);
    if chat.send_command(
        uid,
        IcaCommand::SocketApiCall {
            event: "getGroupEssenceMessages".into(),
            args: vec![json!(gin), json!(page), json!(20)],
            expect_ack: true,
        },
    ) {
        let st = chat.directory.extras.essence.entry(key).or_default();
        st.loading = true;
        st.page = page;
        st.notice = None;
    }
}

pub fn set_essence(chat: &mut Chat, index: usize, message_id: &str, enable: bool) -> bool {
    set_essence_with_seq(chat, index, message_id, None, enable)
}

pub fn set_essence_with_seq(
    chat: &mut Chat,
    index: usize,
    message_id: &str,
    msg_seq: Option<i64>,
    enable: bool,
) -> bool {
    let Some(room) = chat.rooms.get(index) else {
        return false;
    };
    let trimmed = message_id.trim();
    if !room.group || (trimmed.is_empty() && msg_seq.is_none()) {
        return false;
    }
    let key = Key::of(room);
    if chat.bridge.is_none() {
        let st = chat.directory.extras.essence.entry(key).or_default();
        if enable {
            if !st.items.iter().any(|i| i.msg_id == trimmed) {
                st.items.insert(
                    0,
                    EssenceItem {
                        msg_id: trimmed.to_owned(),
                        msg_seq,
                        sender_nick: "演示".into(),
                        sender_uin: 10001,
                        content: format!("消息 {trimmed}"),
                        time_label: "刚刚".into(),
                    },
                );
            }
        } else {
            st.items.retain(|i| {
                !((!trimmed.is_empty() && i.msg_id == trimmed)
                    || (msg_seq.is_some() && i.msg_seq == msg_seq))
            });
        }
        return true;
    }
    let Some(gin) = group_gin(room.remote_id) else {
        return false;
    };
    let uid = chat.account_uid(room.account);
    let mut args = vec![json!(gin), json!(trimmed), json!(enable)];
    if let Some(seq) = msg_seq.filter(|&s| s > 0) {
        args.push(json!(seq));
    }
    let sent = chat.send_command(
        uid,
        IcaCommand::SocketApiCall {
            event: "setGroupEssence".into(),
            args,
            expect_ack: true,
        },
    );
    if sent {
        chat.directory.extras.pending_essence_refresh = Some(key);
    }
    sent
}

pub fn fetch_honor(chat: &mut Chat, key: Key) {
    let Some(index) = key.index(chat) else {
        return;
    };
    if chat.bridge.is_none() {
        let st = chat.directory.extras.honor.entry(key).or_default();
        st.loaded = true;
        st.loading = false;
        st.rows = vec![
            ("龙王".into(), "星辰".into(), "连续发言".into()),
            ("群聊炽焰".into(), "阿明".into(), "活跃成员".into()),
        ];
        return;
    }
    let Some(gin) = group_gin(key.remote) else {
        return;
    };
    let uid = chat.account_uid(chat.rooms[index].account);
    if chat.send_command(
        uid,
        IcaCommand::SocketApiCall {
            event: "getGroupHonorInfo".into(),
            args: vec![json!(gin), json!("all")],
            expect_ack: true,
        },
    ) {
        let st = chat.directory.extras.honor.entry(key).or_default();
        st.loading = true;
        st.notice = None;
    }
}

pub fn on_event(chat: &mut Chat, account: usize, name: &str, data: &Value) {
    match name {
        "fileManagerResponse" => {
            let gin = data["gin"].as_i64().unwrap_or_default();
            let ev = data["event"].as_str().unwrap_or_default();
            let Some(key) = chat
                .rooms
                .iter()
                .find(|r| r.account == account && r.group && group_gin(r.remote_id) == Some(gin))
                .map(Key::of)
            else {
                return;
            };
            let st = chat.directory.extras.files.entry(key).or_default();
            match ev {
                "ls" => {
                    st.loading = false;
                    st.entries = parse_file_list(&data["ack"]);
                }
                "download" => {
                    if let Some(url) = extract_first_string(&data["ack"]) {
                        st.last_download_url = Some(("下载链接".into(), url.clone()));
                        st.notice = Some(format!("已获取下载链接：{url}"));
                    } else if let Some(err) = extract_download_error(&data["ack"]) {
                        st.notice = Some(format!("获取下载链接失败：{err}"));
                    } else {
                        st.notice = Some("获取下载链接失败".into());
                    }
                }
                "mkdir" | "rm" | "rename" => {
                    st.notice = Some("目录操作已完成".into());
                    fetch_files(chat, key);
                }
                _ => {}
            }
        }
        "groupFileUploadCompleted" => {
            let gid = data["groupId"].as_i64().unwrap_or_default();
            if let Some(key) = chat
                .rooms
                .iter()
                .find(|r| r.account == account && r.group && group_gin(r.remote_id) == Some(gid))
                .map(Key::of)
            {
                let st = chat.directory.extras.files.entry(key).or_default();
                st.uploading = false;
                st.notice = Some("群文件上传完成".into());
                fetch_files(chat, key);
            }
        }
        "socketApiResponse" => {
            let api = data["event"].as_str().unwrap_or_default();
            let ack = data["ack"]
                .as_array()
                .and_then(|a| a.first())
                .unwrap_or(&data["ack"]);
            match api {
                "getGroupEssenceMessages" => {
                    let target = chat
                        .directory
                        .extras
                        .essence
                        .iter()
                        .find(|(k, v)| k.account == account && v.loading)
                        .map(|(k, _)| *k);
                    if let Some(key) = target {
                        let st = chat.directory.extras.essence.entry(key).or_default();
                        st.loading = false;
                        if ack.get("ok").and_then(Value::as_bool) == Some(false) {
                            st.notice = Some(
                                ack.get("error")
                                    .and_then(Value::as_str)
                                    .unwrap_or("获取群精华失败")
                                    .to_owned(),
                            );
                        } else {
                            st.is_end = ack.get("isEnd").and_then(Value::as_bool).unwrap_or(true);
                            let list = ack
                                .get("messages")
                                .and_then(Value::as_array)
                                .or_else(|| ack.as_array());
                            st.items = list
                                .map(|arr| arr.iter().filter_map(parse_essence_item).collect())
                                .unwrap_or_default();
                        }
                    }
                }
                "setGroupEssence" => {
                    let pending_key = chat
                        .directory
                        .extras
                        .pending_essence_refresh
                        .take()
                        .filter(|k| k.account == account);
                    if ack.get("ok").and_then(Value::as_bool) == Some(false) {
                        chat.status = ack
                            .get("error")
                            .and_then(Value::as_str)
                            .unwrap_or("设置群精华失败")
                            .to_owned();
                    } else {
                        chat.status = "已更新群精华状态".into();
                        if let Some(key) = pending_key
                            && let Some(page) =
                                chat.directory.extras.essence.get(&key).map(|st| st.page)
                        {
                            fetch_essence(chat, key, page);
                        }
                    }
                }
                "getGroupHonorInfo" => {
                    let target = chat
                        .directory
                        .extras
                        .honor
                        .iter()
                        .find(|(k, v)| k.account == account && v.loading)
                        .map(|(k, _)| *k);
                    if let Some(key) = target {
                        let st = chat.directory.extras.honor.entry(key).or_default();
                        st.loading = false;
                        st.loaded = true;
                        if ack.get("ok").and_then(Value::as_bool) == Some(false) {
                            st.rows.clear();
                            st.notice = Some(
                                ack.get("error")
                                    .and_then(Value::as_str)
                                    .unwrap_or("获取群荣誉失败")
                                    .to_owned(),
                            );
                        } else {
                            st.notice = None;
                            st.rows = parse_honor_rows(ack);
                        }
                    }
                }
                "getUserProfile" => {
                    if let Some(uin) = ack
                        .get("uin")
                        .or_else(|| ack.get("user_id"))
                        .and_then(Value::as_i64)
                    {
                        chat.directory
                            .extras
                            .profiles
                            .insert((account, uin), ack.clone());
                    }
                }
                "setGroupNick" | "setFriendRemark" | "setGroupRemark" | "setGroupKick"
                | "setGroupLeave" => {
                    if ack.get("ok").and_then(Value::as_bool) == Some(false)
                        && let Some(err) = ack.get("error").and_then(Value::as_str)
                    {
                        chat.status = format!("操作失败：{err}");
                    }
                }
                _ => {}
            }
        }
        "commandFailed" => match data["kind"].as_str() {
            Some("uploadGroupFile") => {
                let remote_room = data["roomId"].as_i64();
                let msg = data["message"].as_str().map(str::to_owned);
                for (key, st) in &mut chat.directory.extras.files {
                    if key.account == account && remote_room.is_none_or(|id| id == key.remote) {
                        st.uploading = false;
                        if let Some(err) = &msg {
                            st.notice = Some(err.clone());
                        }
                    }
                }
            }
            Some("fileManagerCall") => {
                let gin = data["gin"].as_i64();
                let msg = data["message"].as_str().map(str::to_owned);
                for (key, st) in &mut chat.directory.extras.files {
                    if key.account == account
                        && gin.is_none_or(|g| group_gin(key.remote) == Some(g))
                    {
                        st.loading = false;
                        if let Some(err) = &msg {
                            st.notice = Some(err.clone());
                        }
                    }
                }
            }
            Some("socketApiCall") => {
                let err = data["message"].as_str().unwrap_or("操作失败").to_owned();
                match data["event"].as_str() {
                    Some("getGroupEssenceMessages") => {
                        for (key, st) in &mut chat.directory.extras.essence {
                            if key.account == account && st.loading {
                                st.loading = false;
                                st.notice = Some(err.clone());
                            }
                        }
                    }
                    Some("getGroupHonorInfo") => {
                        for (key, st) in &mut chat.directory.extras.honor {
                            if key.account == account && st.loading {
                                st.loading = false;
                                st.notice = Some(err.clone());
                            }
                        }
                    }
                    Some("setGroupEssence") => {
                        if chat
                            .directory
                            .extras
                            .pending_essence_refresh
                            .is_some_and(|k| k.account == account)
                        {
                            chat.directory.extras.pending_essence_refresh = None;
                        }
                        chat.status = format!("设置群精华失败：{err}");
                    }
                    _ => {
                        chat.status = format!("操作失败：{err}");
                    }
                }
            }
            _ => {}
        },
        _ => {}
    }
}

fn extract_first_string(val: &Value) -> Option<String> {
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

fn extract_download_error(val: &Value) -> Option<String> {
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

fn parse_file_list(val: &Value) -> Vec<GroupFileEntry> {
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

fn extract_essence_content(val: &Value) -> String {
    if let Some(s) = val.get("content").and_then(Value::as_str)
        && !s.trim().is_empty()
    {
        return s.to_owned();
    }
    let arr = val
        .get("content")
        .and_then(Value::as_array)
        .or_else(|| val.get("segments").and_then(Value::as_array));
    if let Some(segments) = arr {
        let mut parts = Vec::new();
        for seg in segments {
            match seg.get("type").and_then(Value::as_str) {
                Some("text") => {
                    let t = seg
                        .pointer("/data/text")
                        .or_else(|| seg.get("text"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if !t.is_empty() {
                        parts.push(t.to_owned());
                    }
                }
                Some("image") => parts.push("[图片]".to_owned()),
                Some("face") => parts.push("[表情]".to_owned()),
                Some("at") => parts.push("@成员".to_owned()),
                Some(other) if !other.is_empty() => parts.push(format!("[{other}]")),
                _ => {}
            }
        }
        let joined = parts.join("");
        if !joined.trim().is_empty() {
            return joined;
        }
    }
    "[富媒体/卡片]".to_owned()
}

fn parse_essence_item(val: &Value) -> Option<EssenceItem> {
    let msg_id = val
        .get("msg_id")
        .or_else(|| val.get("messageId"))
        .or_else(|| val.get("message_id"))
        .or_else(|| val.get("_id"))
        .and_then(|v| {
            v.as_str()
                .map(str::to_owned)
                .or_else(|| v.as_i64().map(|n| n.to_string()))
        })
        .unwrap_or_default();
    let msg_seq = val
        .get("msg_seq")
        .or_else(|| val.get("message_seq"))
        .and_then(Value::as_i64)
        .filter(|&n| n > 0);
    let sender_nick = val
        .get("sender_nick")
        .or_else(|| val.get("sender_name"))
        .or_else(|| val.get("username"))
        .and_then(Value::as_str)
        .unwrap_or("群成员")
        .to_owned();
    let sender_uin = val
        .get("sender_uin")
        .or_else(|| val.get("sender_id"))
        .or_else(|| val.get("senderId"))
        .and_then(Value::as_i64)
        .unwrap_or_default();
    let content = extract_essence_content(val);
    let time_label = val
        .get("add_digest_time")
        .or_else(|| val.get("operator_time"))
        .or_else(|| val.get("sender_time"))
        .or_else(|| val.get("time"))
        .and_then(Value::as_i64)
        .and_then(|sec| chrono::DateTime::from_timestamp(sec, 0))
        .map(|dt| {
            dt.with_timezone(&chrono::Local)
                .format("%m/%d %H:%M")
                .to_string()
        })
        .unwrap_or_default();
    Some(EssenceItem {
        msg_id,
        msg_seq,
        sender_nick,
        sender_uin,
        content,
        time_label,
    })
}

fn parse_honor_rows(ack: &Value) -> Vec<(String, String, String)> {
    let data = ack.get("data").unwrap_or(ack);
    let mut rows = Vec::new();
    if let Some(cur) = data.get("current_talkative")
        && let Some(nick) = cur.get("nickname").and_then(Value::as_str)
    {
        rows.push(("当前龙王".into(), nick.to_owned(), "今日发言榜首".into()));
    }
    for (field, label) in [
        ("talkative_list", "历史龙王"),
        ("performer_list", "群聊之火"),
        ("legend_list", "群聊炽焰"),
        ("strong_newbie_list", "冒尖小春笋"),
        ("emotion_list", "快乐源泉"),
    ] {
        if let Some(arr) = data.get(field).and_then(Value::as_array) {
            for item in arr.iter().take(10) {
                let nick = item
                    .get("nickname")
                    .and_then(Value::as_str)
                    .unwrap_or("群成员");
                let desc = item
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                rows.push((label.into(), nick.to_owned(), desc.to_owned()));
            }
        }
    }
    rows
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

pub fn show_essence_tab(ui: &mut Ui<'_>, chat: &mut Chat, key: Key) {
    let mut refresh = false;
    let mut next_page: Option<usize> = None;
    let mut add_essence = false;
    let mut remove_item: Option<(String, Option<i64>)> = None;

    {
        let theme = ui.theme();
        let st = chat.directory.extras.essence.entry(key).or_default();
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            let inp = ui
                .text_input(&mut st.manual_msg_id)
                .placeholder("输入消息 ID 设为精华")
                .aria_label("精华消息 ID")
                .w_fill()
                .response();
            if (inp.submitted() || ui.button("设为精华").outline().small().clicked())
                && !st.manual_msg_id.trim().is_empty()
            {
                add_essence = true;
            }
            if ui
                .button("刷新")
                .ghost()
                .small()
                .disabled(st.loading)
                .clicked()
            {
                refresh = true;
            }
        });
        if let Some(n) = &st.notice {
            ui.text(n).text_sm().muted();
        }
        if st.loading {
            ui.row().gap(6).items_center().children(|ui| {
                ui.spinner();
                ui.text("正在加载群精华消息…").text_sm().muted();
            });
        }
        if st.page > 0 || !st.is_end {
            ui.row().w_fill().items_center().gap(6).children(|ui| {
                if ui
                    .button("上一页")
                    .small()
                    .disabled(st.loading || st.page == 0)
                    .clicked()
                {
                    next_page = Some(st.page.saturating_sub(1));
                }
                ui.spacer();
                ui.text(format!("第 {} 页", st.page + 1)).text_sm().muted();
                ui.spacer();
                if ui
                    .button("下一页")
                    .small()
                    .disabled(st.loading || st.is_end)
                    .clicked()
                {
                    next_page = Some(st.page + 1);
                }
            });
        }
        let items = st.items.clone();
        ui.scroll().fill().gap(6).children(|ui| {
            if items.is_empty() && !st.loading {
                ui.text("暂无群精华消息").muted();
                return;
            }
            for (i, item) in items.iter().enumerate() {
                ui.key(("ess", i, &item.msg_id), |ui| {
                    ui.column()
                        .w_fill()
                        .p(8)
                        .gap(4)
                        .rounded(8)
                        .bg(theme.muted)
                        .children(|ui| {
                            ui.row().w_fill().items_center().gap(6).children(|ui| {
                                ui.text(format!("{} ({})", item.sender_nick, item.sender_uin))
                                    .font_semibold()
                                    .text_sm();
                                ui.spacer();
                                ui.text(&item.time_label).text_size(11).muted();
                                if (!item.msg_id.is_empty() || item.msg_seq.is_some())
                                    && ui.button("移出精华").ghost().small().clicked()
                                {
                                    remove_item = Some((item.msg_id.clone(), item.msg_seq));
                                }
                            });
                            ui.text(&item.content).text_sm().selectable();
                        });
                });
            }
        });
    }

    if let Some(page) = next_page {
        fetch_essence(chat, key, page);
    } else if refresh {
        let page = chat
            .directory
            .extras
            .essence
            .get(&key)
            .map_or(0, |st| st.page);
        fetch_essence(chat, key, page);
    }
    if add_essence && let Some(idx) = key.index(chat) {
        let id = chat
            .directory
            .extras
            .essence
            .entry(key)
            .or_default()
            .manual_msg_id
            .trim()
            .to_owned();
        if set_essence(chat, idx, &id, true) {
            chat.directory
                .extras
                .essence
                .entry(key)
                .or_default()
                .manual_msg_id
                .clear();
        }
    }
    if let Some((id, seq)) = remove_item
        && let Some(idx) = key.index(chat)
    {
        set_essence_with_seq(chat, idx, &id, seq, false);
    }
}

pub fn show_honor_tab(ui: &mut Ui<'_>, chat: &mut Chat, key: Key) {
    let mut refresh = false;
    {
        let theme = ui.theme();
        let st = chat.directory.extras.honor.entry(key).or_default();
        ui.row().w_fill().items_center().children(|ui| {
            ui.text("群荣誉榜").font_semibold();
            ui.spacer();
            if ui
                .button("刷新")
                .ghost()
                .small()
                .disabled(st.loading)
                .clicked()
            {
                refresh = true;
            }
        });
        if let Some(n) = &st.notice {
            ui.text(n).text_sm().muted();
        }
        if st.loading {
            ui.row().gap(6).items_center().children(|ui| {
                ui.spinner();
                ui.text("正在加载群荣誉…").text_sm().muted();
            });
        }
        let rows = st.rows.clone();
        ui.scroll().fill().gap(6).children(|ui| {
            if rows.is_empty() && !st.loading {
                ui.text(if st.loaded {
                    "当前群暂无荣誉数据"
                } else {
                    "请刷新加载群荣誉数据"
                })
                .muted();
                return;
            }
            for (i, (badge, nick, desc)) in rows.iter().enumerate() {
                ui.key(("honor", i), |ui| {
                    ui.row()
                        .w_fill()
                        .p(6)
                        .gap(8)
                        .rounded(6)
                        .bg(theme.muted)
                        .items_center()
                        .children(|ui| {
                            ui.icon(IconName::Award).size(16).text_color(theme.accent);
                            ui.text(format!("[{badge}] {nick}")).font_medium();
                            ui.spacer();
                            if !desc.is_empty() {
                                ui.text(desc).text_sm().muted();
                            }
                        });
                });
            }
        });
    }
    if refresh {
        fetch_honor(chat, key);
    }
}
