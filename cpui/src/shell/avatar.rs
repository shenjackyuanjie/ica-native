//! 账号、会话、发言人和通讯录共用的头像控件。切换形状只改变绘制，不重取图片。

use crate::model::{Chat, Room};
use cpui::{Bitmap, Color, Gradient, Ui};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AvatarShape {
    #[default]
    Circle,
    Rounded,
}

impl AvatarShape {
    pub fn show(
        self,
        ui: &mut Ui<'_>,
        label: &str,
        color: u32,
        size: f32,
        picture: Option<&Bitmap>,
    ) {
        let radius = match self {
            Self::Circle => size / 2.0,
            Self::Rounded => size * 0.22,
        };
        if let Some(image) = picture {
            match self {
                Self::Circle => {
                    ui.avatar(label).image(image).size(size);
                }
                Self::Rounded => {
                    ui.row()
                        .size(size, size)
                        .rounded(radius)
                        .overflow_hidden()
                        .children(|ui| {
                            ui.image(image).size(size, size).alt(label);
                        });
                }
            }
            return;
        }
        let t = ui.theme();
        let ink = Color::hex(color);
        let start = t.surface.mix(ink, if t.is_dark() { 0.45 } else { 0.24 });
        let end = t.surface.mix(ink, if t.is_dark() { 0.24 } else { 0.11 });
        ui.row()
            .size(size, size)
            .center()
            .rounded(radius)
            .bg_gradient(Gradient::linear(135.0, start, end))
            .children(|ui| {
                ui.text(label)
                    .text_size(size * 0.44)
                    .font_semibold()
                    .text_color(t.foreground.mix(ink, 0.46));
            });
    }
}

pub fn room_avatar(ui: &mut Ui<'_>, chat: &Chat, room: &Room, size: f32) {
    let image =
        crate::media::avatars::for_room(chat.bridge.as_ref(), &chat.preferences, room, None);
    chat.preferences.reading().avatar_shape.show(
        ui,
        &room.avatar,
        room.color,
        size,
        image.as_ref(),
    );
}

pub fn contact_avatar(
    ui: &mut Ui<'_>,
    chat: &Chat,
    account: usize,
    remote: i64,
    group: bool,
    name: &str,
    size: f32,
) {
    let image = chat.avatar(account, remote, group);
    let initial = name.chars().next().unwrap_or('·').to_string();
    chat.preferences
        .reading()
        .avatar_shape
        .show(ui, &initial, 0x4789af, size, image.as_ref());
}
