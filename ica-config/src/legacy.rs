//! 仅在启动页显式迁移时转换 0.1 与早期 CPUI 的已知配置字段。

#[cfg(test)]
mod tests;

use serde::Deserialize;
use toml::{Table, Value};

use crate::IcaCfg;

const OLD_TOP: &[&str] = &[
    "agent_context",
    "cache_path",
    "chat_groups",
    "custom_chat",
    "disk_image_cache_max_bytes",
    "image_cache_max_bytes",
    "sticker_path",
    "tokio_rt_work_thread",
    "ui_setting",
];

/// 在内存里生成迁移候选，不写配置或备份，也不发起连接。
///
/// `Ok(None)` 表示不走迁移流程：可能没有旧字段，也可能连 TOML 都无法解析，
/// 调用方仍需走常规加载与报错。只有识别到旧结构却无法转换时才返回迁移错误。
pub fn convert(source: &str) -> Result<Option<IcaCfg>, &'static str> {
    let Ok(mut root) = toml::from_str::<Table>(source) else {
        return Ok(None);
    };
    let mut changed = OLD_TOP.iter().any(|key| root.contains_key(*key));
    changed |= remove_fields(
        section_mut(&mut root, "screen"),
        &["vsync", "renderer", "wgpu_backend"],
    );
    let old_noticer = remove_fields(
        section_mut(&mut root, "noticer"),
        &["auth_token", "direct_token", "default_bridge", "rooms"],
    );
    changed |= old_noticer;
    if let Some(cpui) = section_mut(&mut root, "cpui") {
        for mode in ["demo", "bridge"] {
            if let Some(settings) = section_mut(cpui, mode) {
                changed |= upgrade_cpui(settings);
            }
        }
    }
    if !changed {
        return Ok(None);
    }

    // 用当前 schema 校验整份结果：未识别的严格字段或坏值不得被静默修复。
    let old_preferences = legacy_preferences(&root);
    let mut cfg = IcaCfg::deserialize(Value::Table(root))
        .map_err(|_| "检测到旧配置，但部分字段无法迁移；请检查配置格式")?;
    if old_noticer
        && !cfg
            .bridges
            .iter()
            .any(|bridge| bridge.enable && !bridge.noticer.token.is_empty())
    {
        // 不把旧全局令牌、房间或直发权限分配给任何账号。
        cfg.noticer.enabled = false;
    }
    // 以整个连接偏好段为界：新版段中省略的字段应使用新版默认值，
    // 不能再从旧界面设置逐项补回；演示模式也不继承这些账号偏好。
    if cfg.cpui.bridge.is_none() {
        cfg.cpui.bridge = old_preferences;
    }
    Ok(Some(cfg))
}

fn section_mut<'a>(table: &'a mut Table, name: &str) -> Option<&'a mut Table> {
    table.get_mut(name)?.as_table_mut()
}

fn section<'a>(table: &'a Table, name: &str) -> Option<&'a Table> {
    table.get(name)?.as_table()
}

fn remove_fields(table: Option<&mut Table>, keys: &[&str]) -> bool {
    let Some(table) = table else { return false };
    let mut changed = false;
    for key in keys {
        changed |= table.remove(*key).is_some();
    }
    changed
}

fn move_field(table: &mut Table, from: &str, to: &str, map: impl FnOnce(Value) -> Value) -> bool {
    let Some(value) = table.remove(from) else {
        return false;
    };
    // 同时写了新字段时，以新字段为准。
    if !table.contains_key(to) {
        table.insert(to.into(), map(value));
    }
    true
}

fn choice(name: &str) -> Value {
    Value::String(name.into())
}

