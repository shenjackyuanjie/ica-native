use super::super::layout::relation_node_by_id;
use super::super::{RelationAction, RelationProgress};
use crate::App;
use crate::bridge::Bridge;
use crate::ica::{BridgeEvent, IcaCommand};
use crate::model::Chat;
use serde_json::{Value, json};
use std::collections::HashSet;
use tokio::sync::mpsc::UnboundedReceiver;

const GROUPS_ACCOUNT_1: i64 = 15;

fn inject(app: &mut App, account: usize, name: &str, data: Value) {
    app.chat
        .bridge
        .as_ref()
        .unwrap()
        .inject(BridgeEvent::from_protocol(account.to_string(), name, data));
    cpui::doctest::update(|control| cpui::App::update(app, control));
}

fn fixture() -> (App, Vec<UnboundedReceiver<IcaCommand>>) {
    let (bridge, mut commands) = Bridge::simulated(2);
    let mut app = App {
        chat: Chat::new(Some(bridge)),
        ..Default::default()
    };
    let rooms_1: Vec<Value> = (0..GROUPS_ACCOUNT_1)
        .map(|offset| {
            let room_id = -7 - offset;
            json!({"roomId":room_id,"roomName":format!("群{}", room_id.abs()),"priority":1,"index":0,"utime":1,"unreadCount":0,"lastMessage":{}})
        })
        .collect();
    for account in [1, 2] {
        inject(
            &mut app,
            account,
            "onlineData",
            json!([{"uin":10+account,"online":true}]),
        );
        let rooms = if account == 1 {
            json!([rooms_1])
        } else {
            json!([[{"roomId":-7,"roomName":"账户二群","priority":1,"index":0,"utime":1,"unreadCount":0,"lastMessage":{}}]])
        };
        inject(&mut app, account, "setAllRooms", rooms);
    }
    for rx in &mut commands {
        while rx.try_recv().is_ok() {}
    }
    (app, commands)
}

fn issued(rx: &mut UnboundedReceiver<IcaCommand>) -> Vec<i64> {
    let mut rooms = Vec::new();
    while let Ok(command) = rx.try_recv() {
        if let IcaCommand::FetchGroupMembers { room_id } = command {
            rooms.push(room_id);
        }
    }
    rooms
}

fn members_response(room_id: i64, members: Value) -> Value {
    json!({"roomId":room_id,"members":members})
}

#[test]
fn progress_clamps_to_total_and_keeps_zero_denominator_safe() {
    let progress = RelationProgress {
        total_groups: 5,
        loaded_groups: 9,
        ..Default::default()
    };
    let visible = progress.member_progress();
    assert_eq!(visible.loaded, 5);
    assert_eq!(visible.total, 5);
    assert!((visible.ratio - 1.0).abs() < f32::EPSILON);
    let empty = RelationProgress::default().member_progress();
    assert_eq!((empty.loaded, empty.total, empty.ratio), (0, 0, 0.0));
}

#[test]
fn load_all_caps_concurrency_tracks_progress_and_rebuilds_each_twelve_groups() {
    let (mut app, mut rx) = fixture();
    app.chat.relation.active = true;
    crate::features::relation::tick(&mut app.chat);
    assert_eq!(app.chat.relation.account, Some(1));
    let graph = &app.chat.relation.state.graph;
    assert_eq!(graph.total_group_count, 15);
    let first = relation_node_by_id(graph, "g:7").expect("群节点按清理后的名称建立");
    assert_eq!(first.name, "群7");
    assert!(relation_node_by_id(graph, "g:7").is_some());
    assert!(
        graph
            .nodes
            .iter()
            .all(|node| !node.name.starts_with("[1] "))
    );
    assert_eq!(app.chat.relation.progress.pending_groups, 15);

    crate::features::relation::apply_action(&mut app.chat, RelationAction::LoadGroups(None));
    assert!(app.chat.relation.state.load_all_active);
    assert_eq!(app.chat.relation.progress.loading_groups, 12);
    assert_eq!(app.chat.relation.progress.pending_groups, 3);
    let initial = issued(&mut rx[0]);
    assert_eq!(initial.len(), 12);
    assert!(rx[1].try_recv().is_err(), "只读取当前绑定账号的群");

    let first_group = initial[0];
    inject(
        &mut app,
        1,
        "groupMembersResponse",
        members_response(
            first_group,
            json!([
                {"user_id":11,"nickname":"我"},
                {"user_id":77,"nickname":"成员77","role":"admin"}
            ]),
        ),
    );
    let refill = issued(&mut rx[0]);
    assert_eq!(refill.len(), 1, "响应后释放槽位继续补下一个群");
    assert_eq!(app.chat.relation.progress.loaded_groups, 1);
    assert_eq!(app.chat.relation.progress.loading_groups, 12);
    assert!(
        relation_node_by_id(&app.chat.relation.state.graph, "u:77").is_none(),
        "未满 12 个新加载群时先不重建图"
    );

    let mut pending_commands = refill;
    for room_id in &initial[1..] {
        inject(
            &mut app,
            1,
            "groupMembersResponse",
            members_response(*room_id, json!([{"user_id":88,"nickname":"群成员"}])),
        );
        pending_commands.extend(issued(&mut rx[0]));
    }
    let graph = &app.chat.relation.state.graph;
    let member = relation_node_by_id(graph, "u:77").expect("第 12 个群完成后重建图并带入成员");
    assert_eq!(member.role, "admin");
    assert_eq!(
        relation_node_by_id(graph, "g:7").unwrap().member_count,
        Some(2)
    );
    assert_eq!(pending_commands.len(), 3);
    let unique: HashSet<_> = pending_commands.iter().copied().collect();
    assert_eq!(unique.len(), 3);
    for room_id in pending_commands {
        inject(
            &mut app,
            1,
            "groupMembersResponse",
            members_response(room_id, json!([{"user_id":99,"nickname":"尾群成员"}])),
        );
    }
    assert_eq!(app.chat.relation.progress.loaded_groups, 15);
    assert_eq!(app.chat.relation.progress.loading_groups, 0);
    assert!(!app.chat.relation.state.load_all_active);
    assert!(relation_node_by_id(&app.chat.relation.state.graph, "u:99").is_some());
    assert!(rx[1].try_recv().is_err());
}

