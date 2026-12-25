//! 群扩展的 Bridge 回执：群文件、群精华、群荣誉以及资料与管理动作。

use crate::directory::{Key, group_gin};
use crate::model::Chat;

use serde_json::Value;

use crate::directory::essence::{fetch_essence, parse_essence_item};
use crate::directory::files::{
    apply_list, extract_download_error, extract_first_string, fetch_files, write_notice,
};
use crate::directory::honor::parse_honor_rows;
use crate::directory::remark;

pub fn on_event(chat: &mut Chat, account: usize, name: &str, data: &Value) {
    if remark::socket_response(chat, account, name, data) {
        return;
    }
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
            // 目录列表由 files 模块判定是不是当前目录的回包：迟到的旧回包直接丢弃。
            if ev == "ls" {
                apply_list(chat, key, &data["ack"]);
                return;
            }
            // 写操作的成败只能从回执判断：失败时 Bridge 返回 {error}，不能照抄成功文案。
            // 先重拉列表再把结论写回，否则拉取时的清理会把失败原因冲掉。
            if matches!(ev, "mkdir" | "rm" | "rename" | "mv") {
                let notice = write_notice(ev, &data["ack"]);
                fetch_files(chat, key);
                chat.directory.extras.files.entry(key).or_default().notice = Some(notice);
                return;
            }
            if ev == "download" {
                let st = chat.directory.extras.files.entry(key).or_default();
                if let Some(url) = extract_first_string(&data["ack"]) {
                    st.last_download_url = Some(("下载链接".into(), url.clone()));
                    st.notice = Some(format!("已获取下载链接：{url}"));
                } else if let Some(err) = extract_download_error(&data["ack"]) {
                    st.notice = Some(format!("获取下载链接失败：{err}"));
                } else {
                    st.notice = Some("获取下载链接失败".into());
                }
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
                                .map_or_default(|arr| arr.iter().map(parse_essence_item).collect());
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
                "setGroupNick" | "setGroupKick" | "setGroupLeave" | "setGroupAdmin" => {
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
