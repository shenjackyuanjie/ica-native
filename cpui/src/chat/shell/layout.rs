//! 主界面分栏布局状态：只保存用户拖动后的会话列表宽度。

use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

pub const LAYOUT_FILE: &str = "layout.json";
pub const LIST_MIN: f32 = 220.0;
pub const LIST_MAX: f32 = 520.0;
pub const CONVERSATION_MIN: f32 = 360.0;
/// 与 CPUI 分栏控件留出的分隔条宽度一致，用于把保存宽度先收口到当前可见范围。
pub const DIVIDER: f32 = 5.0;

#[derive(Default, Serialize, Deserialize)]
struct LayoutFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    chat_list_width: Option<f32>,
}

/// 只接受有限的正宽度并收口到可拖动范围；损坏值退回按窗口自适应。
pub fn sanitize(width: f32) -> Option<f32> {
    (width.is_finite() && width > 0.0).then_some(width.clamp(LIST_MIN, LIST_MAX))
}

/// 状态目录沿用统一数据根，测试构建不读取真实用户目录。
pub fn state_directory() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    ica_config::paths::DataPaths::current()
        .state_dir()
        .map(Path::to_path_buf)
}

/// 读取保存的宽度；文件缺失、损坏或数值异常都回退默认宽度。
pub fn read_list_width(dir: Option<&Path>) -> Option<f32> {
    let dir = dir?;
    let bytes = fs::read(dir.join(LAYOUT_FILE)).ok()?;
    let file: LayoutFile = serde_json::from_slice(&bytes).ok()?;
    file.chat_list_width.and_then(sanitize)
}

/// 同目录临时文件写完后原子替换，写入失败保留旧布局。
pub fn write_list_width(dir: Option<&Path>, width: f32) -> Result<(), String> {
    let Some(width) = sanitize(width) else {
        return Ok(());
    };
    let Some(dir) = dir else {
        return Ok(());
    };
    let data = serde_json::to_vec(&LayoutFile {
        chat_list_width: Some(width),
    })
    .map_err(|_| "无法编码界面布局")?;
    fs::create_dir_all(dir).map_err(|_| "无法创建界面布局目录")?;
    let path = dir.join(LAYOUT_FILE);
    let temp = path.with_extension(format!("lay-{}.tmp", std::process::id()));
    let mut file = fs::File::create_new(&temp).map_err(|_| "无法创建界面布局临时文件")?;
    let written = file.write_all(&data).and_then(|()| file.sync_all());
    drop(file);
    if written.and_then(|()| fs::rename(&temp, &path)).is_err() {
        let _ = fs::remove_file(temp);
        return Err("保存界面布局失败，已保留原宽度".into());
    }
    Ok(())
}
