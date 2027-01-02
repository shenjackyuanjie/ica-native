use super::{Tab, archive, roam};
use crate::App;
use crate::bridge::Bridge;
use crate::ica::{BridgeEvent, IcaCommand};
use crate::model::{Chat, Message, Room};
use chrono::{Local, TimeZone};
use cpui::{Key, Shortcut};
use cpui_test::{Harness, Role, Setup};
use serde_json::json;

#[test]
fn continuous_seek_passes_multiple_batches_and_stops_on_the_target_page() {
    let mut app = App::default();
    let index = app.chat.rooms.iter().position(|r| r.id == 4).unwrap();
    app.chat.select(index);
    // 在离线长会话的第十七页取一个真实目标，不预加载到待测窗口。
    let mut archive = crate::app::demo::rooms().remove(index);
    for _ in 0..17 {
        crate::app::demo::load_older(&mut archive);
    }
    let target = &archive.messages[0];
    super::seek::start(&mut app.chat, index, super::seek::Target::Local(target.id));
    let mut h = Harness::with(Setup::new().size(960, 680), app);
    h.settle();
    h.click(Role::Button, "继续定位");
    h.settle();
    assert!(h.app.chat.room().messages[0].id > target.id);
    h.click(Role::Button, "一直定位");
    h.settle();
    assert_eq!(h.app.chat.room().messages[0].id, target.id);
    assert!(h.app.chat.room().lookup.seek.is_none());
    h.get(Role::Label, &target.text);
}

