use super::*;
use crate::App;
use crate::preferences::Reading;
use cpui::Shortcut;
use cpui_test::{Harness, Role, Setup};

fn fixture() -> App {
    let mut chat = Chat::connecting();
    chat.rooms = [(-3, "讨论"), (-6, "研习"), (7, "同学")]
        .into_iter()
        .enumerate()
        .map(|(i, (remote_id, name))| Room {
            id: i as i64 + 1,
            account: 1,
            remote_id,
            name: name.into(),
            group: remote_id < 0,
            ..Default::default()
        })
        .collect();
    chat.groups.apply_server(
        1,
        vec![
            ChatGroup::new("计划", vec![-3, -9]),
            ChatGroup::new_empty("收藏"),
        ],
    );
    chat.groups.select(1, Filter::Custom(0));
    open(&mut chat);
    App {
        chat,
        ..Default::default()
    }
}

#[test]
fn editing_preserves_unloaded_members_and_follows_selection_on_reorder() {
    let mut h = Harness::with(Setup::new().size(960, 640), fixture());
    h.click(Role::Button, "编辑计划");
    h.settle();
    h.shortcut(Shortcut::command('a'));
    h.type_text("课题整理");
    h.resize(380, 480);
    h.settle();
    h.click(Role::CheckBox, "讨论");
    h.click(Role::CheckBox, "研习");
    h.click(Role::Switch, "包含所有私聊");
    h.click(Role::Button, "返回列表");
    h.settle();
    h.click(Role::Button, "下移课题整理");
    h.settle();
    assert_eq!(h.app.chat.groups.custom(1)[0].name, "计划");
    h.click(Role::Button, "保存");
    let chat = &h.app.chat;
    let groups = &chat.groups;
    assert_eq!(groups.selected(1), Filter::Custom(1));
    assert_eq!(groups.custom(1)[1].rooms, [-9, -6]);
    assert_eq!(
        groups.visible(1, &chat.rooms, "", false, Reading::default()),
        [1, 2]
    );
}

#[test]
fn cancelled_deletion_and_stale_edits_do_not_replace_incoming_groups() {
    let mut h = Harness::with(Setup::new().size(380, 480), fixture());
    h.click(Role::Button, "删除计划");
    h.click(Role::Button, "取消");
    h.settle();
    assert!(!h.app.chat.groups.has_override(1));
    assert_eq!(h.app.chat.groups.selected(1), Filter::Custom(0));
    open(&mut h.app.chat);
    h.settle();
    h.click(Role::Button, "删除计划");
    h.app
        .chat
        .groups
        .apply_server(1, vec![ChatGroup::new_empty("更新")]);
    h.click(Role::Button, "保存");
    h.settle();
    assert_eq!(h.app.chat.groups.custom(1)[0].name, "更新");
    assert!(!h.app.chat.groups.has_override(1));
    h.get(Role::Button, "取消");
    assert!(h.find(Role::Button, "编辑收藏").is_none());
}

#[test]
fn restoring_a_deleted_group_requires_confirmation() {
    let mut h = Harness::with(Setup::new().size(380, 480), fixture());
    h.click(Role::Button, "删除计划");
    h.click(Role::Button, "保存");
    h.settle();
    assert_eq!(h.app.chat.groups.selected(1), Filter::All);
    open(&mut h.app.chat);
    h.settle();
    h.click(Role::Button, "恢复默认分组");
    h.settle();
    h.click(Role::Button, "取消");
    h.settle();
    assert_eq!(h.app.chat.groups.custom(1)[0].name, "收藏");
    h.click(Role::Button, "恢复默认分组");
    h.settle();
    h.click(Role::Button, "确认恢复");
    assert_eq!(h.app.chat.groups.custom(1)[0].name, "计划");
    assert!(!h.app.chat.groups.has_override(1));
}
