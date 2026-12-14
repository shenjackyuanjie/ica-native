mod drafts;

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
    let dir = std::env::temp_dir().join(format!("ica-native-stickers-{uniq}"));
    let src = dir.join("src");
    std::fs::create_dir_all(&src).unwrap();
    let png = include_bytes!("../../../app/demo/city.png");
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

#[test]
fn outgoing_spacing_fills_cjk_latin_gaps_and_leaves_addressing_untouched() {
    let mentions = [Mention {
        user_id: 7,
        text: "@张三abc".into(),
    }];
    let message = Message {
        text: "提醒@张三abc看https://example.org/v2的第3版[Face: 14]".into(),
        mentions: mentions.to_vec(),
        ..Default::default()
    };
    // 关闭时正文逐字不变，草稿也不参与转换。
    assert_eq!(spacing::outgoing(message.clone(), false).text, message.text);
    let sent = spacing::outgoing(message, true).text;
    // 中文也是合法 URL 字符：紧跟链接的中文留在链接里，宁可少插空格也不破坏链接。
    assert_eq!(
        sent,
        "提醒@张三abc 看 https://example.org/v2的第3版[Face: 14]"
    );
    // @ 可见文本内的中英文不被拆开，重复发送也不会再插一遍空格。
    assert_eq!(spacing::spaced(&sent, &mentions).as_ref(), sent.as_str());
    // 含中文路径的链接整段保留：显示端按 ASCII 分段会截断，发送端不能跟着丢。
    let unicode = Message {
        text: "看这个https://example.com/中文A好".into(),
        ..Default::default()
    };
    // 中文路径整段保留，紧贴链接的中文也留在链接里。
    assert_eq!(
        spacing::outgoing(unicode, true).text,
        "看这个 https://example.com/中文A好"
    );
    // 链接后已有间隔时，正文仍按中英文规则补空格。
    let trailing = Message {
        text: "看这个https://example.com/中文A 好".into(),
        ..Default::default()
    };
    assert_eq!(
        spacing::outgoing(trailing, true).text,
        "看这个 https://example.com/中文A 好"
    );
}

#[test]
fn local_sticker_picker_sorts_by_modified_time_and_keeps_unknown_last() {
    let at = |seconds: u64| {
        let base = std::time::SystemTime::UNIX_EPOCH;
        Some(base + std::time::Duration::from_secs(seconds))
    };
    let sticker = |rel: &str, category: &str, modified| stickers::LocalSticker {
        rel_path: rel.into(),
        category: category.into(),
        name: rel.into(),
        full_path: rel.into(),
        sha256: String::new(),
        modified,
        thumb: None,
    };
    let mut hub = stickers::StickerHub::default();
    hub.selected_category = "常用".into();
    hub.locals = vec![
        sticker("常用/a.png", "常用", at(30)),
        sticker("常用/b.png", "常用", at(10)),
        sticker("常用/c.png", "常用", at(20)),
        sticker("常用/d.png", "常用", at(30)),
        sticker("常用/e.png", "常用", None),
        sticker("其他/f.png", "其他", at(40)),
    ];
    let names = |sort| {
        hub.picker_items(sort)
            .into_iter()
            .map(|item| item.name)
            .collect::<Vec<_>>()
    };
    let sort = crate::preferences::StickerSort::default;
    // 默认保持旧路径顺序；最新/最早按修改时间排序，同一时间按路径稳定排列，
    // 读不到修改时间的条目始终落在末尾。
    assert_eq!(
        names(sort()),
        [
            "常用/a.png",
            "常用/b.png",
            "常用/c.png",
            "常用/d.png",
            "常用/e.png"
        ]
    );
    assert_eq!(
        names(crate::preferences::StickerSort::Newest),
        [
            "常用/a.png",
            "常用/d.png",
            "常用/c.png",
            "常用/b.png",
            "常用/e.png"
        ]
    );
    assert_eq!(
        names(crate::preferences::StickerSort::Oldest),
        [
            "常用/b.png",
            "常用/c.png",
            "常用/a.png",
            "常用/d.png",
            "常用/e.png"
        ]
    );
}

#[test]
fn sticker_panel_layout_and_sort_follow_reading_and_bottom_panel_stays_usable() {
    let mut h = editor();
    h.app.chat.preferences.reading.sticker_sort = crate::preferences::StickerSort::Oldest;
    h.app.chat.preferences.reading.sticker_panel = crate::preferences::StickerPanelLayout::Bottom;
    h.frame();
    h.shortcut(Shortcut::new('e').ctrl());
    h.settle();
    assert_eq!(
        h.app.chat.favorites.stickers.sticker_sort,
        crate::preferences::StickerSort::Oldest
    );
    assert_eq!(
        h.app.chat.favorites.sticker_panel,
        crate::preferences::StickerPanelLayout::Bottom
    );
    // 底部停靠面板照样显示页签与当前页内容，选中后插入草稿并关闭。
    h.get(Role::Button, "QQ 表情");
    h.click(Role::Button, "Emoji");
    h.settle();
    h.click(Role::Button, "😀");
    h.settle();
    assert_eq!(h.app.chat.room().draft.text, "😀");
    assert!(h.find(Role::Button, "Emoji").is_none());
}

