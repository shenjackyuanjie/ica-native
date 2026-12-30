use super::*;
use crate::{App, bridge::Bridge, model::Message};
use cpui::{CursorIcon, Key};
use cpui_test::{Harness, Role, Setup};
use serde_json::json;

fn demo() -> Harness<App> {
    let mut h = Harness::with(Setup::new().size(960, 760), App::default());
    h.click(Role::Button, "白描开发组");
    h.settle();
    h
}

#[test]
fn forward_card_opens_from_title_preview_footer_and_padding() {
    let mut h = demo();
    h.get(Role::Button, "查看聊天记录：白描 · 图文与 Markdown");
    let title = h.get(Role::Label, "白描 · 图文与 Markdown").rect();
    let preview = h.get(Role::Label, "陈安：请 @许帆 看桥图和排版").rect();
    let footer = h.get(Role::Label, "查看 2 条转发消息").rect();
    for (name, at) in [
        ("标题", (title.x + 8.0, title.y + title.h / 2.0)),
        ("摘要", (preview.x + 8.0, preview.y + preview.h / 2.0)),
        ("底栏", (footer.x + 8.0, footer.y + footer.h / 2.0)),
        ("左侧留白", (title.x - 7.0, preview.y + preview.h / 2.0)),
    ] {
        assert_eq!(h.click_at(at).open_windows.len(), 1, "点击{name}应打开详情");
        assert!(h.find(Role::MenuItem, "回复").is_none());
    }
}

#[test]
fn forward_card_context_menu_targets_the_source_message() {
    let mut h = demo();
    h.secondary_click(Role::Label, "查看 2 条转发消息");
    assert!(h.app.chat.forward.views.is_empty());
    h.click(Role::MenuItem, "回复");
    let reply = h.app.chat.room().reply.as_ref().unwrap();
    assert_eq!(reply.remote_id, "demo-forward-layout");
}

#[test]
fn forward_history_scrolls_in_both_directions_until_middle_button_releases() {
    let mut h = demo();
    let window = h
        .click(Role::Button, "查看聊天记录：白描 · 图文与 Markdown")
        .open_windows[0]
        .0;
    h.app
        .chat
        .forward
        .views
        .get_mut(&window)
        .unwrap()
        .page
        .room
        .messages = (1..=40)
        .map(|id| Message {
            id,
            system: true,
            text: format!("转发记录第 {id} 条"),
            ..Default::default()
        })
        .collect();
    h.ctx.set_windows(window, &[Window::MAIN, window]);
    h.settle();

    let row_y = |h: &Harness<App>| h.get(Role::Label, "转发记录第 10 条").rect().y;
    let start_y = row_y(&h);
    let (x, y) = (360.0, 320.0);
    h.ctx.input.pointer = Some((x, y));
    (h.ctx.input.middle_pressed, h.ctx.input.middle_down) = (true, true);
    assert_eq!(h.frame().cursor, CursorIcon::ResizeVertical);

    h.ctx.input.pointer = Some((x, y + 88.0));
    h.frame();
    h.frame();
    let after_down = row_y(&h);
    assert!(after_down < start_y - 8.0, "向下移时列表内容应向上滚动");

    h.ctx.input.pointer = Some((x, y - 48.0));
    h.frame();
    h.frame();
    assert!(row_y(&h) > after_down, "向上移时应能反向滚动");

    (h.ctx.input.middle_released, h.ctx.input.middle_down) = (true, false);
    assert_ne!(h.frame().cursor, CursorIcon::ResizeVertical);
    let after_release = row_y(&h);
    h.ctx.input.pointer = Some((x, y + 150.0));
    h.frame();
    h.frame();
    assert_eq!(row_y(&h), after_release, "松开后移动指针不再滚动");
}

