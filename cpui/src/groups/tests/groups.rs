use super::{ChatGroup, Filter, Groups, Room};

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
    assert_eq!(groups.visible(1, &rooms, "", false), [2, 0, 3]);
    assert_eq!(groups.visible(1, &rooms, " art ", false), [0]);
    assert_eq!(groups.visible(1, &rooms, "-8", false), [0]);
    assert_eq!(groups.unread(1, &rooms, custom), 3);
    groups.count_messages = true;
    assert_eq!(groups.unread(1, &rooms, custom), 10);
    groups.mute_all = true;
    assert_eq!(groups.unread(1, &rooms, custom), 7);
    groups.count_messages = false;
    assert_eq!(groups.unread(1, &rooms, custom), 2);
    assert_eq!(groups.visible(1, &rooms, "art", true), [0]);
    groups.hide_chat_group_sidebar = true;
    assert_eq!(groups.visible(1, &rooms, "art", true), [0, 4]);
}
