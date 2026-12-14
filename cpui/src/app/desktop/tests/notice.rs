use serde_json::json;

use crate::app::desktop::notice::{
    Moment, Notice, Words, body, clip, draft, open_notice, should_notify,
};
use crate::app::desktop::refresh;
use crate::app::desktop::tests::room;
use crate::ica::BridgeEvent;
use crate::model::{Chat, Message, Picture};

/// 一条原始 addMessage 事件：`bridge_key` 是账号槽位，`uin` 是连接确认的登录身份。
fn incoming(bridge_key: &str, room: i64, message_id: &str) -> BridgeEvent {
    BridgeEvent::from_protocol(
        bridge_key,
        "addMessage",
        json!({
            "roomId": room,
            "message": {
                "_id": message_id,
                "senderId": 123,
                "username": "张三",
                "content": "晚上好"
            }
        }),
    )
}

/// 只在槽位 0 里放一个群，最后一条消息正是事件里的那条来信。
fn chat_with_incoming() -> Chat {
    let mut chat = Chat::connecting();
    chat.preferences.reading.show_unread_badge = true;
    let mut group = room(7, 0, 1, 3, false, 0);
    group.remote_id = -100;
    group.messages.push(Message {
        id: 41,
        remote_id: "m1".into(),
        author: "张三".into(),
        text: "晚上好".into(),
        ..Message::default()
    });
    chat.rooms = vec![group];
    chat
}

fn words() -> Words {
    Words {
        group: "群聊",
        direct: "私聊",
        image: "[图片]",
        images_suffix: "张图片",
        file: "[文件]",
    }
}

/// 提醒门槛（免打扰、夜间、范围与级别）由 preferences::alerts 决定；
/// 锁定一律不弹；平时只放过前台正盯着该会话的情况，后台或别的会话都要弹。
#[test]
fn notices_skip_only_the_room_the_user_is_watching_in_front() {
    let at = |locked, allowed, foreground, same_room| Moment {
        locked,
        allowed,
        foreground,
        same_room,
    };
    assert!(should_notify(at(false, true, false, true)));
    assert!(should_notify(at(false, true, true, false)));
    assert!(!should_notify(at(false, true, true, true)));
    assert!(!should_notify(at(false, false, false, true)));
    assert!(!should_notify(at(false, false, true, false)));
    // 锁定后无论门槛、前后台与会话是否相同都不弹。
    assert!(!should_notify(at(true, true, false, true)));
    assert!(!should_notify(at(true, true, true, false)));
    assert!(!should_notify(at(true, true, true, true)));
}

/// 正文沿用列表预览的规则：群聊带发言人、隐藏预览只报会话类型、图片与文件给占位。
#[test]
fn notice_body_follows_preview_privacy_and_placeholders() {
    let words = words();
    let message = Message {
        author: "张三".into(),
        text: "晚上好\n第二行".into(),
        ..Message::default()
    };
    assert_eq!(
        body(true, "张三", &message, false, &words),
        "张三：晚上好 第二行"
    );
    assert_eq!(
        body(false, "张三", &message, false, &words),
        "晚上好 第二行"
    );
    assert_eq!(body(true, "张三", &message, true, &words), "群聊");
    assert_eq!(body(false, "张三", &message, true, &words), "私聊");
    let long_name = "名".repeat(20);
    assert!(
        body(true, &long_name, &message, false, &words)
            .starts_with(&format!("{}…：", "名".repeat(12)))
    );
    let photos = Message {
        images: vec![Picture::default(); 2],
        text: "看这个".into(),
        ..Message::default()
    };
    assert_eq!(body(false, "", &photos, false, &words), "[2 张图片] 看这个");
    let photo = Message {
        images: vec![Picture::default()],
        text: "看这个".into(),
        ..Message::default()
    };
    assert_eq!(body(false, "", &photo, false, &words), "[图片] 看这个");
    let attachment = Message {
        file: Some("报告.pdf".into()),
        text: "请查收".into(),
        ..Message::default()
    };
    assert_eq!(
        body(false, "", &attachment, false, &words),
        "[文件] 报告.pdf 请查收"
    );
    // 超级表情整串是协议标记，通知只显示表情名，不把标记原文弹出去。
    let marker = "[QLottie: 33,358]";
    let face = Message {
        text: marker.into(),
        ..Message::default()
    };
    let summary = body(false, "", &face, false, &words);
    let expected = crate::chat::superface::preview(marker).expect("整串标记应解析为超级表情");
    assert_eq!(summary, expected);
    assert!(!summary.contains("QLottie"));
}

/// 标题与正文按字符截断并加省略号，未超限时原样保留。
#[test]
fn notice_text_clips_overlong_titles_and_bodies() {
    assert_eq!(clip("短标题", 28), "短标题");
    let long = "长".repeat(30);
    assert_eq!(clip(&long, 28), format!("{}…", "长".repeat(28)));
}

