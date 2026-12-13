use super::*;
use cpui::{App, Bitmap, ClipboardImage};
use cpui_test::{Harness, Role, Setup};

#[derive(Default)]
struct Editor {
    chat: Chat,
    clipboard: Option<ClipboardImage>,
}

impl App for Editor {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        crate::preferences::sync(ui, &mut self.chat);
        // 同帧内存剪贴板，Harness 不运行原生宿主，不接触系统剪贴板。
        if let Some(image) = &self.clipboard {
            ui.copy_image(image.clone());
        }
        ui.column()
            .w_fill()
            .h(height(self.chat.room()))
            .children(|ui| show(ui, &mut self.chat));
    }
}

fn editor() -> Harness<Editor> {
    let mut app = Editor::default();
    app.chat.rooms = [1, 2]
        .into_iter()
        .map(|id| Room {
            id,
            ..Default::default()
        })
        .collect();
    let mut harness = Harness::with(Setup::new().size(540, 260), app);
    harness.click(Role::MultilineTextInput, "消息输入框");
    harness
}

#[test]
fn ime_confirmation_and_unfocused_enter_never_send_or_insert_breaks() {
    let mut h = editor();
    h.type_text("已经");
    h.compose("hao");
    h.key(Key::Enter);
    h.ctx.input.preedit.clear();
    h.ctx.input.text.push('好');
    h.key(Key::Enter);
    h.ctx.set_window_focused(false);
    h.key(Key::Enter);
    assert!(h.app.chat.room().messages.is_empty());
    assert_eq!(h.app.chat.room().draft.text, "已经好");
    h.ctx.set_window_focused(true);
    h.key(Key::Left);
    h.key(Key::Enter);
    h.key(Key::Enter);
    let sent = &h.app.chat.room().messages;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].text, "已经好");
}

#[test]
fn newline_preserves_cursor_and_undo_and_only_the_configured_chord_sends() {
    let mut h = editor();
    h.type_text("甲乙");
    h.key(Key::Left);
    h.shortcut(Shortcut::new(Key::Enter).shift());
    assert_eq!(h.app.chat.room().draft.text, "甲\n乙");
    h.shortcut(Shortcut::command('z'));
    assert_eq!(h.app.chat.room().draft.text, "甲乙");
    h.app.chat.send_key = SendKey::CtrlEnter;
    h.key(Key::Enter);
    h.shortcut(Shortcut::new(Key::Enter).ctrl().shift());
    h.app.chat.send_key = SendKey::ShiftEnter;
    h.type_text("下一条");
    h.shortcut(Shortcut::new(Key::Enter).ctrl());
    h.shortcut(Shortcut::new(Key::Enter).shift());
    let sent = &h.app.chat.room().messages;
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0].text, "甲\n乙");
    assert_eq!(sent[1].text, "下一条\n");
}

fn paste(h: &mut Harness<Editor>, red: u8) -> ClipboardImage {
    let bitmap = Bitmap::from_rgba(1, 1, vec![red, 1, 2, 255]).unwrap();
    let image = ClipboardImage::from_bitmap(&bitmap).unwrap();
    h.app.clipboard = Some(image.clone());
    h.shortcut(Shortcut::command('v'));
    h.app.clipboard = None;
    image
}

#[test]
fn member_picker_preserves_identity_across_ime_edits_and_group_switches() {
    let mut h = editor();
    for room in &mut h.app.chat.rooms {
        room.account = room.id as usize;
        room.group = true;
        room.remote_id = -7;
        room.messages.push(Message {
            author: "小周".into(),
            sender_id: 100 + room.id,
            ..Default::default()
        });
    }
    h.type_text("早，");
    h.type_text("@");
    h.settle();
    h.compose("zhou");
    h.key(Key::Enter);
    h.ctx.input.preedit.clear();
    h.ctx.input.text.push('周');
    h.key(Key::Enter);
    assert_eq!(h.app.chat.room().draft.text, "早，@");
    h.key(Key::Enter);
    assert_eq!(h.app.chat.room().draft.text, "早，@小周 ");
    h.key(Key::Backspace);
    assert_eq!(h.app.chat.room().draft.text, "早，");
    h.type_text("@小周");
    assert!(h.app.chat.room().draft.message().mentions.is_empty());
    h.app.chat.select(1);
    h.frame();
    h.shortcut(Shortcut::new('m').ctrl());
    h.settle();
    h.type_text("102");
    h.key(Key::Enter);
    h.key(Key::Home);
    h.type_text("提醒：");
    paste(&mut h, 1);
    paste(&mut h, 2);
    h.key(Key::Enter);
    let sent = h.app.chat.room().messages.last().unwrap();
    assert_eq!(sent.text, "提醒：@小周 ");
    assert_eq!(
        sent.mentions,
        [Mention {
            user_id: 102,
            text: "@小周".into()
        }]
    );
    assert_eq!(sent.images.len(), 2);
    assert_eq!(h.app.chat.rooms[0].draft.text, "早，@小周");
}

