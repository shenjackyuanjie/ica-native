//! 全群自动签到的设置与进度窗口：模式、活跃窗口、间隔范围、进度与待签清单。

use crate::app::windows;
use crate::features::auto_sign::{
    AutoSignMode, DELAY_STEP, HOT_DEFAULT_HOURS, HOT_MAX_HOURS, HOT_WEEK_HOURS, MAX_DELAY_SECONDS,
    MIN_DELAY_SECONDS, start,
};
use crate::model::Chat;
use cpui::{Key, Ui, Window};

const DIALOG: &str = "ica-auto-sign";
const TITLE: &str = "全群自动签到";
/// 留给标题、面板内边距与窗口边距的高度，其余交给内容区。
const DIALOG_CHROME_HEIGHT: f32 = 120.0;
const DIALOG_MIN_HEIGHT: f32 = 360.0;
const DIALOG_MAX_HEIGHT: f32 = 800.0;
/// 窗口较矮时收起说明文字，把高度留给控件与待签队列。
const COMPACT_WINDOW_HEIGHT: f32 = 620.0;
/// 待签群每一行的高度。
const QUEUE_ROW_HEIGHT: f32 = 28.0;

pub fn window() -> Window {
    Window::named(DIALOG)
}

fn request_window(ui: &mut Ui<'_>) {
    ui.open_window(
        window(),
        windows::options(TITLE)
            .size(560, 700)
            .min_size(420, 450)
            .locale(ui.locale()),
    );
}

/// 已弹出时只聚焦该窗口，否则打开主窗内的面板。
pub fn open(ui: &mut Ui<'_>, chat: &mut Chat) {
    if ui.is_window_open(window()) {
        request_window(ui);
    } else {
        chat.auto_sign.open = true;
        chat.auto_sign.opening = true;
    }
}

/// 关闭视图不会停止、重置或重新开始任务。
pub fn dismiss_panel(chat: &mut Chat) {
    chat.auto_sign.open = false;
    chat.auto_sign.opening = false;
}

pub fn show(ui: &mut Ui<'_>, chat: &mut Chat) {
    // 确认建窗成功才收起模态；若原生窗口没建成，面板仍可继续操作。
    if ui.is_window_open(window()) {
        dismiss_panel(chat);
    }
    let opening = std::mem::take(&mut chat.auto_sign.opening);
    if opening {
        ui.open_dialog(DIALOG);
    }
    if !chat.auto_sign.open {
        if ui.is_dialog_open(DIALOG) {
            ui.close_dialog(DIALOG);
        }
        return;
    }
    let (_, window_height) = ui.window_size();
    let compact = window_height < COMPACT_WINDOW_HEIGHT;
    let height = (window_height - DIALOG_CHROME_HEIGHT).clamp(DIALOG_MIN_HEIGHT, DIALOG_MAX_HEIGHT);
    // 面板宽度沿用 CPUI 对话框的默认尺寸，在窗口边距内自适应。
    let close = ui.dialog(DIALOG).title(TITLE).children(|ui| {
        ui.column().w_fill().h(height).gap(8).children(|ui| {
            ui.row().w_fill().children(|ui| {
                ui.spacer();
                if windows::popout_button(ui) {
                    request_window(ui);
                }
            });
            panel(ui, chat, compact)
        })
    });
    if close == Some(true) || !ui.is_dialog_open(DIALOG) {
        dismiss_panel(chat);
        ui.close_dialog(DIALOG);
    }
}

pub fn show_window(ui: &mut Ui<'_>, chat: &mut Chat) {
    if ui.take_key(Key::Escape) {
        dismiss_panel(chat);
        ui.close_window();
        return;
    }
    let height = ui.window_size().1;
    let background = ui.theme().background;
    let close = ui
        .scroll()
        .fill()
        .bg(background)
        .px(16)
        .py(14)
        .children(|ui| {
            ui.column()
                .w_fill()
                .h((height - 28.0).max(DIALOG_MIN_HEIGHT))
                .gap(8)
                .children(|ui| panel(ui, chat, height < COMPACT_WINDOW_HEIGHT))
        });
    if close {
        dismiss_panel(chat);
        ui.close_window();
    }
}

fn panel(ui: &mut Ui<'_>, chat: &mut Chat, compact: bool) -> bool {
    settings(ui, chat, compact);
    progress(ui, chat);
    let close = buttons(ui, chat);
    queue(ui, chat);
    close
}