#[test]
fn search_locates_loaded_messages_across_resizes_without_sending_the_draft() {
    let mut chat = Chat::connecting();
    chat.rooms.push(Room {
        id: 7,
        name: "读书会".into(),
        has_older: true,
        messages: (1..=200)
            .map(|id| Message {
                id,
                text: if id == 15 {
                    "ABC 早期记录".into()
                } else {
                    format!("消息 {id}")
                },
                file: (id == 130).then(|| "abc.txt".into()),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    });
    chat.room_mut().draft.text = "留在草稿".into();
    let mut h = Harness::with(
        Setup::new().size(1080, 700),
        App {
            chat,
            ..Default::default()
        },
    );
    h.shortcut(Shortcut::command('f'));
    h.type_text("abc");
    h.settle();
    let visible = |h: &Harness<App>, label: &str| {
        let (_, y) = h.get(Role::Label, label).center();
        assert!(
            (h.get(Role::Button, "下一条匹配").center().1
                ..h.only(Role::MultilineTextInput).rect().y)
                .contains(&y)
        );
    };
    visible(&h, "abc.txt");
    h.key(Key::Enter);
    h.settle();
    visible(&h, "ABC 早期记录");

    h.resize(380, 620);
    h.click(Role::Button, "下一条匹配");
    h.settle();
    visible(&h, "abc.txt");
    h.click(Role::Button, "上一条匹配");
    h.settle();
    visible(&h, "ABC 早期记录");
    h.click(Role::Button, "关闭搜索");
    h.settle();
    assert!(h.find(Role::Button, "下一条匹配").is_none());
    assert_eq!(h.app.chat.room().messages.len(), 200);
    assert_eq!(h.app.chat.room().draft.text, "留在草稿");
}

#[test]
fn search_does_not_follow_duplicate_message_ids_across_rooms_or_survive_redaction() {
    let mut chat = Chat::connecting();
    for id in [1, 2] {
        chat.rooms.push(Room {
            id,
            name: format!("会话 {id}"),
            messages: vec![Message {
                id: 10,
                text: "候选记录".into(),
                ..Default::default()
            }],
            ..Default::default()
        });
    }
    let mut h = Harness::with(
        Setup::new().size(920, 640),
        App {
            chat,
            ..Default::default()
        },
    );
    h.click(Role::Button, "搜索聊天记录");
    h.type_text("候选");
    h.settle();
    h.get(Role::Label, "1 / 1");
    h.click(Role::Button, "会话 2");
    h.settle();
    assert!(h.find(Role::Button, "下一条匹配").is_none());

    let room = &mut h.app.chat.rooms[0];
    room.messages[0].system = true;
    room.messages[0].text = "消息已隐藏".into();
    room.lookup.invalidate();
    h.click(Role::Button, "会话 1");
    h.settle();
    h.get(Role::Label, "无匹配");
}

#[test]
fn roam_and_batch_dispatch_commands_stop_and_respect_account_isolation() {
    let (bridge, mut cmds) = Bridge::simulated(2);
    let mut chat = Chat::new(Some(bridge));
    for (acc, uin) in [(1usize, 1001i64), (2usize, 2002i64)] {
        let b = chat.bridge.as_mut().unwrap();
        b.inject(BridgeEvent::from_protocol(
            acc.to_string(),
            "onlineData",
            json!([{"uin": uin, "online": true}]),
        ));
        b.inject(BridgeEvent::from_protocol(
            acc.to_string(),
            "setAllRooms",
            json!([[{
                "roomId": -88,
                "roomName": format!("群 {acc}"),
                "index": 0,
                "unreadCount": 0,
                "priority": 3,
                "utime": 1000 * acc as i64,
                "lastMessage": {}
            }]]),
        ));
    }
    let mut b = chat.bridge.take().unwrap();
    b.poll(
        &mut chat.rooms,
        &mut chat.selected,
        &mut chat.status,
        &mut chat.groups,
    );
    chat.bridge = Some(b);
    chat.route_updates();
    while cmds[0].try_recv().is_ok() {}
    while cmds[1].try_recv().is_ok() {}

    let acc1_idx = chat.rooms.iter().position(|r| r.account == 1).unwrap();
    roam::start_single(&mut chat, acc1_idx);
    assert!(matches!(
        cmds[0].try_recv().unwrap(),
        IcaCommand::FetchLatestHistory { room_id: -88, .. }
    ));
    assert!(cmds[1].try_recv().is_err());

    roam::on_event(
        &mut chat,
        2002,
        &BridgeEvent::from_protocol("2", "closeLoading", json!(null)),
    );
    assert!(chat.rooms[acc1_idx].lookup.roam.fetching());

    roam::stop_single(&mut chat, acc1_idx);
    assert!(matches!(
        cmds[0].try_recv().unwrap(),
        IcaCommand::StopFetchingHistory
    ));
    assert!(matches!(
        chat.rooms[acc1_idx].lookup.roam.status,
        roam::RoamStatus::Stopped { .. }
    ));

    roam::select_recent(&mut chat, acc1_idx, 5);
    assert_eq!(chat.rooms[acc1_idx].lookup.batch.selected.len(), 1);
    roam::start_batch(&mut chat, acc1_idx);
    assert!(matches!(
        cmds[0].try_recv().unwrap(),
        IcaCommand::FetchLatestHistory { room_id: -88, .. }
    ));
    roam::on_event(
        &mut chat,
        1001,
        &BridgeEvent::from_protocol("1", "closeLoading", json!(null)),
    );
    assert!(!chat.rooms[acc1_idx].lookup.batch.running);
    assert_eq!(chat.rooms[acc1_idx].lookup.batch.completed_count(), 1);
}

#[test]
fn archive_global_and_sender_search_jump_and_respect_redaction() {
    let ts_jan = Local
        .with_ymd_and_hms(2026, 1, 10, 10, 0, 0)
        .unwrap()
        .timestamp_millis();
    let ts_feb = Local
        .with_ymd_and_hms(2026, 2, 10, 10, 0, 0)
        .unwrap()
        .timestamp_millis();

    let mut chat = Chat::connecting();
    chat.rooms.push(Room {
        id: 1,
        remote_id: -10,
        account: 0,
        name: "主群".into(),
        group: true,
        messages: vec![Message {
            id: 11,
            remote_id: "r11".into(),
            sender_id: 5001,
            author: "张三".into(),
            timestamp_ms: ts_jan,
            text: "一月总结报告".into(),
            ..Default::default()
        }],
        ..Default::default()
    });
    chat.rooms.push(Room {
        id: 2,
        remote_id: -20,
        account: 0,
        name: "二群".into(),
        group: true,
        messages: vec![Message {
            id: 22,
            remote_id: "r22".into(),
            sender_id: 5002,
            author: "李四".into(),
            timestamp_ms: ts_feb,
            text: "二月总结报告 <IcaAt qq=23>@演示成员</IcaAt>".into(),
            ..Default::default()
        }],
        ..Default::default()
    });

    chat.rooms[0].lookup.archive.form.keyword = "总结".into();
    chat.rooms[0].lookup.archive.form.start = "2026-01-01".into();
    chat.rooms[0].lookup.archive.form.end = "2026-01-31".into();
    archive::request(&mut chat, 0, Tab::Room, false);
    assert_eq!(chat.rooms[0].lookup.archive.results.len(), 1);
    assert_eq!(chat.rooms[0].lookup.archive.results[0].remote_msg_id, "r11");

    chat.rooms[0].lookup.global.form.keyword = "二月".into();
    archive::request(&mut chat, 0, Tab::Global, false);
    assert_eq!(chat.rooms[0].lookup.global.results.len(), 1);
    let hit = chat.rooms[0].lookup.global.results[0].clone();
    assert_eq!(hit.summary.text, "二月总结报告 @演示成员");
    assert_eq!(
        &hit.summary.text[hit.summary.emphasis.clone().unwrap()],
        "二月"
    );
    assert_eq!(archive::jump_to_hit(&mut chat, &hit, false), Some(1));
    assert_eq!(chat.selected, 1);

    chat.rooms[0].lookup.sender_filter.scope = archive::SenderScope::AllRooms;
    chat.rooms[0].lookup.sender_filter.query = "5002".into();
    archive::request(&mut chat, 0, Tab::Sender, false);
    assert_eq!(chat.rooms[0].lookup.sender.results.len(), 1);
    super::on_removed(&mut chat, 0, None, &["r22".into()]);
    assert!(chat.rooms[0].lookup.global.results.is_empty());
    assert!(chat.rooms[0].lookup.sender.results.is_empty());
    super::on_revealed(&mut chat, 0, Some(-20), "r22");
    assert_eq!(chat.rooms[0].lookup.global.results[0].remote_msg_id, "r22");
    assert_eq!(chat.rooms[0].lookup.sender.results[0].remote_msg_id, "r22");
}

fn live_search(cursor: bool) -> (Chat, tokio::sync::mpsc::UnboundedReceiver<IcaCommand>) {
    let (mut bridge, mut commands) = Bridge::simulated(1);
    bridge.inject(BridgeEvent::from_protocol(
        "1",
        "authSucceed",
        json!([{"searchCursor": cursor}]),
    ));
    bridge.inject(BridgeEvent::from_protocol(
        "1",
        "onlineData",
        json!([{"uin": 1001, "online": true}]),
    ));
    let mut chat = Chat::connecting();
    bridge.poll(
        &mut chat.rooms,
        &mut chat.selected,
        &mut chat.status,
        &mut chat.groups,
    );
    chat.rooms.clear();
    chat.bridge = Some(bridge);
    chat.open_room(1, -10, "测试".into()).unwrap();
    let mut commands = commands.remove(0);
    while commands.try_recv().is_ok() {}
    (chat, commands)
}

fn search_response(
    request: &crate::ica::SearchRequest,
    messages: serde_json::Value,
) -> BridgeEvent {
    BridgeEvent::from_protocol(
        "1",
        "searchMessagesResponse",
        json!({
            "requestId": request.request_id, "roomId": request.room_id, "offset": request.offset,
            "keyword": request.keyword, "senderId": request.sender_id, "messages": messages,
        }),
    )
}

#[test]
fn sidebar_opens_global_search_on_the_selected_account() {
    let mut h = Harness::with(Setup::new().size(1080, 740), App::default());
    let key = (h.app.chat.room().account, h.app.chat.room().id);
    h.click(Role::Button, "会话管理");
    h.settle();
    h.click(Role::MenuItem, "全局搜索聊天记录");
    assert_eq!(h.app.chat.room().lookup.tab, Tab::Global);
    assert!(h.app.chat.windows.searches.values().any(|&v| v == key));
}

struct SearchWindow(Chat);

impl cpui::App for SearchWindow {
    fn ui(&mut self, ui: &mut cpui::Ui<'_>) {
        super::show_window(ui, &mut self.0, (0, 1));
    }
}

#[test]
fn global_search_switches_room_types_without_losing_the_query() {
    let mut chat = Chat::connecting();
    for (id, name, author, text) in [
        (-10, "周末摄影社", "小林", "周六的返图放在相册里了。"),
        (20, "小夏", "小夏", "返图收到了，谢谢！"),
    ] {
        chat.rooms.push(Room {
            id: chat.rooms.len() as i64 + 1,
            remote_id: id,
            name: name.into(),
            group: id < 0,
            messages: vec![Message {
                id: 1,
                remote_id: "m1".into(),
                author: author.into(),
                text: text.into(),
                timestamp_ms: 1_799_000_000_000,
                ..Default::default()
            }],
            ..Default::default()
        });
    }
    chat.rooms[0].lookup.tab = Tab::Global;
    let mut h = Harness::with(
        Setup::new().size(640, 440).theme(cpui::Theme::dark()),
        SearchWindow(chat),
    );
    h.click(Role::TextInput, "全局检索关键词");
    h.type_text("返图");
    h.click(Role::Button, "搜索");
    h.settle();
    h.get(Role::Label, "找到 2 条记录");
    h.click(Role::RadioButton, "仅群聊");
    h.settle();
    super::on_revealed(&mut h.app.0, 0, Some(20), "m1");
    let hits = &h.app.0.rooms[0].lookup.global.results;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].remote_room_id, -10);
    h.click(Role::Button, "日期");
    h.resize(420, 440);
    h.click(Role::RadioButton, "仅私聊");
    h.settle();
    let hits = &h.app.0.rooms[0].lookup.global.results;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].remote_room_id, 20);
    h.click(Role::RadioButton, "全部");
    h.settle();
    h.get(Role::Label, "找到 2 条记录");
    h.click(Role::RadioButton, "发言人");
    h.settle();
    assert!(h.find(Role::RadioButton, "仅私聊").is_none());
    h.click(Role::RadioButton, "全部会话");
    h.settle();
    h.click(Role::RadioButton, "仅私聊");
    h.settle();
    h.click(Role::TextInput, "发言人");
    h.type_text("小夏");
    h.key(Key::Enter);
    h.settle();
    h.get(Role::Label, "找到 1 条发言");
}

