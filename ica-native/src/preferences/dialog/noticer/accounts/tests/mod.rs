use cpui::{App, Shortcut, Ui};
use cpui_test::{Harness, Role, Setup};
use ica_config::{NoticerBridgeConfig, NoticerRoom};

use super::Accounts;
use crate::model::Room;

struct Panel {
    editor: Accounts,
    account: usize,
    configs: [NoticerBridgeConfig; 2],
    rooms: Vec<Room>,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            editor: Accounts::default(),
            account: 1,
            configs: [
                NoticerBridgeConfig {
                    token: "fixture-alpha".into(),
                    ..Default::default()
                },
                NoticerBridgeConfig {
                    token: "fixture-bravo".into(),
                    ..Default::default()
                },
            ],
            rooms: Vec::new(),
        }
    }
}

impl App for Panel {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        self.editor.show(
            ui,
            self.account,
            &mut self.configs[self.account - 1],
            &self.rooms,
        );
    }
}

fn enter(h: &mut Harness<Panel>, name: &str, text: &str) {
    h.click(Role::TextInput, name);
    h.shortcut(Shortcut::command('a'));
    h.type_text(text);
    h.settle();
}

#[test]
fn account_search_filters_remote_ids_and_unconfirmed_edits_cannot_cross_accounts() {
    let panel = Panel {
        rooms: vec![
            Room {
                id: 12,
                account: 1,
                remote_id: -310,
                name: "合成甲组".into(),
                ..Room::default()
            },
            Room {
                id: 13,
                account: 2,
                remote_id: -310,
                name: "合成乙组".into(),
                ..Room::default()
            },
            Room {
                id: 14,
                account: 1,
                remote_id: 0,
                name: "合成无效组".into(),
                ..Room::default()
            },
        ],
        ..Panel::default()
    };
    let mut h = Harness::with(Setup::new().size(360, 760), panel);
    h.click(Role::Button, "添加房间");
    enter(&mut h, "搜索本账号已加载会话", "合成");
    h.get(Role::Button, "选择会话：合成甲组 · 群聊 310");
    assert_eq!(
        h.all(Role::Button)
            .into_iter()
            .filter(|e| e.name().is_some_and(|name| name.starts_with("选择会话：")))
            .count(),
        1
    );
    h.click(Role::Button, "选择会话：合成甲组 · 群聊 310");
    enter(&mut h, "房间别名", "仅账号甲");
    assert!(h.app.editor.unfinished());

    h.app.editor.select_room(2, -310, "不能覆盖甲的草稿");
    h.app.account = 2;
    h.settle();
    assert!(h.find(Role::Button, "确认房间").is_none());
    assert!(h.find(Role::PasswordInput, "账号令牌").is_none());
    h.app.account = 1;
    h.settle();
    h.click(Role::Button, "确认房间");
    assert_eq!(h.app.configs[0].rooms["仅账号甲"].room_id, -310);
    assert!(h.app.configs[1].rooms.is_empty());
    assert!(!h.app.editor.unfinished());
}

#[test]
fn renaming_to_a_taken_alias_preserves_both_rooms_and_keeps_the_draft() {
    let mut panel = Panel::default();
    panel.configs[0].rooms.extend([
        (
            "原别名".into(),
            NoticerRoom {
                room_id: -101,
                description: "原说明".into(),
            },
        ),
        (
            "已占用".into(),
            NoticerRoom {
                room_id: 202,
                description: "不应被覆盖".into(),
            },
        ),
    ]);
    let mut h = Harness::with(Setup::new().size(360, 760), panel);
    h.click(Role::Button, "编辑房间：原别名");
    enter(&mut h, "房间别名", " 已占用 ");
    h.click(Role::Button, "确认房间");
    assert_eq!(h.app.configs[0].rooms["原别名"].room_id, -101);
    assert_eq!(h.app.configs[0].rooms["已占用"].room_id, 202);
    assert!(h.app.editor.unfinished());
    h.get(Role::Label, "此账号已有同名房间，请换一个别名。");

    enter(&mut h, "房间别名", "新的入口");
    enter(&mut h, "房间说明", "新的说明");
    h.click(Role::Button, "确认房间");
    assert!(!h.app.configs[0].rooms.contains_key("原别名"));
    assert_eq!(h.app.configs[0].rooms["新的入口"].description, "新的说明");
    h.click(Role::Button, "编辑房间：新的入口");
    h.click(Role::Button, "移除房间");
    assert!(!h.app.configs[0].rooms.contains_key("新的入口"));

    h.app.editor.select_room(1, 580, "右键预填");
    h.settle();
    enter(&mut h, "房间别名", "重新命名的私聊");
    enter(&mut h, "群号或私聊账号", "0");
    h.click(Role::Button, "确认房间");
    assert!(h.app.editor.unfinished());
    assert!(!h.app.configs[0].rooms.contains_key("重新命名的私聊"));
    enter(&mut h, "群号或私聊账号", "581");
    h.click(Role::Button, "确认房间");
    assert_eq!(h.app.configs[0].rooms["重新命名的私聊"].room_id, 581);
}

#[test]
fn token_is_masked_and_only_explicit_confirmation_mutates_or_copies_it() {
    let mut h = Harness::with(Setup::new().size(360, 760), Panel::default());
    let current = h.get(Role::PasswordInput, "账号令牌");
    assert!(current.node.is_read_only());
    assert!(!current.node.value().unwrap().contains("fixture"));
    h.click(Role::PasswordInput, "账号令牌");
    h.shortcut(Shortcut::command('a'));
    assert!(h.shortcut(Shortcut::command('c')).clipboard.is_none());
    assert_eq!(
        h.click(Role::Button, "复制令牌").clipboard.as_deref(),
        Some("fixture-alpha")
    );

    h.click(Role::Button, "手填令牌");
    h.click(Role::PasswordInput, "新令牌");
    h.type_text("fixture-unsaved");
    h.settle();
    assert!(
        !h.get(Role::PasswordInput, "新令牌")
            .node
            .value()
            .unwrap()
            .contains("fixture")
    );
    assert!(h.app.editor.unfinished());
    assert_eq!(h.app.configs[0].token, "fixture-alpha");
    h.click(Role::Button, "取消令牌编辑");
    assert!(!h.app.editor.unfinished());

    h.click(Role::Button, "生成令牌");
    assert_eq!(h.app.configs[0].token, "fixture-alpha");
    assert!(h.click(Role::Button, "确认重置").clipboard.is_none());
    let token = &h.app.configs[0].token;
    assert!(token.len() >= 43 && token.bytes().all(|byte| byte.is_ascii_graphic()));
    assert_eq!(h.app.configs[1].token, "fixture-bravo");

    h.app.configs[0].rooms.insert(
        "合成房间".into(),
        NoticerRoom {
            room_id: -101,
            description: String::new(),
        },
    );
    h.settle();
    assert!(h.get(Role::Button, "清除令牌").node.is_disabled());
    h.app.configs[0].rooms.clear();
    h.settle();
    h.click(Role::Button, "清除令牌");
    assert!(!h.app.configs[0].token.is_empty());
    h.click(Role::Button, "确认清除");
    assert!(h.app.configs[0].token.is_empty());
}
