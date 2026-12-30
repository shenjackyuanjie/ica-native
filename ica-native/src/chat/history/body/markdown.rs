//! QQ 机器人 Markdown 只生成 CPUI 文本和受限的链接动作，不渲染 HTML 或从正文加载资源。

use cpui::{Response, Ui};
use pulldown_cmark::{CowStr, Event, Options, Parser, Tag, TagEnd, TextMergeStream};

use super::{BodyAction, content, flash_share, line_height, link_dialog};
use crate::{model::Message, preferences::Reading};

#[derive(Clone, Default)]
struct Style<'a> {
    bold: bool,
    italic: bool,
    strike: bool,
    code: bool,
    link: Option<CowStr<'a>>,
}

#[derive(Default)]
struct Line<'a> {
    heading: u32,
    quoted: bool,
    code: bool,
    runs: Vec<(CowStr<'a>, Style<'a>)>,
}

impl Line<'_> {
    fn draw(
        &mut self,
        ui: &mut Ui<'_>,
        reading: Reading,
        enabled: bool,
        menu: &mut impl FnMut(&mut Ui<'_>, &Response),
    ) -> Option<String> {
        if self.runs.is_empty() {
            return None;
        }
        let compact = reading.density.compact();
        let extra = match self.heading {
            1 => 4,
            2 => 2,
            3 => 1,
            _ => 0,
        };
        let size = if compact { 14 } else { 15 } + extra;
        let theme = ui.theme();
        let links = enabled && !reading.disable_links;
        let (clicked, response) = ui
            .column()
            .w_fill()
            .when(self.quoted || self.code, |c| {
                c.px(8).py(3).rounded(4).bg(theme.muted)
            })
            .children(|ui| {
                ui.rich_text(|span| {
                    for (text, style) in &self.runs {
                        let text = if reading.pangu_spacing && !style.code && !self.code {
                            content::pangu(text)
                        } else {
                            std::borrow::Cow::Borrowed(text.as_ref())
                        };
                        let mut run = match style.link.as_deref() {
                            Some(url) if links && (is_command(url) || web_url(url).is_some()) => {
                                span.link(&text, url)
                            }
                            Some(url) if url.starts_with("mqqapi://markdown/mention?") => {
                                span.text(&text).text_color(theme.accent)
                            }
                            _ if style.code => span.code(&text),
                            _ => span.text(&text),
                        };
                        if self.heading != 0 || style.bold {
                            run = run.font_bold();
                        }
                        if style.italic {
                            run = run.italic();
                        }
                        if style.strike {
                            run = run.line_through();
                        }
                        if self.code {
                            run.mono();
                        }
                    }
                })
                .w_fill()
                .text_size(size)
                .line_height(line_height(compact) + extra)
                .when(enabled, |text| text.selectable())
                .key_with_response()
            });
        menu(ui, &response);
        let clicked = clicked.map(str::to_owned);
        self.runs.clear();
        clicked
    }
}

fn web_url(raw: &str) -> Option<reqwest::Url> {
    raw.contains("://").then(|| content::target(raw)).flatten()
}

fn is_command(url: &str) -> bool {
    url.starts_with("mqqapi://aio/inlinecmd?")
}

