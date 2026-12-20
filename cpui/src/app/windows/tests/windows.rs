use cpui::{Key, Shortcut, Window};
use cpui_test::{Harness, Role, Setup};

use crate::{App, model::Room};

#[test]
fn close_shortcut_requests_the_titlebar_close_for_the_focused_window() {
    let mut h = Harness::with(Setup::new().size(960, 660), App::default());
    let shortcut = Shortcut::command('w');
    let child = h.click(Role::Button, "独立窗口打开").open_windows[0].0;
    h.ctx.set_windows(child, &[Window::MAIN, child]);
    h.settle();
    h.click(Role::MultilineTextInput, "消息输入框");
    h.type_text("独立窗口草稿");
    let requested = h.shortcut(shortcut);
    assert!(requested.request_close && !requested.close_window);
    assert_eq!(h.app.chat.rooms[0].draft.text, "独立窗口草稿");

    h.ctx.set_windows(Window::MAIN, &[Window::MAIN, child]);
    h.settle();
    h.ctx.set_window_focused(false);
    assert!(!h.shortcut(shortcut).request_close);
    h.ctx.set_window_focused(true);
    let requested = h.shortcut(shortcut);
    assert!(requested.request_close && !requested.close_window);
}

#[test]
fn detached_editor_survives_reordering_and_returns_its_draft_without_cross_sending() {
    let mut app = App::default();
    app.chat.rooms = ["读书社", "放映室"]
        .into_iter()
        .enumerate()
        .map(|(i, name)| Room {
            id: (i + 1) as i64,
            name: name.into(),
            ..Room::default()
        })
        .collect();
    let mut h = Harness::with(Setup::new().size(960, 660), app);
    let child = h.click(Role::Button, "独立窗口打开").open_windows[0].0;

    // Harness 不创建系统窗口，手动提供宿主看到的窗口集合。
    let both = [Window::MAIN, child];
    h.ctx.set_windows(Window::MAIN, &both);
    h.settle();
    assert!(h.find(Role::MultilineTextInput, "消息输入框").is_none());
    let raise = h.click(Role::Button, "前往独立窗口");
    assert_eq!(raise.open_windows[0].0, child);
    h.click(Role::Button, "放映室");
    h.type_text("主窗草稿");

    // 模拟房间重排，旧索引现在指向另一个会话。
    h.app.chat.rooms.swap(0, 1);
    h.app.chat.select(0);
    h.ctx.set_windows(child, &both);
    h.settle();
    h.type_text("只发给读书社");
    h.key(Key::Enter);
    h.settle();
    h.type_text("读书社待续");
    assert_eq!(h.app.chat.room().name, "放映室");
    assert_eq!(h.app.chat.room().draft.text, "主窗草稿");
    assert!(h.app.chat.room().messages.is_empty());
    let sent = &h.app.chat.rooms[1].messages;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].text, "只发给读书社");

    assert!(h.click(Role::Button, "收回主窗口").close_window);
    h.app.chat.windows.retain(&[Window::MAIN]);
    h.ctx.set_windows(Window::MAIN, &[Window::MAIN]);
    h.settle();
    h.click(Role::Button, "读书社");
    h.type_text("！");
    assert_eq!(h.app.chat.room().draft.text, "读书社待续！");
}

#[test]
fn removed_room_closes_its_window_instead_of_handling_enter_for_the_main_room() {
    let mut h = Harness::with(Setup::new().size(960, 660), App::default());
    let child = h.click(Role::Button, "独立窗口打开").open_windows[0].0;
    h.ctx.set_windows(child, &[Window::MAIN, child]);
    h.settle();
    h.app.chat.rooms.remove(0);
    let main = h.app.chat.room_mut();
    main.draft.text = "保留在原会话".into();
    let count = main.messages.len();
    assert!(h.key(Key::Enter).close_window);
    assert!(h.find(Role::MultilineTextInput, "消息输入框").is_none());
    assert_eq!(h.app.chat.room().messages.len(), count);
    assert_eq!(h.app.chat.room().draft.text, "保留在原会话");
}
