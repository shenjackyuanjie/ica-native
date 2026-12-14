//! 系统桌面通知的策略、文案与点击落地：只认实时来信，点通知按身份三元组恢复会话。

use std::fmt::Write as _;

use serde::Deserialize;

use crate::app::i18n::Text;
use crate::ica::{BridgeEvent, types::message::NewMessage};
use crate::model::{Chat, Message};

/// 标题最多保留的字符数：留足余量给气泡标题的 63 个 UTF-16 单元。
const TITLE_CHARS: usize = 28;
/// 正文最多保留的字符数：留足余量给气泡正文的 255 个 UTF-16 单元。
const BODY_CHARS: usize = 100;
/// 群聊发言人前缀的字符上限，与列表预览一致。
const SPEAKER_CHARS: usize = 12;
/// 单行摘要的字符上限，与列表预览一致。
const EXCERPT_CHARS: usize = 80;

/// 通知激活身份：账号槽位、当时确认的登录 UIN 与会话界面键。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Notice {
    pub account: usize,
    pub uin: i64,
    pub room: i64,
}

/// 一条待展示的系统通知：标题、正文与点击后要恢复的身份。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoticeText {
    pub notice: Notice,
    pub title: String,
    pub body: String,
}

/// 正文要用的界面词；集成时从 `Text` 取，测试可直接给字面量。
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Words {
    pub group: &'static str,
    pub direct: &'static str,
    pub image: &'static str,
    pub images_suffix: &'static str,
    pub file: &'static str,
}

impl Words {
    pub fn from_text(tr: &Text) -> Self {
        Self {
            group: tr.room_group,
            direct: tr.room_private,
            image: tr.image,
            images_suffix: tr.images_suffix,
            file: tr.file,
        }
    }
}

/// 弹通知前要看的现场：是否上锁、提醒门槛是否放行、主窗是否在前台、是否正看着这个会话。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Moment {
    pub locked: bool,
    pub allowed: bool,
    pub foreground: bool,
    pub same_room: bool,
}

/// 系统通知是否展示：锁定期间一律不弹；平时提醒门槛先过（免打扰、夜间、提醒范围与级别，
/// 与前台提醒同一道），再排除用户正盯着这个会话的情况；免打扰与 @全体 不在这里另开口子。
pub fn should_notify(moment: Moment) -> bool {
    !moment.locked && moment.allowed && !(moment.foreground && moment.same_room)
}

/// 单行摘录：超级表情整串是协议标记，摘要只给表情名；其余解码 `<IcaAt>` 等标记、
/// 空白压成空格并截断，与会话列表预览同规则。
pub fn excerpt(text: &str) -> String {
    if let Some(preview) = crate::chat::superface::preview(text) {
        return preview;
    }
    crate::chat::history::readable(text)
        .trim_start()
        .chars()
        .take(EXCERPT_CHARS)
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .collect()
}

/// 群聊的发言人前缀：长名省略，空名不带前缀。
fn speaker(author: &str) -> Option<String> {
    if author.is_empty() {
        return None;
    }
    let mut name: String = author.chars().take(SPEAKER_CHARS).collect();
    if author.chars().count() > SPEAKER_CHARS {
        name.push('…');
    }
    Some(format!("{name}："))
}

/// 通知正文：隐藏预览只报会话类型；否则群聊带发言人，摘要先给图片与文件提示再接正文。
pub fn body(
    group: bool,
    author: &str,
    message: &Message,
    hide_previews: bool,
    words: &Words,
) -> String {
    if hide_previews {
        return if group { words.group } else { words.direct }.to_owned();
    }
    let mut summary = String::new();
    if message.images.len() > 1 {
        let _ = write!(
            summary,
            "[{} {}] ",
            message.images.len(),
            words.images_suffix
        );
    } else if !message.images.is_empty() {
        summary.push_str(words.image);
        summary.push(' ');
    }
    if let Some(file) = &message.file {
        let _ = write!(summary, "{} {} ", words.file, excerpt(file));
    }
    summary.push_str(&excerpt(&message.text));
    match group.then(|| speaker(author)).flatten() {
        Some(prefix) => format!("{prefix}{summary}"),
        None => summary,
    }
}

/// 按字符截断并加省略号；调用方给的上限已保证不超出系统气泡长度。
pub fn clip(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_owned();
    }
    text.chars()
        .take(limit)
        .chain(std::iter::once('…'))
        .collect()
}

/// 把一条原始 `addMessage` 事件折成待发通知。
///
/// - 只认真实追加进来的他人非系统消息：会话最后一条必须就是这次事件里的消息；
/// - 账号槽位取自事件自身的 bridge_key，再要求该槽位当前确认的登录 UIN 与事件一致；
///   同 UIN 的两条连接各认各的槽位，不按 UIN 逆查，房间也必须属于这个槽位；
/// - 锁定期间（`chat.desktop.locked`）一律不弹；
/// - 同一会话的同一消息只提醒一次，重放或重复推送不会二次打扰；
/// - 提醒门槛直接调用 `preferences::alerts`，与前台提示共用一套免打扰、夜间、范围与级别规则。
pub fn draft(chat: &mut Chat, uin: i64, event: &BridgeEvent, hour: u32) -> Option<NoticeText> {
    if event.name() != "addMessage" {
        return None;
    }
    let payload = event.payload();
    let data = payload.get(0).unwrap_or(payload);
    let Ok(new) = NewMessage::deserialize(data) else {
        return None;
    };
    let account = event.bridge_key.parse::<usize>().ok()?;
    if chat.account_uid(account) != Some(uin) {
        return None;
    }
    let index = chat
        .rooms
        .iter()
        .position(|room| room.account == account && room.remote_id == new.room_id)?;
    let (room_id, message_id, arrived) = {
        let room = &chat.rooms[index];
        let last = room.messages.last()?;
        (
            room.id,
            last.id,
            last.remote_id == new.msg.msg_id && !last.mine && !last.system,
        )
    };
    if !arrived || chat.desktop.notified.get(&room_id) == Some(&message_id) {
        return None;
    }
    chat.desktop.notified.insert(room_id, message_id);
    let foreground = chat.desktop.shown && chat.desktop.focused && !chat.desktop.minimized;
    let same_room = chat
        .rooms
        .get(chat.selected)
        .is_some_and(|room| room.id == room_id);
    if !should_notify(Moment {
        locked: chat.desktop.locked,
        allowed: crate::preferences::alerts(chat, index, hour),
        foreground,
        same_room,
    }) {
        return None;
    }
    let words = Words::from_text(chat.desktop.text?);
    let reading = chat.preferences.committed_reading();
    let hide_previews = chat.preferences.hide_previews;
    let room = &chat.rooms[index];
    let last = room.messages.last()?;
    let title = clip(
        &crate::chat::groups::room_name(room, reading.clean_group_names),
        TITLE_CHARS,
    );
    let body = clip(
        &body(room.group, &last.author, last, hide_previews, &words),
        BODY_CHARS,
    );
    Some(NoticeText {
        notice: Notice {
            account,
            uin,
            room: room_id,
        },
        title,
        body,
    })
}

/// 点通知恢复会话：账号槽位、登录 UIN 与会话归属都对上才切过去，否则静默丢弃。
pub fn open_notice(chat: &mut Chat, notice: Notice) {
    if chat.account_uid(notice.account) != Some(notice.uin) {
        return;
    }
    let Some(index) = chat
        .rooms
        .iter()
        .position(|room| room.id == notice.room && room.account == notice.account)
    else {
        return;
    };
    chat.shell.list_open = false;
    chat.select(index);
}
