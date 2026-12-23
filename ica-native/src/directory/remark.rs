//! 备注写入先等待明确确认，不把发包结果投影到标题和通讯录。
use cpui::Ui;
use serde_json::{Value, json};

use crate::directory::{Key, contacts, demo};
use crate::{ica::IcaCommand, model::Chat};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Write(u64),
    Verify(u64),
}

struct Pending {
    phase: Phase,
    group: bool,
    remark: String,
    // 部分旧适配器把备注字段固定返回空串；没有观察过非空旧值时不能靠空串确认清空。
    had_remark: bool,
}

#[derive(Default)]
pub struct State {
    pending: Option<Pending>,
    notice: Option<&'static str>,
    demo_original: Option<String>,
}

const UNCONFIRMED: &str = "当前 Bridge 未能确认备注已修改，已保留原显示；请刷新核对";

fn api(group: bool) -> &'static str {
    if group {
        "setGroupRemark"
    } else {
        "setFriendRemark"
    }
}

fn part(group: bool) -> &'static str {
    if group { "groups" } else { "friends" }
}

fn contact_id(chat: &Chat, key: Key, group: bool) -> i64 {
    if chat.is_demo() && !group {
        demo::member_id(key.remote)
    } else {
        key.remote
    }
}

pub fn submit(chat: &mut Chat, key: Key, remark: &str) -> Result<(), &'static str> {
    let index = key.index(chat).ok_or("会话已失效")?;
    let group = chat.rooms[index].group;
    if chat
        .directory
        .remarks
        .get(&key)
        .is_some_and(|state| state.pending.is_some())
    {
        return Err("备注正在确认，请勿重复操作");
    }
    let remark = remark.trim();
    if chat.is_demo() {
        chat.directory
            .remarks
            .entry(key)
            .or_default()
            .demo_original
            .get_or_insert_with(|| chat.rooms[index].name.clone());
        apply(chat, key, group, remark, None);
        finish(chat, key, "已修改本次演示的备注");
        return Ok(());
    }
    if chat.is_read_only() {
        return Err("只读历史库不能修改备注");
    }
    let had_remark = chat
        .directory
        .contacts
        .get(&key.account)
        .and_then(|book| {
            book.part(group)
                .rows
                .iter()
                .find(|row| row.remote == key.remote)
        })
        .is_some_and(|row| !row.remark.trim().is_empty());
    let id = if group {
        super::group_gin(key.remote).ok_or("群号无效")?
    } else if key.remote > 0 {
        key.remote
    } else {
        return Err("好友号码无效");
    };
    let request_id = chat.directory.request();
    chat.dispatch(index, |_| IcaCommand::SocketApiCallTracked {
        event: api(group).into(),
        args: vec![json!(id), json!(remark)],
        expect_ack: true,
        request_id,
    })?;
    let state = chat.directory.remarks.entry(key).or_default();
    state.pending = Some(Pending {
        phase: Phase::Write(request_id),
        group,
        remark: remark.to_owned(),
        had_remark,
    });
    state.notice = None;
    Ok(())
}

fn finish(chat: &mut Chat, key: Key, notice: &'static str) {
    if let Some(state) = chat.directory.remarks.get_mut(&key) {
        state.pending = None;
        state.notice = Some(notice);
    }
}

fn apply(
    chat: &mut Chat,
    key: Key,
    group: bool,
    remark: &str,
    verified: Option<contacts::Contact>,
) {
    let Some(index) = key.index(chat) else {
        return;
    };
    let id = contact_id(chat, key, group);
    let mut name = verified.as_ref().map(|row| row.name.clone());
    if let Some(book) = chat.directory.contacts.get_mut(&key.account) {
        let rows = &mut book.part_mut(group).rows;
        if let Some(row) = rows.iter_mut().find(|row| row.remote == id) {
            if let Some(verified) = verified {
                *row = verified;
            } else {
                row.set_remark(remark.to_owned());
            }
            name = Some(row.name.clone());
            rows.sort_by_cached_key(|row| (row.name.to_lowercase(), row.remote));
        }
    }
    let name = name.unwrap_or_else(|| {
        let original = chat
            .directory
            .remarks
            .get(&key)
            .and_then(|state| state.demo_original.as_deref())
            .or_else(|| {
                (!group)
                    .then(|| {
                        chat.directory
                            .extras
                            .profiles
                            .get(&(key.account, key.remote))
                    })
                    .flatten()
                    .and_then(|profile| profile["nickname"].as_str())
            })
            .unwrap_or_default();
        contacts::display_name(id, original, remark)
    });
    chat.rooms[index].avatar = name.chars().take(1).collect();
    chat.rooms[index].name = name;
}