#[test]
fn failed_group_is_not_retried_forever_and_stop_halts_new_requests() {
    let (mut app, mut rx) = fixture();
    app.chat.relation.active = true;
    crate::features::relation::tick(&mut app.chat);
    crate::features::relation::apply_action(&mut app.chat, RelationAction::LoadGroups(Some(3)));
    let issued_batch = issued(&mut rx[0]);
    assert_eq!(issued_batch.len(), 3);
    let failed = issued_batch[0];
    inject(
        &mut app,
        1,
        "commandFailed",
        json!({"kind":"fetchGroupMembers","roomId":failed,"message":"timeout"}),
    );
    assert_eq!(app.chat.relation.progress.failed_groups, 1);
    assert!(app.chat.relation.progress.failed_error.is_some());
    assert!(issued(&mut rx[0]).is_empty(), "失败后不自动无限重发");

    // 显式新批次先继续未尝试的缺失群，不会反复自动重试失败群。
    crate::features::relation::apply_action(&mut app.chat, RelationAction::LoadGroups(Some(1)));
    assert_eq!(issued(&mut rx[0]), vec![-10]);

    // 新一批加载全部后停止：在途响应仍入缓存，但不再补充新请求。
    crate::features::relation::apply_action(&mut app.chat, RelationAction::LoadGroups(None));
    let _ = issued(&mut rx[0]);
    crate::features::relation::apply_action(&mut app.chat, RelationAction::StopLoad);
    assert!(!app.chat.relation.state.load_all_active);
    assert!(app.chat.relation.notice.contains("停止"));
    let in_flight = app.chat.relation.progress.loading_groups;
    assert!(in_flight > 0);
    // 找到仍在加载的一个群并回执。
    let loading_room = app
        .chat
        .rooms
        .iter()
        .find_map(|room| {
            if room.account == 1 && room.group {
                let state =
                    crate::directory::roster_view(&app.chat, crate::directory::Key::of(room)).state;
                (state == crate::directory::RosterState::Loading).then_some(room.remote_id)
            } else {
                None
            }
        })
        .unwrap();
    let pending_before = app.chat.relation.progress.pending_groups;
    inject(
        &mut app,
        1,
        "groupMembersResponse",
        members_response(loading_room, json!([{"user_id":66,"nickname":"已回执"}])),
    );
    assert!(issued(&mut rx[0]).is_empty(), "停止后不再补槽");
    assert_eq!(app.chat.relation.progress.pending_groups, pending_before);
    assert!(relation_node_by_id(&app.chat.relation.state.graph, "u:66").is_some());
}

fn fail_group(app: &mut App, rx: &mut UnboundedReceiver<IcaCommand>, room_id: i64) {
    let index = app
        .chat
        .rooms
        .iter()
        .position(|room| room.account == 1 && room.remote_id == room_id)
        .expect("fixture 群应存在");
    crate::directory::load_members(&mut app.chat, index, false).unwrap();
    let _ = issued(rx);
    inject(
        app,
        1,
        "commandFailed",
        json!({"kind":"fetchGroupMembers","roomId":room_id,"message":"timeout"}),
    );
}

