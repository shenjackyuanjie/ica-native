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

#[test]
fn pasted_image_and_reply_stay_with_the_original_draft_until_sent() {
    let mut h = editor();
    h.app.chat.room_mut().messages.push(Message {
        id: 1,
        author: "甲".into(),
        text: "进展？".into(),
        ..Default::default()
    });
    h.shortcut(Shortcut::new(Key::Up).ctrl());
    h.type_text("见图");
    let bitmap = Bitmap::from_rgba(1, 1, vec![0, 1, 2, 255]).unwrap();
    let image = ClipboardImage::from_bitmap(&bitmap).unwrap();
    h.app.clipboard = Some(image.clone());
    h.shortcut(Shortcut::command('v'));
    h.app.clipboard = None;
    h.app.chat.select(1);
    h.frame();
    assert!(h.app.chat.room().draft.is_empty() && h.app.chat.room().reply.is_none());
    h.app.chat.select(0);
    h.frame();
    h.click(Role::Button, "发送消息");
    let room = h.app.chat.room();
    let sent = room.messages.last().unwrap();
    assert_eq!(sent.quote.as_deref(), Some("甲：进展？"));
    assert_eq!(sent.text, "见图");
    assert_eq!(sent.image.as_deref(), Some(image.png()));
    assert!(room.draft.is_empty() && room.reply.is_none());
    h.type_text("继续");
    assert_eq!(h.app.chat.room().draft.text, "继续");
}
