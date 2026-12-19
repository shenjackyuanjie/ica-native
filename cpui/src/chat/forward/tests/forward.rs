use super::*;
use crate::{App, bridge::Bridge, model::Message};
use cpui_test::{Harness, Role, Setup};
use serde_json::json;

#[test]
fn forward_card_decodes_mentions_in_bridge_preview_lines() {
    let wire: crate::ica::types::message::Message = serde_json::from_value(json!({
        "_id": "synthetic-forward",
        "senderId": 23,
        "username": "合成发言人",
        "content": "[Forward: synthetic-resource]",
        "code": {"meta": {"detail": {"news": [
            {"text": "合成发言人：请看 <IcaAt qq=23>@演示成员</IcaAt>"}
        ]}}}
    }))
    .unwrap();
    let mut app = App::default();
    app.chat.room_mut().messages = vec![Message {
        id: 1,
        forward: parse(&wire),
        ..Default::default()
    }];
    let h = Harness::with(Setup::new().size(960, 760), app);
    h.get(Role::Label, "合成发言人：请看 @演示成员");
}

#[test]
fn nested_history_returns_to_original_and_closes_on_redaction() {
    let mut app = App::default();
    app.chat.select(1);
    let index = app.chat.selected;
    let row = app
        .chat
        .room()
        .messages
        .iter()
        .position(|m| m.forward.is_some())
        .unwrap();
    let id = app.chat.room().messages[row].id;
    open(&mut app.chat, Window::MAIN, index, id);
    let mut h = Harness::with(Setup::new().size(960, 760), app);
    h.settle();
    h.click(Role::Button, "定位引用");
    h.click(Role::Button, "查看合并转发");
    h.settle();
    h.get(Role::Label, "键盘验收.txt");
    h.click(Role::Button, "返回上层");
    h.settle();
    h.get(Role::Button, "定位引用");
    h.app.chat.room_mut().messages[row].forward = None;
    h.settle();
    assert!(h.app.chat.forward.views.is_empty());
    assert!(h.find(Role::Button, "定位引用").is_none());
}

#[test]
fn wrong_account_and_replaced_source_cannot_open_a_late_response() {
    let (bridge, mut rx) = Bridge::simulated(2);
    let mut app = App {
        chat: Chat::new(Some(bridge)),
        ..Default::default()
    };
    for account in 1..=2 {
        let bridge = app.chat.bridge.as_ref().unwrap();
        bridge.inject(BridgeEvent::from_protocol(
            account.to_string(),
            "onlineData",
            json!([{"uin":account,"online":true}]),
        ));
        bridge.inject(BridgeEvent::from_protocol(account.to_string(),"setAllRooms",json!([[{"roomId":-7,"roomName":"演示","index":0,"unreadCount":0,"priority":3,"utime":1,"lastMessage":{}}]])));
    }
    cpui::doctest::update(|ctrl| cpui::App::update(&mut app, ctrl));
    let chat = &mut app.chat;
    while rx[0].try_recv().is_ok() {}
    let card = Card(Arc::new(card::Resource {
        id: "演示资源".into(),
        ..Default::default()
    }));
    chat.room_mut().messages.push(Message {
        id: 3,
        forward: Some(card),
        ..Default::default()
    });
    open(chat, Window::MAIN, 0, 3);
    let IcaCommand::FetchForwardMessages { request_id, .. } = rx[0].try_recv().unwrap() else {
        panic!("未按账号请求转发")
    };
    let response = BridgeEvent::from_protocol(
        "2".to_owned(),
        "forwardMessagesResponse",
        json!({"requestId":request_id,"resId":"演示资源","messages":[{"_id":1,"username":"甲","content":"错误账号"}]}),
    );
    event(chat, 2, &response);
    assert!(matches!(
        chat.forward.views[&Window::MAIN].page.state,
        State::Loading(_)
    ));
    chat.room_mut().messages[0].forward = Some(demo());
    event(chat, 1, &response);
    assert!(chat.forward.views.is_empty());
    assert!(rx[1].try_recv().is_err());
}