#[test]
fn full_load_retries_failed_groups_after_a_first_wave_of_missing() {
    let (mut app, mut rx) = fixture();
    app.chat.relation.active = true;
    crate::features::relation::tick(&mut app.chat);
    // 末尾 3 个群先处于失败状态，前 12 个仍缺失：首波派发必须全是缺失群。
    for offset in 12..15 {
        fail_group(&mut app, &mut rx[0], -7 - offset);
    }
    assert!(issued(&mut rx[0]).is_empty());

    crate::features::relation::apply_action(&mut app.chat, RelationAction::LoadGroups(None));
    let first = issued(&mut rx[0]);
    let missing: HashSet<i64> = (-18..=-7).collect();
    assert_eq!(first.len(), 12);
    assert!(
        first.iter().all(|room_id| missing.contains(room_id)),
        "首波必须是缺失群: {first:?}"
    );
    let mut refill = Vec::new();
    for room_id in &first {
        inject(
            &mut app,
            1,
            "groupMembersResponse",
            members_response(*room_id, json!([{"user_id":88,"nickname":"成员"}])),
        );
        refill.extend(issued(&mut rx[0]));
    }
    let failed: HashSet<i64> = [-19, -20, -21].into_iter().collect();
    assert_eq!(refill.len(), 3, "首波全是缺失群时仍需继续重试后续失败群");
    assert!(refill.iter().all(|room_id| failed.contains(room_id)));

    for room_id in &refill {
        inject(
            &mut app,
            1,
            "commandFailed",
            json!({"kind":"fetchGroupMembers","roomId":*room_id,"message":"timeout"}),
        );
    }
    assert!(
        issued(&mut rx[0]).is_empty(),
        "本轮重试过的失败群不能自动无限重发"
    );
    assert!(!app.chat.relation.state.load_all_active);
    assert_eq!(app.chat.relation.progress.loaded_groups, 12);
    assert_eq!(app.chat.relation.progress.failed_groups, 3);
}

#[test]
fn full_load_retries_more_than_twelve_failed_groups_across_waves() {
    let (mut app, mut rx) = fixture();
    app.chat.relation.active = true;
    crate::features::relation::tick(&mut app.chat);
    for offset in 0..15 {
        fail_group(&mut app, &mut rx[0], -7 - offset);
    }
    assert!(issued(&mut rx[0]).is_empty());

    crate::features::relation::apply_action(&mut app.chat, RelationAction::LoadGroups(None));
    let first = issued(&mut rx[0]);
    assert_eq!(first.len(), 12);
    let mut all = first.clone();
    for room_id in &first {
        inject(
            &mut app,
            1,
            "commandFailed",
            json!({"kind":"fetchGroupMembers","roomId":*room_id,"message":"timeout"}),
        );
        all.extend(issued(&mut rx[0]));
    }
    let expected: HashSet<i64> = (-21..=-7).collect();
    let unique: HashSet<i64> = all.iter().copied().collect();
    assert_eq!(all.len(), 15, "超过 12 个失败群应分波各重试一次: {all:?}");
    assert_eq!(unique, expected);

    let refills: Vec<i64> = all
        .iter()
        .copied()
        .filter(|room_id| !first.contains(room_id))
        .collect();
    assert_eq!(refills.len(), 3);
    for room_id in &refills {
        inject(
            &mut app,
            1,
            "commandFailed",
            json!({"kind":"fetchGroupMembers","roomId":*room_id,"message":"timeout"}),
        );
    }
    assert!(
        issued(&mut rx[0]).is_empty(),
        "全量重试结束后失败群不能自动无限重发"
    );
    assert!(!app.chat.relation.state.load_all_active);
    assert_eq!(app.chat.relation.progress.loaded_groups, 0);
    assert_eq!(app.chat.relation.progress.failed_groups, 15);
}