#[test]
fn private_search_skips_group_pages_and_ignores_superseded_requests() {
    let (mut chat, mut commands) = live_search(true);
    let mut next = || {
        let IcaCommand::SearchMessages(request) = commands.try_recv().unwrap() else {
            panic!()
        };
        request
    };
    chat.rooms[0].lookup.global.form.keyword = "消息".into();
    archive::request(&mut chat, 0, Tab::Global, false);
    let old = next();
    chat.rooms[0].lookup.global.form.room_filter = archive::RoomFilter::Private;
    archive::request(&mut chat, 0, Tab::Global, false);
    let first = next();
    archive::on_event(&mut chat, 1001, &search_response(&old, json!([])));
    let rows: Vec<_> = (1..=20).map(|id| {
        json!({"roomId": -10, "_id": id, "content": "群消息", "time": 1_700_000_000_000_i64})
    }).collect();
    archive::on_event(&mut chat, 1001, &search_response(&first, json!(rows)));
    let second = next();
    assert_eq!(second.offset, 20);
    assert_eq!(second.cursor.as_ref().unwrap().room_id, -10);
    let answer = search_response(
        &second,
        json!([
            {"roomId": -10, "_id": "group", "username": "甲", "content": "群消息"},
            {"roomId": 88, "_id": "direct", "username": "乙", "content": "私聊消息"},
        ]),
    );
    archive::on_event(&mut chat, 1001, &answer);
    let hits = &chat.rooms[0].lookup.global.results;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].remote_room_id, 88);
}