/// 点通知按身份三元组恢复会话：UIN 对不上、会话不属于该账号或已被移除都静默丢弃。
#[test]
fn notice_click_restores_only_the_matching_account_room_and_login_identity() {
    let mut chat = Chat::connecting();
    chat.rooms = vec![room(7, 0, 1, 3, false, 0), room(8, 1, 0, 3, false, 0)];
    // 先停在另一个会话上，才看得出通知有没有切过去。
    chat.selected = 1;
    chat.shell.list_open = true;
    let untouched = |chat: &Chat| chat.selected == 1 && chat.shell.list_open;
    let valid = Notice {
        account: 0,
        uin: 10001,
        room: 7,
    };
    // 登录身份已换：上一任的通知不能落到新身份上。
    open_notice(
        &mut chat,
        Notice {
            uin: 99999,
            ..valid
        },
    );
    assert!(untouched(&chat));
    // 会话属于别的账号：不跨账号选中。
    open_notice(&mut chat, Notice { room: 8, ..valid });
    assert!(untouched(&chat));
    // 会话已被移除：静默丢弃。
    open_notice(&mut chat, Notice { room: 404, ..valid });
    assert!(untouched(&chat));
    // 三项都对上才切过去，并退出窄屏列表。
    open_notice(&mut chat, valid);
    assert_eq!(chat.selected, 0);
    assert!(!chat.shell.list_open);
}

/// 上锁即清空气泡相关的点选、未读、签名与托盘摘要；锁定时 refresh 不重建，解锁后按正常门槛恢复。
#[test]
fn lock_clears_tray_summary_and_unlock_rebuilds_it() {
    let mut chat = chat_with_incoming();
    refresh(&mut chat);
    assert_eq!(chat.desktop.snapshot.rooms.len(), 1);
    assert!(chat.desktop.unread > 0);
    chat.desktop.pending = Some(7);
    chat.desktop.pending_notice = Some(Notice {
        account: 0,
        uin: 10001,
        room: 7,
    });
    chat.desktop.set_locked(true);
    assert!(chat.desktop.snapshot.rooms.is_empty());
    assert!(chat.desktop.signature.is_empty());
    assert_eq!(chat.desktop.unread, 0);
    assert!(chat.desktop.pending.is_none() && chat.desktop.pending_notice.is_none());
    // 锁定期间来了新消息：不弹通知，refresh 也不把摘要写回托盘。
    chat.rooms[0].unread = 5;
    chat.rooms[0].messages.push(Message {
        id: 42,
        remote_id: "m2".into(),
        author: "张三".into(),
        text: "锁屏后的消息".into(),
        ..Message::default()
    });
    let event = incoming("0", -100, "m2");
    assert!(draft(&mut chat, 10001, &event, 12).is_none());
    refresh(&mut chat);
    assert!(chat.desktop.snapshot.rooms.is_empty());
    assert!(chat.desktop.signature.is_empty());
    assert_eq!(chat.desktop.unread, 0);
    // 解锁后下一帧按正常门槛重建摘要。
    chat.desktop.set_locked(false);
    refresh(&mut chat);
    assert_eq!(chat.desktop.snapshot.rooms.len(), 1);
    assert!(chat.desktop.snapshot.total > 0 && chat.desktop.unread > 0);
}

/// 来信按事件自己的账号槽位认房间：同 UIN 的另一条连接、或槽位身份已不匹配，都不能混进通知流程。
#[test]
fn incoming_matches_the_event_account_slot_and_confirmed_uin() {
    let mut chat = chat_with_incoming();
    // 槽位 1 没连着这个 UIN：即便 UIN 相同、房间号相同也不能按 UIN 逆查到槽位 0 的房间。
    assert!(draft(&mut chat, 10001, &incoming("1", -100, "m1"), 12).is_none());
    assert!(chat.desktop.notified.is_empty());
    // 槽位对但 UIN 对不上：身份已换，丢弃。
    assert!(draft(&mut chat, 99999, &incoming("0", -100, "m1"), 12).is_none());
    assert!(chat.desktop.notified.is_empty());
    // 槽位、UIN、房间与消息都对上才进入门槛判断（默认关闭提醒，所以这里不产出通知文本）。
    assert!(draft(&mut chat, 10001, &incoming("0", -100, "m1"), 12).is_none());
    assert_eq!(chat.desktop.notified.get(&7), Some(&41));
    // 同一消息的重放不再提醒。
    chat.desktop.notified.insert(7, 41);
    assert!(draft(&mut chat, 10001, &incoming("0", -100, "m1"), 12).is_none());
}
