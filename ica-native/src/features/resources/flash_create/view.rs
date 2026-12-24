//! 闪传新建页的 CPUI 视图：展示绑定账号、文件集草稿、进度和分享结果。
//!
//! 视图只产生 `Action`，实际文件读取、上传和分享由父模块推进；这样窗口关闭或账号
//! 切换时可以统一取消任务并清理代际状态。

use super::{Action, Capability, Progress, State, Target, now};
use crate::{features::resources::Action as ResourceAction, model::Room};
use cpui::Ui;

/// 绘制闪传新建页，并把用户操作追加到资源窗口的动作队列。
pub fn show(
    ui: &mut Ui<'_>,
    state: &mut State,
    rooms: &[Room],
    browse_ready: bool,
    actions: &mut Vec<ResourceAction>,
) {
    // CPUI 即使遇到相同空文本也会保留撤销缓冲；账号与连接代际必须属于控件键。
    ui.key(("flash-create-session", state.binding), |ui| {
        content(ui, state, rooms, browse_ready, actions);
    });
}

fn content(
    ui: &mut Ui<'_>,
    state: &mut State,
    rooms: &[Room],
    browse_ready: bool,
    actions: &mut Vec<ResourceAction>,
) {
    let mut action = None;
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        if ui.button("返回浏览").outline().small().clicked() {
            action = Some(Action::Show(false));
        }
        ui.text("新建闪传").font_semibold();
        ui.spacer();
        if let Some(binding) = state.binding {
            ui.text(format!("当前账号：{}", binding.owner.uin))
                .text_sm()
                .muted();
        }
    });
    if let Some((note, error)) = state.notice {
        let theme = ui.theme();
        ui.text(note)
            .text_sm()
            .text_color(if error {
                theme.danger
            } else {
                theme.muted_foreground
            })
            .w_fill();
    }
    if state.binding.is_none() {
        ui.text("请先连接闪传窗口绑定的账号。浏览、下载和上传不会借用其他账号。")
            .muted()
            .w_fill();
    } else if state.capability != Capability::Ready {
        let message = match state.capability {
            Capability::Unchecked | Capability::Checking => {
                "正在检测 Bridge 是否支持闪传客户端直传…"
            }
            Capability::Unsupported => {
                "当前 Bridge 不支持闪传客户端直传 v2；请更新 Bridge 及其 oicq。仍可回到浏览页。"
            }
            Capability::Unavailable => {
                "无法确认闪传能力；检查连接、Bridge 版本及协议适配器后重新检测。"
            }
            Capability::Ready => unreachable!(),
        };
        ui.text(message).muted().w_fill();
        if matches!(
            state.capability,
            Capability::Unsupported | Capability::Unavailable
        ) && ui.button("重新检测").outline().small().clicked()
        {
            action = Some(Action::Probe);
        }
    } else if state.result.is_some() {
        result(ui, state, rooms, browse_ready, &mut action);
    } else {
        draft(ui, state, &mut action);
    }
    if let Some(action) = action {
        actions.push(ResourceAction::FlashCreate(action));
    }
}

fn draft(ui: &mut Ui<'_>, state: &mut State, action: &mut Option<Action>) {
    let ready = state.ready();
    ui.text_input(&mut state.name)
        .w_fill()
        .max_length(128)
        .disabled(!ready)
        .placeholder("文件集名称（留空使用首项名称）")
        .aria_label("文件集名称");
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        if ui
            .button("添加文件")
            .outline()
            .small()
            .disabled(!ready)
            .clicked()
        {
            *action = Some(Action::Pick(false));
        }
        if ui
            .button("导入目录")
            .outline()
            .small()
            .disabled(!ready)
            .clicked()
        {
            *action = Some(Action::Pick(true));
        }
        ui.spacer();
        ui.text(format!("{} 项", state.entries.len()))
            .muted()
            .text_sm();
    });
    ui.text_input(&mut state.path_input)
        .w_fill()
        .max_length(4096)
        .disabled(!ready)
        .placeholder("文件集内路径，例如 资料/照片.jpg")
        .aria_label("文件集内路径");
    ui.row().w_fill().gap(8).children(|ui| {
        let has_path = !state.path_input.trim().is_empty();
        if ui
            .button("新建目录")
            .outline()
            .small()
            .disabled(!ready || !has_path)
            .clicked()
        {
            *action = Some(Action::Folder);
        }
        if ui
            .button("移动或重命名")
            .outline()
            .small()
            .disabled(!ready || !has_path || state.selected.is_none())
            .clicked()
        {
            *action = Some(Action::Relocate);
        }
        if ui
            .button("移除所选")
            .outline()
            .small()
            .disabled(!ready || state.selected.is_none())
            .clicked()
        {
            *action = Some(Action::Remove);
        }
    });
    if state.entries.is_empty() {
        ui.text("添加文件或完整目录，再创建文件集并上传。")
            .muted()
            .w_fill();
        ui.spacer();
    } else {
        ui.list(state.entries.len())
            .estimated_row_height(32.0)
            .fill()
            .row_key(|index| &state.entries[index].relative)
            .show(|ui, index| {
                let entry = &state.entries[index];
                let current = state.selected.as_ref() == Some(&entry.relative);
                ui.row().w_fill().gap(6).items_center().children(|ui| {
                    let label = if entry.directory() {
                        format!("{}/", entry.relative)
                    } else {
                        entry.relative.clone()
                    };
                    if ui
                        .button(label)
                        .small()
                        .when(!current, |button| button.ghost())
                        .disabled(!ready)
                        .clicked()
                    {
                        state.selected = Some(entry.relative.clone());
                        state.path_input = entry.relative.clone();
                    }
                });
            });
    }
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        if let Some(job) = &state.job {
            let label = match *job.progress.borrow() {
                Progress::Hash(0, _) => "正在准备…".to_owned(),
                Progress::Hash(n, total) => format!("读取文件 {n}/{total}…"),
                Progress::Create => "正在创建远端文件集…".to_owned(),
                Progress::Register => "正在登记文件及目录…".to_owned(),
                Progress::Upload(bytes, total, done, count) => {
                    let ratio = if total == 0 {
                        done as f64 / count as f64
                    } else {
                        bytes as f64 / total as f64
                    };
                    format!("直传 {:.0}% · 已同步 {done}/{count} 个文件", ratio * 100.0)
                }
                Progress::Submit => "正在确认提交，不能撤回…".to_owned(),
            };
            ui.text(label).text_sm().muted().truncate();
            ui.spacer();
            if ui
                .button("取消上传")
                .outline()
                .small()
                .disabled(job.submitting)
                .clicked()
            {
                *action = Some(Action::Cancel);
            }
        } else {
            if state.picker.is_some() || state.import.is_some() {
                ui.text("正在选择或扫描本地项目…").muted().text_sm();
            }
            ui.spacer();
            if ui
                .button("创建并上传")
                .primary()
                .disabled(!ready || !state.entries.iter().any(|e| !e.directory()))
                .clicked()
            {
                *action = Some(Action::Upload);
            }
        }
    });
}

