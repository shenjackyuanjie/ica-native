use cpui::{Key, Shortcut};
use cpui_test::Role;

use super::super::mention_search::MentionQuery;
use super::editor;
use crate::model::Message;

#[test]
fn mention_query_matches_electron_direct_id_and_pinyin_rules() {
    let cases = [
        ("沈杰克", "shen", true),
        ("沈杰克", "hen", false),
        ("沈杰克", "sj", true),
        ("沈杰克", "sjk", true),
        ("沈杰克", "shj", false),
        ("沈杰克", "shenj", true),
        ("沈杰克", "shenji", true),
        ("沈杰克", "shenjie", true),
        ("沈杰克", "she", true),
        ("沈杰克", "shej", false),
        ("沈杰克", "jiek", true),
        ("沈杰克", "jieke", true),
        ("ds更了吗", "ds", true),
        ("ds更了吗", "gl", true),
        ("ds更了吗", "geng", true),
        ("一只绵羊2333", "yzm", true),
        ("木冷", "ml", true),
        ("木冷", "mul", true),
        ("木冷", "mleng", false),
        ("木冷", "muy", false),
        ("重庆", "cq", true),
        ("重庆", "chq", false),
        ("重庆", "zhq", false),
        ("重庆", "tq", false),
        ("王小明", "yxm", false),
        ("沈杰克", "tjk", false),
        ("略", "lue", true),
        ("虐", "nue", true),
        ("齐", "zi", true),
        ("参", "san", true),
        ("✨沈", "✨s", true),
        ("Café", "cafe", true),
        ("测试abc", "cèshì", true),
        ("曾小贤", "ceng", true),
        ("曾小贤", "zeng", true),
        ("曾小贤", "cen", true),
        ("曾小贤", "zqx", false),
        ("测试abc", "abc", true),
        ("测试abc", "ABC", true),
        ("测试abc", "ab", true),
        ("测试abc", "测试a", true),
        ("测试abc", "试a", true),
        ("测试abc", "ce shi", true),
        ("测试abc", "cesh", true),
        ("测试abc", "ceshi", true),
        ("测试abc", "ceshia", true),
        ("测试abc", "测s", false),
        ("测试abc", "ceshij", false),
        ("落辞✨eve", "✨", true),
        ("落辞✨eve", "eve", true),
        ("落辞✨eve", "EVE", true),
        ("全体成员", "quan", true),
        ("全体成员", "qtcy", true),
        ("全体成员", "qty", false),
        ("全体成员", "all", false),
        ("沈2", "shen2", false),
        ("沈2", "s2", true),
        ("测试1", "ceshi1", false),
        ("王_", "wang_", false),
        ("沈i", "sheni", false),
        ("沈v", "shenv", false),
        ("沈a", "shena", true),
        ("沈 杰", "sj", true),
        ("沈　杰", "sj", false),
        ("a　b", "ab", false),
    ];
    for (name, query, expected) in cases {
        assert_eq!(
            MentionQuery::new(query).matches(name, "999999"),
            expected,
            "query {query:?} on {name:?}"
        );
    }
    let by_id = MentionQuery::new("369");
    assert!(by_id.matches("shenjack", "3695888"));
    assert!(MentionQuery::new("").matches("任何人", "1"));
    // 原始查询优先直接匹配名称/QQ 号，保留空格与大小写语义；移除重音仅用于后续归一化。
    assert!(MentionQuery::new("lü").matches("lü", "999999"));
    assert!(!MentionQuery::new("lülü").matches("吕吕", "999999"));
    assert!(!MentionQuery::new("0 ").matches("全体成员", "0"));
    assert!(!MentionQuery::new(" 0").matches("全体成员", "0"));
    assert!(!MentionQuery::new(" 9999 ").matches("王", "999999"));
}

#[test]
fn mention_query_rejects_exponential_pinyin_segmentation() {
    let query = MentionQuery::new(&"an".repeat(24));
    assert!(!query.matches("沈杰克", "10002"));
    assert!(!query.matches("a".repeat(24).as_str(), "10003"));
}

