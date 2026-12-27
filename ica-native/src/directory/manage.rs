//! 群成员管理操作：禁言、管理员、移出、全员禁言和退群/解散。
//!
//! 面板绘制阶段只记录 `Wanted` 动作，不直接修改会话或发送命令；确认后由 `Action`
//! 重新按账号和协议房间读取成员快照，并再次校验操作者与目标的角色等级，避免资料页
//! 打开期间发生权限变化时越权执行。演示模式只展示能力，不伪造在线管理回执。
use cpui::{Ui, Window};

use serde_json::json;

use crate::directory::{GroupMember, Key, Member, Roster, demo, roster};
use crate::ica::IcaCommand;
use crate::model::Chat;

pub const CUSTOM_MUTE_SENTINEL: u64 = u64::MAX;
pub const CUSTOM_MUTE_DIALOG: &str = "directory-custom-mute";

#[derive(Clone, Copy)]
pub enum Action {
    Sign,
    Poke(i64),
    Ban(i64, u64),
    Admin(i64, bool),
    WholeBan(bool),
    Kick(i64, bool),
    Leave(bool),
}
impl Action {
    pub fn target(self) -> Option<i64> {
        match self {
            Self::Sign | Self::WholeBan(_) | Self::Leave(_) => None,
            Self::Poke(id) | Self::Ban(id, _) | Self::Admin(id, _) | Self::Kick(id, _) => Some(id),
        }
    }
    pub fn question(self) -> String {
        match self {
            Self::Sign => "确认在此群签到？".into(),
            Self::Poke(_) => "确认戳一戳该成员？".into(),
            Self::Ban(_, 0) => "确认解除该成员禁言？".into(),
            Self::Ban(_, duration) => format!("确认将该成员禁言 {}？", mute_duration(duration)),
            Self::Admin(_, true) => "确认设置该成员为管理员？".into(),
            Self::Admin(_, false) => "确认取消该成员的管理员资格？".into(),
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
            if let Self::Admin(_, enable) = self {
                let actor = r.find(uid).ok_or("成员列表中没有当前账号的权限信息")?;
                if actor.role_rank() < 2 {
                    return Err("仅群主可设置管理员");
                }
                if target.role_rank() == 2
                    || (enable && target.role_rank() != 0)
                    || (!enable && target.role_rank() != 1)
                {
                    return Err("目标成员的管理员状态已变化，请刷新成员");
                }
            }
        }
        if matches!(self, Self::WholeBan(_)) && r.find(uid).is_none_or(|m| m.role_rank() == 0) {
            return Err("仅群主或管理员可操作全员禁言");
        }
        if matches!(self, Self::Leave(true)) && r.find(uid).is_none_or(|m| m.role_rank() < 2) {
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
                    duration: u64::from(enable),
                })?;
            }
            Self::Admin(target_id, enable) => {
                if !chat.submit_to_room(
                    index,
                    IcaCommand::SocketApiCall {
                        event: "setGroupAdmin".into(),
                        args: vec![
                            json!(key.remote.unsigned_abs()),
                            json!(target_id),
                            json!(enable),
                        ],
                        expect_ack: true,
                    },
                ) {
                    return Err("设置管理员请求发送失败");
                }
            }
            Self::Kick(target_id, reject) => {
                if !chat.submit_to_room(
                    index,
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
                if !chat.submit_to_room(
                    index,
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

fn mute_duration(seconds: u64) -> String {
    let minutes = seconds / 60;
    let days = minutes / 1440;
    let hours = minutes % 1440 / 60;
    let minutes = minutes % 60;
    match (days, hours, minutes) {
        (days, hours, minutes) if days > 0 => {
            format!("{days} 天 {hours} 小时 {minutes} 分钟")
        }
        (0, hours, minutes) if hours > 0 => format!("{hours} 小时 {minutes} 分钟"),
        (0, 0, minutes) => format!("{minutes} 分钟"),
        _ => "0 分钟".to_owned(),
    }
}

/// 弹窗里点出的操作先收集，回到外层统一执行，绘制途中不改会话。
#[derive(Default)]
struct Wanted {
    action: Option<Action>,
    mention: bool,
    direct: bool,
}

/// 群管理面板在一次绘制期间共享的成员与权限快照。
///
/// 把多个并行参数收拢到一个上下文，避免按钮布局和权限判断在调用层交叉传递，
/// 也保证本帧的目标成员、操作者等级和待执行动作来自同一份资料。
struct Management<'a> {
    id: i64,
    blocked: Option<&'static str>,
    actor_id: i64,
    actor_rank: u8,
    target_rank: u8,
    custom_minutes: &'a mut String,
    want: &'a mut Wanted,
}

pub fn member(
    ui: &mut Ui<'_>,
    chat: &mut Chat,
    index: usize,
    id: i64,
    custom_minutes: &mut String,
) -> (bool, Option<Action>) {
    let account = chat.rooms[index].account;
    let uid = chat.account_uid(account).unwrap_or_default();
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
    let blocked = if chat.bridge.is_some() {
        denied(r, m, uid)
    } else if chat.is_demo() {
        denied(r, m, uid).or(Some("禁言、移出等群管理操作需要在线连接"))
    } else {
        Some("离线演示不执行群管理操作")
    };
    let mut want = Wanted::default();
    ui.scroll().fill().gap(10).children(|ui| {
        identity(ui, chat, account, m, uid, now);
        ui.grid(190).gap(8).items_stretch().children(|ui| {
            ui.card().children(|ui| {
                card_title(ui, "互动");
                social(ui, m, uid, chat.bridge.is_some(), &mut want);
            });
            ui.card().children(|ui| {
                card_title(ui, "分享与复制");
                copies(ui, chat, account, m, chat.is_demo());
            });
        });
        if let Some(note) = r.error.or(r.note) {
            ui.text(note).muted().text_sm();
        }
        let actor_rank = r.find(uid).map_or(0, |member| member.role_rank());
        management(
            ui,
            Management {
                id: m.id,
                blocked,
                actor_id: uid,
                actor_rank,
                target_rank: m.role_rank(),
                custom_minutes,
                want: &mut want,
            },
        );
    });
    if want.mention {
        let name = m.name().to_owned();
        crate::chat::composer::mention(chat, ui, id, &name);
        return (true, None);
    }
    if want.direct {
        let name = if m.nickname.trim().is_empty() {
            m.name().to_string()
        } else {
            m.nickname.clone()
        };
        let remote = if chat.is_demo() {
            demo::direct_room(id)
        } else {
            id
        };
        match chat.open_room(account, remote, name) {
            Ok(_) => return (true, None),
            Err(error) => {
                ui.toast(error).warning();
            }
        }
    }
    if let Some(Action::Poke(target_id)) = want.action.take() {
        match Action::Poke(target_id).run(chat, Key::of(&chat.rooms[index])) {
            Ok(()) => ui.toast("已提交戳一戳"),
            Err(error) => ui.toast(error).warning(),
        };
        return (false, None);
    }
    (false, want.action)
}

/// 头像、展示名和关键身份最先读到；资料项按可用宽度自动分栏，窄窗只换行不溢出。
fn identity(ui: &mut Ui<'_>, chat: &Chat, account: usize, m: &Member, uid: i64, now: i64) {
    ui.card().children(|ui| {
        ui.row().w_fill().gap(12).items_center().children(|ui| {
            crate::chat::shell::contact_avatar(ui, chat, account, m.id, false, m.name(), 56.);
            ui.column().w_fill().gap(4).children(|ui| {
                ui.text(m.name())
                    .font_semibold()
                    .truncate()
                    .tooltip(m.name());
                ui.text(format!("QQ 号 {}", m.id))
                    .text_sm()
                    .muted()
                    .selectable();
                ui.flow().gap(4).items_center().children(|ui| {
                    ui.badge(m.role_label().unwrap_or("群成员"));
                    if m.id == uid {
                        ui.badge("我").primary();
                    }
                    if !m.level.trim().is_empty() {
                        ui.badge(format!("等级 {}", m.level.trim()));
                    }
                    if m.is_muted_at(now) {
                        let minutes = m.remaining_mute_seconds_at(now).div_ceil(60);
                        ui.badge(format!("禁言剩余 {minutes} 分钟")).warning();
                    }
                });
            });
        });
        ui.separator();
        ui.grid(150).gap(6).children(|ui| {
            for (label, value) in [
                ("昵称", &m.nickname),
                ("群名片", &m.card),
                ("备注", &m.remark),
                ("头衔", &m.title),
            ] {
                if value.trim().is_empty() {
                    continue;
                }
                ui.column().gap(1).children(|ui| {
                    ui.text(label).text_size(11).muted();
                    ui.text(value.as_str()).text_sm().selectable().line_clamp(2);
                });
            }
        });
    });
}

fn card_title(ui: &mut Ui<'_>, title: &str) {
    ui.text(title).font_semibold().text_sm();
}

fn social(ui: &mut Ui<'_>, m: &Member, uid: i64, online: bool, want: &mut Wanted) {
    ui.flow().gap(6).children(|ui| {
        if uid != m.id
            && ui.window() == Window::MAIN
            && ui.button("私聊").small().primary().outline().clicked()
        {
            want.direct = true;
        }
        if ui.button("@ 提及").small().outline().clicked() {
            want.mention = true;
        }
        if uid != m.id
            && online
            && ui
                .button(crate::app::i18n::text(ui).group_member_poke)
                .small()
                .outline()
                .clicked()
        {
            want.action = Some(Action::Poke(m.id));
        }
    });
}

fn copies(ui: &mut Ui<'_>, chat: &Chat, account: usize, m: &Member, demo: bool) {
    ui.flow().gap(6).children(|ui| {
        if ui.button("复制号码").small().outline().clicked() {
            ui.copy_text(m.id.to_string());
        }
        if ui.button("复制名称").small().outline().clicked() {
            ui.copy_text(m.name());
        }
        if !demo && ui.button("复制头像地址").small().outline().clicked() {
            ui.copy_text(crate::directory::avatar_url(m.id, false));
        }
        if !demo && ui.button("复制头像").small().outline().clicked() {
            let bitmap = crate::media::avatars::lookup(chat.bridge.as_ref(), account, m.id, false);
            if let Some(image) =
                bitmap.and_then(|bitmap| cpui::ClipboardImage::from_bitmap(&bitmap))
            {
                ui.copy_image(image);
                ui.toast("已复制头像");
            } else {
                ui.toast("头像尚未加载，请稍后重试").warning();
            }
        }
    });
}

/// 禁言和移出默认收起：打开后才出现按钮，权限不足时只说明原因。
fn management(ui: &mut Ui<'_>, context: Management<'_>) {
    let Management {
        id,
        blocked,
        actor_id,
        actor_rank,
        target_rank,
        custom_minutes,
        want,
    } = context;
    if let Some(reason) = blocked {
        ui.text(reason).muted().text_sm();
        return;
    }
    ui.collapsible("群管理").children(|ui| {
        ui.text("所有操作都会先确认，并在提交前重新校验权限。")
            .text_sm()
            .muted();
        ui.text("禁言时长").font_medium().text_sm();
        ui.flow().gap(8).children(|ui| {
            for (label, seconds) in [
                (crate::app::i18n::text(ui).group_member_mute_1m, 60),
                (crate::app::i18n::text(ui).group_member_mute_10m, 600),
                (crate::app::i18n::text(ui).group_member_mute_1h, 3600),
                (crate::app::i18n::text(ui).group_member_mute_1d, 86400),
                (
                    crate::app::i18n::text(ui).group_member_mute_max_minus_one,
                    crate::ica::GROUP_BAN_MAX_DURATION - 60,
                ),
            ] {
                if ui.button(label).w(116).outline().clicked() {
                    want.action = Some(Action::Ban(id, seconds));
                }
            }
        });
        ui.flow().gap(8).children(|ui| {
            if ui
                .button(crate::app::i18n::text(ui).group_member_custom_mute)
                .w(116)
                .primary()
                .clicked()
            {
                custom_minutes.clear();
                want.action = Some(Action::Ban(id, CUSTOM_MUTE_SENTINEL));
            }
            if ui
                .button(crate::app::i18n::text(ui).group_member_unmute)
                .w(116)
                .ghost()
                .clicked()
            {
                want.action = Some(Action::Ban(id, 0));
            }
        });
        if actor_id != id && actor_rank >= 2 && target_rank < 2 {
            ui.separator();
            ui.text("管理员权限").font_medium().text_sm();
            let (label, enable) = if target_rank == 0 {
                (crate::app::i18n::text(ui).group_member_set_admin, true)
            } else {
                (crate::app::i18n::text(ui).group_member_remove_admin, false)
            };
            if ui.button(label).w(116).outline().clicked() {
                want.action = Some(Action::Admin(id, enable));
            }
        }
        ui.separator();
        ui.text("移出群聊").font_medium().text_sm();
        ui.flow().gap(8).children(|ui| {
            if ui.button("移出群聊").w(116).danger().clicked() {
                want.action = Some(Action::Kick(id, false));
            }
            if ui.button("移出并拒加").w(116).danger().clicked() {
                want.action = Some(Action::Kick(id, true));
            }
        });
    });
}

pub fn custom_mute_dialog(ui: &mut Ui<'_>, minutes: &mut String) -> Option<u64> {
    let mut result = None;
    let tr = crate::app::i18n::text(ui);
    ui.dialog(CUSTOM_MUTE_DIALOG)
        .title(tr.group_member_custom_mute)
        .children(|ui| {
            ui.text(tr.group_member_custom_mute_hint).text_sm().muted();
            ui.text_input(minutes)
                .placeholder("例如：90")
                .aria_label("自定义禁言分钟数")
                .autofocus();
            if let Ok(value) = minutes.trim().parse::<u64>()
                && (1..=crate::ica::GROUP_BAN_MAX_DURATION / 60).contains(&value)
            {
                ui.text(format!(
                    "{} 天 {} 小时 {} 分钟",
                    value / 1440,
                    value % 1440 / 60,
                    value % 60
                ))
                .text_sm()
                .muted();
            }
            ui.row().gap(6).justify_end().children(|ui| {
                if ui.button(tr.preferences_cancel).clicked() {
                    ui.close_dialog(CUSTOM_MUTE_DIALOG);
                }
                if ui.button(tr.group_member_confirm).primary().clicked() {
                    match minutes.trim().parse::<u64>() {
                        Ok(value)
                            if (1..=crate::ica::GROUP_BAN_MAX_DURATION / 60).contains(&value) =>
                        {
                            result = Some(value * 60);
                            ui.close_dialog(CUSTOM_MUTE_DIALOG);
                        }
                        _ => {
                            ui.toast(tr.group_member_custom_mute_invalid).warning();
                        }
                    }
                }
            });
        });
    result
}