#[test]
fn pangu_send_spaces_new_messages_but_leaves_edit_resend_alone() {
    let mut h = editor();
    // 开关是行为型设置：只有已提交的偏好才会影响发送。
    h.app.chat.preferences.reading.pangu_send = true;
    h.type_text("看https://example.org/v2的第3版");
    h.key(Key::Enter);
    let sent = h.app.chat.room().messages.last().unwrap().text.clone();
    assert_eq!(sent, "看 https://example.org/v2的第3版");
    // 编辑重发按原消息正文提交，不再补空格。
    h.app.chat.room_mut().messages.push(Message {
        id: 9,
        mine: true,
        author: "我".into(),
        text: "第3版".into(),
        ..Default::default()
    });
    h.frame();
    h.key(Key::Up);
    assert_eq!(h.app.chat.room().draft.text, "第3版");
    h.key(Key::Enter);
    let edited = &h
        .app
        .chat
        .room()
        .messages
        .iter()
        .find(|message| message.id == 9)
        .unwrap();
    assert_eq!(edited.text, "第3版");
}

#[test]
fn copying_message_pictures_into_the_draft_reuses_the_attachment_limits() {
    // 复制到编辑区复用发送附件的上限：一条消息 9 张、单张 16 MiB。
    let lake: &[u8] = include_bytes!("../../../app/demo/lake.png");
    let mut draft = Draft::default();
    let many: Vec<Picture> = (0..10).map(|_| Picture::local(lake)).collect();
    assert_eq!(
        draft
            .copy_from(String::new(), &many, None, false)
            .unwrap_err(),
        "一条消息最多添加 9 张图片"
    );
    let oversized = Picture::local(vec![0u8; crate::model::MAX_IMAGE_BYTES + 1]);
    assert_eq!(
        draft
            .copy_from(String::new(), &[oversized], None, false)
            .unwrap_err(),
        "单张图片不能超过 16 MiB"
    );
    // 装配失败时不能留下半份草稿。
    assert!(draft.is_empty());
    // 已经有草稿时拒绝替换。
    draft.text = "正在写的草稿".into();
    assert_eq!(
        draft
            .copy_from("新的".into(), &[], None, false)
            .unwrap_err(),
        "编辑区已有草稿，请先发送或清空后再复制"
    );
    assert_eq!(draft.text, "正在写的草稿");
    // 正常复制：正文与两张本地图一起进入待发送列表。
    draft.text.clear();
    let both: Vec<Picture> = [
        &include_bytes!("../../../app/demo/lake.png")[..],
        &include_bytes!("../../../app/demo/summit.png")[..],
    ]
    .into_iter()
    .map(Picture::local)
    .collect();
    assert_eq!(
        draft
            .copy_from("看这两张".into(), &both, None, false)
            .unwrap(),
        2
    );
    assert_eq!(draft.text, "看这两张");
    assert_eq!(draft.message_parts().images.len(), 2);
}

/// 小尺寸 GIF 只有“像表情”，是不是表情要由来源决定。
fn small_gif() -> Vec<u8> {
    use image::{Delay, Frame, Rgba, RgbaImage, codecs::gif::GifEncoder};
    let mut bytes = Vec::new();
    {
        let mut encoder = GifEncoder::new(&mut bytes);
        for i in 0..2u8 {
            let pixels = RgbaImage::from_pixel(300, 300, Rgba([i, 80, 120, 255]));
            encoder
                .encode_frame(Frame::from_parts(
                    pixels,
                    0,
                    0,
                    Delay::from_numer_denom_ms(100, 1),
                ))
                .unwrap();
        }
    }
    bytes
}

#[test]
fn only_the_sticker_library_and_copied_stickers_use_the_sticker_channel() {
    let gif: Arc<[u8]> = Arc::from(small_gif());
    assert!(
        crate::media::visual::local_sticker(&gif),
        "夹具必须命中表情启发式"
    );
    // 文件选择器：小 GIF 依旧是普通图片。
    let mut picked = Draft::default();
    picked
        .attachments
        .append(std::iter::once(Ok(gif.clone())))
        .unwrap();
    assert!(!picked.message_parts().images[0].sticker);
    // 贴图库：同一张图走表情通道。
    let mut library = Draft::default();
    library
        .attachments
        .append_stickers(std::iter::once(gif.clone()))
        .unwrap();
    assert!(library.message_parts().images[0].sticker);
    // 复制一条表情消息：继续当表情发。
    let mut copied = Draft::default();
    let sticker = Picture {
        sticker: true,
        ..Picture::local(gif.clone())
    };
    copied
        .copy_from(String::new(), &[sticker], None, false)
        .unwrap();
    assert!(copied.message_parts().images[0].sticker);
    // 复制一条普通图片消息：即便尺寸像表情，也不改发送通道。
    let mut received = Draft::default();
    received
        .copy_from(
            String::new(),
            &[Picture {
                sticker: false,
                ..Picture::local(gif)
            }],
            None,
            false,
        )
        .unwrap();
    assert!(!received.message_parts().images[0].sticker);
}

