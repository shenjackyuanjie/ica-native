use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use cpui::{App, Key, Shortcut, Ui};
use cpui_test::{Harness, Role, Setup};

use crate::{
    chat::composer::{drafts, height, show},
    ica::{IcaCommand, types::message::Mention},
    model::{Chat, Message, Room},
};

// 使用独立的临时目录，不接触真实用户目录或配置。
fn temp_root(case: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("ica-native-draft-{case}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    root
}

fn room(id: i64, account: usize, remote_id: i64) -> Room {
    Room {
        id,
        account,
        remote_id,
        name: format!("会话 {remote_id}"),
        ..Default::default()
    }
}

fn chat_with(rooms: Vec<Room>, root: &Path, keys: &[(usize, &str)]) -> Chat {
    let mut chat = Chat {
        rooms,
        ..Chat::connecting()
    };
    chat.drafts.bind(root.to_path_buf(), keys);
    chat
}

fn per_room(mut chat: Chat) -> Chat {
    chat.preferences.reading.carry_draft = false;
    chat
}

#[test]
fn restart_restores_text_reply_mentions_and_attachments_under_the_same_identity() {
    let root = temp_root("roundtrip");
    let file_source = root.join("report.txt");
    let file_content = b"draft attachment";
    fs::write(&file_source, file_content).unwrap();
    let city: Arc<[u8]> = include_bytes!("../../../app/demo/city.png")
        .as_slice()
        .into();
    let summit: Arc<[u8]> = include_bytes!("../../../app/demo/summit.png")
        .as_slice()
        .into();
    let mention = Mention {
        user_id: 102,
        text: "@小周".into(),
    };
    let text = "早，@小周 收到请回复";
    let source = Message {
        id: 11,
        remote_id: "remote-1".into(),
        author: "甲".into(),
        text: "原话".into(),
        ..Default::default()
    };

    let mut first = per_room(chat_with(
        vec![room(1, 1, -100), room(2, 1, -200)],
        &root,
        &[(1, "alpha")],
    ));
    let draft = &mut first.rooms[0].draft;
    assert!(draft.restore_with_mentions(text.into(), vec![], vec![mention.clone()]));
    draft
        .attachments
        .append(std::iter::once(Ok(city.clone())))
        .unwrap();
    draft
        .attachments
        .append_stickers(std::iter::once(summit.clone()))
        .unwrap();
    first.rooms[0].reply = Some(source.as_reference());
    first.rooms[1].draft.text = "附件说明".into();
    assert!(
        first.rooms[1]
            .draft
            .attachments
            .load(std::slice::from_ref(&file_source), false, false, true)
            .is_ok()
    );
    drafts::flush(&mut first);

    let alpha = root.join("alpha");
    assert!(alpha.join("-100.json").is_file());
    assert!(alpha.join("-200.json").is_file());
    let names: Vec<String> = fs::read_dir(&alpha)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names.len(), 2, "原子写入后不留下临时文件: {names:?}");

    // 重启：账号与协议会话保持，界面键和消息本地编号都换了。
    let mut second = per_room(chat_with(
        vec![room(70, 1, -100), room(71, 1, -200)],
        &root,
        &[(1, "alpha")],
    ));
    second.rooms[0].messages.push(Message {
        id: 55,
        remote_id: "remote-1".into(),
        author: "甲".into(),
        text: "原话".into(),
        ..Default::default()
    });
    drafts::open(&mut second, 0);
    drafts::open(&mut second, 1);

    let restored = &second.rooms[0];
    assert_eq!(restored.draft.text, text);
    assert!(!restored.draft.retry, "恢复的草稿可以直接按回车发送");
    let parts = restored.draft.message_parts();
    assert_eq!(parts.mentions, vec![mention]);
    assert_eq!(parts.images.len(), 2);
    assert!(!parts.images[0].sticker);
    assert!(parts.images[1].sticker, "贴图库图片恢复后仍走表情通道");
    assert_eq!(parts.images[0].bytes.as_deref(), Some(&city[..]));
    assert_eq!(parts.images[1].bytes.as_deref(), Some(&summit[..]));
    let reply = restored.reply.as_ref().expect("引用随草稿恢复");
    assert_eq!(reply.id, 55, "引用应重新指到重启后的原消息");
    assert_eq!(reply.remote_id, "remote-1");
    assert_eq!((reply.author.as_str(), reply.text.as_str()), ("甲", "原话"));

    let parts = second.rooms[1].draft.message_parts();
    assert_eq!(parts.text, "附件说明");
    let pending = parts.pending_file.expect("普通文件随草稿恢复");
    assert_eq!(pending.name, "report.txt");
    assert_eq!(pending.path, file_source);
    assert_eq!(pending.size, file_content.len() as u64);
    assert_eq!(pending.file_type, "text/plain");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn drafts_follow_the_account_key_not_the_slot_and_damaged_files_stay_isolated() {
    let root = temp_root("isolation");
    let mut first = per_room(chat_with(vec![room(1, 1, -100)], &root, &[(1, "alpha")]));
    first.rooms[0].draft.text = "alpha 的草稿".into();
    drafts::flush(&mut first);
    let damaged = root.join("alpha").join("-300.json");
    fs::write(&damaged, b"{\"text\":\"unfinished").unwrap();
    let damaged_bytes = fs::read(&damaged).unwrap();

    // 同一账号序号换成另一个登录身份：同号会话读不到别人的草稿，也写不到别人的文件。
    let mut other = per_room(chat_with(vec![room(1, 1, -100)], &root, &[(1, "beta")]));
    drafts::open(&mut other, 0);
    assert!(other.rooms[0].draft.is_empty());
    other.rooms[0].draft.text = "beta 的草稿".into();
    drafts::flush(&mut other);

    // 重启后账号槽位对调：按账号键仍取回各自的草稿，不按序号串号。
    let mut alpha = per_room(chat_with(
        vec![room(9, 2, -100), room(10, 2, -300)],
        &root,
        &[(2, "alpha")],
    ));
    drafts::open(&mut alpha, 0);
    assert_eq!(alpha.rooms[0].draft.text, "alpha 的草稿");
    // 损坏的文件只影响它自己：不崩溃、不清空其他会话，也不在空稿时被悄悄覆盖。
    drafts::open(&mut alpha, 1);
    assert!(alpha.rooms[1].draft.is_empty());
    drafts::flush(&mut alpha);
    assert_eq!(fs::read(&damaged).unwrap(), damaged_bytes);
    // 用户重新输入后以新内容替换损坏文件，并且能被下一次启动读回。
    alpha.rooms[1].draft.text = "重新写".into();
    drafts::flush(&mut alpha);
    let mut check = per_room(chat_with(vec![room(11, 3, -300)], &root, &[(3, "alpha")]));
    drafts::open(&mut check, 0);
    assert_eq!(check.rooms[0].draft.text, "重新写");

    let mut beta = per_room(chat_with(vec![room(12, 5, -100)], &root, &[(5, "beta")]));
    drafts::open(&mut beta, 0);
    assert_eq!(beta.rooms[0].draft.text, "beta 的草稿");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn super_face_intent_survives_restart_and_keeps_the_same_outgoing_payload() {
    let root = temp_root("superface");
    let marker = "[QLottie: 1,311]";
    let source = Message {
        id: 11,
        remote_id: "remote-9".into(),
        author: "甲".into(),
        text: "原话".into(),
        ..Default::default()
    };
    let mut before_chat = per_room(chat_with(
        vec![room(1, 1, -100), room(2, 1, -200)],
        &root,
        &[(1, "alpha")],
    ));
    let before_room = &mut before_chat.rooms[0];
    before_room.messages.push(source.clone());
    before_room.reply = Some(source.as_reference());
    before_room.draft.text = marker.into();
    before_room.draft.insert_super_face(311, marker.into());
    assert!(before_room.draft.message().super_face);
    let plain = before_room.draft.message();
    let before = match crate::bridge::messages::command(before_room, -100, &plain) {
        Ok(IcaCommand::SendMessage(outgoing)) => outgoing,
        other => panic!("重启前面板选中的超级表情应走文本发送: {other:?}"),
    };
    assert!(before.reply_to.is_some(), "夹具必须带引用");
    // 同号会话里手打同形文本：不带显式超级表情意图。
    before_chat.rooms[1].draft.text = marker.into();
    assert!(!before_chat.rooms[1].draft.message().super_face);
    drafts::flush(&mut before_chat);

    // 重启后界面键和消息本地编号都变了，引用原消息加载出来后才能重新校准。
    let mut after_chat = per_room(chat_with(
        vec![room(70, 1, -100), room(71, 1, -200)],
        &root,
        &[(1, "alpha")],
    ));
    after_chat.rooms[0]
        .messages
        .push(Message { id: 55, ..source });
    drafts::open(&mut after_chat, 0);
    drafts::open(&mut after_chat, 1);

    let restored = &after_chat.rooms[0];
    assert_eq!(restored.draft.text, marker);
    let message = restored.draft.message();
    assert!(message.super_face, "面板插入的超级表情恢复后仍带显式意图");
    let after = match crate::bridge::messages::command(restored, -100, &message) {
        Ok(IcaCommand::SendMessage(outgoing)) => outgoing,
        other => panic!("恢复后应继续按超级表情发送，不能退化成普通 raw 文本: {other:?}"),
    };
    assert_eq!(
        serde_json::to_value(&after).unwrap(),
        serde_json::to_value(&before).unwrap(),
        "恢复后送出的报文应与重启前一致（含引用 reply_to）"
    );

    let typed = &after_chat.rooms[1];
    assert_eq!(typed.draft.text, marker);
    assert!(
        !typed.draft.message().super_face,
        "手打的同形文本不能因恢复升级成超级表情"
    );
    let payload = match crate::bridge::messages::command(typed, -200, &typed.draft.message()) {
        Ok(IcaCommand::SendRawMessage { room_id, content }) => {
            assert_eq!(room_id, -200);
            content
        }
        other => panic!("手打文本恢复后仍按普通文字发送: {other:?}"),
    };
    assert_eq!(
        payload,
        serde_json::json!([{"type": "text", "data": {"text": marker}}])
    );
    fs::remove_dir_all(root).unwrap();
}
struct Typing {
    chat: Chat,
}

impl App for Typing {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        crate::preferences::sync(ui, &mut self.chat);
        ui.column()
            .w_fill()
            .h(height(self.chat.room()))
            .children(|ui| show(ui, &mut self.chat));
    }
}

fn typing(root: &Path) -> Harness<Typing> {
    let chat = chat_with(
        vec![room(1, 1, -100), room(2, 1, -200)],
        root,
        &[(1, "alpha")],
    );
    let mut h = Harness::with(Setup::new().size(540, 260), Typing { chat });
    h.click(Role::MultilineTextInput, "消息输入框");
    h
}

#[test]
fn typing_autosaves_switching_flushes_and_sending_or_clearing_removes_the_copy() {
    let root = temp_root("lifecycle");
    let path = root.join("alpha").join("carry.json");
    let mut h = typing(&root);
    h.type_text("还没发出去的草稿");
    h.advance(Duration::from_millis(600));
    assert!(path.is_file(), "停止输入后应把草稿写入磁盘");
    h.type_text("，再补一句");
    // 默认平移：切到另一会话时草稿跟着走，账号级挂盘文件保持最新内容。
    h.app.chat.select(1);
    h.frame();
    let text = "还没发出去的草稿，再补一句";
    assert_eq!(
        h.app.chat.rooms[1].draft.text, text,
        "草稿应随切换进入新会话"
    );
    assert!(
        h.app.chat.rooms[0].draft.is_empty(),
        "原会话不再保留这份草稿"
    );
    let saved: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved["text"], text);
    h.app.chat.select(0);
    h.frame();
    assert_eq!(h.app.chat.room().draft.text, text);
    assert!(h.app.chat.rooms[1].draft.is_empty());

    // 发送成功：输入区清空，落盘副本同时删除。
    h.click(Role::Button, "发送消息");
    h.frame();
    assert_eq!(h.app.chat.room().messages.last().unwrap().text, text);
    assert!(h.app.chat.room().draft.is_empty());
    assert!(!path.exists(), "发送成功后应清理草稿文件");

    // 手动清空同样立即删除，不必等到节流时间。
    h.type_text("准备清空");
    h.advance(Duration::from_millis(600));
    assert!(path.is_file());
    h.shortcut(Shortcut::command('a'));
    h.key(Key::Backspace);
    h.frame();
    assert!(h.app.chat.room().draft.text.is_empty());
    assert!(!path.exists(), "清空输入区后应清理草稿文件");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn carrying_into_room_keeps_unread_per_room_draft_intact() {
    let root = temp_root("carry-keeps-room-draft");
    let account_dir = root.join("alpha");
    fs::create_dir_all(&account_dir).unwrap();
    let room_file = account_dir.join("-200.json");
    let room_draft = "{\"text\":\"B 房间的独立草稿\"}".as_bytes();
    fs::write(&room_file, room_draft).unwrap();

    let mut chat = chat_with(
        vec![room(1, 1, -100), room(2, 1, -200)],
        &root,
        &[(1, "alpha")],
    );
    drafts::open(&mut chat, 0);
    chat.rooms[0].draft.text = "A 的平移稿".into();
    drafts::switch(&mut chat, 0, 1);
    chat.selected = 1;
    drafts::open(&mut chat, 1);
    assert_eq!(chat.rooms[1].draft.text, "A 的平移稿");
    chat.rooms[1].draft.text = "A 的平移稿，到 B 后补充".into();
    drafts::flush(&mut chat);

    let carry: serde_json::Value =
        serde_json::from_slice(&fs::read(account_dir.join("carry.json")).unwrap()).unwrap();
    assert_eq!(carry["text"], "A 的平移稿，到 B 后补充");
    assert_eq!(
        fs::read(&room_file).unwrap(),
        room_draft,
        "未读的 B 房间独立草稿不能被平移保存清理或覆盖"
    );
    fs::remove_dir_all(root).unwrap();
}
