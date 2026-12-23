use super::{AUTO_LABEL, DEMO_IMAGES, FILE_LABEL};
use crate::App;
use cpui::Key;
use cpui_test::{Harness, Role, Setup};

#[test]
fn attachment_picker_and_drop_require_the_selected_type_before_sending() {
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("synthetic.png");
    std::fs::write(&path, DEMO_IMAGES[0]).unwrap();
    // 从真实回形针菜单选择同一张 PNG，每次都用原生文件对话框的离屏回执。
    for (choice, as_file) in [(AUTO_LABEL, false), (FILE_LABEL, true)] {
        let mut h = Harness::with(Setup::new().size(1280, 800), App::default());
        h.click(Role::Button, "白描开发组");
        h.settle();
        h.click(Role::Button, "添加文件");
        h.settle();
        let (dialog, _) = h.click(Role::MenuItem, choice).file_dialog.unwrap();
        h.ctx.input.file_dialog = Some((dialog, vec![path.clone()]));
        h.settle();
        let draft = &mut h.app.chat.room_mut().draft;
        if as_file {
            let file = draft.attachments.file.as_ref().unwrap();
            assert_eq!(file.path, path);
            assert_eq!(file.file_type, "application/octet-stream");
            assert!(draft.attachments.images.is_empty());
        } else {
            assert!(draft.attachments.file.is_none());
            let [picture] = draft.attachments.images.as_slice() else {
                panic!("应生成普通图片预览")
            };
            assert_eq!(picture.bytes.as_ref(), DEMO_IMAGES[0]);
            assert!(!picture.as_sticker);
        }
    }

    let mut h = Harness::with(Setup::new().size(1280, 800), App::default());
    h.click(Role::Button, "白描开发组");
    let before = h.app.chat.room().messages.len();
    h.click(Role::MultilineTextInput, "消息输入框");
    h.type_text("保留原草稿");
    h.ctx.input.dropped = vec![path.clone()];
    h.frame();
    h.ctx.input.dropped.clear();
    h.settle();
    h.get(Role::Button, AUTO_LABEL);
    h.key(Key::Enter);
    assert_eq!(h.app.chat.room().messages.len(), before);
    assert!(h.app.chat.room().draft.attachments.is_empty());
    assert_eq!(h.app.chat.room().draft.text, "保留原草稿");
    h.click(Role::Button, FILE_LABEL);
    let draft = &h.app.chat.room().draft;
    assert_eq!(draft.attachments.file.as_ref().unwrap().path, path);
    assert!(draft.attachments.images.is_empty());
    assert_eq!(
        h.app.chat.room().messages.len(),
        before,
        "选择类型不是发送操作"
    );
}
