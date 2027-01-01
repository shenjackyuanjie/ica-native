//! Noticer 专用草稿：普通偏好预览不改变监听器，只有用户确认保存才重载服务。
mod accounts;
mod limits;
#[cfg(test)]
mod tests;
mod tools;

use super::{Choice, Editor};
use crate::{
    bridge::{Bridge, noticer::NoticerStatus},
    model::Room,
    preferences::storage::NotificationSettings,
};
use cpui::Ui;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Tab {
    #[default]
    Service,
    Accounts,
    Advanced,
}

pub struct Panel {
    pub saved: NotificationSettings,
    pub draft: NotificationSettings,
    account: usize,
    tab: Tab,
    fields: accounts::Accounts,
    target: usize,
    confirm: Option<tools::Confirm>,
}

impl Panel {
    pub fn new(saved: NotificationSettings, selected: usize) -> Self {
        let account = selected.clamp(1, saved.accounts.len());
        Self {
            draft: saved.clone(),
            saved,
            account,
            tab: Tab::Service,
            fields: Default::default(),
            target: 0,
            confirm: None,
        }
    }

    pub fn dirty(&self) -> bool {
        self.unfinished() || self.saved != self.draft
    }

    pub fn unfinished(&self) -> bool {
        self.fields.unfinished()
    }

    pub fn committed(&mut self) {
        self.saved = self.draft.clone();
        self.confirm = None;
        self.target = 0;
    }

    fn select(&mut self, account: usize) {
        self.account = account;
        self.fields = Default::default();
        self.confirm = None;
        self.target = 0;
    }