fn upgrade_cpui(settings: &mut Table) -> bool {
    let mut changed = move_field(settings, "compact", "reading", |value| match value {
        Value::Boolean(flag) => Value::Table(Table::from_iter([(
            "density".into(),
            choice(if flag { "Compact" } else { "Comfortable" }),
        )])),
        other => other,
    });
    if let Some(reading) = section_mut(settings, "reading") {
        changed |= move_field(
            reading,
            "newest_stickers",
            "sticker_sort",
            |value| match value {
                Value::Boolean(flag) => choice(if flag { "newest" } else { "default" }),
                other => other,
            },
        );
        changed |= move_field(
            reading,
            "preload_older",
            "optimize_method",
            |value| match value {
                // 与旧兼容层一致：旧布尔值都回到按滚动加载。
                Value::Boolean(_) => choice("scroll"),
                other => other,
            },
        );
        if reading.get("optimize_method").and_then(Value::as_str) == Some("infinite-loading") {
            reading.insert("optimize_method".into(), choice("scroll"));
            changed = true;
        }
    }
    if let Some(display) = section_mut(settings, "display") {
        let zoom = match display.get("zoom").and_then(Value::as_str) {
            Some("Small") => Some("90"),
            Some("Normal") => Some("100"),
            Some("Large") => Some("110"),
            _ => None,
        };
        if let Some(zoom) = zoom {
            display.insert("zoom".into(), choice(zoom));
            changed = true;
        }
    }
    changed
}

/// 仅从 0.1 显式写出的偏好中搬运有明确对应的字段，不覆盖已存在的 CPUI 连接偏好。
fn legacy_preferences(root: &Table) -> Option<crate::cpui::Settings> {
    let custom = section(root, "custom_chat");
    let ui = section(root, "ui_setting");
    let mut mapped = Table::new();
    let mut reading = Table::new();
    for (from, to) in [
        ("key_to_send_message", "send_key"),
        ("hide_chat_img", "hide_images"),
        ("disable_chat_group_dot", "hide_badges"),
    ] {
        copy_field(custom, from, &mut mapped, to);
    }
    if let Some(hidden) = ["disable_chat_group", "hide_chat_group_sidebar"]
        .into_iter()
        .filter_map(|key| custom?.get(key)?.as_bool())
        .reduce(|a, b| a || b)
    {
        mapped.insert("hide_rail".into(), Value::Boolean(hidden));
    }
    for (from, to) in [
        ("hide_chat_video", "hide_videos"),
        ("disable_super_face", "disable_super_face"),
        ("disable_img_swap_in_chat", "single_image"),
        ("disable_highlight_url", "disable_links"),
        ("disable_image_viewer_touch_gestures", "disable_gestures"),
        ("use_pangu_to_view_msg", "pangu_spacing"),
        ("use_pangu_to_send_msg", "pangu_send"),
        ("auto_read_on_select", "select_marks_read"),
    ] {
        copy_field(custom, from, &mut reading, to);
    }
    if let Some(newest) = custom
        .and_then(|table| table.get("sort_stickers_by_time"))
        .and_then(Value::as_bool)
    {
        reading.insert(
            "sticker_sort".into(),
            choice(if newest { "newest" } else { "default" }),
        );
    }
    copy_field(
        ui,
        "auto_fetch_history_on_room_select",
        &mut reading,
        "fetch_history_on_open",
    );
    copy_field(ui, "relation_network", &mut mapped, "relation_network");
    if !reading.is_empty() {
        mapped.insert("reading".into(), Value::Table(reading));
    }
    if let Some(contrast) = custom.and_then(|table| table.get("high_contrast_chat")) {
        mapped.insert(
            "display".into(),
            Value::Table(Table::from_iter([(
                "high_contrast".into(),
                contrast.clone(),
            )])),
        );
    }
    (!mapped.is_empty())
        .then(|| crate::cpui::Settings::deserialize(Value::Table(mapped)).ok())
        .flatten()
}

fn copy_field(source: Option<&Table>, from: &str, target: &mut Table, to: &str) {
    if let Some(value) = source.and_then(|table| table.get(from)) {
        target.insert(to.into(), value.clone());
    }
}
