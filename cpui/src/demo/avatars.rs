//! 离线演示只使用内置插图，独立的群图与用户头像不走网络。

use cpui::Bitmap;
use std::sync::OnceLock;

pub fn avatar(id: i64, group: bool) -> Option<Bitmap> {
    // 对应 stories 中的演示群和私聊；成员从私聊、群消息和资料页看到同一张头像。
    let tile = match (group, id) {
        (true, 1) => 8,
        (true, 2) => 9,
        (true, 4) => 10,
        (true, 6) => 11,
        (true, 8) => 12,
        (false, 3) => 1,
        (false, 5) => 4,
        (false, 7) => 6,
        (false, 9) => 5,
        (false, 10) => 2,
        (false, 10001..=10008) => (id - 10001) as usize,
        _ => return None,
    };
    static TILES: OnceLock<Vec<Bitmap>> = OnceLock::new();
    TILES
        .get_or_init(|| {
            let sheet =
                image::load_from_memory(include_bytes!("avatars.webp")).expect("演示头像图集");
            (0..13)
                .map(|i| {
                    let rgba = sheet.crop_imm(i % 4 * 96, i / 4 * 96, 96, 96).into_rgba8();
                    Bitmap::from_rgba(96, 96, rgba.into_raw()).expect("演示头像尺寸")
                })
                .collect()
        })
        .get(tile)
        .cloned()
}