    pub fn add_room(&mut self, account: usize, id: i64, name: &str) -> Result<(), &'static str> {
        if account == 0 || account > self.draft.accounts.len() || id == 0 {
            return Err("无法确认会话所属账号");
        }
        if self.unfinished() {
            return Err("请先确认或取消令牌或房间编辑");
        }
        self.select(account);
        self.tab = Tab::Accounts;
        self.fields.select_room(account, id, name);
        Ok(())
    }

    pub fn show(&mut self, ui: &mut Ui<'_>, bridge: &Bridge, rooms: &[Room]) -> Choice {
        let status = bridge.noticer_status();
        if matches!(
            status,
            NoticerStatus::Running { .. } | NoticerStatus::Starting
        ) {
            ui.request_repaint_after(Duration::from_secs(1));
        }
        let t = ui.theme();
        let (label, color) = match &status {
            NoticerStatus::Disabled => ("未启用".to_owned(), t.muted_foreground),
            NoticerStatus::Starting => ("正在启动…".to_owned(), t.foreground),
            NoticerStatus::InvalidConfig(_) => ("配置有误".to_owned(), t.danger),
            NoticerStatus::Failed(_) => ("启动失败".to_owned(), t.danger),
            NoticerStatus::Running { host, port } => (format!("运行中 · {host}:{port}"), t.success),
        };
        let mut action = Choice::Keep;
        ui.row().w_fill().items_center().gap(6).children(|ui| {
            ui.text(label).font_semibold().text_color(color).w_fill();
            if self.saved.global.enabled
                && ui
                    .button("重启服务")
                    .small()
                    .outline()
                    .disabled(self.dirty() || matches!(status, NoticerStatus::Starting))
                    .clicked()
            {
                self.confirm = None;
                action = Choice::Restart;
            }
        });
        match &status {
            NoticerStatus::InvalidConfig(error) | NoticerStatus::Failed(error) => {
                ui.text(error).w_fill().text_color(t.danger).text_sm();
            }
            _ => {}
        }
        let previous = self.tab;
        ui.segmented(&mut self.tab)
            .w_fill()
            .small()
            .aria_label("Noticer 页面")
            .children(|tabs| {
                tabs.item(Tab::Service, "服务");
                tabs.item(Tab::Accounts, "账号与房间");
                tabs.item(Tab::Advanced, "高级");
            });
        if self.tab != previous {
            self.confirm = None;
        }
        ui.key(self.tab as u8, |ui| {
            if self.tab != Tab::Advanced {
                let labels: Vec<_> = (1..=self.draft.accounts.len())
                    .map(|id| match bridge.account_display_name(id) {
                        Some(name) => format!("账号 {id} · {name}"),
                        None => format!("账号 {id}"),
                    })
                    .collect();
                let options: Vec<_> = labels
                    .iter()
                    .enumerate()
                    .map(|(i, label)| (i + 1, label.as_str()))
                    .collect();
                let mut account = self.account;
                ui.select(&mut account, &options)
                    .w_fill()
                    .aria_label("Noticer 账号")
                    .disabled(self.unfinished());
                if account != self.account {
                    self.select(account);
                }
            }
            match self.tab {
                Tab::Service => self.service(ui, bridge, &status),
                Tab::Accounts => ui.key(("noticer-account", self.account), |ui| {
                    let config = &mut self.draft.accounts[self.account - 1];
                    Editor::toggle(
                        ui,
                        &mut config.allow_direct,
                        "允许按房间 ID 直发",
                        Some("关闭后仅允许通过下方白名单别名发送或提问。"),
                    );
                    self.fields.show(ui, self.account, config, rooms);
                }),
                Tab::Advanced => limits::show(ui, &mut self.draft.global),
            }
        });
        if self.unfinished() {
            ui.text("请在「账号与房间」中确认或取消当前编辑后再保存。")
                .w_fill()
                .text_sm()
                .muted();
        } else if self.dirty() {
            self.confirm = None;
            ui.text("应用后立即更新服务，不重连聊天账号。")
                .w_fill()
                .text_sm()
                .muted();
        }
        action
    }

    fn service(&mut self, ui: &mut Ui<'_>, bridge: &Bridge, status: &NoticerStatus) {
        let cfg = &mut self.draft.global;
        Editor::toggle(
            ui,
            &mut cfg.enabled,
            "启用 Noticer",
            Some("应用设置会启停或重载服务，清空队列和待答提问；已提交消息无法撤回。"),
        );
        ui.text("监听地址").font_medium();
        ui.text_input(&mut cfg.host)
            .w_fill()
            .aria_label("监听地址")
            .placeholder("127.0.0.1")
            .max_length(253);
        if cfg.host != "localhost"
            && !cfg
                .host
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback())
        {
            let danger = ui.theme().danger;
            ui.text("非回环地址可能允许其他设备访问。请仅在可信网络使用，妥善保管令牌。")
                .w_fill()
                .text_sm()
                .text_color(danger);
        }
        ui.row().w_fill().items_center().gap(8).children(|ui| {
            ui.text("端口（0 为自动分配）").w_fill();
            ui.number_input(&mut cfg.port, 0..=u16::MAX)
                .w(112)
                .aria_label("监听端口");
        });
        let stats = bridge.noticer_stats(self.account);
        let state = if self.saved.accounts[self.account - 1]
            .effective_token()
            .is_none()
        {
            "未授权"
        } else if stats.ready {
            "已就绪"
        } else {
            "未就绪"
        };
        ui.text(format!("当前账号 · {state}")).font_semibold();
        ui.text(format!(
            "排队 {}　待回复 {}　已受理 {}　失败 {}",
            stats.queued, stats.pending_asks, stats.sent, stats.failed
        ))
        .w_fill()
        .text_sm();
        if let Some(error) = stats.last_error {
            ui.text(format!("最近失败：{error}")).w_fill().text_sm();
        }
        ui.text("统计自本次启动起计算。Bridge 受理不表示 QQ 已送达。")
            .text_sm()
            .muted()
            .w_fill();
        if let NoticerStatus::Running { host, port } = status {
            self.tools(ui, bridge, host, *port);
        }
    }
}
