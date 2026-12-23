use super::{AUTO_LABEL, DEMO_IMAGES, FILE_LABEL};
use crate::App;
use cpui_test::{Harness, Role, Setup};

#[test]
fn attachment_picker_keeps_explicit_type_and_drop_uses_auto_detection() {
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
    h.click(Role::MultilineTextInput, "消息输入框");
    h.type_text("保留原草稿");
    h.ctx.input.dropped = vec![path.clone()];
    h.frame();
    h.ctx.input.dropped.clear();
    h.settle();
    let draft = &h.app.chat.room().draft;
    let [picture] = draft.attachments.images.as_slice() else {
        panic!("拖入图片应直接进入图片草稿")
    };
    assert_eq!(picture.bytes.as_ref(), DEMO_IMAGES[0]);
    assert!(draft.attachments.file.is_none());
    assert_eq!(h.app.chat.room().draft.text, "保留原草稿");

    // 非图片拖入同样走自动识别，但只保留普通文件元数据；只有回形针菜单的
    // “作为普通文件”入口才会强制把图片当普通文件。
    let text_path = temporary.path().join("notes.txt");
    std::fs::write(&text_path, b"dragged text").unwrap();
    let mut h = Harness::with(Setup::new().size(1280, 800), App::default());
    h.click(Role::Button, "白描开发组");
    h.ctx.input.dropped = vec![text_path.clone()];
    h.frame();
    h.ctx.input.dropped.clear();
    h.settle();
    let file = h
        .app
        .chat
        .room()
        .draft
        .attachments
        .file
        .as_ref()
        .expect("拖入普通文件应直接进入文件草稿");
    assert_eq!(file.path, text_path);
    assert_eq!(file.file_type, "text/plain");
}
