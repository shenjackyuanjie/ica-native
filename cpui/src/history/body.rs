//! 普通正文保留原生选择和复制。富文本处理链接及 @，图片表情用同一行的可换行容器。

use super::content::{self, Part};
use crate::{
    composer::faces,
    model::Message,
    preferences::{Density, Reading},
};
use cpui::{Response, Ui};

pub fn show(
    ui: &mut Ui<'_>,
    message: &Message,
    group: bool,
    reading: Reading,
    mut menu: impl FnMut(&mut Ui<'_>, &Response),
) -> Option<i64> {
    let text = &message.text;
    let plain = reading.density == Density::Plain;
    let compact = reading.density.compact();
    let pangu_spacing = reading.pangu_spacing;
    let (size, height): (u32, u32) = if compact { (14, 20) } else { (15, 23) };
    if message.markdown && !plain {
        return show_markdown(ui, message, size, height, pangu_spacing, &mut menu);
    }
    let mut parts = content::parse_with(text, &message.mentions, !reading.disable_links);
    if plain {
        for part in &mut parts {
            if let Part::Face(_, raw) = part {
                *part = Part::Text(raw);
            }
        }
    }
    if matches!(parts.as_slice(), [Part::Text(_)]) {
        let (size, height) = if !plain && emoji_only(text) {
            (28, 36)
        } else {
            (size, height)
        };
        let display = if pangu_spacing {
            content::pangu(text)
        } else {
            std::borrow::Cow::Borrowed(text.as_str())
        };
        let body = ui
            .text(display.as_ref())
            .text_size(size)
            .line_height(height)
            .selectable()
            .response();
        menu(ui, &body);
        return None;
    }
    let mut person = None;
    let mut paragraph = |ui: &mut Ui<'_>, runs: &[Part<'_>]| {
        let (clicked, body) = ui
            .rich_text(|span| {
                for (index, part) in runs.iter().enumerate() {
                    match part {
                        Part::Text(s) => {
                            if pangu_spacing {
                                span.text(content::pangu(s).as_ref());
                            } else {
                                span.text(s);
                            }
                        }
                        Part::At(id, name) if group && *id > 1 => {
                            span.tag(name, index);
                        }
                        Part::At(_, name) => {
                            span.bold(name);
                        }
                        Part::Link(label) => {
                            span.link(label, index);
                        }
                        Part::Face(_, _) => unreachable!(),
                    }
                }
            })
            .text_size(size)
            .line_height(height)
            .selectable()
            .key_with_response();
        menu(ui, &body);
        if let Some(index) = clicked {
            match &runs[index] {
                Part::At(id, _) => person = Some(*id),
                Part::Link(label) => ui.open_dialog(("url", message.id, *label)),
                _ => {}
            }
        }
    };
    if parts.iter().any(|p| matches!(p, Part::Face(..))) {
        let side = if parts.len() == 1 { 36 } else { 24 };
        ui.flow().gap(0).items_center().children(|ui| {
            let mut start = 0;
            for (i, part) in parts.iter().enumerate() {
                if let Part::Face(id, raw) = part {
                    if start < i {
                        paragraph(ui, &parts[start..i]);
                    }
                    if let Some(bitmap) = faces::bitmap(*id) {
                        let name = faces::name(*id).unwrap_or(raw);
                        ui.image(&bitmap).size(side, side).alt(name).tooltip(name);
                    } else {
                        ui.text(raw);
                    }
                    start = i + 1;
                }
            }
            if start < parts.len() {
                paragraph(ui, &parts[start..]);
            }
        });
    } else {
        paragraph(ui, &parts);
    }
    // 只为仍在原消息内的地址展示二次确认。重复链接只生成一个窗口。
    for part in parts {
        if let Part::Link(label) = part
            && ui.is_dialog_open(("url", message.id, label))
            && let Some(target) = content::target(label)
        {
            link_dialog(ui, message.id, label, &target);
            break;
        }
    }
    person
}

