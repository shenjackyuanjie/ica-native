//! 普通聊天的合成样例。媒体均来自随包资源，引用使用稳定的演示消息 ID。

#[cfg(test)]
#[path = "tests/chat.rs"]
mod tests;

use super::images::Sample;
use crate::{
    ica::types::{files::MessageFile, message::Mention},
    model::{ACCENT_OTHER, ACCENT_SELF, Message, Picture, Reaction, Room, Visibility},
};

pub const ROOM_ID: i64 = 18;
const ME: (i64, &str) = (10001, "我");
const AN: (i64, &str) = (10005, "陈安");
const YAO: (i64, &str) = (10006, "阿遥");
const FAN: (i64, &str) = (10007, "许帆");
const GUEST: (i64, &str) = (
    10009,
    "北堤胶片与城市手绘记录长期整理志愿者LongNicknameWithoutSpaces",
);
const PHOTO_START: &str = "桥图前😀";
const PHOTO_MIDDLE: &str = "桥图后，湖图接在这里。";
const PHOTO_END: &str = "湖图后，两张都放进索引。";
const OLDER_NOTE: &str = "上一页的取景记录：先拍桥，再到湖边。";
const URL: &str = "https://example.invalid/offline-chat";

fn remote(id: &str) -> String {
    format!("demo-chat:{id}")
}

fn say(id: &str, (sender_id, author): (i64, &str), text: impl Into<String>) -> Message {
    let mine = sender_id == ME.0;
    Message {
        remote_id: remote(id),
        sender_id,
        author: author.into(),
        avatar: author.chars().take(1).collect(),
        mine,
        color: if mine { ACCENT_SELF } else { ACCENT_OTHER },
        text: text.into(),
        ..Default::default()
    }
}

fn reply(mut message: Message, (author, id, excerpt): (&str, &str, &str)) -> Message {
    message.quote_id = Some(remote(id));
    message.quote_author = Some(author.into());
    message.quote = Some(format!("{author}：{excerpt}"));
    message
}

fn photo_message() -> Message {
    let bridge_at = PHOTO_START.encode_utf16().count() as u32;
    let lake_at = bridge_at + PHOTO_MIDDLE.encode_utf16().count() as u32;
    Message {
        images: [include_bytes!("city.png").as_slice(), super::stories::LAKE]
            .map(Picture::local)
            .into(),
        reply_files: [bridge_at, lake_at]
            .map(|order| MessageFile {
                file_type: "image/png".into(),
                order: Some(order),
                ..Default::default()
            })
            .into(),
        ..say(
            "photos",
            AN,
            [PHOTO_START, PHOTO_MIDDLE, PHOTO_END].concat(),
        )
    }
}

pub fn room() -> Room {
    let photos = photo_message();
    let mut hidden = say("hidden", FAN, "恢复显示后才可读：这条图注还在校对。");
    hidden.set_visibility(Visibility {
        hide: true,
        ..Default::default()
    });
    let mut recalled = say("recalled", ME, "显示撤回原文后才可读：刚才把湖名写错了。");
    recalled.mark_recalled(None);
    let photo_quote = (photos.author.as_str(), "photos", photos.text.as_str());
    let photo_reply = reply(
        say(
            "photo-reply",
            YAO,
            "图组回复：点小图预览，点引用作者回到原消息。",
        ),
        photo_quote,
    );
    let second_reply = reply(
        say("photo-followup", FAN, "图组补充：桥图在前，湖图在后。"),
        (photos.author.as_str(), "photos", PHOTO_MIDDLE),
    );
    Room {
        id: ROOM_ID,
        name: "普通消息演练场".into(),
        avatar: "练".into(),
        color: 0x587EA5,
        subtitle: "离线样例 · 正文、图文引用与消息操作".into(),
        group: true,
        pinned: true,
        messages: vec![
            Message {
                protocol_system: true,
                system: true,
                ..say(
                    "system",
                    (0, ""),
                    "取景记录演练开始 · 本会话的消息均为虚构样例",
                )
            },
            Message {
                mentions: vec![Mention {
                    user_id: FAN.0,
                    text: "@许帆".into(),
                }],
                ..say(
                    "inline",
                    YAO,
                    "请 @许帆 看取景图[Face: 14]，这是CPUI图文记录。",
                )
            },
            say("face", AN, "[Face: 201]"),
            say(
                "long",
                GUEST,
                "长正文：清晨到了北堤，雾还没散。沿着石栏往前，远处的船只只剩一个轮廓；等太阳升高，可以看见桥拱倒映在水面。\n\n午后改去湖边，绕过木栈道找一处背光的位置。把相机放低一些，旧路牌和芦苇刚好能一起入镜。\n\n文件索引保留这一段无空格编号：NorthEmbankmentPhotographyNotebookContactSheet20261219ABCDEFGHIJKLMNOPQRSTUVWX。缩窄窗口后核对长昵称和全文布局。",
            ),
            photos,
            hidden,
            recalled,
            Message {
                markdown: true,
                button_rows: vec![vec![("标记已阅".into(), String::new())]],
                reactions: vec![
                    Reaction {
                        id: "128077".into(),
                        kind: 2,
                        count: 2,
                        clicked: false,
                    },
                    Reaction {
                        id: "127881".into(),
                        kind: 2,
                        count: 1,
                        clicked: true,
                    },
                ],
                ..say(
                    "markdown",
                    ME,
                    "# 取景清单\n\n- 校对桥名\n- 核对湖边插图\n\n```text\nbridge → lake\n```",
                )
            },
            reply(
                say(
                    "missing-reply",
                    FAN,
                    "缺失引用对照：旧草图没有收录，定位应在最早记录处结束。",
                ),
                (YAO.1, "missing", "[原记录不在演示历史中]"),
            ),
            reply(
                say(
                    "older-reply",
                    AN,
                    "旧页引用对照：这条可以翻到较早的取景记录。",
                ),
                (YAO.1, "older-note", OLDER_NOTE),
            ),
            second_reply,
            photo_reply,
            say("link", ME, format!("链接对照（只看确认，点取消）：{URL}")),
            say(
                "repeat-hint",
                AN,
                "纯图加一对照：右键下一条只有两张缩略图的消息，选择「+1」。演示会先补两个原图，再向当前会话追加一条本地消息。",
            ),
            Message {
                images: vec![Sample::RepeatBridge.picture(), Sample::RepeatLake.picture()],
                ..say("repeat-pictures", AN, "")
            },
        ],
        ..Default::default()
    }
}

pub fn older_messages() -> Vec<Message> {
    vec![say("older-note", YAO, OLDER_NOTE)]
}

pub fn incoming() -> Message {
    Message {
        remote_id: String::new(),
        ..say("incoming", FAN, "我再核对一下两张图的排序。")
    }
}
