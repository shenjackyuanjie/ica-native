mod drafts;
mod mentions;
mod offline_demo;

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
        let selected = self.chat.selected;
        faces::show_layout(ui, &mut self.chat, selected, |ui, chat| {
            ui.column()
                .w_fill()
                .h(height(chat.room()))
                .children(|ui| show(ui, chat));
        });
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
    let mut harness = Harness::with(Setup::new().size(900, 620), app);
    harness.click(Role::MultilineTextInput, "消息输入框");
    harness
}

#[test]
fn reply_preview_decodes_mentions_without_changing_the_outgoing_quote() {
    let mut h = editor();
    let raw = "请看 <IcaAt qq=23>@小明&amp;</IcaAt>";
    let original = Message {
        id: 7,
        remote_id: "synthetic-original".into(),
        author: "合成发言人".into(),
        text: raw.into(),
        ..Default::default()
    };
    h.app.chat.room_mut().reply = Some(original.as_reference());
    h.app.chat.room_mut().messages.push(original);
    h.type_text("收到");
    h.get(Role::Label, "合成发言人：请看 @小明&");

    let room = h.app.chat.room();
    assert_eq!(room.reply.as_ref().unwrap().text, raw);
    let crate::ica::IcaCommand::SendMessage(outgoing) =
        crate::bridge::messages::command(room, -100, &room.draft.message()).unwrap()
    else {
        panic!("回复应走普通文本发送");
    };
    let reply = outgoing.reply_to.unwrap();
    assert_eq!(reply.msg_id, "synthetic-original");
    assert_eq!(reply.content, raw);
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
fn up_to_edit_places_the_caret_at_the_end_once() {
    let mut h = editor();
    h.app.chat.room_mut().messages.push(Message {
        id: 9,
        mine: true,
        text: "第一行\n末行🙂".into(),
        ..Default::default()
    });

    h.key(Key::Up);
    h.type_text("补充");
    assert_eq!(h.app.chat.room().draft.text, "第一行\n末行🙂补充");

    h.key(Key::Left);
    h.type_text("再");
    assert_eq!(h.app.chat.room().draft.text, "第一行\n末行🙂补再充");
}

#[test]
fn up_to_edit_preserves_a_reply_draft_and_skips_unsupported_messages() {
    let mut h = editor();
    let original = Message {
        id: 7,
        remote_id: "原回复对象".into(),
        text: "引用草稿".into(),
        ..Default::default()
    };
    let room = h.app.chat.room_mut();
    room.reply = Some(original.as_reference());
    room.messages.extend([
        original,
        Message {
            id: 8,
            mine: true,
            text: "可编辑正文".into(),
            ..Default::default()
        },
        Message {
            id: 9,
            mine: true,
            text: "卡片摘要".into(),
            code: Some(serde_json::json!({"app":"fixture"})),
            ..Default::default()
        },
    ]);
    h.key(Key::Up);
    let room = h.app.chat.room();
    assert!(room.draft.editing.is_none());
    assert_eq!(room.reply.as_ref().unwrap().remote_id, "原回复对象");

    h.app.chat.room_mut().reply = None;
    h.key(Key::Up);
    assert_eq!(
        h.app.chat.room().draft.editing.as_ref().unwrap().local_id,
        8
    );
    h.type_text("续写");
    assert_eq!(h.app.chat.room().draft.text, "可编辑正文续写");

    h.app
        .chat
        .room_mut()
        .draft
        .editing
        .as_mut()
        .unwrap()
        .sending = true;
    h.frame();
    h.type_text("回执前的额外输入");
    assert_eq!(h.app.chat.room().draft.text, "可编辑正文续写");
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
fn window_image_paste_respects_existing_input_and_focuses_once() {
    struct PasteWindow {
        app: crate::App,
        image: ClipboardImage,
        open_dialog: bool,
    }

    impl App for PasteWindow {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            ui.copy_image(self.image.clone());
            if std::mem::take(&mut self.open_dialog) {
                ui.open_dialog("synthetic-paste-dialog");
            }
            ui.dialog("synthetic-paste-dialog")
                .title("合成对话框")
                .children(|ui| {
                    ui.text("弹窗不接收图片");
                });
            App::ui(&mut self.app, ui);
        }
    }

    let mut app = crate::App::default();
    app.chat.rooms = vec![Room {
        id: 1,
        name: "合成会话".into(),
        ..Default::default()
    }];
    let rgba = Bitmap::from_rgba(1, 1, vec![70, 1, 2, 255]).unwrap();
    let image = ClipboardImage::from_bitmap(&rgba).unwrap();
    let mut h = Harness::with(
        Setup::new().size(960, 690),
        PasteWindow {
            app,
            image,
            open_dialog: false,
        },
    );
    h.ctx.set_keymap(window_keymap());
    let paste = Shortcut::command('v');
    let count = |window: &PasteWindow| window.app.chat.room().draft.attachments.images.len();
    let focused = |h: &Harness<PasteWindow>| {
        h.focused()
            .and_then(|field| field.name().map(str::to_owned))
    };

    // 已打开会话的搜索有焦点时，既不附图，也不抢走原本的文本粘贴。
    h.shortcut(Shortcut::command('f'));
    h.ctx.input.text.push_str("合成搜索文本");
    h.shortcut(paste);
    assert_eq!(focused(&h).as_deref(), Some("搜索已加载消息"));
    h.shortcut(paste);
    assert_eq!(count(&h.app), 0);
    h.key(Key::Escape);

    // 非文本模态也拥有键盘；随后普通窗口中的文本粘贴仍不能切换焦点。
    h.app.open_dialog = true;
    h.frame();
    h.shortcut(paste);
    assert_eq!(count(&h.app), 0);
    h.key(Key::Escape);
    h.click(Role::Button, "互动与卡片");
    h.shortcut(paste);
    assert_eq!(count(&h.app), 0, "组成区菜单开启时不接收回退粘贴");
    h.key(Key::Escape);
    h.ctx.input.text.push_str("普通文本");
    h.shortcut(paste);
    assert_eq!(count(&h.app), 0);
    assert_ne!(focused(&h).as_deref(), Some("消息输入框"));

    h.shortcut(paste);
    assert_eq!(count(&h.app), 1);
    assert_eq!(focused(&h).as_deref(), Some("消息输入框"));
    assert!(h.app.app.chat.room().messages.is_empty());
    // 再次粘贴时，已聚焦输入框只走原来的路径；回退不能再附一份。
    h.shortcut(paste);
    assert_eq!(count(&h.app), 2);
    h.key(Key::Escape);
    assert!(h.app.app.chat.main_room_index().is_none());
    h.shortcut(paste);
    assert_eq!(count(&h.app), 2);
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
    h.click(Role::Button, "收藏");
    assert!(h.find(Role::Button, "收藏表情 1").is_none());
    h.click(Role::Button, "关闭表情面板");
    h.app.chat.select(0);
    h.frame();
    h.click(Role::Button, "插入表情");
    h.click(Role::Button, "收藏");
    h.click(Role::Button, "收藏表情 1");
    assert_eq!(
        h.app.chat.room().draft.message().images[0].bytes.as_deref(),
        Some(png.png())
    );
}

#[test]
fn local_sticker_tiles_keep_their_size_on_the_first_frame_back() {
    let mut h = editor();
    let hub = &mut h.app.chat.favorites.stickers;
    let root = std::env::temp_dir().join("ica-native-synthetic-sticker-grid");
    hub.dir = Some(root.clone());
    hub.loaded = true;
    let tile = Bitmap::from_rgba(32, 16, [225, 120, 19, 255].repeat(32 * 16)).unwrap();
    hub.locals = (1..=24)
        .map(|i| {
            let file = format!("{i:02}.png");
            stickers::LocalSticker {
                rel_path: file.clone(),
                category: String::new(),
                name: format!("合成贴图 {i:02}"),
                full_path: root.join(file),
                sha256: String::new(),
                modified: None,
                thumb: Some(tile.clone()),
            }
        })
        .collect();
    h.click(Role::Button, "插入表情");
    h.click(Role::Button, "贴图");
    h.settle();
    let first = |h: &Harness<Editor>| h.get(Role::Image, "合成贴图 01").rect();
    let stable = first(&h);
    let stable_rail = h.get(Role::Button, "默认").rect();
    h.click(Role::Button, "表情");
    h.settle();
    h.get(Role::TextInput, "搜索 QQ 表情");
    assert!(h.find(Role::Image, "合成贴图 01").is_none());

    // click 返回松开鼠标后的首帧，在任何 settle 或下一个时钟刻度前取实际绘制布局。
    h.click(Role::Button, "贴图");
    let immediate = first(&h);
    assert!(
        (stable.w - immediate.w).abs() < 1.
            && (stable.h - immediate.h).abs() < 1.
            && (stable.x - immediate.x).abs() < 1.
            && (stable.y - immediate.y).abs() < 1.,
        "回切首帧不应出现放大或横移：首帧 {immediate:?}，稳定帧 {stable:?}"
    );
    let rail = h.get(Role::Button, "默认").rect();
    assert!((rail.x - stable_rail.x).abs() < 1., "分类栏首帧应就位");
    let hit = h.get(Role::Button, "合成贴图 01").rect();
    assert!(
        hit.h <= immediate.h + 10.0 && hit.h < hit.w,
        "横图的边框不能占满方格"
    );
    let fourth = h.get(Role::Image, "合成贴图 04").rect();
    assert!((fourth.y - immediate.y).abs() < 1. && fourth.x + fourth.w < rail.x);

    let (x, y) = h.get(Role::Button, "调整表情面板宽度").center();
    h.press_at((x, y));
    h.move_to((x - 60., y));
    h.release_at((x - 60., y));
    h.settle();
    assert!(
        first(&h).w > stable.w + 10.,
        "用户实际拖宽面板后仍应重新排版"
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

    // 复制到编辑区复用发送附件的上限，失败不留半份草稿。
    let lake: &[u8] = include_bytes!("../../../app/demo/lake.png");
    let mut draft = Draft::default();
    let many: Vec<Picture> = (0..10).map(|_| Picture::local(lake)).collect();
    assert_eq!(
        draft
            .copy_from(String::new(), &many, None, false)
            .unwrap_err(),
        "一条消息最多添加 9 张图片"
    );
    let oversized = Picture::local(vec![0u8; crate::model::MAX_SEND_IMAGE_BYTES + 1]);
    assert_eq!(
        draft
            .copy_from(String::new(), &[oversized], None, false)
            .unwrap_err(),
        "单张图片不能超过 64 MiB"
    );
    assert!(draft.is_empty(), "装配失败时不能留下半份草稿");
    draft.text = "正在写的草稿".into();
    assert_eq!(
        draft
            .copy_from("新的".into(), &[], None, false)
            .unwrap_err(),
        "编辑区已有草稿，请先发送或清空后再复制"
    );
    assert_eq!(draft.text, "正在写的草稿");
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
    // 已保存的发送设置只影响新消息；编辑重发按原正文提交，不二次补空格。
    let mut h = editor();
    h.app.chat.preferences.reading.pangu_send = true;
    h.type_text("看https://example.org/v2的第3版");
    h.key(Key::Enter);
    let sent = h.app.chat.room().messages.last().unwrap().text.clone();
    assert_eq!(sent, "看 https://example.org/v2的第3版");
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
    let edited = h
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
fn large_canvas_keeps_original_when_draft_preview_exceeds_budget() {
    // 真实的 6400×6400 逻辑画布，只写一个小帧，不在测试中分配整幅 RGBA。
    let mut bytes = Vec::new();
    {
        let mut encoder =
            gif::Encoder::new(&mut bytes, 6400, 6400, &[0, 0, 0, 255, 255, 255]).unwrap();
        let frame = gif::Frame::from_indexed_pixels(1, 1, vec![1], None);
        encoder.write_frame(&frame).unwrap();
    }
    let original: Arc<[u8]> = bytes.into();
    let mut draft = Draft::default();
    draft
        .attachments
        .append(std::iter::once(Ok(original.clone())))
        .unwrap();
    assert!(draft.attachments.images[0].thumbnail.is_none());
    let command =
        crate::bridge::messages::command(&Room::default(), -7, &draft.message_parts()).unwrap();
    let crate::ica::IcaCommand::SendImageMessage {
        image_data,
        as_sticker: false,
        ..
    } = command
    else {
        panic!("预览降级不能阻止普通原图发送");
    };
    assert_eq!(image_data, original);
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
    let title = format!(
        "{} · 超级表情",
        crate::chat::composer::faces::name(311).expect("311 是内置表情")
    );
    h.click(Role::Button, &title);
    h.settle();
    // 点击面板插入的是真实协议文本，并带上显式意图。
    assert_eq!(h.app.chat.room().draft.text, "[QLottie: 1,311]");
    assert!(h.app.chat.room().draft.message().super_face);
    h.click(Role::Button, "关闭表情面板");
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
    h.click(Role::Button, &title);
    h.settle();
    h.type_text("！");
    assert!(!h.app.chat.room().draft.message().super_face);
    // 关闭超级表情：面板不再出现入口，也不展示相关表情。
    h.app.chat.room_mut().draft.text.clear();
    h.app.chat.preferences.reading.disable_super_face = true;
    h.settle();
    assert!(h.find(Role::Label, "超级表情").is_none());
    assert!(h.find(Role::Button, &title).is_none());
    h.get(Role::Button, "表情");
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
