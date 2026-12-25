//! 普通正文保留原生选择和复制。富文本处理链接及 @，图片表情用同一行的可换行容器。

use crate::chat::history::content::{self, Part};
use crate::chat::superface::{self, SuperFace};
use crate::features::resources::flash_share;
use crate::{chat::composer::faces, model::Message, preferences::Reading};
use cpui::{Font, Response, Sizing, Ui};

pub enum BodyAction {
    Mention(i64, String),
    OpenFlash(String),
}

pub struct BodyInteraction {
    pub group: bool,
    pub enabled: bool,
}

pub fn line_height(compact: bool) -> u32 {
    if compact { 20 } else { 23 }
}

pub fn show(
    ui: &mut Ui<'_>,
    message: &Message,
    range: std::ops::Range<usize>,
    interaction: BodyInteraction,
    reading: Reading,
    max_width: f32,
    mut menu: impl FnMut(&mut Ui<'_>, &Response),
) -> Option<BodyAction> {
    let text = &message.text[range.clone()];
    let BodyInteraction { group, enabled } = interaction;
    let plain = reading.density.text_only();
    // 超级表情：整条正文就是一个 QLottie 标记且未关闭、非纯文本布局时按大图动画渲染；
    // 关闭偏好或纯文本布局降级为普通 QQ 表情标记，混在文字里的同形文本按原文显示。
    let downgraded;
    let text: &str = match superface::parse(text) {
        Some(face) if !plain && !reading.disable_super_face => {
            super_face(ui, &face, text, enabled, &mut menu);
            return None;
        }
        Some(face) => {
            downgraded = superface::downgrade(face.face_id);
            &downgraded
        }
        None => text,
    };
    let compact = reading.density.compact();
    let standalone = range.start == 0
        && range.end == message.text.len()
        && message.images.is_empty()
        && message.downloads.is_empty()
        && message.file.is_none()
        && message.pending_file.is_none()
        && message.forward.is_none();
    let pangu_spacing = reading.pangu_spacing;
    let size: u32 = if compact { 14 } else { 15 };
    let height = line_height(compact);
    if message.markdown && !plain {
        return show_markdown(ui, message, range, reading, enabled, &mut menu);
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
        let (size, height) = if !plain && standalone && emoji_only(text) {
            (28, 36)
        } else {
            (size, height)
        };
        let display = if pangu_spacing {
            content::pangu(text)
        } else {
            std::borrow::Cow::Borrowed(text)
        };
        let width = paragraph_width(ui, display.split_whitespace(), size, max_width);
        let body = ui
            .text(display.as_ref())
            .w(width)
            .text_size(size)
            .line_height(height)
            .when(enabled, |text| text.selectable())
            .response();
        menu(ui, &body);
        return None;
    }
    let mut action = None;
    let mut paragraph = |ui: &mut Ui<'_>, runs: &[Part<'_>]| {
        let words = runs
            .iter()
            .filter_map(|part| match part {
                Part::Text(text) | Part::Link(text) => Some(*text),
                Part::At(_, name) => Some(name.as_ref()),
                Part::Face(..) => None,
            })
            .flat_map(str::split_whitespace);
        let width = paragraph_width(ui, words, size, max_width);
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
            .w(width)
            .text_size(size)
            .line_height(height)
            .when(enabled, |text| text.selectable())
            .key_with_response();
        menu(ui, &body);
        if enabled && let Some(index) = clicked {
            match &runs[index] {
                Part::At(id, name) => action = Some(BodyAction::Mention(*id, name.to_string())),
                Part::Link(label) => {
                    if let Some(share) = content::target(label).as_ref().and_then(flash_share) {
                        action = Some(BodyAction::OpenFlash(share));
                    } else {
                        ui.open_dialog(("url", message.id, *label));
                    }
                }
                _ => {}
            }
        }
    };
    if parts.iter().any(|p| matches!(p, Part::Face(..))) {
        let side = if standalone && parts.len() == 1 {
            36
        } else {
            24
        };
        ui.flow().gap(0).items_center().children(|ui| {
            let mut start = 0;
            for (i, part) in parts.iter().enumerate() {
                if let Part::Face(id, raw) = part {
                    if start < i {
                        paragraph(ui, &parts[start..i]);
                    }
                    if let Some(bitmap) = faces::bitmap(*id) {
                        let name = faces::name(*id).unwrap_or(raw);
                        ui.image(&bitmap).size(side, side).alt(name);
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
    action
}

/// 普通文本与富文本只在不可断片段超过内宽时改用固定宽度，交给 CPUI 按字素折行。
fn paragraph_width<'a>(
    ui: &Ui<'_>,
    mut words: impl Iterator<Item = &'a str>,
    size: u32,
    max_width: f32,
) -> Sizing {
    if max_width.is_finite() && max_width > 0.0 {
        let font = Font::ui(ui.theme().text_size(size as f32));
        if words.any(|word| ui.font_system().measure(font, word) > max_width) {
            return Sizing::Fixed(max_width);
        }
    }
    Sizing::Fit
}

fn show_markdown(
    ui: &mut Ui<'_>,
    message: &Message,
    range: std::ops::Range<usize>,
    reading: Reading,
    enabled: bool,
    menu: &mut impl FnMut(&mut Ui<'_>, &Response),
) -> Option<BodyAction> {
    let compact = reading.density.compact();
    let size: u32 = if compact { 14 } else { 15 };
    let height = line_height(compact);
    let pangu_spacing = reading.pangu_spacing;
    let mut in_code = false;
    let t = ui.theme();
    let mut opened_url: Option<String> = None;
    ui.column().gap(4).children(|ui| {
        for (line_idx, raw_line) in message.text[range.clone()].lines().enumerate() {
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
                            .when(enabled, |text| text.selectable())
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
                    .when(enabled, |text| text.selectable());
                if bold {
                    el = el.font_semibold();
                }
                el.response()
            });
            let _ = line_idx;
            menu(ui, &r);
        }
        if range.end == message.text.len() && !message.button_rows.is_empty() {
            for (r_idx, row) in message.button_rows.iter().enumerate() {
                ui.flow().gap(6).children(|ui| {
                    for (b_idx, (label, url)) in row.iter().enumerate() {
                        ui.key(("md-btn", message.id, r_idx, b_idx), |ui| {
                            if ui
                                .button(label)
                                .outline()
                                .small()
                                .disabled(!enabled)
                                .clicked()
                            {
                                if url.is_empty() {
                                    ui.toast(format!("已触发按钮：{label}"));
                                } else {
                                    opened_url = Some(url.clone());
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
            if let Some(share) = flash_share(&parsed) {
                if !reading.disable_links {
                    return Some(BodyAction::OpenFlash(share));
                }
            } else {
                let _ = launch(&parsed);
            }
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

pub fn link_dialog(ui: &mut Ui<'_>, id: u64, label: &str, url: &reqwest::Url) {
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

// 只把已正规化的 HTTP(S) 地址交给系统关联，不交给资源管理器解释命令行。
pub fn launch(url: &reqwest::Url) -> std::io::Result<()> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    open_web_link(url.as_str())
}

#[cfg(windows)]
fn open_web_link(url: &str) -> std::io::Result<()> {
    use windows_sys::Win32::UI::{
        Shell::{SEE_MASK_FLAG_NO_UI, SHELLEXECUTEINFOW, ShellExecuteExW},
        WindowsAndMessaging::SW_SHOWNORMAL,
    };

    let wide_url = url
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();
    let mut request = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_FLAG_NO_UI,
        lpVerb: windows_sys::core::w!("open"),
        lpFile: wide_url.as_ptr(),
        nShow: SW_SHOWNORMAL,
        ..Default::default()
    };
    // 安全：结构尺寸正确；动词和 URL 均以 NUL 结尾，缓冲区在系统调用返回前有效。
    if unsafe { ShellExecuteExW(&raw mut request) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(windows))]
fn open_web_link(url: &str) -> std::io::Result<()> {
    let app = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let mut child = std::process::Command::new(app).arg(url).spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// 超级表情的大图边长：资源多为 128px，缩到 120px 既清楚又不挤占气泡。
const SUPER_FACE: f32 = 120.0;

/// 大图动画渲染：优先用内置表情资源的动图帧（经 Motion 解码，沿用帧数、像素与缓存上限），
/// 帧未就绪、动效被关闭或资源本身只有一帧时回退同编号的静态大图；缺资源时显示原文。
fn super_face(
    ui: &mut Ui<'_>,
    face: &SuperFace,
    raw: &str,
    enabled: bool,
    menu: &mut impl FnMut(&mut Ui<'_>, &Response),
) {
    let frame =
        faces::asset(face.face_id).and_then(|bytes| crate::media::motion::shared_frame(ui, &bytes));
    let bitmap = match &frame {
        Some((bitmap, _)) => Some(bitmap.clone()),
        None => faces::still(face.face_id),
    };
    let Some(bitmap) = bitmap else {
        let body = ui
            .text(raw)
            .when(enabled, |text| text.selectable())
            .response();
        menu(ui, &body);
        return;
    };
    let name = faces::name(face.face_id).unwrap_or("超级表情");
    let lottie = face.lottie_id;
    let detail = match face.result_id {
        Some(result) => format!("超级表情 · {name} · 结果 {result}"),
        None => format!("超级表情 · {name} · 动画 {lottie}"),
    };
    if let Some((_, delay)) = frame {
        ui.request_repaint_after(delay);
    }
    let (w, h) = bitmap.size();
    let scale = SUPER_FACE / w.max(h).max(1) as f32;
    let ((), image) = ui.row().children_with_response(|ui| {
        ui.image(&bitmap)
            .size(w as f32 * scale, h as f32 * scale)
            .alt(detail.clone());
    });
    menu(ui, &image);
}