#[test]
fn batched_load_prefers_missing_groups_and_rotates_through_failed_ones() {
    // 前 10 个群持续失败、后面 5 个群缺失：新批次不能反复挑前 10 个失败群饿死后续群。
    let (mut app, mut rx) = fixture();
    app.chat.relation.active = true;
    crate::features::relation::tick(&mut app.chat);
    for offset in 0..10 {
        fail_group(&mut app, &mut rx[0], -7 - offset);
    }
    assert!(issued(&mut rx[0]).is_empty());
    crate::features::relation::apply_action(&mut app.chat, RelationAction::LoadGroups(Some(10)));
    let first = issued(&mut rx[0]);
    let missing: Vec<i64> = vec![-17, -18, -19, -20, -21];
    assert_eq!(
        &first[..missing.len()],
        missing.as_slice(),
        "分批加载必须优先缺失群"
    );
    assert_eq!(first.len(), 10);
    let failed_part: HashSet<i64> = first[missing.len()..].iter().copied().collect();
    let expected_failed: HashSet<i64> = (-11..=-7).collect();
    assert_eq!(failed_part, expected_failed);

    // 全部失败时反复分批：每次只尝试本轮尚未派发的失败群，整轮结束后显式新批次才重试。
    let (mut app, mut rx) = fixture();
    app.chat.relation.active = true;
    crate::features::relation::tick(&mut app.chat);
    for offset in 0..15 {
        fail_group(&mut app, &mut rx[0], -7 - offset);
    }
    assert!(issued(&mut rx[0]).is_empty());
    crate::features::relation::apply_action(&mut app.chat, RelationAction::LoadGroups(Some(10)));
    let first: HashSet<i64> = issued(&mut rx[0]).into_iter().collect();
    let prefix: HashSet<i64> = (-16..=-7).collect();
    assert_eq!(first, prefix);
    for room_id in &first {
        inject(
            &mut app,
            1,
            "commandFailed",
            json!({"kind":"fetchGroupMembers","roomId":*room_id,"message":"timeout"}),
        );
    }
    assert!(issued(&mut rx[0]).is_empty());
    crate::features::relation::apply_action(&mut app.chat, RelationAction::LoadGroups(Some(10)));
    let second = issued(&mut rx[0]);
    let tail: Vec<i64> = vec![-17, -18, -19, -20, -21];
    assert_eq!(second, tail, "再次分批不能重复挑前 10 个失败群");
    for room_id in &second {
        inject(
            &mut app,
            1,
            "commandFailed",
            json!({"kind":"fetchGroupMembers","roomId":*room_id,"message":"timeout"}),
        );
    }
    assert!(issued(&mut rx[0]).is_empty());
    crate::features::relation::apply_action(&mut app.chat, RelationAction::LoadGroups(Some(10)));
    let retried: HashSet<i64> = issued(&mut rx[0]).into_iter().collect();
    assert_eq!(retried, prefix, "整轮尝试完后显式新批次可重新尝试失败群");
}

#[test]
fn relation_follows_selected_account_and_resets_on_disconnect() {
    let (mut app, _rx) = fixture();
    app.chat.relation.active = true;
    crate::features::relation::tick(&mut app.chat);
    assert_eq!(app.chat.relation.account, Some(1));
    assert!(relation_node_by_id(&app.chat.relation.state.graph, "u:11").is_some());

    let account_2 = app
        .chat
        .rooms
        .iter()
        .position(|room| room.account == 2)
        .unwrap();
    app.chat.selected = account_2;
    crate::features::relation::tick(&mut app.chat);
    assert_eq!(app.chat.relation.account, Some(2));
    assert_eq!(app.chat.relation.progress.total_groups, 1);
    let graph = &app.chat.relation.state.graph;
    let group = relation_node_by_id(graph, "g:7").unwrap();
    assert_eq!(group.name, "账户二群");
    assert!(
        relation_node_by_id(graph, "u:12").is_some(),
        "绑定账号自己的 QQ"
    );
    assert!(
        relation_node_by_id(graph, "u:11").is_none(),
        "另一账号身份不得混入"
    );
    assert_eq!(
        graph.nodes.iter().filter(|node| node.id == "g:7").count(),
        1
    );

    inject(&mut app, 2, "setOffline", json!([]));
    assert!(app.chat.relation.state.graph.nodes.is_empty());
    assert_eq!(app.chat.relation.progress, RelationProgress::default());
    assert!(!app.chat.relation.state.load_all_active);

    // 重连后按新缓存重新构图。
    inject(&mut app, 2, "onlineData", json!([{"uin":12,"online":true}]));
    inject(
        &mut app,
        2,
        "setAllRooms",
        json!([[{"roomId":-7,"roomName":"账户二群","priority":1,"index":0,"utime":1,"unreadCount":0,"lastMessage":{}}]]),
    );
    crate::features::relation::tick(&mut app.chat);
    assert!(relation_node_by_id(&app.chat.relation.state.graph, "g:7").is_some());
}

#[test]
fn demo_mode_shows_rooms_but_never_schedules_bridge_requests() {
    let mut app = App::default();
    app.chat.relation.active = true;
    crate::features::relation::tick(&mut app.chat);
    assert_eq!(app.chat.relation.mode, crate::model::Mode::Demo);
    assert!(!app.chat.relation.connected);
    assert!(!app.chat.relation.state.graph.nodes.is_empty());
    assert!(app.chat.relation.progress.total_groups > 0);
    crate::features::relation::apply_action(&mut app.chat, RelationAction::LoadGroups(None));
    assert!(!app.chat.relation.state.load_all_active);
    assert!(app.chat.relation.notice.contains("离线演示"));
    assert_eq!(app.chat.relation.progress.loading_groups, 0);
    assert_eq!(app.chat.relation.progress.loaded_groups, 0);
    crate::features::relation::apply_action(&mut app.chat, RelationAction::LoadGroups(Some(10)));
    assert!(app.chat.relation.notice.contains("离线演示"));
    assert_eq!(app.chat.relation.progress.loading_groups, 0);
}
