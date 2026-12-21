//! 资源面板的视图层：一扇窗口、分类切换与各 tab 的内容。

pub mod favorites;
pub mod flash;
pub mod requests;

use crate::features::resources::{Action, DIALOG, Tab};
use crate::model::Chat;
use cpui::Ui;

/// 面板主窗口。视图只读状态并记录动作，动作在窗口闭包外由 `resources::run` 执行。
pub fn show_main(
    ui: &mut Ui<'_>,
    chat: &mut Chat,
    accounts: &[(usize, String)],
    actions: &mut Vec<Action>,
) {
    let online = chat.bridge.is_some();
    let owner = chat.resources.browse.owner();
    let height = (ui.window_size().1 - 200.0).clamp(280.0, 560.0);
    let resources = &mut chat.resources;
    ui.dialog(DIALOG)
        .title("QQ 验证请求 · 收藏 · 闪传")
        .children(|ui| {
            ui.column().w_fill().h(height).gap(10).children(|ui| {
                let _ = ui
                    .segmented(&mut resources.tab)
                    .w_fill()
                    .aria_label("资源视图")
                    .children(|group| {
                        group.item(Tab::Requests, "验证请求");
                        group.item(Tab::Favorites, "QQ 收藏");
                        group.item(Tab::Flash, "QQ 闪传");
                    });
                match resources.tab {
                    Tab::Requests => requests::show(ui, resources, accounts, online, actions),
                    Tab::Favorites => {
                        favorites::show(ui, resources, owner, accounts, online, actions);
                    }
                    Tab::Flash => flash::show(ui, resources, owner, accounts, online, actions),
                }
            });
        });
}
