//! 账号、会话、发言人和通讯录共用的头像控件。切换形状只改变绘制，不重取图片。

use crate::model::{Chat, Message, Room};
use cpui::{Bitmap, Color, Gradient, Ui};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AvatarShape {
    #[default]
    Circle,
    Rounded,
}

impl AvatarShape {
    /// 与 [`show`](Self::show) 的绘制圆角一致，供外层描边和叠图复用。
    pub fn radius(self, size: f32) -> f32 {
        match self {
            Self::Circle => size / 2.0,
            Self::Rounded => size * 0.22,
        }
    }

    pub fn show(
        self,
        ui: &mut Ui<'_>,
        label: &str,
        color: u32,
        size: f32,
        picture: Option<&Bitmap>,
    ) {
        let radius = self.radius(size);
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

/// 会话行的群头像：右下角叠最后发言人的小头像。
///
/// 头像只在行真正绘制时请求，列表滚出视口后不会再排新的下载。
pub fn room_avatar_with_speaker(
    ui: &mut Ui<'_>,
    chat: &Chat,
    room: &Room,
    latest: Option<&Message>,
    background: Color,
    size: f32,
) {
    let Some(speaker) = speaker(chat, room, latest) else {
        room_avatar(ui, chat, room, size);
        return;
    };
    let shape = chat.preferences.reading().avatar_shape;
    let mini = (size * 0.45).round();
    // 描边用行背景色隔开两张头像，并向外突出 1px，避免被行内容裁掉。
    let ring = 2.0;
    ui.row().size(size, size).children(|ui| {
        room_avatar(ui, chat, room, size);
        ui.row()
            .absolute()
            .right(-1)
            .bottom(-1)
            .size(mini + ring * 2.0, mini + ring * 2.0)
            .rounded(shape.radius(mini) + ring)
            .bg(background)
            .center()
            .children(|ui| {
                shape.show(
                    ui,
                    &speaker.label,
                    speaker.color,
                    mini,
                    speaker.image.as_ref(),
                );
            });
    });
}

struct Speaker {
    label: String,
    color: u32,
    image: Option<Bitmap>,
}

/// 隐藏头像、隐藏预览或用户关闭叠头像时都不请求图片。
fn speaker(chat: &Chat, room: &Room, latest: Option<&Message>) -> Option<Speaker> {
    let message = latest?;
    if !room.group
        || message.system
        || message.hidden
        || message.sender_id <= 0
        || chat.preferences.hide_avatars
        || chat.preferences.hide_previews
        || chat.preferences.reading().hide_speaker_avatar
    {
        return None;
    }
    Some(Speaker {
        label: message.avatar.clone(),
        // 列表摘要没有发言人配色，退回群头像的颜色，避免冷启动时出现近黑占位。
        color: if message.color == 0 {
            room.color
        } else {
            message.color
        },
        image: crate::media::avatars::for_room(
            chat.bridge.as_ref(),
            &chat.preferences,
            room,
            Some(message.sender_id),
        ),
    })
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
