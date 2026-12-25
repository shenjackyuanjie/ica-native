use super::{DIALOG, show};
use crate::{
    ica::BridgeEvent,
    model::{Chat, Room},
};
use cpui::{App, Ui};
use cpui_test::{Harness, Setup};
use serde_json::{Value, json};

struct UploadWindow {
    chat: Chat,
    visible: bool,
}

impl App for UploadWindow {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        show(ui, &self.chat);
        self.visible = ui.is_dialog_open(DIALOG);
    }
}

fn progress(account: usize, uploaded: Value, window: &mut UploadWindow) {
    window.chat.file_uploads.event(
        account,
        &BridgeEvent::from_protocol(
            account.to_string(),
            "fileUploadProgress",
            json!({"roomId": 7, "fileName": "fixture.bin", "uploaded": uploaded, "total": 10}),
        ),
    );
}

#[test]
fn bridge_upload_popup_opens_and_waits_for_the_correct_submission() {
    let mut chat = Chat::connecting();
    chat.rooms.push(Room {
        id: 101,
        remote_id: 7,
        account: 1,
        ..Room::default()
    });
    let mut h = Harness::with(
        Setup::new().size(640, 500),
        UploadWindow {
            chat,
            visible: false,
        },
    );
    progress(1, Value::Null, &mut h.app);
    h.frame();
    assert!(h.app.visible, "准备文件时必须实际打开弹窗");

    progress(2, Value::Null, &mut h.app);
    progress(1, json!(10), &mut h.app);
    h.app.chat.file_uploads.reset(2);
    h.frame();
    assert!(
        h.app.visible,
        "其他账号断线不能清掉当前上传，100% 也不是消息提交成功"
    );

    h.app.chat.file_uploads.event(
        1,
        &BridgeEvent::from_protocol("1", "fileUploadCompleted", json!({"roomId": 7})),
    );
    h.frame();
    assert!(!h.app.visible, "提交结束后应收起弹窗");
}