#[test]
fn plain_history_opens_forward_from_its_bounded_text_preview() {
    let mut h = demo();
    h.app.chat.preferences.reading.density = crate::preferences::Density::Plain;
    h.app.chat.room_mut().messages.clear();
    let make = |id, code| {
        let wire = json!({"_id":id,"username":"合成发言人","content":format!("[Forward: {id}]"),"code":code});
        let wire = serde_json::from_value(wire).unwrap();
        Message {
            forward: parse(&wire),
            mine: true,
            ..Default::default()
        }
    };
    let summary: Vec<_> = (1..=5)
        .map(|n| json!({"text":format!("摘要第 {n} 行")}))
        .collect();
    let card = make(
        "sample",
        json!({"app":"com.tencent.multimsg","meta":{"detail":{
            "resid":"sample", "source":"示例记录", "news":summary
        }}}),
    );
    let inline = make(
        "inline",
        json!([
            {"_id":"hidden", "username":"合成发言人", "content":"隐藏内容", "hide":1},
            {"_id":"deleted", "username":"", "content":"撤回内容", "deleted":true},
            {"_id":"flash", "username":"", "content":"闪照内容", "flash":1},
            {"_id":"blank", "username":"", "content":"  "},
            {"_id":"first", "username":"合成发言人", "content":"随附正文\n不展开第二行"},
            {"_id":"second", "username":"", "content":"可见第二行"},
            {"_id":"third", "username":"", "content":"可见第三行"},
            {"_id":"fourth", "username":"", "content":"可见第四行"},
            {"_id":"fifth", "username":"", "content":"可见第五行"},
        ]),
    );
    h.app
        .chat
        .room_mut()
        .messages
        .extend([Message { id: 1001, ..card }, Message { id: 1002, ..inline }]);
    h.settle();
    h.get(Role::Label, "示例记录");
    h.get(Role::Label, "摘要第 4 行");
    assert!(h.find(Role::Label, "摘要第 5 行").is_none());
    h.get(Role::Button, "合并转发：示例记录");
    h.secondary_click(Role::Label, "摘要第 4 行");
    h.click(Role::MenuItem, "回复");
    assert_eq!(h.app.chat.room().reply.as_ref().unwrap().id, 1001);
    h.settle();
    let row = h.get(Role::Label, "合成发言人：随附正文").rect();
    for label in ["可见第二行", "可见第三行", "可见第四行"] {
        h.get(Role::Label, label);
    }
    for label in ["合成发言人：隐藏内容", "撤回内容", "闪照内容", "可见第五行"]
    {
        assert!(h.find(Role::Label, label).is_none(), "不应显示：{label}");
    }
    assert!(h.app.chat.forward.views.is_empty());
    let window = h
        .click_at((row.x + row.w / 2.0, row.y + row.h / 2.0))
        .open_windows[0]
        .0;
    h.ctx.set_windows(window, &[Window::MAIN, window]);
    h.settle();
    h.get(Role::Label, "随附正文\n不展开第二行");
    h.get(Role::Label, "消息已隐藏");
}

#[test]
fn only_the_protocol_preview_is_replaced_in_chat_and_nested_forward() {
    let mut h = demo();
    let code = |id: &str, file: Option<&str>, title: &str, line: &str| {
        json!({"app":"com.tencent.multimsg", "meta":{"detail":{
            "resid":id, "uniseq":file, "source":title, "news":[{"text":line}], "summary":"[查看 3 条转发消息]"
        }}})
    };
    let wire = |id: &str, content: &str, code: Value| json!({"_id":id,"username":"合成发言人","content":content,"time":1_760_000_000,"code":code});
    let room = h.app.chat.room_mut();
    room.messages.clear();
    let content = [
        "请核对原文 [合并转发]",
        "样例转发标题",
        "合成摘要一",
        "[Forward: parent]",
    ]
    .join("\n");
    let messages = [
        wire(
            "copy",
            &content,
            code("parent", None, "样例转发标题", "合成摘要一"),
        ),
        wire("plain", "这里是手写的 [Forward: 示例文字]", Value::Null),
    ];
    let mut next = 90_000;
    for value in messages {
        crate::bridge::messages::push(
            room,
            serde_json::from_value(value).unwrap(),
            None,
            &mut next,
            -1,
            &Default::default(),
        );
    }
    let card = room.messages[0].forward.as_mut().expect("真实转发卡");
    let nested = [
        "我要保留：子摘要一",
        "子记录标题",
        "子摘要一",
        "[NestedForward: child.json]",
        "这是卡片后面的真实正文",
    ]
    .join("\r\n");
    Arc::get_mut(&mut card.0).unwrap().inline = Some(vec![wire(
        "nested",
        &nested,
        code("child", Some("child.json"), "子记录标题", "子摘要一"),
    )]);
    h.settle();
    let count_label = |h: &Harness<App>, label| {
        h.all(Role::Label)
            .iter()
            .filter(|node| node.name() == Some(label))
            .count()
    };
    assert_eq!(count_label(&h, "样例转发标题"), 1);
    assert_eq!(count_label(&h, "合成摘要一"), 1);
    h.get(Role::Label, "请核对原文 [合并转发]");
    assert!(h.app.chat.room().messages[1].forward.is_none());
    assert!(count_label(&h, "这里是手写的 [Forward: 示例文字]") > 0);
    let window = h
        .click(Role::Button, "查看聊天记录：样例转发标题")
        .open_windows[0]
        .0;
    h.ctx.set_windows(window, &[Window::MAIN, window]);
    h.settle();
    assert_eq!(count_label(&h, "子记录标题"), 1);
    assert_eq!(count_label(&h, "子摘要一"), 1);
    h.get(Role::Label, "我要保留：子摘要一");
    h.get(Role::Label, "这是卡片后面的真实正文");
    h.get(Role::Button, "查看聊天记录：子记录标题");
}

