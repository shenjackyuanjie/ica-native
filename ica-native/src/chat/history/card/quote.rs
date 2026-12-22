//! 引用正文只显示两行。混排时按引用字号量字形簇，不沿用正文独立表情的大图尺寸。

use cpui::{Bitmap, Color, Font, TextDirection, Ui};

use crate::chat::{composer::faces, history::content};

enum Run {
    Text(String),
    Face(Bitmap, &'static str),
}

pub fn show(ui: &mut Ui<'_>, text: &str, available: f32, color: Color) {
    let text = content::readable(text);
    let mut markers = text
        .match_indices('[')
        .filter_map(|(at, _)| {
            let (id, len) = content::face_marker(&text[at..])?;
            Some((at, id, len))
        })
        .peekable();
    if markers.peek().is_none() {
        let width = quote_body_width(ui, &text, available);
        let label = ui.text(&text).text_size(12).text_color(color).line_clamp(2);
        if let Some(width) = width {
            label.w(width);
        }
        return;
    }

    let font = Font::ui(ui.theme().text_size(12.0));
    let side = ui.theme().text_size(16.0).ceil();
    let fonts = ui.font_system();
    let ellipsis = fonts.measure(font, "…").ceil();
    let mut rows = [Vec::new(), Vec::new()];
    let mut row = 0;
    let mut left = available.floor();
    let mut start = 0;
    // 第一行填满再折行；第二行仅在后面还有内容时给省略号留位。
    while start < text.len() {
        let marker = markers.peek().copied().filter(|m| m.0 == start);
        let (run, end, width) = if let Some((at, id, len)) = marker {
            let name = faces::name(id).unwrap_or("QQ 表情");
            if let Some(bitmap) = faces::bitmap(id) {
                (Run::Face(bitmap, name), at + len, side)
            } else {
                let label = format!("[{name}]");
                let width = fonts.measure(font, &label).ceil();
                (Run::Text(label), at + len, width)
            }
        } else {
            let end = markers.peek().map_or(text.len(), |m| m.0);
            let label = text[start..end].replace(['\r', '\n'], " ");
            let width = fonts.measure(font, &label).ceil();
            (Run::Text(label), end, width)
        };
        let reserve = if row == 1 && end < text.len() {
            ellipsis
        } else {
            0.0
        };
        if width + reserve <= left {
            rows[row].push((run, width));
            left -= width;
            if marker.is_some() {
                markers.next();
            }
            start = end;
            continue;
        }
        if row == 1 {
            let mut last = match run {
                Run::Text(label) => label,
                Run::Face(..) => String::new(),
            };
            last.push('…');
            rows[row].push((Run::Text(last), left));
            break;
        }
        // 只切实际文字，缺素材的表情占位和图片一样整体移到下一行。
        if let Run::Text(label) = run
            && marker.is_none()
        {
            let dir = TextDirection::of(&label);
            let mut cut = label.len();
            fonts.clusters(font, &label, dir, |cluster| {
                let edge = if dir.is_rtl() {
                    width - cluster.x
                } else {
                    cluster.x + cluster.width
                };
                if edge > left {
                    cut = cut.min(cluster.range.start);
                }
            });
            if cut > 0 {
                rows[row].push((Run::Text(label[..cut].to_owned()), left));
                start += cut;
            }
        }
        row = 1;
        left = available.floor();
    }
    ui.column().gap(0).children(|ui| {
        for line in rows.into_iter().filter(|line| !line.is_empty()) {
            ui.row().items_center().gap(0).children(|ui| {
                for (run, width) in line {
                    match run {
                        Run::Text(label) => {
                            ui.text(label)
                                .text_size(12)
                                .line_height(16)
                                .text_color(color)
                                .w(width)
                                .truncate();
                        }
                        Run::Face(bitmap, name) => {
                            ui.image(&bitmap).size(side, side).alt(name);
                        }
                    }
                }
            });
        }
    });
}

/// CPUI 的换行文本以下限最长的不可断片段；引用正文只占气泡内的可用宽，遇到超长无空格串
/// 时须显式收口，换行器才会按字素断开并保留正常的末尾省略号。
/// 仅当单行自然宽超过可用宽时测量一次，短引用继续按内容收缩，不强制撑满气泡。
fn quote_body_width(ui: &Ui<'_>, text: &str, available: f32) -> Option<f32> {
    if available <= 0.0 || text.is_empty() {
        return None;
    }
    let font = Font::ui(ui.theme().text_size(12.0));
    let fonts = ui.font_system();
    let natural = text
        .split('\n')
        .map(|line| fonts.measure(font, line.trim_end_matches([' ', '\t'])))
        .fold(0.0_f32, f32::max)
        .ceil();
    (natural > available).then_some(available)
}
