//! 管理操作只在确认后执行，确认时重新读取最新成员身份。
use super::*;
use cpui::{Ui, Window};

#[derive(Clone, Copy)]
pub enum Action {
    Sign,
    Poke(i64),
    Ban(i64, u64),
    WholeBan(bool),
    Kick(i64, bool),
    Leave(bool),
}
impl Action {
    pub fn target(self) -> Option<i64> {
        match self {
            Self::Sign | Self::WholeBan(_) | Self::Leave(_) => None,
            Self::Poke(id) | Self::Ban(id, _) | Self::Kick(id, _) => Some(id),
        }
    }
    pub fn question(self) -> String {
        match self {
            Self::Sign => "确认在此群签到？".into(),
            Self::Poke(_) => "确认戳一戳该成员？".into(),
            Self::Ban(_, 0) => "确认解除该成员禁言？".into(),
            Self::Ban(_, duration) => format!("确认将该成员禁言 {} 分钟？", duration / 60),
            Self::WholeBan(true) => "确认开启全员禁言？开启后仅群主和管理员可发言。".into(),
            Self::WholeBan(false) => "确认解除全员禁言？".into(),
            Self::Kick(_, true) => "确认将该成员移出群聊并拒绝再次加群？".into(),
            Self::Kick(_, false) => "确认将该成员移出群聊？".into(),
            Self::Leave(true) => "确认解散该群？解散后不可恢复！".into(),
            Self::Leave(false) => "确认退出该群？".into(),
        }
    }
    pub fn run(self, chat: &mut Chat, key: Key) -> Result<(), &'static str> {
        let index = key.index(chat).ok_or("会话已失效")?;
        let uid = chat.account_uid(key.account).ok_or("当前账号未登录")?;
        let r = roster(chat, index).ok_or("群资料不可用")?;
        if let Some(id) = self.target() {
            let target = r.find(id).ok_or("该成员已不在群中")?;
            if uid == id {
                return Err("不能对自己操作");
            }
            if matches!(self, Self::Ban(..) | Self::Kick(..)) {
                if let Some(reason) = denied(r, target, uid) {
                    return Err(reason);
                }
                if let Self::Ban(_, duration) = self
                    && duration > crate::ica::GROUP_BAN_MAX_DURATION
                {
                    return Err("最长禁言 30 天");
                }
            }
        }
        if matches!(self, Self::WholeBan(_)) && !r.find(uid).is_some_and(|m| m.role_rank() > 0) {
            return Err("仅群主或管理员可操作全员禁言");
        }
        if matches!(self, Self::Leave(true)) && !r.find(uid).is_some_and(|m| m.role_rank() >= 2) {
            return Err("仅群主可解散群");
        }
        match self {
            Self::Sign => chat.dispatch(index, |room_id| IcaCommand::SendGroupSign { room_id })?,
            Self::Poke(target_id) => chat.dispatch(index, |room_id| IcaCommand::SendGroupPoke {
                room_id,
                target_id,
            })?,
            Self::Ban(target_id, duration) => {
                chat.dispatch(index, |room_id| IcaCommand::SetGroupBan {
                    room_id,
                    target_id,
                    duration,
                })?;
            }
            Self::WholeBan(enable) => {
                chat.dispatch(index, |room_id| IcaCommand::SetGroupBan {
                    room_id,
                    target_id: 0,
                    duration: if enable { 1 } else { 0 },
                })?;
            }
            Self::Kick(target_id, reject) => {
                if !chat.send_command(
                    Some(uid),
                    IcaCommand::SocketApiCall {
                        event: "setGroupKick".into(),
                        args: vec![
                            json!(key.remote.unsigned_abs()),
                            json!(target_id),
                            json!(reject),
                        ],
                        expect_ack: true,
                    },
                ) {
                    return Err("移出群成员请求发送失败");
                }
            }
            Self::Leave(dismiss) => {
                if !chat.send_command(
                    Some(uid),
                    IcaCommand::SocketApiCall {
                        event: "setGroupLeave".into(),
                        args: vec![json!(key.remote.unsigned_abs()), json!(dismiss)],
                        expect_ack: true,
                    },
                ) {
                    return Err("退群/解散请求发送失败");
                }
            }
        }
        let r = chat.directory.groups.get_mut(&key).unwrap();
        if let Self::Ban(id, duration) = self {
            r.ban = Some((id, duration));
        }
        r.note = Some("请求已提交，请以群内实际结果为准");
        Ok(())
    }
}

