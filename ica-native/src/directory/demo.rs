//! 离线目录使用的合成身份及头像导出，不改变已有会话（和草稿）的键。

use std::path::{Component, Path};

// 在群消息、成员列表中使用发言人编号；已有的演示私聊保留原来的协议房间键。
const DIRECTS: [(i64, i64); 5] = [(3, 10002), (5, 10005), (7, 10007), (9, 10006), (10, 10003)];
pub const WALK_ROOM: i64 = 1;
pub const CONTACT_ONLY: (i64, &str, &str) = (10004, "小雨", "路线联络");

pub fn member_id(direct: i64) -> i64 {
    DIRECTS
        .iter()
        .find_map(|&(room, id)| (room == direct).then_some(id))
        .unwrap_or(direct)
}

pub fn direct_room(id: i64) -> i64 {
    DIRECTS
        .iter()
        .find_map(|&(room, member)| (member == id).then_some(room))
        .unwrap_or(id)
}

pub fn save_avatar(path: &Path, remote: i64, group: bool) -> Result<(), &'static str> {
    if !path.is_absolute()
        || path.components().any(|c| matches!(c, Component::ParentDir))
        || !path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
    {
        return Err("演示头像请选择本地 .png 文件");
    }
    #[cfg(windows)]
    {
        use std::path::Prefix;
        if !matches!(path.components().next(), Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
            || path
                .file_name()
                .and_then(|name| name.to_str())
                .is_none_or(|name| name.contains(':'))
        {
            return Err("演示头像请选择本地 .png 文件");
        }
    }
    let id = if group { remote } else { member_id(remote) };
    let bitmap = crate::app::demo::avatar(id, group).ok_or("此联系人没有内置演示头像")?;
    let (width, height) = bitmap.size();
    image::save_buffer_with_format(
        path,
        bitmap.rgba(),
        width,
        height,
        image::ColorType::Rgba8,
        image::ImageFormat::Png,
    )
    .map_err(|_| "无法写入演示头像")
}