#[test]
fn member_picker_uses_scrolling_avatar_rows_and_all_member_permissions() {
    let mut h = editor();
    let room = &mut h.app.chat.rooms[0];
    room.account = 0;
    room.group = true;
    room.remote_id = -7;
    room.messages = vec![
        Message {
            author: "我".into(),
            sender_id: 10001,
            mine: true,
            ..Default::default()
        },
        Message {
            author: "沈杰克".into(),
            sender_id: 10002,
            ..Default::default()
        },
        Message {
            author: "小周".into(),
            sender_id: 10003,
            ..Default::default()
        },
        Message {
            author: "曾小贤".into(),
            sender_id: 10004,
            ..Default::default()
        },
    ];
    h.type_text("@");
    h.settle();
    assert!(h.find(Role::Button, "全体成员").is_some());
    assert!(h.find(Role::Button, "沈杰克 · 10002").is_some());
    assert!(h.find(Role::Image, "沈").is_some(), "成员行应渲染头像");
    assert!(h.find(Role::Image, "全").is_none(), "全体成员行不渲染头像");
    assert!(
        h.find(Role::Label, "4 位成员").is_some(),
        "计数不含全体成员"
    );
    for removed in ["上一页", "下一页", "刷新成员"] {
        assert!(
            h.find(Role::Button, removed).is_none(),
            "不应再出现 {removed}"
        );
    }

    h.click(Role::TextInput, "搜索群成员");
    h.type_text("sj");
    h.settle();
    assert!(h.find(Role::Button, "沈杰克 · 10002").is_some());
    assert!(h.find(Role::Button, "全体成员").is_none());
    assert!(h.find(Role::Label, "1 位成员").is_some());
    h.key(Key::Enter);
    let draft = h.app.chat.room().draft.message();
    assert_eq!(draft.text, "@沈杰克 ");
    assert_eq!(draft.mentions.len(), 1);
    assert_eq!(draft.mentions[0].user_id, 10002);

    // 重新打开会清空上次查询；全体成员通过拼音 quan 选中并按协议 id=1 发送。
    h.shortcut(Shortcut::new('m').ctrl());
    h.settle();
    assert!(h.find(Role::Button, "全体成员").is_some());
    h.click(Role::TextInput, "搜索群成员");
    h.type_text("quan");
    h.settle();
    assert!(h.find(Role::Button, "全体成员").is_some());
    h.key(Key::Enter);
    let draft = h.app.chat.room().draft.message();
    assert!(draft.text.ends_with("@全体成员 "), "{}", draft.text);
    assert!(
        draft
            .mentions
            .iter()
            .any(|m| m.user_id == 1 && m.text == "@全体成员")
    );

    // 普通成员 / 无法确认身份时不提供全体成员条目。
    h.app.chat.rooms[0].account = 9;
    h.shortcut(Shortcut::new('m').ctrl());
    h.settle();
    h.click(Role::TextInput, "搜索群成员");
    h.type_text("quan");
    h.settle();
    assert!(h.find(Role::Button, "全体成员").is_none());
    assert!(h.find(Role::Label, "没有匹配的成员").is_some());
    h.key(Key::Escape);
    h.settle();
    assert!(
        h.find(Role::TextInput, "搜索群成员").is_none(),
        "Esc 应关闭弹窗"
    );

    // 已确认的普通成员同样不能看到全体成员（不是未知身份）。
    h.app.chat.rooms[0].account = 0;
    h.app.chat.rooms[0].messages[0].mine = false;
    crate::directory::load_members(&mut h.app.chat, 0, true).unwrap();
    h.shortcut(Shortcut::new('m').ctrl());
    h.settle();
    h.click(Role::TextInput, "搜索群成员");
    h.type_text("quan");
    h.settle();
    assert!(h.find(Role::Button, "全体成员").is_none());
    assert!(h.find(Role::Label, "没有匹配的成员").is_some());
}

#[test]
fn typed_at_with_no_match_closes_picker_and_keeps_query_in_composer() {
    let mut h = editor();
    let room = &mut h.app.chat.rooms[0];
    room.account = 0;
    room.group = true;
    room.remote_id = -7;
    room.messages = vec![Message {
        author: "沈杰克".into(),
        sender_id: 10002,
        ..Default::default()
    }];
    h.type_text("@");
    h.settle();
    assert!(h.find(Role::TextInput, "搜索群成员").is_some());
    h.type_text("zzzz");
    h.settle();
    assert!(
        h.find(Role::TextInput, "搜索群成员").is_none(),
        "无匹配时应收起弹窗"
    );
    assert_eq!(h.app.chat.room().draft.text, "@zzzz");
    for _ in 0..4 {
        h.key(Key::Backspace);
    }
    h.settle();
    assert_eq!(h.app.chat.room().draft.text, "@");
    assert!(
        h.find(Role::TextInput, "搜索群成员").is_some(),
        "删回 @ 时应重新打开"
    );

    // 空查询退格取消与 Electron SearchInput 的 breakspace 一致，保留输入框中的 @。
    let mut h = editor();
    let room = &mut h.app.chat.rooms[0];
    room.account = 0;
    room.group = true;
    room.remote_id = -7;
    room.messages = vec![Message {
        author: "沈杰克".into(),
        sender_id: 10002,
        ..Default::default()
    }];
    h.type_text("@");
    h.settle();
    h.type_text("s");
    h.settle();
    h.key(Key::Backspace);
    h.settle();
    assert!(
        h.find(Role::TextInput, "搜索群成员").is_some(),
        "删除最后一个查询字符不应关闭弹窗"
    );
    h.key(Key::Backspace);
    h.settle();
    assert!(
        h.find(Role::TextInput, "搜索群成员").is_none(),
        "空搜索退格应关闭弹窗"
    );
    assert_eq!(h.app.chat.room().draft.text, "@");
}

#[test]
fn mention_overlay_keeps_temporary_role_sort_separate_from_its_default() {
    let mut h = editor();
    let room = &mut h.app.chat.rooms[0];
    room.group = true;
    room.remote_id = -7;
    room.messages = vec![
        Message {
            sender_id: 10001,
            author: "Zed".into(),
            mine: true,
            ..Default::default()
        },
        Message {
            sender_id: 10002,
            author: "Adam".into(),
            ..Default::default()
        },
    ];
    let owner_first = |h: &super::Harness<super::Editor>| {
        h.get(Role::Button, "Zed · 10001").rect().y < h.get(Role::Button, "Adam · 10002").rect().y
    };
    let shortcut = Shortcut::new('m').ctrl();
    h.shortcut(shortcut);
    h.settle();
    assert!(owner_first(&h));
    h.click(Role::CheckBox, "管理员优先");
    h.settle();
    assert!(!owner_first(&h));
    h.click(Role::MultilineTextInput, "消息输入框");
    h.settle();
    assert!(h.find(Role::TextInput, "搜索群成员").is_none());
    h.shortcut(shortcut);
    h.settle();
    assert!(owner_first(&h));
    h.key(Key::Escape);
    h.app.chat.preferences.reading.mention_admins_first = false;
    h.shortcut(shortcut);
    h.settle();
    assert!(!owner_first(&h));
}
