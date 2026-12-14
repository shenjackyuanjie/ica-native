use super::{
    ChatGroup, Filter, Groups, Room, clean_group_name, counts_unread, matches_query, room_name,
};
use crate::preferences::Reading;

#[test]
fn custom_filter_and_badge_share_membership_but_not_notification_threshold() {
    let mut groups = Groups::default();
    groups.apply_server(
        1,
        vec![ChatGroup {
            include_all_personal: true,
            ..ChatGroup::new("漫游", vec![-8, 9])
        }],
    );
    let rooms = [
        Room {
            account: 1,
            remote_id: -8,
            group: true,
            name: "Art".into(),
            unread: 3,
            at_all: true,
            // 协议里 priority<3 的会话就是免打扰，@ 也不能穿透。
            muted: true,
            ..Room::default()
        },
        Room {
            account: 2,
            remote_id: -8,
            group: true,
            name: "Art".into(),
            unread: 12,
            priority: 3,
            ..Room::default()
        },
        Room {
            account: 1,
            remote_id: 9,
            pinned: true,
            unread: 2,
            priority: 3,
            ..Room::default()
        },
        Room {
            account: 1,
            remote_id: 10,
            unread: 5,
            at_me: true,
            muted: true,
            ..Room::default()
        },
        Room {
            account: 1,
            remote_id: -11,
            group: true,
            name: "Art".into(),
            unread: 7,
            priority: 3,
            ..Room::default()
        },
    ];
    let custom = Filter::Custom(0);
    groups.select(1, custom);
    let reading = Reading::default();
    assert_eq!(groups.visible(1, &rooms, "", false, reading), [2, 0, 3]);
    assert_eq!(groups.visible(1, &rooms, " art ", false, reading), [0]);
    assert_eq!(groups.visible(1, &rooms, "-8", false, reading), [0]);
    assert_eq!(groups.unread(1, &rooms, custom, reading), 3);
    groups.count_messages = true;
    assert_eq!(groups.unread(1, &rooms, custom, reading), 10);
    let muted_all = Reading {
        mute_all: true,
        ..reading
    };
    assert_eq!(groups.unread(1, &rooms, custom, muted_all), 7);
    groups.count_messages = false;
    assert_eq!(groups.unread(1, &rooms, custom, muted_all), 2);
    assert_eq!(groups.visible(1, &rooms, "art", true, reading), [0]);
    groups.hide_chat_group_sidebar = true;
    assert_eq!(groups.visible(1, &rooms, "art", true, reading), [0, 4]);
}

#[test]
fn group_name_cleanup_only_strips_legacy_emote_codes() {
    assert_eq!(clean_group_name("技术<%0>交流"), "技术交流");
    assert_eq!(clean_group_name("<&1><$2><%3>群"), "群");
    assert_eq!(clean_group_name("真实😀emoji"), "真实😀emoji");
    assert_eq!(clean_group_name("普通<文本>"), "普通<文本>");
    // 旧代码长度上限 4，超出的尖括号内容按普通文本保留。
    assert_eq!(clean_group_name("<%12345>"), "<%12345>");
}

#[test]
fn room_name_keeps_source_and_search_matches_both_forms() {
    let room = Room {
        name: "技术<%0>交流".into(),
        remote_id: -88,
        group: true,
        ..Room::default()
    };
    assert_eq!(room_name(&room, false), "技术<%0>交流");
    assert_eq!(room_name(&room, true), "技术交流");
    assert!(matches_query(&room, "技术交流", true));
    assert!(matches_query(&room, "<%0>", true));
    assert!(!matches_query(&room, "技术交流", false));
    assert_eq!(room.name, "技术<%0>交流");

    // 私聊昵称不是群名，即使带尖括号也原样显示与检索。
    let private = Room {
        name: "讨<%0>论".into(),
        ..Room::default()
    };
    assert_eq!(room_name(&private, true), "讨<%0>论");
    assert!(!matches_query(&private, "讨论", true));

    // 整名都是旧表情代码时不能显示为空。
    let blank = Room {
        name: "<%0>".into(),
        group: true,
        ..Room::default()
    };
    assert_eq!(room_name(&blank, true), "<%0>");
}

#[test]
fn notify_threshold_gates_badges_but_keeps_mention_exceptions() {
    let reading = Reading::default();
    let normal = Room {
        unread: 1,
        priority: 3,
        ..Room::default()
    };
    let below = Room {
        unread: 1,
        priority: 2,
        muted: true,
        ..Room::default()
    };
    let mentioned = Room {
        unread: 1,
        priority: 1,
        at_me: true,
        muted: true,
        ..Room::default()
    };
    let hidden = Room {
        unread: 1,
        priority: 3,
        hidden: true,
        ..Room::default()
    };
    assert!(counts_unread(&normal, reading));
    // @ 例外仍计入分组，免打扰只限制提醒路径。
    assert!(counts_unread(&mentioned, reading));
    assert!(!counts_unread(&below, reading));
    assert!(!counts_unread(&hidden, reading));

    // 门槛升到 4：priority 3 的普通会话不再计入，@我 与 @全体 仍可加成。
    let raised = Reading {
        notify_level: 4,
        ..reading
    };
    let quiet_group = Room {
        unread: 1,
        priority: 3,
        group: true,
        at_all: true,
        ..Room::default()
    };
    assert!(!counts_unread(&normal, raised));
    assert!(counts_unread(&mentioned, raised));
    assert!(counts_unread(&quiet_group, raised));
    let no_all = Reading {
        mute_all: true,
        ..raised
    };
    assert!(!counts_unread(&quiet_group, no_all));
}

#[test]
fn priority_sorting_keeps_pinned_rooms_on_time_order() {
    let rooms = [
        Room {
            account: 1,
            remote_id: 1,
            name: "置顶旧".into(),
            pinned: true,
            priority: 5,
            activity_ms: 10,
            ..Room::default()
        },
        Room {
            account: 1,
            remote_id: 2,
            name: "置顶新".into(),
            pinned: true,
            priority: 1,
            activity_ms: 20,
            ..Room::default()
        },
        Room {
            account: 1,
            remote_id: 3,
            name: "低".into(),
            priority: 1,
            activity_ms: 40,
            ..Room::default()
        },
        Room {
            account: 1,
            remote_id: 4,
            name: "高".into(),
            priority: 5,
            activity_ms: 30,
            ..Room::default()
        },
    ];
    let groups = Groups::default();
    let sorted = Reading {
        sort_priority: true,
        ..Reading::default()
    };
    // 置顶组只按时间；非置顶组按通知级别，同级别仍按时间。
    assert_eq!(groups.visible(1, &rooms, "", false, sorted), [1, 0, 3, 2]);
    assert_eq!(
        groups.visible(1, &rooms, "", false, Reading::default()),
        [1, 0, 2, 3]
    );
}
