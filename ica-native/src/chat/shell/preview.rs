//! 会话列表的单行摘要：复用聊天正文的标记解析，普通 QQ 表情只显示本地首帧。

use std::borrow::Cow;

use cpui::{Font, Sizing, Ui};

use crate::chat::{
    composer::faces,
    history::{self, Part},
    superface,
};
use crate::{app::i18n::Text, model::Message};

const PREVIEW_CHARS: usize = 80;
const SPEAKER_CHARS: usize = 12;
const TEXT_SIZE: u32 = 12;
const FACE_SIDE: f32 = 16.;
const ELLIPSIS: &str = "…";

pub enum Run {
    Text(String),
    Face(u16),
}

#[derive(Default)]
pub struct Summary(pub Vec<Run>);

impl Summary {
    pub fn plain(text: &str) -> Self {
        Self(vec![Run::Text(text.to_owned())])
    }

    fn push_text(&mut self, text: &str) {
        if let Some(Run::Text(last)) = self.0.last_mut() {
            last.push_str(text);
        } else if !text.is_empty() {
            self.0.push(Run::Text(text.to_owned()));
        }
    }

    fn push_excerpt(&mut self, raw: &str, inline_faces: bool) {
        let decoded = superface::summary(raw);
        let parts = if matches!(decoded, Cow::Owned(_)) {
            // 整条超级表情仍只显示现有文字摘要。
            vec![Part::Text(&decoded)]
        } else {
            history::parse_with(&decoded, &[], false)
        };
        let (mut left, mut started) = (PREVIEW_CHARS, false);
        for part in parts {
            if left == 0 {
                break;
            }
            let text = match &part {
                Part::Face(id, _) if inline_faces => {
                    self.0.push(Run::Face(*id));
                    left -= 1;
                    started = true;
                    continue;
                }
                Part::At(_, name) => name.as_ref(),
                Part::Face(_, text) | Part::Text(text) | Part::Link(text) => text,
            };
            let text = if started { text } else { text.trim_start() };
            let kept = history::face_safe_prefix(text, left);
            self.push_text(&kept.replace(char::is_whitespace, " "));
            if kept.len() < text.len() {
                break;
            }
            left -= kept.chars().count();
            started |= !kept.is_empty();
        }
    }

    pub fn show(&self, ui: &mut Ui<'_>, speaker: Option<&str>) {
        let (head, rest) = match self.0.split_first() {
            Some((Run::Text(text), rest)) => (text.as_str(), rest),
            _ => ("", self.0.as_slice()),
        };
        if rest.is_empty() {
            line_text(ui, speaker, head, Sizing::FILL);
            return;
        }
        // 此宽度已扣除未读徽标、提及和草稿提示。
        ui.row()
            .w_fill()
            .items_center()
            .overflow_hidden()
            .children(|ui| {
                let mut left = ui.available_width();
                let mut font = Font::ui(TEXT_SIZE as f32 * ui.theme().text_scale);
                let ellipsis = ui.font_system().measure(font, ELLIPSIS).ceil();
                font.tabular_nums = true;
                let speaker_width = speaker.map_or(0., |name| ui.font_system().measure(font, name));
                font.tabular_nums = false;
                if (speaker.is_some() || !head.is_empty())
                    && !place_text(ui, font, speaker, speaker_width, head, ellipsis, &mut left)
                {
                    return;
                }
                for (i, run) in rest.iter().enumerate() {
                    let reserve = if i + 1 < rest.len() { ellipsis } else { 0. };
                    let fallback;
                    let text = match run {
                        Run::Text(text) => text.as_str(),
                        Run::Face(id) => {
                            if left < FACE_SIDE + reserve {
                                line_text(ui, None, ELLIPSIS, left.into());
                                return;
                            }
                            let name = faces::name(*id).unwrap_or("QQ 表情");
                            if let Some(bitmap) = faces::bitmap(*id) {
                                ui.image(&bitmap).size(FACE_SIDE, FACE_SIDE).alt(name);
                                left -= FACE_SIDE;
                                continue;
                            }
                            fallback = format!("[{name}]");
                            &fallback
                        }
                    };
                    if !place_text(ui, font, None, 0., text, reserve, &mut left) {
                        break;
                    }
                }
            });
    }
}