#[test]
fn overlapping_local_page_still_advances_legacy_offset_and_repeated_page_stops() {
    let (mut chat, mut commands) = live_search(false);
    chat.rooms[0].lookup.archive.form.keyword = "记录".into();
    let rows: Vec<_> = (1..=20)
        .map(|id| {
            chat.rooms[0].messages.push(Message {
                id,
                remote_id: id.to_string(),
                text: "记录".into(),
                ..Default::default()
            });
            json!({"_id": id, "username": "甲", "content": "记录", "time": 1_700_000_000_000_i64})
        })
        .collect();
    archive::request(&mut chat, 0, Tab::Room, false);
    let IcaCommand::SearchMessages(first) = commands.try_recv().unwrap() else {
        panic!()
    };
    archive::on_event(&mut chat, 1001, &search_response(&first, json!(rows)));
    assert_eq!(chat.rooms[0].lookup.archive.results.len(), 20);
    archive::request(&mut chat, 0, Tab::Room, true);
    let IcaCommand::SearchMessages(second) = commands.try_recv().unwrap() else {
        panic!()
    };
    assert_eq!(second.offset, 20);
    assert!(second.cursor.is_none());
    // 上一页的迟到失败不能中断本页，哪怕房间和关键词完全相同。
    archive::on_event(
        &mut chat,
        1001,
        &BridgeEvent::from_protocol(
            "1",
            "commandFailed",
            json!({"kind":"searchMessages", "requestId":first.request_id, "roomId":-10}),
        ),
    );
    assert!(chat.rooms[0].lookup.archive.running());
    archive::on_event(&mut chat, 1001, &search_response(&second, json!(rows)));
    assert!(!chat.rooms[0].lookup.archive.more);
}

