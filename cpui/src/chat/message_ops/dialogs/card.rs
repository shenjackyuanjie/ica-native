//! 结构化 JSON / XML 卡片编辑与发送。

use cpui::{IconName, Ui};
use serde_json::{Value, json};

use crate::chat::message_ops::dialogs::{RAW_CARD_DIALOG, RawCardKind};
use crate::ica::IcaCommand;
use crate::model::{Chat, Message};

pub fn show(ui: &mut Ui<'_>, chat: &mut Chat, index: usize) {
    let Some(mut dlg) = chat.rooms[index].selection.raw_card.take() else {
        if ui.is_dialog_open(RAW_CARD_DIALOG) {
            ui.close_dialog(RAW_CARD_DIALOG);
        }
        return;
    };
    if std::mem::take(&mut dlg.opening) {
        ui.open_dialog(RAW_CARD_DIALOG);
    }
    let mut submit = false;
    let mut close = false;
    ui.dialog(RAW_CARD_DIALOG)
        .title("发送 JSON / XML 结构化卡片")
        .children(|ui| {
            ui.column().w(440).gap(10).children(|ui| {
                ui.segmented(&mut dlg.kind)
                    .w_fill()
                    .aria_label("卡片格式")
                    .children(|g| {
                        g.item(RawCardKind::Json, "JSON 卡片");
                        g.item(RawCardKind::Xml, "XML 卡片");
                    });
                let area = ui
                    .textarea(&mut dlg.content)
                    .placeholder(match dlg.kind {
                        RawCardKind::Json => r#"{"app":"com.tencent.structmsg","prompt":"[卡片]","meta":{"detail":{"title":"标题","desc":"内容"}}}"#,
                        RawCardKind::Xml => r#"<msg serviceID="1"><item><title>标题</title><summary>内容</summary></item></msg>"#,
                    })
                    .aria_label("卡片源码输入")
                    .w_fill()
                    .h(180)
                    .response();
                if area.changed() {
                    dlg.error = None;
                }
                if let Some(err) = dlg.error {
                    let danger = ui.theme().danger;
                    ui.text(err).text_sm().text_color(danger);
                }
                ui.row().w_fill().gap(8).children(|ui| {
                    ui.spacer();
                    if ui.button("取消").ghost().clicked() {
                        close = true;
                    }
                    if ui.button("发送卡片").primary().icon(IconName::Send).clicked() {
                        submit = true;
                    }
                });
            });
        });

    if submit {
        let trimmed = dlg.content.trim();
        if trimmed.is_empty() {
            dlg.error = Some("请输入卡片内容");
        } else {
            let valid = match dlg.kind {
                RawCardKind::Json => serde_json::from_str::<Value>(trimmed)
                    .map(|_| ())
                    .map_err(|_| "JSON 格式无效，请检查括号与引号"),
                RawCardKind::Xml => roxmltree::Document::parse(trimmed)
                    .map(|_| ())
                    .map_err(|_| "XML 格式无效，请检查标签闭合"),
            };
            match valid {
                Ok(()) => {
                    let kind_str = match dlg.kind {
                        RawCardKind::Json => "json",
                        RawCardKind::Xml => "xml",
                    };
                    if chat.bridge.is_some() {
                        let remote_id = chat.rooms[index].remote_id;
                        let account_uid = chat.account_uid(chat.rooms[index].account);
                        let raw = json!([{"type": kind_str, "data": {"data": trimmed}}]);
                        if chat.send_command(
                            account_uid,
                            IcaCommand::SendRawMessage {
                                room_id: remote_id,
                                content: raw,
                            },
                        ) {
                            ui.toast("已提交结构化卡片").success();
                            ui.close_dialog(RAW_CARD_DIALOG);
                            return;
                        }
                        dlg.error = Some("发送失败，请检查 Bridge 连接");
                    } else {
                        let msg = Message {
                            text: format!("[{} 卡片]", kind_str.to_uppercase()),
                            code: Some(Value::String(trimmed.to_owned())),
                            ..Default::default()
                        };
                        chat.send_at(index, msg);
                        ui.toast("已发送本地演示卡片").success();
                        ui.close_dialog(RAW_CARD_DIALOG);
                        return;
                    }
                }
                Err(err) => dlg.error = Some(err),
            }
        }
    }
    if close || !ui.is_dialog_open(RAW_CARD_DIALOG) {
        ui.close_dialog(RAW_CARD_DIALOG);
        return;
    }
    chat.rooms[index].selection.raw_card = Some(dlg);
}
