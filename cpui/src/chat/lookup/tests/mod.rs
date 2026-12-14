use super::{archive, roam};
use crate::App;
use crate::bridge::Bridge;
use crate::ica::{BridgeEvent, IcaCommand};
use crate::model::{Chat, Message, Room};
use chrono::{Local, TimeZone};
use cpui::{Key, Shortcut};
use cpui_test::{Harness, Role, Setup};
use serde_json::json;

#[test]
fn history_window_stays_bound_after_reordering_and_keeps_results_on_jump() {
    let mut app = App::default();
    let chat = &mut app.chat;
    chat.rooms[0].messages[0].text = format!("{}唯一目标", "很长的聊天正文".repeat(50));
    chat.rooms[1].draft.text = "保留草稿".into();
    let source = chat.rooms[0].id;
    let mut h = Harness::with(Setup::new().size(1024, 700), app);
    let child = h.shortcut(Shortcut::command('h').shift()).open_windows[0].0;
    let both = [cpui::Window::MAIN, child];
    h.ctx.set_windows(cpui::Window::MAIN, &both);
    h.app.chat.rooms.swap(0, 1);
    h.settle();
    h.ctx.set_windows(child, &both);
    h.resize(420, 440);
    h.settle();
    h.type_text("唯一目标");
    h.key(Key::Enter);
    h.settle();
    assert_eq!(h.app.chat.room().draft.text, "保留草稿");
    let results = &h.app.chat.rooms[1].lookup.archive.results;
    assert_eq!(results.len(), 1);
    assert!(results[0].summary.text.contains("唯一目标"));
    h.resize(860, 720);
    h.settle();
    let jump = h.click(Role::Button, "定位到聊天");
    assert!(!jump.close_window);
    assert_eq!(jump.open_windows[0].0, cpui::Window::MAIN);
    assert_eq!(h.app.chat.room().id, source);
    h.settle();
    h.get(Role::Button, "定位到聊天");
    h.app.chat.rooms.remove(1);
    h.app.chat.select(0);
    assert!(h.key(Key::Enter).close_window);
    assert_eq!(h.app.chat.room().draft.text, "保留草稿");
}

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
fn global_search_shortcut_opens_the_global_tab_in_main_and_detached_windows() {
    let mut app = App::default();
    app.chat.rooms = vec![Room {
        id: 1,
        name: "读书".into(),
        remote_id: 1,
        has_older: true,
        ..Room::default()
    }];
    app.chat.selected = 0;
    let mut h = Harness::with(Setup::new().size(1080, 700), app);
    let opened = h.shortcut(Shortcut::command('f').shift());
    assert_eq!(opened.open_windows.len(), 1);
    let tools = opened.open_windows[0].0;
    assert_eq!(h.app.chat.room().lookup.tab, super::Tab::Global);
    h.ctx.set_windows(tools, &[cpui::Window::MAIN, tools]);
    h.settle();
    h.get(Role::TextInput, "全局检索关键词");

    // Ctrl+F 仍是当前会话内的即时检索，不打开检索窗口。
    h.ctx
        .set_windows(cpui::Window::MAIN, &[cpui::Window::MAIN, tools]);
    h.settle();
    let inline = h.shortcut(Shortcut::command('f'));
    assert!(inline.open_windows.is_empty());
    assert!(h.app.chat.room().lookup.open);
    h.click(Role::Button, "关闭搜索");
    h.settle();

    // 独立聊天窗口与主窗共用同一份检索窗口。
    h.secondary_click(Role::Button, "读书");
    let detached = h.click(Role::MenuItem, "在独立窗口打开").open_windows[0].0;
    h.ctx
        .set_windows(detached, &[cpui::Window::MAIN, detached, tools]);
    h.settle();
    let again = h.shortcut(Shortcut::command('f').shift());
    assert!(
        again
            .open_windows
            .iter()
            .any(|(window, _)| *window == tools)
    );
    assert_eq!(h.app.chat.room().lookup.tab, super::Tab::Global);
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
            text: "二月总结报告".into(),
            ..Default::default()
        }],
        ..Default::default()
    });

    chat.rooms[0].lookup.archive.form.keyword = "总结".into();
    chat.rooms[0].lookup.archive.form.start = "2026-01-01".into();
    chat.rooms[0].lookup.archive.form.end = "2026-01-31".into();
    archive::request_room(&mut chat, 0, false);
    assert_eq!(chat.rooms[0].lookup.archive.results.len(), 1);
    assert_eq!(chat.rooms[0].lookup.archive.results[0].remote_msg_id, "r11");

    chat.rooms[0].lookup.global.form.keyword = "二月".into();
    archive::request_global(&mut chat, 0);
    assert_eq!(chat.rooms[0].lookup.global.results.len(), 1);
    let hit = chat.rooms[0].lookup.global.results[0].clone();
    assert_eq!(archive::jump_to_hit(&mut chat, &hit, false), Some(1));
    assert_eq!(chat.selected, 1);

    chat.rooms[0].lookup.sender.scope = archive::SenderScope::AllRooms;
    chat.rooms[0].lookup.sender.form.query = "5002".into();
    archive::request_sender(&mut chat, 0, false);
    assert_eq!(chat.rooms[0].lookup.sender.results.len(), 1);
    chat.rooms[0].lookup.sender.note_redacted(-20, "r22");
    assert!(chat.rooms[0].lookup.sender.results.is_empty());
}