#[test]
fn sender_search_pages_past_filtered_dates_into_unlisted_private_archive() {
    let (mut chat, mut commands) = live_search(true);
    let state = &mut chat.rooms[0].lookup;
    state.sender_filter.scope = archive::SenderScope::AllRooms;
    state.sender_filter.query = "7".into();
    state.sender.form.start = "2026-01-01".into();
    state.sender.form.end = "2026-01-01".into();
    // 先前已彻底删除的消息即使在新查询的迟到历史页中也不能复活。
    chat.bridge
        .as_mut()
        .unwrap()
        .remember_removed(1, Some(-10), &["same".into()], &mut chat.rooms);
    archive::request(&mut chat, 0, Tab::Sender, false);
    let IcaCommand::SearchMessages(first) = commands.try_recv().unwrap() else {
        panic!()
    };
    assert_eq!((first.room_id, first.sender_id), (0, Some(7)));
    let start = Local
        .with_ymd_and_hms(2026, 1, 1, 0, 0, 0)
        .unwrap()
        .timestamp_millis();
    assert_eq!(
        (first.start_time, first.end_time),
        (Some(start), Some(start + 86_399_999))
    );
    let outside = start + 90_000_000;
    let rows: Vec<_> = (1..=20).map(|id| {
        json!({"roomId": -10, "_id": id, "senderId": 7, "username": "甲", "content": "较新", "time": outside})
    }).collect();
    archive::on_event(&mut chat, 1001, &search_response(&first, json!(rows)));
    assert!(chat.rooms[0].lookup.sender.results.is_empty());
    archive::request(&mut chat, 0, Tab::Sender, true);
    let IcaCommand::SearchMessages(second) = commands.try_recv().unwrap() else {
        panic!()
    };
    let cursor = second.cursor.as_ref().unwrap();
    assert_eq!(
        (cursor.room_id, cursor.time, &cursor.id),
        (-10, outside, &json!(20))
    );
    let answer = search_response(
        &second,
        json!([
            {"roomId": -10, "_id": "same", "senderId": 7, "username": "甲", "content": "已删除", "time": start},
            {"roomId": 88, "_id": "same", "senderId": 7, "username": "甲", "content": "私聊", "time": start},
        ]),
    );
    archive::on_event(&mut chat, 1001, &answer);
    let results = &chat.rooms[0].lookup.sender.results;
    assert_eq!(results.len(), 1);
    let hit = results[0].clone();
    assert_eq!(hit.remote_room_id, 88);
    let target = archive::jump_to_hit(&mut chat, &hit, false).unwrap();
    assert_eq!(chat.rooms[target].remote_id, 88);
}

