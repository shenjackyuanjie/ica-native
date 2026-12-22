//! 群精华：分页读取、设置与撤销（E12/E13）。

use crate::directory::{Key, group_gin};
use crate::ica::IcaCommand;
use crate::model::Chat;

use cpui::Ui;
use serde_json::{Value, json};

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

pub fn fetch_essence(chat: &mut Chat, key: Key, page: usize) {
    let Some(index) = key.index(chat) else {
        return;
    };
    if chat.is_demo() {
        chat.directory
            .extras
            .essence
            .entry(key)
            .or_insert_with(|| EssenceState {
                is_end: true,
                items: vec![EssenceItem {
                    msg_id: "demo-ess-1".into(),
                    msg_seq: None,
                    sender_nick: "群主".into(),
                    sender_uin: 10001,
                    content: "欢迎查阅本群精华汇总消息。".into(),
                    time_label: "示例时间".into(),
                }],
                ..Default::default()
            });
        return;
    }
    let Some(gin) = group_gin(key.remote) else {
        return;
    };
    if chat.submit_to_room(
        index,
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
    if chat.is_demo() {
        fetch_essence(chat, key, 0);
        let st = chat.directory.extras.essence.get_mut(&key).unwrap();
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
    let mut args = vec![json!(gin), json!(trimmed), json!(enable)];
    if let Some(seq) = msg_seq.filter(|&s| s > 0) {
        args.push(json!(seq));
    }
    let sent = chat.submit_to_room(
        index,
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

pub fn parse_essence_item(val: &Value) -> EssenceItem {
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
        .map_or_default(|dt| {
            dt.with_timezone(&chrono::Local)
                .format("%m/%d %H:%M")
                .to_string()
        });
    EssenceItem {
        msg_id,
        msg_seq,
        sender_nick,
        sender_uin,
        content,
        time_label,
    }
}

pub fn show_essence_tab(ui: &mut Ui<'_>, chat: &mut Chat, key: Key) {
    if chat.is_demo() {
        ui.text("精华修改只用于本次离线演示").text_sm().muted();
    }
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