fn show_markdown(
    ui: &mut Ui<'_>,
    message: &Message,
    size: u32,
    height: u32,
    pangu_spacing: bool,
    menu: &mut impl FnMut(&mut Ui<'_>, &Response),
) -> Option<i64> {
    let mut in_code = false;
    let t = ui.theme();
    let mut opened_url: Option<String> = None;
    ui.column().gap(4).children(|ui| {
        for (line_idx, raw_line) in message.text.lines().enumerate() {
            let trimmed = raw_line.trim_start();
            if trimmed.starts_with("```") {
                in_code = !in_code;
                continue;
            }
            let text_line = if pangu_spacing && !in_code {
                content::pangu(raw_line)
            } else {
                std::borrow::Cow::Borrowed(raw_line)
            };
            if in_code {
                let (_, r) = ui
                    .row()
                    .w_fill()
                    .px(8)
                    .py(3)
                    .rounded(4)
                    .bg(t.muted)
                    .children_with_response(|ui| {
                        ui.text(text_line.as_ref())
                            .text_sm()
                            .selectable()
                            .response()
                    });
                menu(ui, &r);
                continue;
            }
            let (line_size, bold, display) = if let Some(rest) = trimmed.strip_prefix("### ") {
                (size + 1, true, rest.to_owned())
            } else if let Some(rest) = trimmed.strip_prefix("## ") {
                (size + 2, true, rest.to_owned())
            } else if let Some(rest) = trimmed.strip_prefix("# ") {
                (size + 4, true, rest.to_owned())
            } else if let Some(rest) = trimmed
                .strip_prefix("- ")
                .or_else(|| trimmed.strip_prefix("* "))
            {
                (size, false, format!("• {rest}"))
            } else {
                (size, false, text_line.into_owned())
            };
            let (_, r) = ui.row().children_with_response(|ui| {
                let mut el = ui
                    .text(&display)
                    .text_size(line_size)
                    .line_height(height)
                    .selectable();
                if bold {
                    el = el.font_semibold();
                }
                el.response()
            });
            let _ = line_idx;
            menu(ui, &r);
        }
        if !message.button_rows.is_empty() {
            for (r_idx, row) in message.button_rows.iter().enumerate() {
                ui.flow().gap(6).children(|ui| {
                    for (b_idx, (label, url)) in row.iter().enumerate() {
                        ui.key(("md-btn", message.id, r_idx, b_idx), |ui| {
                            if ui.button(label).outline().small().clicked() {
                                if !url.is_empty() {
                                    opened_url = Some(url.clone());
                                } else {
                                    ui.toast(format!("已触发按钮：{label}"));
                                }
                            }
                        });
                    }
                });
            }
        }
    });
    if let Some(url) = opened_url {
        if let Some(parsed) = content::target(&url) {
            let _ = launch(&parsed);
        } else {
            ui.toast("按钮链接格式不受支持").warning();
        }
    }
    None
}

fn emoji_only(text: &str) -> bool {
    let mut count = 0;
    for c in text.trim().chars() {
        match c as u32 {
            0x1F3FB..=0x1F3FF | 0x200D | 0xFE0F => continue,
            0x1F300..=0x1FAFF | 0x2600..=0x27BF => count += 1,
            _ => return false,
        }
        if count > 4 {
            return false;
        }
    }
    count > 0
}

fn link_dialog(ui: &mut Ui<'_>, id: u64, label: &str, url: &reqwest::Url) {
    let key = ("url", id, label);
    ui.dialog(key).title("打开外部链接？").children(|ui| {
        ui.text(url.host_str().unwrap_or_default())
            .font_semibold()
            .w_fill()
            .line_clamp(2);
        ui.text(url.as_str())
            .w_fill()
            .text_sm()
            .muted()
            .line_clamp(5)
            .selectable();
        ui.row().w_fill().gap(6).children(|ui| {
            if ui.button("复制链接").ghost().clicked() {
                ui.copy_text(url.as_str());
                ui.close_dialog(key);
                ui.toast("已复制链接");
            }
            ui.spacer();
            if ui.button("取消").clicked() {
                ui.close_dialog(key);
            }
            if ui.button("浏览器打开").primary().clicked() {
                ui.close_dialog(key);
                if launch(url).is_err() {
                    ui.toast("无法启动浏览器，请复制链接");
                }
            }
        });
    });
}

// 只将已正规化的 HTTP(S) 地址作为单独参数，不拼接命令行。
fn launch(url: &reqwest::Url) -> std::io::Result<()> {
    let app = if cfg!(windows) {
        "explorer.exe"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let mut child = std::process::Command::new(app).arg(url.as_str()).spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}