#[test]
fn nested_history_returns_to_original_and_closes_on_redaction() {
    let mut h = demo();
    let root_card = "查看聊天记录：白描 · 输入体验验收";
    let nested_card = "查看聊天记录：聊天记录";
    let root = h.click(Role::Button, root_card).open_windows[0].0;
    let root_windows = [Window::MAIN, root];
    h.ctx.set_windows(root, &root_windows);
    h.app.chat.select(0);
    h.settle();
    h.get(Role::Label, "转发的消息记录");
    assert!(h.find(Role::Button, "按 ID 打开").is_none());
    assert!(h.find(Role::MultilineTextInput, "消息输入框").is_none());
    h.get(Role::Label, "引用内容不在本层或不可见");
    assert!(h.find(Role::Label, "未随记录转发的旧正文").is_none());
    h.click(Role::Button, "定位引用");
    let child = h.click(Role::Button, nested_card).open_windows[0].0;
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

    // 回主窗走正常离线撤回入口；不是直接改卡片或注入 Bridge 撤回事件。
    let child = h.click(Role::Button, nested_card).open_windows[0].0;
    let windows = [Window::MAIN, root, child];
    h.ctx.set_windows(Window::MAIN, &windows);
    h.settle();
    h.click(Role::Button, "白描开发组");
    h.settle();
    h.secondary_click(Role::Button, root_card);
    h.click(Role::MenuItem, "撤回消息");
    h.click(Role::Button, "确认撤回");
    assert!(h.find(Role::Button, root_card).is_none());
    for window in [child, root] {
        h.ctx.set_windows(window, &windows);
        assert!(h.frame().close_window);
    }
    assert!(h.app.chat.forward.views.is_empty());
}

#[test]
fn forwarded_body_renders_markdown_and_keeps_images_at_their_text_offset() {
    let mut h = demo();
    let window = h
        .click(Role::Button, "查看聊天记录：白描 · 图文与 Markdown")
        .open_windows[0]
        .0;
    let windows = [Window::MAIN, window];
    h.ctx.set_windows(window, &windows);
    h.settle();
    // 此处用演示转发卡真实装入的缩略图，不直接修改图片状态。
    let picture = &h
        .app
        .chat
        .forward
        .views
        .get(&window)
        .unwrap()
        .page
        .room
        .messages[1]
        .images[0];
    assert!(picture.preview.is_some() && picture.bytes.is_none());
    h.get(Role::Label, "排版检查");
    h.get(Role::Label, "• 检查换行");
    h.get(Role::Label, "Shift + Enter");
    h.click(Role::Button, "查看原文");
    h.settle();
    let copy = h.click(Role::Button, "复制原文");
    assert!(
        copy.clipboard
            .as_deref()
            .unwrap()
            .starts_with("# 排版检查\n")
    );
    h.click(Role::Button, "恢复排版");
    h.settle();
    h.get(Role::Label, "排版检查");
    let before = h.get(Role::Label, "桥图前😀").rect();
    let image = h.get(Role::Image, "转发图片").rect();
    let after = h.get(Role::Label, "桥图后").rect();
    assert!(before.y < image.y && image.y < after.y);

    h.ctx.set_windows(Window::MAIN, &windows);
    h.settle();
    h.click(Role::Button, "偏好设置");
    h.click(Role::RadioButton, "媒体");
    h.click(Role::Switch, "隐藏聊天图片");
    h.click(Role::Button, "完成");
    h.ctx.set_windows(window, &windows);
    h.settle();
    assert!(h.find(Role::Image, "转发图片").is_none());
    h.get(Role::Label, "桥图前😀桥图后");
    h.get(Role::Label, "已隐藏 1 张图片");
}