/// 模式选择、活跃窗口与随机间隔；运行中只允许改间隔范围。
fn settings(ui: &mut Ui<'_>, chat: &mut Chat, compact: bool) {
    let running = chat.auto_sign.running;
    if !compact {
        ui.text("按设定的随机间隔依次请求当前账号的群签到，失败不会中断整批。")
            .text_sm()
            .muted();
        ui.text(
            "任务在应用有画面刷新时推进；窗口全部隐藏会随之暂停，可点「立即签下一个」手动继续。",
        )
        .text_sm()
        .muted();
    }
    if running {
        // 任务绑在启动时的账号上，切到别的账号重开时必须说清这是谁的任务。
        let owner = chat.bridge.as_ref().map_or_else(
            || format!("#{}", chat.auto_sign.account),
            |bridge| bridge.account_label(chat.auto_sign.account),
        );
        ui.text(format!(
            "任务账号：{owner} · 选群模式：{} · 模式与活跃窗口运行中不可更改",
            chat.auto_sign.mode.label()
        ))
        .text_sm()
        .muted();
    } else {
        let _ = ui
            .segmented(&mut chat.auto_sign.mode)
            .w_fill()
            .aria_label("选群模式")
            .children(|group| {
                group.item(AutoSignMode::All, "所有群");
                group.item(AutoSignMode::Hot, "活跃群");
            });
    }
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        ui.text("活跃窗口").text_sm().muted();
        ui.slider(&mut chat.auto_sign.hot_hours, 1..=HOT_MAX_HOURS)
            .disabled(running)
            .w_fill();
        ui.text(format!("{} 小时", chat.auto_sign.hot_hours))
            .text_sm()
            .muted();
        if ui
            .button("12 小时")
            .ghost()
            .small()
            .disabled(running)
            .clicked()
        {
            chat.auto_sign.hot_hours = HOT_DEFAULT_HOURS;
        }
        if ui
            .button("7 天")
            .ghost()
            .small()
            .disabled(running)
            .clicked()
        {
            chat.auto_sign.hot_hours = HOT_WEEK_HOURS;
        }
    });
    let sign = &mut chat.auto_sign;
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        ui.text("间隔（秒）").text_sm().muted();
        // 单轨双端：运行中也保持可编辑，修改对之后排定的间隔生效。
        let changed = ui
            .range_slider(
                &mut sign.min_delay_seconds,
                &mut sign.max_delay_seconds,
                MIN_DELAY_SECONDS..=MAX_DELAY_SECONDS,
            )
            .step(DELAY_STEP)
            .w_fill()
            .changed();
        if changed {
            sign.normalize_delay_range();
        }
        ui.text(format!(
            "{:.1} 到 {:.1} 秒",
            sign.min_delay_seconds, sign.max_delay_seconds
        ))
        .text_sm()
        .muted();
    });
    if !compact {
        ui.text(if running {
            "运行中可调（步进 0.1 秒），新的间隔从下一次排期起生效。"
        } else {
            "拖动两个端点调整随机范围（步进 0.1 秒），下限不会超过上限。"
        })
        .text_sm()
        .muted();
    }
}

/// 进度条、计数、耗时、倒计时与最后一条状态。
fn progress(ui: &mut Ui<'_>, chat: &mut Chat) {
    let sign = &chat.auto_sign;
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        ui.progress(f64::from(sign.progress())).w_fill();
        ui.text(format!("{} / {}", sign.done(), sign.total()))
            .text_sm()
            .muted();
    });
    ui.row().w_fill().gap(10).items_center().children(|ui| {
        ui.text(format!("成功 {} · 失败 {}", sign.signed, sign.failed))
            .text_sm()
            .muted();
        if let Some(elapsed) = sign.elapsed() {
            ui.text(format!("耗时 {:.1}s", elapsed.as_secs_f32()))
                .text_sm()
                .muted();
        }
        if sign.running
            && let Some(wait) = sign.next_wait()
            && !wait.is_zero()
        {
            ui.text(format!("下一次 {:.1}s", wait.as_secs_f32()))
                .text_sm()
                .muted();
        }
    });
    if let Some(room) = &sign.current_room {
        ui.text(format!("当前群：{room}")).text_sm().truncate();
    }
    ui.text(&sign.message).text_sm();
}

/// 开始、停止、立即签下一个与关闭。
fn buttons(ui: &mut Ui<'_>, chat: &mut Chat) -> bool {
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        if chat.auto_sign.running {
            if ui.button("立即签下一个").outline().small().clicked() {
                crate::features::auto_sign::sign_next(chat);
            }
            if ui.button("停止").small().clicked() {
                chat.auto_sign.stop("用户停止");
                ui.toast("已停止全群自动签到").warning();
            }
        } else if ui.button("开始签到").primary().small().clicked()
            && let Err(error) = start(chat)
        {
            ui.toast(error).warning();
        }
        if !chat.auto_sign.rooms.is_empty()
            && !chat.auto_sign.running
            && ui.button("重置进度").ghost().small().clicked()
        {
            chat.auto_sign.clear();
        }
        ui.spacer();
        ui.button("关闭").ghost().small().clicked()
    })
}

/// 本次任务的群清单；✔ 已处理，→ 下一个。虚拟列表只绘制可见行，
/// 队列推进时自动滚到新的目标行，其余时间保留用户的手动滚动位置。
fn queue(ui: &mut Ui<'_>, chat: &mut Chat) {
    let sign = &mut chat.auto_sign;
    if sign.rooms.is_empty() {
        ui.text("开始后会在这里列出本次要签到的群。")
            .text_sm()
            .muted();
        return;
    }
    ui.separator();
    ui.text(format!(
        "待签群（{} 个） · ✔ 已处理，含发送失败 · → 下一个",
        sign.rooms.len()
    ))
    .text_sm()
    .muted();
    let total = sign.rooms.len();
    let done = sign.done();
    let next = sign.next_index();
    let running = sign.running;
    let list = ui
        .list(total)
        .fill()
        .bordered()
        .rounded_md()
        .scrollbar_gutter()
        .scroll_smooth()
        .row_height(QUEUE_ROW_HEIGHT)
        .row_key(|row| sign.rooms[row].room_id)
        .show(|ui, row| {
            let room = &sign.rooms[row];
            // ✔ 是「已处理」，失败的群同样算处理过；箭头只在运行中指向下一个。
            let marker = if row < done {
                "✔"
            } else if running && row == next {
                "→"
            } else {
                "·"
            };
            ui.row().w_fill().px(8).items_center().children(|ui| {
                ui.text(format!("{marker} {}（{}）", room.room_name, room.room_id))
                    .text_sm()
                    .truncate();
            });
        });
    if let Some(row) = sign.take_follow_row() {
        ui.scroll_to_row(&list, row);
    }
}
