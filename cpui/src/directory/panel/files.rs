//! 私聊文件页：协议没有私聊文件列表接口，只列已加载消息里的附件，下载走 `getPrivateFileUrl`。

use cpui::{IconName, Ui};

use crate::directory::files::size_text;
use crate::ica::types::files::MessageFile;
use crate::model::Chat;

/// 附件只来自已加载消息；上限避免长会话把资料卡拖慢。
const MAX_ROWS: usize = 100;

/// 好友资料页的「文件」区：列出已加载消息里的附件并交给统一下载队列。
pub fn show_private_files(ui: &mut Ui<'_>, chat: &mut Chat, index: usize) {
    let rows = attachments(chat, index);
    ui.text(format!("已加载消息中的附件 {} 个", rows.len()))
        .text_sm()
        .muted();
    if rows.is_empty() {
        ui.text("当前会话已加载的消息里没有附件").text_sm().muted();
        return;
    }
    let theme = ui.theme();
    let mut download: Option<MessageFile> = None;
    ui.column().w_fill().gap(4).children(|ui| {
        for (i, (file, author, time)) in rows.iter().enumerate() {
            ui.key(("pfile", i, &file.fid), |ui| {
                ui.row()
                    .w_fill()
                    .p(6)
                    .gap(8)
                    .rounded(6)
                    .bg(theme.muted)
                    .items_center()
                    .children(|ui| {
                        ui.icon(IconName::File).size(18).text_color(theme.accent);
                        ui.column().w_fill().gap(2).children(|ui| {
                            ui.text(file.name.as_deref().unwrap_or("附件"))
                                .font_medium()
                                .truncate();
                            let meta = meta_text(file, author, time);
                            if !meta.is_empty() {
                                ui.text(meta).text_size(11).muted().truncate();
                            }
                        });
                        if ui.button("下载").outline().small().clicked() {
                            download = Some(file.clone());
                        }
                    });
            });
        }
    });
    if let Some(file) = download {
        crate::media::transfers::start_download(ui, chat, index, &file, None, false);
    }
}

/// 只取已加载消息里的真实附件：图片走图窗，这里不重复列出。
fn attachments(chat: &Chat, index: usize) -> Vec<(MessageFile, String, String)> {
    chat.rooms[index]
        .messages
        .iter()
        .rev()
        .flat_map(|message| {
            let author = message.author.clone();
            let time = message.time.clone();
            message
                .downloads
                .iter()
                .map(move |file| (file.clone(), author.clone(), time.clone()))
        })
        .take(MAX_ROWS)
        .collect()
}

fn meta_text(file: &MessageFile, author: &str, time: &str) -> String {
    let mut meta = Vec::new();
    if let Some(size) = file.size.filter(|&n| n > 0) {
        meta.push(size_text(size.unsigned_abs()));
    }
    if !author.is_empty() {
        meta.push(format!("{author} 发送"));
    }
    if !time.is_empty() {
        meta.push(time.to_owned());
    }
    meta.join(" · ")
}