pub fn socket_response(chat: &mut Chat, account: usize, name: &str, data: &Value) -> bool {
    let Some(api_name @ ("setGroupRemark" | "setFriendRemark")) = data["event"].as_str() else {
        return false;
    };
    if name != "socketApiResponse" && !(name == "commandFailed" && data["kind"] == "socketApiCall")
    {
        return false;
    }
    let Some(id) = data["requestId"].as_u64() else {
        return true;
    };
    let Some((key, pending)) = chat.directory.remarks.iter().find_map(|(key, state)| {
        let pending = state.pending.as_ref()?;
        (key.account == account
            && pending.phase == Phase::Write(id)
            && api(pending.group) == api_name)
            .then_some((*key, pending))
    }) else {
        return true;
    };
    let ack = data["ack"]
        .as_array()
        .and_then(|values| match values.as_slice() {
            [one] => Some(one),
            _ => None,
        });
    match ack.and_then(|value| value["ok"].as_bool()) {
        Some(true) if name == "socketApiResponse" && data.get("sent").is_none() => {
            let (group, remark) = (pending.group, pending.remark.clone());
            apply(chat, key, group, &remark, None);
            finish(chat, key, "已保存备注");
        }
        Some(false) => finish(chat, key, "Bridge 拒绝修改备注，原备注未变"),
        // 旧版 Bridge 不调用 ACK。只补一次同账号的只读核对，不自动重发写入。
        _ if name == "socketApiResponse"
            || data["message"]
                .as_str()
                .is_some_and(|msg| msg.ends_with(": ACK 等待超时")) =>
        {
            let request_id = chat.directory.request();
            if key.index(chat).is_some()
                && chat
                    .dispatch_account(account, IcaCommand::FetchContacts { request_id })
                    .is_ok()
            {
                if let Some(pending) = chat
                    .directory
                    .remarks
                    .get_mut(&key)
                    .and_then(|state| state.pending.as_mut())
                {
                    pending.phase = Phase::Verify(request_id);
                }
            } else {
                finish(chat, key, UNCONFIRMED);
            }
        }
        _ => finish(chat, key, UNCONFIRMED),
    }
    true
}

pub fn contacts_response(chat: &mut Chat, account: usize, name: &str, data: &Value) -> bool {
    let Some(id) = data["requestId"].as_u64() else {
        return false;
    };
    let Some((key, pending)) = chat.directory.remarks.iter().find_map(|(key, state)| {
        let pending = state.pending.as_ref()?;
        (key.account == account
            && pending.phase == Phase::Verify(id)
            && data["part"] == part(pending.group))
        .then_some((*key, pending))
    }) else {
        return false;
    };
    let (group, desired) = (pending.group, pending.remark.clone());
    let verified = (name == "contactsPartResponse" && (!desired.is_empty() || pending.had_remark))
        .then(|| data["items"].as_array())
        .flatten()
        .and_then(|rows| {
            rows.iter().find_map(|raw| {
                let field = if group { "group_remark" } else { "remark" };
                if raw[field].as_str() != Some(desired.as_str()) {
                    return None;
                }
                contacts::Contact::parse(raw, group).filter(|row| row.remote == key.remote)
            })
        });
    if let Some(row) = verified {
        apply(chat, key, group, &desired, Some(row));
        finish(chat, key, "已核对并保存备注");
    } else {
        finish(chat, key, UNCONFIRMED);
    }
    true
}

pub fn show(ui: &mut Ui<'_>, chat: &mut Chat, key: Key, draft: &mut String, group: bool) {
    let state = chat.directory.remarks.get(&key);
    let pending = state.is_some_and(|state| state.pending.is_some());
    if let Some(notice) = state.and_then(|state| state.notice) {
        ui.text(notice).text_sm().muted();
    }
    let choice = ui.flow().w_fill().gap(4).items_center().children(|ui| {
        let label = if group {
            "新群备注"
        } else {
            "新好友备注"
        };
        let submitted = ui
            .text_input(draft)
            .placeholder(label)
            .aria_label(label)
            .w(130)
            .response()
            .submitted();
        let save = ui
            .button("保存备注")
            .small()
            .outline()
            .disabled(pending || draft.trim().is_empty())
            .clicked();
        let clear = ui
            .button("清空备注")
            .small()
            .outline()
            .disabled(pending)
            .clicked();
        if pending {
            ui.text("正在确认备注…").text_sm().muted();
        }
        if clear {
            Some(true)
        } else if !pending && (save || submitted) && !draft.trim().is_empty() {
            Some(false)
        } else {
            None
        }
    });
    if let Some(clear) = choice
        && let Err(error) = submit(chat, key, if clear { "" } else { draft })
    {
        ui.toast(error).warning();
    }
}