#[test]
fn around_context_outside_loaded_history_is_merged_with_gap_marker() {
    let (bridge, _commands) = Bridge::simulated(1);
    let mut chat = Chat::new(Some(bridge));
    chat.rooms.clear();
    chat.rooms.push(Room {
        id: 9,
        account: 1,
        remote_id: -70,
        messages: vec![Message {
            id: 100,
            remote_id: "new1".into(),
            timestamp_ms: 1_700_000_003_000,
            author: "甲".into(),
            text: "当前窗口最新消息".into(),
            ..Default::default()
        }],
        ..Default::default()
    });
    let page: Vec<crate::ica::types::message::Message> = serde_json::from_value(json!([
        {"_id": "old1", "username": "甲", "content": "更早一", "time": 1_700_000_001_000i64},
        {"_id": "old2", "username": "乙", "content": "更早二", "time": 1_700_000_002_000i64}
    ]))
    .unwrap();
    assert!(
        chat.bridge
            .as_mut()
            .unwrap()
            .merge_around(&mut chat.rooms, 1, 9, -70, page)
    );
    let room = &chat.rooms[0];
    let ids: Vec<&str> = room
        .messages
        .iter()
        .map(|message| message.remote_id.as_str())
        .collect();
    assert_eq!(ids, ["old1", "old2", "new1"]);
    assert!(room.lookup.gap_before(100));
    assert!(!room.lookup.gap_before(1));
    assert!(!room.lookup.gap_before(2));
}

#[test]
fn gap_fill_requests_successive_context_pages_until_loaded_history_connects() {
    let (mut chat, mut commands) = live_search(false);
    chat.rooms[0].messages = vec![Message {
        id: 100,
        remote_id: "new1".into(),
        timestamp_ms: 1_700_000_003_000,
        text: "当前窗口最新消息".into(),
        ..Default::default()
    }];
    let around = |rows| -> Vec<crate::ica::types::message::Message> {
        serde_json::from_value(json!(rows)).expect("合成上下文页应可解析")
    };
    let local_room_id = chat.rooms[0].id;
    assert!(chat.bridge.as_mut().unwrap().merge_around(
        &mut chat.rooms,
        1,
        local_room_id,
        -10,
        around([
            json!({"_id":"old1","username":"甲","content":"旧一","time":1_700_000_001_000i64}),
            json!({"_id":"old2","username":"乙","content":"旧二","time":1_700_000_002_000i64})
        ])
    ));
    assert!(chat.rooms[0].lookup.gap_before(100));

    assert!(super::seek::start_gap(&mut chat, 0));
    let IcaCommand::SocketApiCallTracked {
        event,
        args,
        request_id,
        ..
    } = commands.try_recv().expect("缺口补拉应发出定点请求")
    else {
        panic!("缺口补拉应使用带关联号的 Socket API 请求")
    };
    assert_eq!(event, "fetchMessagesAround");
    assert_eq!(args[1], "old2");

    super::on_event(
        &mut chat,
        1001,
        &BridgeEvent::from_protocol(
            "1",
            "socketApiResponse",
            json!([{
                "event":"fetchMessagesAround",
                "requestId":request_id,
                "ack":[[
                    {"_id":"old2","username":"乙","content":"旧二","time":1_700_000_002_000i64},
                    {"_id":"old3","username":"甲","content":"旧三","time":1_700_000_002_500i64},
                    {"_id":"old4","username":"乙","content":"旧四","time":1_700_000_002_700i64}
                ]]
            }]),
        ),
    );
    assert!(
        chat.rooms[0].lookup.seek.is_some(),
        "第一段回包后定位状态应继续存在，status={}",
        chat.status
    );
    let IcaCommand::SocketApiCallTracked {
        args, request_id, ..
    } = commands
        .try_recv()
        .expect("未接上当前历史时应继续请求下一段")
    else {
        panic!("应继续使用定点请求补齐缺口")
    };
    assert_eq!(args[1], "old4");

    super::on_event(
        &mut chat,
        1001,
        &BridgeEvent::from_protocol(
            "1",
            "socketApiResponse",
            json!([{
                "event":"fetchMessagesAround",
                "requestId":request_id,
                "ack":[[
                    {"_id":"old4","username":"乙","content":"旧四","time":1_700_000_002_700i64},
                    {"_id":"old5","username":"甲","content":"旧五","time":1_700_000_002_800i64},
                    {"_id":"new1","username":"甲","content":"当前窗口最新消息","time":1_700_000_003_000i64}
                ]]
            }]),
        ),
    );
    assert!(!chat.rooms[0].lookup.gap_before(100));
    assert!(chat.rooms[0].lookup.seek.is_none());
}
