//! 全群自动签到的设置与进度窗口：模式、活跃窗口、间隔范围、进度与待签清单。

use crate::features::auto_sign::{
    AutoSignMode, HOT_DEFAULT_HOURS, HOT_MAX_HOURS, HOT_WEEK_HOURS, MAX_DELAY_SECONDS,
    MIN_DELAY_SECONDS, start,
};
use crate::model::Chat;
use cpui::Ui;

const DIALOG: &str = "ica-auto-sign";

pub fn show(ui: &mut Ui<'_>, chat: &mut Chat) {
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
    let height = (ui.window_size().1 - 200.0).clamp(320.0, 560.0);
    let mut close = false;
    ui.dialog(DIALOG).title("全群自动签到").children(|ui| {
        ui.column().w(480).h(height).gap(10).children(|ui| {
            settings(ui, chat);
            progress(ui, chat);
            buttons(ui, chat, &mut close);
            queue(ui, chat);
        });
    });
    if close || !ui.is_dialog_open(DIALOG) {
        chat.auto_sign.open = false;
        ui.close_dialog(DIALOG);
    }
}

/// 模式选择、活跃窗口与随机间隔；运行中不允许改。
fn settings(ui: &mut Ui<'_>, chat: &mut Chat) {
    let running = chat.auto_sign.running;
    ui.text("按设定的随机间隔依次请求当前账号的群签到，失败不会中断整批。")
        .text_sm()
        .muted();
    ui.text("任务在应用有画面刷新时推进；窗口全部隐藏会随之暂停，可点「立即签下一个」手动继续。")
        .text_sm()
        .muted();
    if running {
        // 任务绑在启动时的账号上，切到别的账号重开时必须说清这是谁的任务。
        let owner = chat.bridge.as_ref().map_or_else(
            || format!("#{}", chat.auto_sign.account),
            |bridge| bridge.account_label(chat.auto_sign.account),
        );
        ui.text(format!(
            "任务账号：{owner} · 选群模式：{}（运行中不可更改）",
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
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        ui.text("间隔（秒）").text_sm().muted();
        ui.slider(
            &mut chat.auto_sign.min_delay_seconds,
            MIN_DELAY_SECONDS..=MAX_DELAY_SECONDS,
        )
        .step(0.1)
        .disabled(running)
        .w_fill();
        ui.text(format!("{:.1}", chat.auto_sign.min_delay_seconds))
            .text_sm()
            .muted();
        ui.text("到").text_sm().muted();
        ui.slider(
            &mut chat.auto_sign.max_delay_seconds,
            MIN_DELAY_SECONDS..=MAX_DELAY_SECONDS,
        )
        .step(0.1)
        .disabled(running)
        .w_fill();
        ui.text(format!("{:.1}", chat.auto_sign.max_delay_seconds))
            .text_sm()
            .muted();
    });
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
fn buttons(ui: &mut Ui<'_>, chat: &mut Chat, close: &mut bool) {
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
    if ui.button("关闭").ghost().small().clicked() {
        *close = true;
    }
}

/// 本次任务的群清单；✔ 已处理，→ 下一个。
fn queue(ui: &mut Ui<'_>, chat: &mut Chat) {
    let sign = &chat.auto_sign;
    if sign.rooms.is_empty() {
        ui.text("开始后会在这里列出本次要签到的群。")
            .text_sm()
            .muted();
        return;
    }
    ui.separator();
    ui.text(format!(
        "待签群（{} 个） · ✔ 已处理，含发送失败",
        sign.rooms.len()
    ))
    .text_sm()
    .muted();
    let done = sign.done();
    let next = sign.next_index();
    ui.scroll().fill().gap(2).children(|ui| {
        for (index, room) in sign.rooms.iter().enumerate() {
            // ✔ 是「已处理」，失败的群同样算处理过；箭头只在运行中指向下一个。
            let marker = if index < done {
                "✔"
            } else if sign.running && index == next {
                "→"
            } else {
                "·"
            };
            ui.text(format!("{marker} {}（{}）", room.room_name, room.room_id))
                .text_sm()
                .truncate();
        }
    });
}
