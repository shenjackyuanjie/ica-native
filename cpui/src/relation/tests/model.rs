use super::super::layout::relation_node_by_id;
use super::super::model::*;
use std::collections::HashMap;

fn room(group: bool, remote_id: i64, name: &str) -> RelationRoom {
    RelationRoom {
        group,
        remote_id,
        name: name.into(),
    }
}

fn member(user_id: i64, name: &str, role: &str) -> RelationMember {
    RelationMember {
        user_id,
        name: name.into(),
        role: role.into(),
    }
}

#[test]
fn builder_classifies_members_dedups_links_and_skips_unloaded_groups_when_disabled() {
    let rooms = vec![
        room(false, 11, "好友A"),
        room(false, 22, ""),
        room(true, -100, "群一"),
        room(true, -200, "群二"),
        room(true, -300, ""),
    ];
    let mut members = HashMap::new();
    members.insert(
        -100,
        vec![
            member(999, "我", ""),
            member(11, "好友A群名片", "owner"),
            member(33, "路人甲", "admin"),
            member(44, "熟人", ""),
        ],
    );
    members.insert(
        -200,
        vec![member(44, "熟人二", ""), member(55, "仅群乙", "")],
    );
    let graph = RelationGraphBuilder::build(Some(999), &rooms, &members, true);
    let get = |id: &str| relation_node_by_id(&graph, id).unwrap();
    assert_eq!(get("u:999").kind, RelationNodeKind::SelfUser);
    assert_eq!(get("u:999").name, "我");
    assert_eq!(get("u:11").kind, RelationNodeKind::Friend);
    assert_eq!(get("u:11").name, "好友A");
    assert_eq!(get("u:11").role, "owner");
    assert_eq!(get("u:22").name, "22");
    assert_eq!(get("u:33").kind, RelationNodeKind::Stranger);
    assert_eq!(get("u:33").common_group_count, 1);
    assert_eq!(get("u:44").kind, RelationNodeKind::Acquaintance);
    assert_eq!(get("u:44").common_group_count, 2);
    assert_eq!(get("u:44").value, 2);
    assert_eq!(get("u:55").kind, RelationNodeKind::Stranger);
    assert_eq!(get("g:100").member_count, Some(4));
    assert_eq!(get("g:200").member_count, Some(2));
    assert_eq!(get("g:300").name, "300");
    assert_eq!(get("g:300").member_count, None);
    assert_eq!(graph.nodes.len(), 9);
    assert_eq!(graph.links.len(), 10);
    assert_eq!(graph.node_counts.friend, 2);
    assert_eq!(graph.node_counts.acquaintance, 1);
    assert_eq!(graph.node_counts.stranger, 2);
    assert_eq!(graph.node_counts.group, 3);
    assert_eq!(graph.loaded_group_count, 2);
    assert_eq!(graph.total_group_count, 3);

    let filtered = RelationGraphBuilder::build(Some(999), &rooms, &members, false);
    assert!(relation_node_by_id(&filtered, "g:300").is_none());
    assert_eq!(filtered.nodes.len(), 8);
    assert_eq!(filtered.links.len(), 9);
    assert_eq!(filtered.total_group_count, 3);
}

#[test]
fn group_color_darkens_with_member_count_and_unknown_uses_base_red() {
    assert_eq!(relation_group_color(None), Rgb8::new(231, 76, 60));
    let small = relation_group_color(Some(5));
    let large = relation_group_color(Some(10_000));
    let capped = relation_group_color(Some(500_000));
    assert!(small.r > large.r && small.g > large.g && small.b > large.b);
    assert_eq!(capped, relation_group_color(Some(50_000)));
}