pub fn show(
    ui: &mut Ui<'_>,
    message: &Message,
    range: std::ops::Range<usize>,
    reading: Reading,
    enabled: bool,
    max_width: f32,
    menu: &mut impl FnMut(&mut Ui<'_>, &Response),
) -> Option<BodyAction> {
    let mut clicked = None;
    let mut dialog = None;
    let mut line = Line::default();
    let mut style = Style::default();
    let mut images = 0_u32;
    let mut quotes = 0_u32;
    let mut lists = Vec::new();
    let parser = Parser::new_ext(&message.text[range.clone()], Options::ENABLE_STRIKETHROUGH);
    ui.column().max_w(max_width).gap(4).children(|ui| {
        for event in TextMergeStream::new(parser) {
            if images > 0 {
                match event {
                    Event::Start(Tag::Image { .. }) => images += 1,
                    Event::End(TagEnd::Image) => images -= 1,
                    _ => {}
                }
                continue;
            }
            match event {
                Event::Start(Tag::Image { .. }) => {
                    // Bridge 已将 Markdown 图片提取为消息附件；不重复显示 URL 或绕过图片加载策略。
                    if message.images.is_empty() {
                        line.runs.push(("[图片]".into(), Style::default()));
                    }
                    images = 1;
                }
                Event::Start(Tag::Link { dest_url, .. }) => {
                    if ui.is_dialog_open(("url", message.id, dest_url.as_ref())) {
                        dialog = Some(dest_url.to_string());
                    }
                    style.link = Some(dest_url);
                }
                Event::End(TagEnd::Link) => style.link = None,
                Event::Start(Tag::Strong) => style.bold = true,
                Event::End(TagEnd::Strong) => style.bold = false,
                Event::Start(Tag::Emphasis) => style.italic = true,
                Event::End(TagEnd::Emphasis) => style.italic = false,
                Event::Start(Tag::Strikethrough) => style.strike = true,
                Event::End(TagEnd::Strikethrough) => style.strike = false,
                Event::Start(Tag::Heading { level, .. }) => line.heading = level as u32,
                Event::Start(Tag::BlockQuote(_)) => {
                    quotes += 1;
                    line.quoted = true;
                }
                Event::Start(Tag::CodeBlock(_)) => line.code = true,
                Event::Start(Tag::List(start)) => lists.push(start),
                Event::End(TagEnd::List(_)) => {
                    lists.pop();
                }
                Event::Start(Tag::Item) => {
                    let prefix = if let Some(Some(number)) = lists.last_mut() {
                        let prefix = format!("{number}. ");
                        *number = number.saturating_add(1);
                        prefix.into()
                    } else {
                        "• ".into()
                    };
                    line.runs.push((prefix, Style::default()));
                }
                Event::Text(text) | Event::Html(text) | Event::InlineHtml(text) => {
                    // QQ 的空链接版本标记没有正文，不产生可见文本行。
                    if line.code {
                        for raw in text.lines() {
                            line.runs.push((raw.to_owned().into(), Style::default()));
                            line.draw(ui, reading, enabled, menu);
                        }
                    } else if !text.is_empty() {
                        line.runs.push((text, style.clone()));
                    }
                }
                Event::Code(text) => line.runs.push((
                    text,
                    Style {
                        code: true,
                        ..style.clone()
                    },
                )),
                Event::Rule => {
                    ui.separator();
                }
                Event::SoftBreak | Event::HardBreak | Event::End(_) => {
                    if let Some(url) = line.draw(ui, reading, enabled, menu) {
                        clicked = Some(url);
                    }
                    match event {
                        Event::End(TagEnd::Heading(_)) => line.heading = 0,
                        Event::End(TagEnd::CodeBlock) => line.code = false,
                        Event::End(TagEnd::BlockQuote(_)) => {
                            quotes -= 1;
                            line.quoted = quotes > 0;
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        if range.end == message.text.len() {
            for (r_idx, row) in message.button_rows.iter().enumerate() {
                ui.flow().gap(6).children(|ui| {
                    for (b_idx, (label, url)) in row.iter().enumerate() {
                        if ui.is_dialog_open(("url", message.id, url.as_str())) {
                            dialog = Some(url.clone());
                        }
                        ui.key(("md-btn", message.id, r_idx, b_idx), |ui| {
                            if ui
                                .button(label)
                                .outline()
                                .small()
                                .disabled(!enabled || reading.disable_links)
                                .clicked()
                            {
                                if url.is_empty() {
                                    ui.toast(format!("已触发按钮：{label}"));
                                } else {
                                    clicked = Some(url.clone());
                                }
                            }
                        });
                    }
                });
            }
        }
    });
    if let Some(raw) = clicked {
        if is_command(&raw) {
            let url = reqwest::Url::parse(&raw).ok()?;
            let mut query = url.query_pairs();
            let (_, command) = query.find(|(key, _)| key == "command")?;
            if !command.trim().is_empty() && !command.chars().any(char::is_control) {
                let reply = url.query_pairs().any(|(k, v)| k == "reply" && v == "true");
                return Some(BodyAction::Command(command.into_owned(), reply));
            }
        } else if let Some(url) = web_url(&raw) {
            if let Some(share) = flash_share(&url) {
                return Some(BodyAction::OpenFlash(share));
            }
            ui.open_dialog(("url", message.id, raw.as_str()));
            dialog = Some(raw);
        } else {
            ui.toast("按钮链接格式不受支持").warning();
        }
    }
    if let Some(raw) = dialog
        && let Some(url) = web_url(&raw)
    {
        link_dialog(ui, message.id, &raw, &url);
    }
    None
}
