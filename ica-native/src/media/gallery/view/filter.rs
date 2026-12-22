//! 筛选工具条：分类切换、批量保存与拉取入口、月份筛选和计数状态。

use crate::media::gallery::Category;
use crate::media::gallery::view::Intents;
use crate::model::Chat;
use cpui::Ui;

pub fn categories(ui: &mut Ui<'_>, chat: &mut Chat) {
    let categories = [
        (Category::All, "全部"),
        (Category::Image, "图片"),
        (Category::Sticker, "表情"),
        (Category::Animated, "动图"),
        (Category::Video, "视频"),
        (Category::File, "文件"),
    ];
    if ui.available_width() < 24.0 * ui.theme().font_size {
        ui.select(&mut chat.gallery.category, &categories)
            .w_fill()
            .aria_label("媒体分类");
    } else {
        ui.segmented(&mut chat.gallery.category)
            .w_fill()
            .aria_label("媒体分类")
            .children(|group| {
                for (category, label) in categories {
                    group.item(category, label);
                }
            });
    }
}

pub fn actions(ui: &mut Ui<'_>, chat: &mut Chat, online: bool, intents: &mut Intents) {
    ui.flow().w_fill().gap(8).items_center().children(|ui| {
        if ui.button("批量保存已加载原图").outline().small().clicked() {
            intents.trigger_batch_save = true;
        }
        if online
            && ui
                .button("拉取更多图片")
                .outline()
                .small()
                .disabled(chat.gallery.remote_loading || !chat.gallery.remote_has_more)
                .clicked()
        {
            intents.fetch_more = true;
        }
        if online && ui.button("刷新相册").outline().small().clicked() {
            intents.refresh = true;
        }
        if ui.button("关闭").ghost().small().clicked() {
            intents.close = true;
        }
    });
}

pub fn months(ui: &mut Ui<'_>, chat: &mut Chat, months: &[String]) {
    ui.flow().w_fill().gap(6).items_center().children(|ui| {
        if ui
            .button("全部月份")
            .small()
            .when(chat.gallery.month.is_none(), |button| button.primary())
            .clicked()
        {
            chat.gallery.month = None;
        }
        for month in months {
            let active = chat.gallery.month.as_deref() == Some(month.as_str());
            if ui
                .button(month)
                .small()
                .when(active, |button| button.primary())
                .clicked()
            {
                chat.gallery.month = Some(month.clone());
            }
        }
    });
}

pub fn summary(ui: &mut Ui<'_>, chat: &mut Chat, count: usize) {
    if let Some(notice) = &chat.gallery.notice {
        ui.text(notice).text_sm().muted();
    }
    ui.row().w_fill().items_center().gap(8).children(|ui| {
        ui.text(format!("共 {count} 项")).text_sm().muted();
        if chat.gallery.remote_loading {
            ui.spinner();
            ui.text("正在加载服务端图片记录…").text_sm().muted();
        }
    });
}