#[test]
fn clicking_forwarded_picture_opens_viewer_until_source_closes() {
    let mut h = demo();
    let detail = h
        .click(Role::Button, "查看聊天记录：白描 · 图文与 Markdown")
        .open_windows[0]
        .0;
    h.ctx.set_windows(detail, &[Window::MAIN, detail]);
    h.settle();
    let frame = h.click(Role::Image, "转发图片");
    let viewer = frame.open_windows[0].0;
    assert!(h.app.chat.viewer.get(viewer).unwrap().opened.is_some());
    h.ctx.set_windows(viewer, &[Window::MAIN, detail, viewer]);
    h.settle();
    h.get(Role::Image, "消息图片");
    h.get(Role::Button, "放大");
    assert!(h.find(Role::Button, "在聊天中定位").is_none());

    // 另一份详情即使来自同一张卡，图片仍绑定各自的详情窗和页面代际。
    h.ctx
        .set_windows(Window::MAIN, &[Window::MAIN, detail, viewer]);
    h.settle();
    let other_detail = h
        .click(Role::Button, "查看聊天记录：白描 · 图文与 Markdown")
        .open_windows[0]
        .0;
    h.ctx
        .set_windows(other_detail, &[Window::MAIN, detail, viewer, other_detail]);
    h.settle();
    let other_viewer = h.click(Role::Image, "转发图片").open_windows[0].0;
    assert_ne!(viewer, other_viewer);

    // 模拟只关闭第一份详情，后台轮询不能清除另一来源的图片。
    h.app.chat.forward.views.remove(&detail);
    cpui::doctest::update(|app| h.app.chat.forward.poll_images(&mut h.app.chat.viewer, app));
    assert!(h.app.chat.viewer.get(viewer).unwrap().opened.is_none());
    assert!(
        h.app
            .chat
            .viewer
            .get(other_viewer)
            .unwrap()
            .opened
            .is_some()
    );

    // 真实详情关闭后的后台更新也会清除最后一份图片，不能再操作失效内容。
    h.ctx
        .set_windows(other_viewer, &[Window::MAIN, other_viewer]);
    cpui::doctest::update(|app| update(&mut h.app.chat, app));
    h.frame();
    assert!(
        h.app
            .chat
            .viewer
            .get(other_viewer)
            .unwrap()
            .opened
            .is_none()
    );
    assert!(h.find(Role::Image, "消息图片").is_none());
}