#[test]
fn qq_faces_insert_at_the_cursor_and_favorites_belong_to_one_login() {
    let mut h = editor();
    h.app.chat.rooms[0].account = 1;
    h.app.chat.rooms[1].account = 2;
    h.type_text("甲乙");
    h.key(Key::Left);
    h.shortcut(Shortcut::new('e').ctrl());
    h.settle();
    h.click(Role::TextInput, "搜索 QQ 表情");
    h.type_text("微笑");
    h.click(Role::Button, "微笑 · 14");
    assert_eq!(h.app.chat.room().draft.text, "甲[Face: 14]乙");
    let png = paste(&mut h, 5);
    h.frame();
    h.click(Role::Button, "预览图片 1");
    h.click(Role::Button, "收藏表情");
    h.click(Role::Button, "移除此图");
    h.app.chat.select(1);
    h.frame();
    h.click(Role::Button, "插入表情");
    h.click(Role::Button, "收藏表情");
    assert!(h.find(Role::Button, "收藏表情 1").is_none());
    h.click(Role::Button, "返回输入框");
    h.app.chat.select(0);
    h.frame();
    h.click(Role::Button, "插入表情");
    h.click(Role::Button, "收藏表情");
    h.click(Role::Button, "收藏表情 1");
    assert_eq!(
        h.app.chat.room().draft.message().images[0].bytes.as_deref(),
        Some(png.png())
    );
}

#[test]
fn invalid_batches_and_late_failures_cannot_replace_a_new_draft() {
    let mut h = editor();
    let first = paste(&mut h, 1);
    let picture = Picture::local(first.into_png());
    let draft = &mut h.app.chat.room_mut().draft;
    let batch = [picture.bytes.clone().unwrap(), vec![1, 2, 3].into()];
    assert!(draft.attachments.append(batch.into_iter().map(Ok)).is_err());
    let many = vec![picture.bytes.clone().unwrap(); crate::model::MAX_IMAGES];
    assert!(draft.attachments.append(many.into_iter().map(Ok)).is_err());
    assert!(!draft.restore("旧消息".into(), vec![picture]));
    assert_eq!(draft.message().images.len(), 1);
    assert!(draft.text.is_empty());
    h.click(Role::Button, "移除图片 1");
    let draft = &mut h.app.chat.room_mut().draft;
    assert!(draft.is_empty());
    assert!(draft.restore("待核实".into(), vec![]));
    h.key(Key::Enter);
    assert!(h.app.chat.room().messages.is_empty());
    assert_eq!(h.app.chat.room().draft.text, "待核实");
}

#[test]
fn pasted_images_and_reply_stay_with_the_original_draft_until_sent() {
    let mut h = editor();
    h.app.chat.room_mut().messages.push(Message {
        id: 1,
        author: "甲".into(),
        text: "进展？".into(),
        ..Default::default()
    });
    h.shortcut(Shortcut::new(Key::Up).ctrl());
    h.type_text("见图");
    let first = paste(&mut h, 1);
    paste(&mut h, 2);
    let third = paste(&mut h, 3);
    h.resize(360, 420);
    h.settle();
    h.click(Role::Button, "预览图片 2");
    h.click(Role::Button, "返回编辑");
    h.type_text("。");
    assert_eq!(h.app.chat.room().draft.text, "见图。");
    h.click(Role::Button, "预览图片 2");
    h.settle();
    h.click(Role::Button, "移除此图");
    h.frame();
    h.app.chat.select(1);
    h.frame();
    assert!(h.app.chat.room().draft.is_empty() && h.app.chat.room().reply.is_none());
    h.app.chat.select(0);
    h.frame();
    h.click(Role::Button, "发送消息");
    let room = h.app.chat.room();
    let sent = room.messages.last().unwrap();
    assert_eq!(sent.quote.as_deref(), Some("甲：进展？"));
    assert_eq!(sent.text, "见图。");
    assert_eq!(room.messages.len(), 2, "图文必须合并为一条消息");
    assert_eq!(sent.images.len(), 2);
    assert_eq!(sent.images[0].bytes.as_deref(), Some(first.png()));
    assert_eq!(sent.images[1].bytes.as_deref(), Some(third.png()));
    assert!(room.draft.is_empty() && room.reply.is_none());
    h.type_text("继续");
    assert_eq!(h.app.chat.room().draft.text, "继续");
}

#[test]
fn sticker_hub_and_file_attachment_respect_categories_and_upload_bounds() {
    let uniq = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("ica-cpui-stickers-{uniq}"));
    let src = dir.join("src");
    std::fs::create_dir_all(&src).unwrap();
    let png = include_bytes!("../../demo/city.png");
    let img_path = src.join("demo.png");
    std::fs::write(&img_path, png).unwrap();

    let mut hub = stickers::StickerHub::default();
    hub.dir = Some(dir.join("store"));
    hub.loaded = true;
    hub.create_category("常用").unwrap();
    assert_eq!(
        hub.import_files(std::slice::from_ref(&img_path)).unwrap(),
        1
    );
    assert_eq!(hub.locals.len(), 1);
    assert_eq!(hub.locals[0].category, "常用");
    assert!(hub.create_category("../bad").is_err());

    hub.move_local(&hub.locals[0].rel_path.clone(), "").unwrap();
    assert_eq!(hub.locals[0].category, "");
    hub.delete_local(&hub.locals[0].rel_path.clone()).unwrap();
    assert!(hub.locals.is_empty());

    let mut draft = Draft::default();
    assert!(
        draft
            .attachments
            .load(&[img_path], false, false, true)
            .is_ok()
    );
    assert_eq!(
        draft.message().pending_file.as_ref().unwrap().name,
        "demo.png"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
