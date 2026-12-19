use super::*;
use crate::{App, bridge::Bridge, model::Message};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use cpui::Key;
use cpui_test::{Harness, Role, Setup};
use serde_json::json;

#[test]
fn forward_card_decodes_mentions_in_bridge_preview_lines() {
    let wire: crate::ica::types::message::Message = serde_json::from_value(json!({
        "_id": "synthetic-forward",
        "senderId": 23,
        "username": "合成发言人",
        "content": "[Forward: synthetic-resource]",
        "code": {"meta": {"detail": {"source": "合成群聊的聊天记录", "summary": "[查看 1 条转发消息]", "news": [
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
    h.get(Role::Button, "查看聊天记录：合成群聊的聊天记录");
    h.get(Role::Label, "合成发言人：请看 @演示成员");
    h.get(Role::Label, "查看 1 条转发消息");
}

#[test]
fn nested_history_returns_to_original_and_closes_on_redaction() {
    let mut app = App::default();
    app.chat.select(1);
    let origin = app.chat.room().id;
    let mut h = Harness::with(Setup::new().size(960, 760), app);
    let root = h
        .click(Role::Button, "查看聊天记录：白描 · 输入体验验收")
        .open_windows[0]
        .0;
    let root_windows = [Window::MAIN, root];
    h.ctx.set_windows(root, &root_windows);
    h.app.chat.select(0);
    h.settle();
    h.get(Role::Label, "转发的消息记录");
    assert!(h.find(Role::Button, "按 ID 打开").is_none());
    assert!(h.find(Role::MultilineTextInput, "消息输入框").is_none());
    h.click(Role::Button, "定位引用");
    let child = h.click(Role::Button, "查看聊天记录：聊天记录").open_windows[0].0;
    assert_ne!(root, child);
    h.ctx.set_windows(child, &[Window::MAIN, root, child]);
    h.settle();
    h.get(Role::Label, "键盘验收.txt");
    let back = h.click(Role::Button, "返回上层");
    assert!(back.close_window);
    assert_eq!(back.open_windows[0].0, root);
    h.ctx.set_windows(root, &root_windows);
    h.settle();
    h.get(Role::Button, "定位引用");
    assert_eq!(h.app.chat.forward.views[&root].page.highlight, Some(0));
    h.app
        .chat
        .rooms
        .iter_mut()
        .find(|room| room.id == origin)
        .unwrap()
        .messages
        .iter_mut()
        .find(|msg| msg.forward.is_some())
        .unwrap()
        .forward = None;
    assert!(h.key(Key::Enter).close_window);
    assert!(h.app.chat.forward.views.is_empty());
}

#[test]
fn forwarded_body_renders_markdown_and_keeps_images_at_their_text_offset() {
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(24, 16, image::Rgb([20, 110, 200]))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let url = format!(
        "data:image/png;base64,{}",
        STANDARD.encode(png.into_inner())
    );
    let mut app = App::default();
    app.chat.room_mut().messages = vec![Message {
        id: 1,
        forward: Some(Card(Arc::new(card::Resource {
            inline: Some(vec![
                json!({"_id":"markdown", "username":"合成甲", "content":"# 只读标题", "markdown":true}),
                json!({"_id":"mixed", "username":"合成乙", "content":"图前😀图后",
                    "files":[{"type":"image/png", "url":url, "order":4}]}),
            ]),
            ..Default::default()
        }))),
        ..Default::default()
    }];
    let mut h = Harness::with(Setup::new().size(460, 520), app);
    let window = h.click(Role::Button, "查看聊天记录：聊天记录").open_windows[0].0;
    h.ctx.set_windows(window, &[Window::MAIN, window]);
    h.settle();
    h.get(Role::Label, "只读标题");
    let before = h.get(Role::Label, "图前😀").rect();
    let image = h.get(Role::Image, "转发图片").rect();
    let after = h.get(Role::Label, "图后").rect();
    assert!(before.y < image.y && image.y < after.y);

    h.app.chat.preferences.hide_images = true;
    h.settle();
    assert!(h.find(Role::Image, "转发图片").is_none());
    h.get(Role::Label, "图前😀图后");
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
    let mut h = Harness::with(Setup::new().size(960, 760), app);
    let window = h.click(Role::Button, "查看聊天记录：聊天记录").open_windows[0].0;
    let chat = &mut h.app.chat;
    let request_id = std::iter::from_fn(|| rx[0].try_recv().ok())
        .find_map(|command| match command {
            IcaCommand::FetchForwardMessages { request_id, .. } => Some(request_id),
            _ => None,
        })
        .expect("未按来源账号请求转发");
    let response = |token, res_id, messages| {
        BridgeEvent::from_protocol(
            "合成账号".to_owned(),
            "forwardMessagesResponse",
            json!({"requestId":token,"resId":res_id,"messages":messages}),
        )
    };
    let parent = response(
        request_id,
        "演示资源",
        json!([
            {"_id":1,"username":"甲","content":"[Forward: 独立资源]",
             "code":{"meta":{"detail":{"uniseq":"子记录文件","source":"嵌套聊天记录"}}}}
        ]),
    );
    event(chat, 2, &parent);
    assert!(matches!(
        chat.forward.views[&window].page.state,
        State::Loading(_)
    ));
    event(chat, 1, &parent);
    h.ctx.set_windows(window, &[Window::MAIN, window]);
    h.settle();
    let child = h
        .click(Role::Button, "查看聊天记录：嵌套聊天记录")
        .open_windows[0]
        .0;
    let request = std::iter::from_fn(|| rx[0].try_recv().ok())
        .find(|command| matches!(command, IcaCommand::FetchForwardMessages { .. }));
    let Some(IcaCommand::FetchForwardMessages {
        request_id,
        res_id,
        file_name,
        fallback_res_id,
    }) = request
    else {
        panic!("未请求嵌套转发")
    };
    assert_eq!(res_id, "演示资源");
    assert_eq!(file_name.as_deref(), Some("子记录文件"));
    assert_eq!(fallback_res_id.as_deref(), Some("独立资源"));
    let chat = &mut h.app.chat;
    chat.room_mut().messages[0].forward = Some(demo());
    event(
        chat,
        1,
        &response(
            request_id,
            "独立资源",
            json!([
                {"_id":2,"username":"乙","content":"晚到的子记录"}
            ]),
        ),
    );
    assert!(matches!(
        chat.forward.views[&child].page.state,
        State::Loading(_)
    ));
    h.ctx.set_windows(child, &[Window::MAIN, window, child]);
    assert!(h.frame().close_window);
    h.ctx.set_windows(window, &[Window::MAIN, window]);
    assert!(h.frame().close_window);
    assert!(h.app.chat.forward.views.is_empty());
    assert!(
        !std::iter::from_fn(|| rx[1].try_recv().ok())
            .any(|command| matches!(command, IcaCommand::FetchForwardMessages { .. }))
    );
}