#[test]
fn forwarded_images_load_on_view_and_respect_reading_preferences() {
    let (bridge, _commands) = Bridge::simulated(1);
    bridge.inject(BridgeEvent::from_protocol(
        "1",
        "onlineData",
        json!([{"uin":1,"online":true}]),
    ));
    bridge.inject(BridgeEvent::from_protocol(
        "1",
        "setAllRooms",
        json!([[{"roomId":-7,"roomName":"演示","index":0,"unreadCount":0,"priority":3,"utime":1,"lastMessage":{}}]]),
    ));
    let mut app = App {
        chat: Chat::new(Some(bridge)),
        ..Default::default()
    };
    cpui::doctest::update(|ctrl| cpui::App::update(&mut app, ctrl));
    let photo = json!({"type":"image/jpeg",
        "url":"https://multimedia.nt.qq.com.cn/download?appid=1407&fileid=demo"});
    let mut rows = vec![json!({"_id":"first","username":"甲","content":"第一张",
        "files":[photo.clone(),{"type":"image/png","url":"https://example.invalid/forward.png"}],
        "replyMessage":{"_id":"end","username":"乙","content":"最后一张"}})];
    rows.extend((0..120).map(|i| json!({"_id":i,"username":"甲","content":"间隔消息"})));
    rows.push(json!({"_id":"end","username":"乙","content":"最后一张","files":[photo]}));
    app.chat.room_mut().messages.push(Message {
        id: 3,
        forward: Some(Card(Arc::new(card::Resource {
            inline: Some(rows),
            ..Default::default()
        }))),
        ..Default::default()
    });
    app.chat.preferences.hide_images = true;
    let mut h = Harness::with(Setup::new().size(800, 720), app);
    let window = h.click(Role::Button, "查看聊天记录：聊天记录").open_windows[0].0;
    h.ctx.set_windows(window, &[Window::MAIN, window]);
    let forwarded = |h: &Harness<App>, last: bool| {
        let rows = &h.app.chat.forward.views[&window].page.room.messages;
        let picture = &if last { rows.last().unwrap() } else { &rows[0] }.images[0];
        (picture.loading, picture.error)
    };
    let wait_for_failure = |h: &mut Harness<App>, last| {
        for _ in 0..200 {
            cpui::doctest::update(|app| {
                let chat = &mut h.app.chat;
                chat.forward.poll_images(&mut chat.viewer, app);
            });
            h.frame();
            if let (false, Some(error)) = forwarded(h, last) {
                return error;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("模拟图片请求没有完成");
    };
    h.settle();
    h.get(Role::Label, "已隐藏 2 张图片");
    assert_eq!(forwarded(&h, false), (false, None));

    h.app.chat.preferences.hide_images = false;
    h.app.chat.preferences.reading.density = crate::preferences::Density::Plain;
    h.app.chat.preferences.reading.manual_images = true;
    h.settle();
    h.get(Role::Button, "加载图片 1/2");
    assert_eq!(forwarded(&h, false), (false, None));

    h.app.chat.preferences.reading.manual_images = false;
    h.frame();
    assert_eq!(
        forwarded(&h, false),
        (true, None),
        "纯文本聊天不影响详情内可见图片的自动加载"
    );
    assert_eq!(forwarded(&h, true), (false, None), "不预载远处行");
    assert_eq!(wait_for_failure(&mut h, false), "离线测试不访问图片服务");
    h.frame();
    h.get(Role::Button, "重试加载图片 1/2");
    assert!(!forwarded(&h, false).0);
    h.get(Role::Label, "不支持的图片来源");

    // 模拟首行收到缩略图，打开它只能由这份详情的加载器请求原图。
    let view = h.app.chat.forward.views.get_mut(&window).unwrap();
    let picture = &mut view.page.room.messages[0].images[0];
    picture.error = None;
    picture.preview = Some(Arc::from(&include_bytes!("../../../app/demo/city.png")[..]));
    h.frame();
    let viewer = h.click(Role::Image, "转发图片").open_windows[0].0;
    h.ctx.set_windows(viewer, &[Window::MAIN, window, viewer]);
    h.frame();
    assert_eq!(forwarded(&h, false), (true, None));
    wait_for_failure(&mut h, false);
    h.get(Role::Button, "重试原图");
    h.get(Role::Image, "消息图片");
    assert!(h.key(Key::Escape).close_window);

    h.ctx.set_windows(window, &[Window::MAIN, window]);
    h.frame();
    h.click(Role::Button, "定位引用");
    h.frame();
    assert_ne!(forwarded(&h, true), (false, None), "滚到该行后才加载");
}

#[test]
fn demo_unavailable_cards_open_distinct_empty_and_expired_states() {
    let mut h = demo();
    for (card, error) in [
        ("白描 · 空记录", "没有可显示的聊天记录"),
        ("白描 · 失效记录", "转发记录已失效或暂不可用"),
    ] {
        let detail = h
            .click(Role::Button, &format!("查看聊天记录：{card}"))
            .open_windows[0]
            .0;
        h.ctx.set_windows(detail, &[Window::MAIN, detail]);
        h.settle();
        h.get(Role::Label, error);
        assert!(h.find(Role::Button, "重试").is_none());
        assert!(h.key(Key::Escape).close_window);
        h.ctx.set_windows(Window::MAIN, &[Window::MAIN]);
        h.settle();
    }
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
    chat.room_mut().messages[0].forward = Some(Card::manual("演示资源".into(), None));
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
