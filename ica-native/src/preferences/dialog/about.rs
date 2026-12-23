//! 关于页：版本、运行信息、项目主页与最近的更新日志。

use cpui::{IconName, Ui};

use crate::preferences::dialog::Editor;

const HOMEPAGE: &str = "https://github.com/shenjackyuanjie/ica-native";
const CHANGELOG_URL: &str = "https://github.com/shenjackyuanjie/ica-native/blob/main/CHANGELOG.md";
const CHANGELOG: &str = include_str!("../../../../CHANGELOG.md");

/// 展示最近两个有条目的章节，发行后跳过空的未发布段。
fn recent(text: &str) -> impl Iterator<Item = (&str, &str)> {
    text.split("\n## ")
        .skip(1)
        .filter_map(|section| section.split_once('\n'))
        .filter(|(_, body)| body.lines().any(|line| line.starts_with("- ")))
        .take(2)
        .map(|(version, body)| (version.trim_end(), body))
}

/// 关于页按纯文本渲染摘要：去掉条目标题里的 Markdown 粗体标记，完整格式留给仓库与浏览器。
fn plain(text: &str) -> String {
    text.replace("**", "")
}

/// 与群相册一致：用系统浏览器打开官方页面，登录状态由浏览器自己维护。
fn open(address: &'static str) -> Result<(), &'static str> {
    let url = reqwest::Url::parse(address).map_err(|_| "链接地址无效")?;
    crate::chat::history::launch_browser(&url).map_err(|_| "无法启动浏览器")
}

impl Editor {
    pub fn about(&mut self, ui: &mut Ui<'_>, updater: &mut crate::app::updater::Panel) {
        let tr = crate::app::i18n::text(ui);
        ui.text(tr.about_version).text_sm().muted();
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            ui.text(format!("ica-native {}", crate::app::build_info::VERSION))
                .font_semibold();
            ui.spacer();
            if ui
                .button(tr.about_copy_version)
                .small()
                .ghost()
                .icon(IconName::Copy)
                .clicked()
            {
                ui.copy_text(crate::app::build_info::VERSION);
                ui.toast(tr.about_copy_version).success();
            }
        });
        match crate::app::build_info::channel() {
            crate::app::build_info::Channel::Debug => {
                ui.text(tr.about_build_debug).text_sm().muted();
            }
            crate::app::build_info::Channel::Test => {
                ui.text(format!(
                    "{}\nref: {}\ncommit: {}\nbuild: {}",
                    tr.about_build_test,
                    crate::app::build_info::reference(),
                    crate::app::build_info::commit_short(),
                    crate::app::build_info::build_time()
                ))
                .text_sm()
                .muted();
            }
            crate::app::build_info::Channel::Production => {}
        }
        ui.text(tr.about_runtime).text_sm().muted();
        ui.text(format!(
            "{} · {} · {}",
            std::env::consts::OS,
            std::env::consts::ARCH,
            if cfg!(debug_assertions) {
                "debug"
            } else {
                "release"
            }
        ))
        .text_sm();
        ui.text(format!(
            "{} · {}",
            tr.about_mode,
            if self.connected {
                "Bridge"
            } else {
                "离线演示"
            }
        ))
        .text_sm();
        updater.show(ui);
        ui.row().w_fill().gap(6).children(|ui| {
            if ui
                .button(tr.about_homepage)
                .small()
                .outline()
                .icon(IconName::ExternalLink)
                .tooltip(tr.about_homepage_tip)
                .clicked()
                && let Err(error) = open(HOMEPAGE)
            {
                ui.toast(error).warning();
            }
            if ui
                .button(tr.about_full_changelog)
                .small()
                .outline()
                .icon(IconName::ExternalLink)
                .tooltip(tr.about_full_changelog_tip)
                .clicked()
                && let Err(error) = open(CHANGELOG_URL)
            {
                ui.toast(error).warning();
            }
        });
        ui.text(tr.about_changelog).text_sm().muted();
        let t = ui.theme();
        ui.column()
            .w_fill()
            .bg(t.surface)
            .border(1, t.border)
            .rounded(8)
            .px(10)
            .py(8)
            .gap(6)
            .children(|ui| {
                for (index, (version, body)) in recent(CHANGELOG).enumerate() {
                    ui.key(version, |ui| {
                        ui.collapsible(version)
                            .default_open(index == 0)
                            .children(|ui| {
                                ui.column().w_fill().gap(4).children(|ui| {
                                    for line in body.lines() {
                                        if let Some(heading) = line.strip_prefix("### ") {
                                            ui.heading(heading);
                                        } else if let Some(heading) = line.strip_prefix("#### ") {
                                            ui.text(heading).font_semibold();
                                        } else if let Some(item) = line.strip_prefix("- ") {
                                            ui.text(format!("· {}", plain(item))).text_sm();
                                        }
                                    }
                                });
                            });
                    });
                }
            });
    }
}