#[test]
fn super_face_tab_inserts_real_marker_and_disappears_when_disabled() {
    let mut h = editor();
    h.shortcut(Shortcut::new('e').ctrl());
    h.settle();
    h.click(Role::Button, "超级表情");
    h.settle();
    let title = format!(
        "{} · 超级表情",
        crate::chat::composer::faces::name(311).expect("311 是内置表情")
    );
    h.click(Role::Button, &title);
    h.settle();
    // 点击面板插入的是真实协议文本，并带上显式意图。
    assert_eq!(h.app.chat.room().draft.text, "[QLottie: 1,311]");
    assert!(h.app.chat.room().draft.message().super_face);
    h.key(Key::Enter);
    let sent = h.app.chat.room().messages.last().cloned().expect("已发送");
    assert_eq!(sent.text, "[QLottie: 1,311]");
    assert!(sent.super_face, "面板选中的超级表情带显式意图");
    assert!(h.app.chat.room().draft.text.is_empty());
    // 手打同形文本不带意图，按普通文字发送。
    h.type_text("[QLottie: 1,311]");
    assert_eq!(h.app.chat.room().draft.text, "[QLottie: 1,311]");
    assert!(!h.app.chat.room().draft.message().super_face);
    h.key(Key::Enter);
    assert_eq!(h.app.chat.room().messages.len(), 2);
    assert!(!h.app.chat.room().messages[1].super_face);
    // 面板插入后又被改动：不再是那条标记，同样退回普通文字。
    h.shortcut(Shortcut::new('e').ctrl());
    h.settle();
    h.click(Role::Button, "超级表情");
    h.settle();
    h.click(Role::Button, &title);
    h.settle();
    h.type_text("！");
    assert!(!h.app.chat.room().draft.message().super_face);
    // 关闭超级表情：面板不再出现入口，也不展示相关表情。
    h.app.chat.room_mut().draft.text.clear();
    h.app.chat.preferences.reading.disable_super_face = true;
    h.shortcut(Shortcut::new('e').ctrl());
    h.settle();
    assert!(h.find(Role::Button, "超级表情").is_none());
    assert!(h.find(Role::Button, &title).is_none());
    h.get(Role::Button, "QQ 表情");
}

#[test]
fn copy_and_restore_clear_stale_identity_and_edit_resend_keeps_the_marker() {
    // 复制或恢复正文本身不凭文本形状升级；由真实来源显式标记后才按超级表情发送。
    let mut copied = Draft::default();
    assert_eq!(
        copied
            .copy_from("[QLottie: 1,311]".into(), &[], None, true)
            .unwrap(),
        0
    );
    assert!(!copied.message().super_face);
    // 上一份草稿残留的意图在复制新内容后被清掉，不会套到新正文上。
    let mut stale = Draft::default();
    stale.insert_super_face(311, "[QLottie: 1,311]".into());
    assert!(
        stale
            .copy_from("[QLottie: 1,311]".into(), &[], None, true)
            .is_ok()
    );
    assert!(!stale.message().super_face);
    assert!(stale.mark_super_face(), "来源确认是超级表情时可显式标记");
    assert!(stale.message().super_face);
    let mut sentence = Draft::default();
    assert!(
        sentence
            .copy_from("看[QLottie: 1,311]".into(), &[], None, true)
            .is_ok()
    );
    assert!(!sentence.message().super_face);
    // 恢复正文（待核副本/重启）同样先清旧意图，再由真实来源决定是否重新标记。
    let mut restored = Draft::default();
    restored.insert_super_face(114, "[QLottie: 13,114,5]".into());
    assert!(restored.restore_with_mentions("[QLottie: 13,114,5]".into(), vec![], vec![]));
    assert!(!restored.message().super_face);
    assert!(restored.mark_super_face());
    assert!(restored.message().super_face);
    // 编辑重发自己的超级表情：按原标记提交，不变成普通文字也不二次加空格。
    let mut h = editor();
    h.app.chat.preferences.reading.pangu_send = true;
    h.app.chat.room_mut().messages.push(Message {
        id: 9,
        mine: true,
        author: "我".into(),
        text: "[QLottie: 13,114,5]".into(),
        ..Default::default()
    });
    h.frame();
    h.key(Key::Up);
    assert_eq!(h.app.chat.room().draft.text, "[QLottie: 13,114,5]");
    assert!(h.app.chat.room().draft.editing.is_some());
    h.key(Key::Enter);
    let edited = h
        .app
        .chat
        .room()
        .messages
        .iter()
        .find(|message| message.id == 9)
        .unwrap();
    assert_eq!(edited.text, "[QLottie: 13,114,5]");
    assert!(h.app.chat.room().draft.editing.is_none());
    assert!(h.app.chat.room().draft.text.is_empty());
}
