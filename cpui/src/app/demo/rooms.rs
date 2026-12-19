//! 「邮局」系列：用同一个搜索词找到通知、未读和清理范围的对照，互不影响原故事。

use chrono::TimeDelta;

use crate::model::{Message, Room};

fn group(id: i64, name: &str, text: &str, mode: u8, unread: usize) -> Room {
    Room {
        id,
        name: format!("邮局·{name}"),
        subtitle: "街角邮局 · 寄送与回执".into(),
        avatar: "邮".into(),
        color: 0x4975A6,
        group: true,
        notify_mode: mode,
        muted: mode != 1,
        unread,
        messages: vec![Message {
            sender_id: 10008,
            author: "松子".into(),
            avatar: "松".into(),
            color: 0x559764,
            text: text.into(),
            ..Message::default()
        }],
        ..Room::default()
    }
}

pub fn scenes() -> [(Room, TimeDelta); 6] {
    // ID 独立于原故事（1–10）；活动年龄相对本次启动，与系统日历日期无关。
    let recent = TimeDelta::zero();
    let week = TimeDelta::days(8);
    let month = TimeDelta::days(31);
    [
        (
            group(11, "大厅", "这一批明信片已经盖好邮戳。", 1, 1_002),
            recent,
        ),
        (
            Room {
                pinned: true,
                ..group(12, "失物", "捡到一只空信封，先收在抽屉里。", 2, 7)
            },
            month,
        ),
        (
            Room {
                at_me: true,
                ..group(
                    13,
                    "值班",
                    "<IcaAt qq=10001>@我</IcaAt> 帮忙核对一下邮袋标签。",
                    2,
                    125,
                )
            },
            recent,
        ),
        (
            Room {
                at_all: true,
                ..group(
                    14,
                    "公告",
                    "<IcaAt qq=1>@全体</IcaAt> 周六下午提前半小时打烊。",
                    2,
                    2,
                )
            },
            recent,
        ),
        (
            group(15, "旧批次", "上一批的邮袋编号已经登记。", 3, 5),
            week,
        ),
        (group(16, "旧回执", "这叠回执已经归档。", 4, 3), month),
    ]
}
