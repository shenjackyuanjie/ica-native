use cpui::Shortcut;
use cpui_test::{Harness, Role, Setup};

use crate::{
    App,
    model::{Message, Room},
};

#[test]
fn hiding_previews_survives_narrow_search_and_keeps_the_draft() {
    let mut app = App::default();
    // 沿用旧版隐藏策略时，用户仍能从偏好入口重新启用分组栏。
    app.chat.groups.disable_chat_group = true;
    app.chat.groups.hide_chat_group_sidebar = true;
    app.chat.rooms = ["其他", "项目动态", "项目讨论"]
        .into_iter()
        .enumerate()
        .map(|(i, name)| Room {
            id: (i + 1) as i64,
            name: name.into(),
            ..Room::default()
        })
        .collect();
    app.chat.rooms[1].messages.push(Message {
        text: "会议摘要".into(),
        ..Message::default()
    });
    app.chat.rooms[2].draft.text = "待确认的草稿".into();
    let mut h = Harness::with(Setup::new().size(760, 600), app);
    h.get(Role::Label, "会议摘要");
    h.get(Role::Label, "待确认的草稿");
    assert!(h.find(Role::Button, "All Chats").is_none());
    h.click(Role::Button, "偏好设置");
    h.click(Role::Switch, "显示聊天分组栏");
    h.click(Role::Switch, "隐藏会话预览");
    h.click(Role::RadioButton, "110%");
    assert!(h.ctx.zoom() > 1.0);
    h.resize(380, 480);
    h.click(Role::RadioButton, "100%");
    assert_eq!(h.ctx.zoom(), 1.0);
    h.click(Role::Button, "完成");
    h.shortcut(Shortcut::command('k'));
    h.get(Role::Button, "All Chats");
    h.type_text("项目");
    h.get(Role::Button, "项目动态");
    assert!(h.find(Role::Button, "其他").is_none());
    assert!(h.find(Role::Label, "会议摘要").is_none());
    assert!(h.find(Role::Label, "待确认的草稿").is_none());
    h.click(Role::Button, "项目讨论");
    assert_eq!(h.app.chat.room().draft.text, "待确认的草稿");
}