fn result(
    ui: &mut Ui<'_>,
    state: &mut State,
    rooms: &[Room],
    browse_ready: bool,
    action: &mut Option<Action>,
) {
    let result = state.result.as_ref().expect("结果页有已提交文件集");
    let binding = state.binding.expect("结果页绑定账号");
    let ready = state.ready();
    let expired = result.expiry.is_some_and(|t| t <= now());
    ui.text(format!("{} · 上传完成", result.name))
        .font_semibold()
        .w_fill()
        .truncate();
    let expiry = if expired {
        "已过期".to_owned()
    } else {
        result
            .expiry
            .and_then(chrono::DateTime::from_timestamp_secs)
            .map_or_else(
                || "未返回有效期".to_owned(),
                |date| {
                    format!(
                        "有效至 {}",
                        date.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M")
                    )
                },
            )
    };
    ui.text(format!(
        "{} 个文件 · {:.2} MiB · {expiry}",
        result.count,
        result.size as f64 / 1_048_576.0
    ))
    .muted()
    .text_sm();
    ui.row().w_fill().gap(8).children(|ui| {
        if ui
            .button("浏览文件集")
            .outline()
            .small()
            .disabled(!browse_ready || expired)
            .clicked()
        {
            *action = Some(Action::BrowseResult);
        }
        if let Some(link) = &result.link
            && ui
                .button("复制链接")
                .outline()
                .small()
                .disabled(expired)
                .clicked()
        {
            ui.copy_text(link);
        }
        if ui
            .button("再建一个")
            .outline()
            .small()
            .disabled(!ready)
            .clicked()
        {
            *action = Some(Action::New);
        }
    });
    ui.text("分享给好友或群").font_semibold();
    let sharing = ready && !expired;
    ui.text_input(&mut state.recipient_filter)
        .w_fill()
        .max_length(128)
        .disabled(!sharing)
        .placeholder("搜索当前账号的会话")
        .aria_label("搜索分享接收方");
    let filter = state.recipient_filter.trim().to_lowercase();
    let recipients: Vec<_> = rooms
        .iter()
        .filter(|r| r.account == binding.owner.account && !r.hidden)
        .filter_map(|r| Some((r, Target::for_room(r)?)))
        .filter(|(r, t)| {
            filter.is_empty()
                || r.name.to_lowercase().contains(&filter)
                || t.id.to_string().contains(&filter)
        })
        .collect();
    if recipients.is_empty() {
        ui.text("没有匹配的会话").muted();
        ui.spacer();
    } else {
        ui.list(recipients.len())
            .estimated_row_height(32.0)
            .fill()
            .row_key(|index| recipients[index].0.id)
            .show(|ui, index| {
                let (room, target) = recipients[index];
                let kind = if target.group { "群" } else { "好友" };
                let label = format!("{kind} · {} ({})", room.name, target.id);
                if ui
                    .button(label)
                    .small()
                    .when(state.recipient != Some(room.id), |b| b.ghost())
                    .disabled(!sharing)
                    .clicked()
                {
                    state.recipient = Some(room.id);
                }
            });
    }
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        if state.share.is_some() {
            ui.text("等待 QQ 确认分享…").muted().text_sm();
        }
        let recipient = state.recipient.and_then(|id| {
            recipients
                .iter()
                .find(|(room, _)| room.id == id)
                .map(|(room, _)| *room)
        });
        if let Some(room) = recipient {
            ui.text(format!("已选：{}", room.name))
                .muted()
                .text_sm()
                .truncate();
        }
        ui.spacer();
        if ui
            .button("发送闪传卡片")
            .primary()
            .disabled(!sharing || recipient.is_none())
            .clicked()
            && let Some(room) = recipient
        {
            *action = Some(Action::Send(room.id));
        }
    });
}
