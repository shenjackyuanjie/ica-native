//! 离线导览仅索引内置样例；点击后由调用方按普通会话入口打开。

use cpui::{IconName, Ui};

use crate::app::{demo, i18n};
use crate::model::Chat;

pub fn pick(ui: &mut Ui<'_>, chat: &Chat) -> Option<usize> {
    if !chat.is_demo() {
        return None;
    }
    let tr = i18n::text(ui);
    ui.submenu(tr.shell_demo_guide)
        .icon(IconName::Folder)
        .children(|ui| {
            let mut has_samples = false;
            for (id, topic) in [
                (demo::CHAT_SAMPLE, tr.shell_demo_message_cases),
                (demo::MEDIA_SAMPLE, tr.shell_demo_media_cases),
                (demo::WALK, tr.shell_demo_chat),
                (demo::DEVELOPMENT, tr.shell_demo_forward),
                (demo::ARCHIVE, tr.shell_demo_archive),
                (demo::LIN_ZHI, tr.shell_demo_direct),
            ] {
                // 清理会话会移动列表下标；隐藏的会话也不应通过导览重新打开。
                let Some(index) = chat
                    .rooms
                    .iter()
                    .position(|room| room.id == id && !room.hidden)
                else {
                    continue;
                };
                has_samples = true;
                if ui
                    .menu_item(topic)
                    .description(&chat.rooms[index].name)
                    .clicked()
                {
                    return Some(index);
                }
            }
            if !has_samples {
                ui.menu_label(tr.shell_demo_no_samples);
            }
            None
        })
        .flatten()
}
