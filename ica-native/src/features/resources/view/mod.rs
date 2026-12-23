//! 独立资源窗口的共用外壳与各自的内容。

pub mod favorites;
pub mod flash;
pub mod requests;

use crate::features::resources::{Action, Tool};
use crate::model::Chat;
use cpui::Ui;

pub fn show(
    ui: &mut Ui<'_>,
    chat: &mut Chat,
    tool: Tool,
    accounts: &[(usize, String)],
    actions: &mut Vec<Action>,
) {
    let online = chat.bridge.is_some();
    let title = tool.title(ui);
    let theme = ui.theme();
    let resources = &mut chat.resources;
    ui.column().fill().bg(theme.background).children(|ui| {
        ui.row()
            .w_fill()
            .h(54)
            .px(16)
            .gap(8)
            .items_center()
            .bg(theme.surface)
            .children(|ui| {
                ui.icon(tool.icon()).size(18).text_color(theme.accent);
                ui.text(title).font_semibold();
                if tool == Tool::Flash {
                    ui.spacer();
                    if ui.button("下载进度").outline().small().clicked() {
                        actions.push(Action::FlashDownloads);
                    }
                }
            });
        ui.column().fill().p(16).gap(10).children(|ui| match tool {
            Tool::Requests => requests::show(ui, resources, accounts, online, actions),
            Tool::Favorites => {
                let owner = resources.favorites.owner();
                favorites::show(ui, resources, owner, accounts, online, actions);
            }
            Tool::Flash => {
                if resources.flash_create.visible {
                    let browse_ready =
                        !resources.browse.pending() && resources.pending_flash.is_none();
                    super::flash_create::view::show(
                        ui,
                        &mut resources.flash_create,
                        &chat.rooms,
                        browse_ready,
                        actions,
                    );
                } else {
                    let owner = resources.browse.owner();
                    flash::show(ui, resources, owner, accounts, online, actions);
                }
            }
        });
    });
}