/// 原生单行省略负责截断文字；下一个表情放不下时也要留下一个省略号。
fn place_text(
    ui: &mut Ui<'_>,
    font: Font,
    speaker: Option<&str>,
    speaker_width: f32,
    text: &str,
    reserve: f32,
    left: &mut f32,
) -> bool {
    let width = (speaker_width + ui.font_system().measure(font, text)).ceil();
    if width > *left - reserve {
        if width <= *left {
            line_text(ui, speaker, &format!("{text}{ELLIPSIS}"), (*left).into());
        } else {
            line_text(ui, speaker, text, (*left).into());
        }
        return false;
    }
    line_text(ui, speaker, text, width.into());
    *left -= width;
    true
}

fn line_text(ui: &mut Ui<'_>, speaker: Option<&str>, text: &str, width: Sizing) {
    let accent = ui.theme().accent;
    ui.rich_text::<()>(|run| {
        if let Some(speaker) = speaker {
            // CPUI 0.4.0 #534：相邻非 ASCII 同字体分段会叠画。让发言人仍用等宽数字，
            // 正文用普通数字；其余文字段由图片隔开，不在同一富文本中新增分段。
            run.text(speaker).tabular_nums(true).text_color(accent);
        }
        if !text.is_empty() {
            run.text(text).tabular_nums(false).muted();
        }
    })
    .text_size(TEXT_SIZE)
    .truncate()
    .w(width);
}

/// 没有可显示的正文时仍保留最后活动时间。
pub fn time(message: Option<&Message>, activity: i64) -> Option<Cow<'_, str>> {
    if let Some(m) = message.filter(|m| !m.time.is_empty()) {
        return Some(Cow::Borrowed(&m.time));
    }
    if activity <= 0 {
        return None;
    }
    let local = chrono::DateTime::from_timestamp_millis(activity)?.with_timezone(&chrono::Local);
    Some(Cow::Owned(local.format("%H:%M").to_string()))
}

pub fn excerpt(text: &str) -> Summary {
    let mut result = Summary::default();
    result.push_excerpt(text, true);
    result
}

/// 群聊预览用同一套本人称呼；私聊、系统消息、隐藏消息和他人的空名不显示。
pub fn speaker(message: Option<&Message>, group: bool, tr: &Text) -> Option<String> {
    let message = message?;
    let author = if message.mine {
        tr.rail_me
    } else {
        &message.author
    };
    (group && !message.system && !message.hidden && !author.is_empty()).then(|| {
        let mut name: String = author.chars().take(SPEAKER_CHARS).collect();
        if author.chars().count() > SPEAKER_CHARS {
            name.push('…');
        }
        format!("{name}：")
    })
}

/// 无消息时回退到会话副标题；有消息时先给图片和文件提示，再接正文。
pub fn summary(message: Option<&Message>, fallback: &str, tr: &Text) -> Summary {
    let Some(last) = message else {
        return excerpt(fallback);
    };
    if let Some(reason) = last.visibility.redaction() {
        return Summary::plain(reason.label());
    }
    let mut s = Summary::default();
    if last.images.len() > 1 {
        s.push_text(&format!("[{} {}] ", last.images.len(), tr.images_suffix));
    } else if !last.images.is_empty() {
        s.push_text(tr.image);
        s.push_text(" ");
    }
    if let Some(file) = &last.file {
        s.push_text(tr.file);
        s.push_text(" ");
        s.push_excerpt(file, false);
        s.push_text(" ");
    }
    s.push_excerpt(&last.text, true);
    s
}