fn denied(r: &Roster, target: &Member, uid: i64) -> Option<&'static str> {
    if r.ban.is_some() || r.loading {
        return Some("等待最新成员资料…");
    }
    if r.error.is_some() {
        return Some("权限信息已失效，请刷新成员");
    }
    if target.role_rank() == 0 && !target.role.trim().eq_ignore_ascii_case("member") {
        return Some("无法确认对方权限");
    }
    GroupMember::moderation_denial_reason(r.find(uid).map(|m| &m.raw), &target.raw, uid)
}

pub fn member(ui: &mut Ui<'_>, chat: &mut Chat, index: usize, id: i64) -> (bool, Option<Action>) {
    let room = &chat.rooms[index];
    let uid = chat.account_uid(room.account).unwrap_or_default();
    let Some(r) = roster(chat, index) else {
        return (false, None);
    };
    let Some(m) = r.find(id) else {
        ui.text(if r.loading {
            "正在加载成员资料…"
        } else {
            r.error.unwrap_or("成员不在当前列表中，请返回刷新")
        })
        .muted();
        return (false, None);
    };
    let now = chrono::Utc::now().timestamp();
    let mut action = None;
    let mut mention = false;
    let mut direct = false;
    ui.scroll().fill().gap(6).children(|ui| {
        crate::shell::avatar_image(
            ui,
            m.name(),
            room.color,
            48.,
            chat.avatar(room.account, id, false),
        );
        ui.text(format!(
            "{} · {}",
            m.name(),
            m.role_label().unwrap_or("群成员")
        ))
        .font_semibold()
        .selectable();
        ui.text(format!("QQ 号 {id}")).selectable();
        for (label, value) in [
            ("昵称", &m.nickname),
            ("名片", &m.card),
            ("备注", &m.remark),
            ("头衔", &m.title),
            ("等级", &m.level),
        ] {
            if !value.trim().is_empty() {
                ui.text(format!("{label}：{value}")).selectable();
            }
        }
        if m.is_muted_at(now) {
            ui.text(format!(
                "禁言剩余 {} 分钟",
                m.remaining_mute_seconds_at(now).div_ceil(60)
            ))
            .text_sm();
        }
        ui.row().gap(6).children(|ui| {
            if ui.button("复制号码").small().clicked() {
                ui.copy_text(id.to_string());
            }
            if ui.button("复制名称").small().clicked() {
                ui.copy_text(m.name());
            }
            if ui.button("复制头像地址").small().clicked() {
                ui.copy_text(super::extras::avatar_url(id, false));
            }
            mention = ui.button("@ 提及").small().clicked();
            if uid != id && ui.window() == Window::MAIN {
                direct = ui.button("私聊").small().clicked();
            }
            if uid != id && chat.bridge.is_some() && ui.button("戳一戳").small().clicked() {
                action = Some(Action::Poke(id));
            }
        });
        if let Some(note) = r.error.or(r.note) {
            ui.text(note).muted().text_sm();
        }
        if chat.bridge.is_none() {
            ui.text("离线演示不执行群管理操作").muted();
        } else if let Some(reason) = denied(r, m, uid) {
            ui.text(reason).muted().text_sm();
        } else {
            ui.flow().gap(4).children(|ui| {
                for (label, seconds) in [
                    ("禁言 10 分钟", 600),
                    ("1 小时", 3600),
                    ("1 天", 86400),
                    ("解禁", 0),
                ] {
                    if ui.button(label).small().clicked() {
                        action = Some(Action::Ban(id, seconds));
                    }
                }
                if ui.button("移出群聊").small().danger().clicked() {
                    action = Some(Action::Kick(id, false));
                }
                if ui.button("移出并拒加").small().danger().clicked() {
                    action = Some(Action::Kick(id, true));
                }
            });
        }
    });
    if mention {
        let name = m.name().to_owned();
        crate::composer::mention(chat, ui, id, &name);
        return (true, None);
    }
    if direct {
        let account = room.account;
        let name = if m.nickname.trim().is_empty() {
            m.name().to_string()
        } else {
            m.nickname.clone()
        };
        match chat.open_room(account, id, name) {
            Ok(_) => return (true, None),
            Err(error) => {
                ui.toast(error).warning();
            }
        }
    }
    (false, action)
}
