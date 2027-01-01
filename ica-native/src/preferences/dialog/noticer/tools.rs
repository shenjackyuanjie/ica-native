//! 只对已应用的账号开放集成工具。真实发送前再次核对账号代际、别名和目标。
use super::Panel;
use crate::bridge::Bridge;
use cpui::Ui;

#[derive(PartialEq)]
pub enum Confirm {
    Copy,
    Send {
        alias: String,
        id: i64,
        generation: u64,
    },
}

/// 生成技能可读的单账号 TOML。主机通配符只能用于监听，客户端改用本机回环。
fn snippet(
    host: &str,
    port: u16,
    account: usize,
    token: &str,
    alias: Option<&str>,
) -> Option<String> {
    let host = match host {
        "0.0.0.0" => "127.0.0.1".to_string(),
        "::" => "[::1]".to_string(),
        ipv6 if ipv6.contains(':') => format!("[{ipv6}]"),
        name => name.to_owned(),
    };
    let mut auth = toml::Table::new();
    auth.insert("token".into(), token.into());
    if let Some(alias) = alias {
        auth.insert("room".into(), alias.into());
    }
    let name = format!("bridge{account}");
    let mut bridges = toml::Table::new();
    bridges.insert(name.clone(), auth.into());
    let mut service = toml::Table::new();
    service.insert("url".into(), format!("http://{host}:{port}").into());
    service.insert("default_bridge".into(), name.into());
    service.insert("bridges".into(), bridges.into());
    let mut root = toml::Table::new();
    root.insert("noticer".into(), service.into());
    toml::to_string_pretty(&root).ok()
}

impl Panel {
    pub fn tools(&mut self, ui: &mut Ui<'_>, bridge: &Bridge, host: &str, port: u16) {
        if self.dirty() {
            ui.text("先应用修改，再复制配置或测试投递。").muted();
            return;
        }
        let account = self.account;
        let entry = &self.saved.accounts[account - 1];
        let Some(token) = entry.effective_token() else {
            ui.text("当前账号未设置令牌。请在「账号与房间」中配置。")
                .w_fill()
                .muted();
            return;
        };
        let names: Vec<_> = entry.rooms.keys().collect();
        let choices: Vec<_> = std::iter::once((0, "选择房间（可选）"))
            .chain(
                names
                    .iter()
                    .enumerate()
                    .map(|(i, name)| (i + 1, name.as_str())),
            )
            .collect();
        let previous = self.target;
        ui.select(&mut self.target, &choices)
            .w_fill()
            .aria_label("通知目标房间");
        if previous != self.target {
            self.confirm = None;
        }
        let alias = self
            .target
            .checked_sub(1)
            .and_then(|i| names.get(i))
            .map(|name| name.as_str());
        ui.flow().w_fill().gap(6).children(|ui| {
            if ui.button("复制客户端配置").outline().clicked() {
                self.confirm = Some(Confirm::Copy);
            }
            if ui.button("复制命令示例").outline().disabled(alias.is_none()).clicked() {
                // 别名保存在导出的 TOML 中，不把用户输入或令牌拼进 shell 命令。
                ui.copy_text(format!("uv run --no-project --python 3.12 report_progress.py --bridge bridge{account} --state progress --task Noticer --message 测试 --dry-run"));
                ui.toast("请在技能脚本目录运行，使用已复制的客户端配置。示例不会发送消息。");
            }
            if ui
                .button("发送测试通知")
                .outline()
                .disabled(alias.is_none())
                .clicked()
                && let Some(alias) = alias
            {
                self.confirm = Some(Confirm::Send {
                    alias: alias.to_owned(),
                    id: entry.rooms[alias].room_id,
                    generation: bridge.generation(account),
                });
            }
        });
        let Some(confirm) = self.confirm.as_ref() else {
            return;
        };
        let button = match confirm {
            Confirm::Copy => {
                ui.text("将当前账号的令牌和服务地址复制为 noticer-progress 配置。剪贴板含密钥，请勿分享。").w_fill();
                "确认复制配置"
            }
            Confirm::Send { alias, id, .. } => {
                let kind = if *id < 0 { "群聊" } else { "私聊" };
                ui.text(format!(
                    "账号 {account} → {alias} · {kind} {}。将真实发送一条「Noticer 测试通知」。",
                    id.unsigned_abs()
                ))
                .w_fill();
                "确认发送测试通知"
            }
        };
        let action = ui.flow().w_fill().gap(6).children(|ui| {
            if ui.button(button).primary().clicked() {
                Some(true)
            } else if ui.button("取消操作").ghost().clicked() {
                Some(false)
            } else {
                None
            }
        });
        if action == Some(true) {
            match confirm {
                Confirm::Copy => {
                    if let Some(text) = snippet(host, port, account, token, alias) {
                        ui.copy_text(text);
                        ui.toast("客户端配置已复制，请妥善保管").success();
                    }
                }
                Confirm::Send {
                    alias: name,
                    id,
                    generation,
                } => {
                    if alias != Some(name.as_str()) || bridge.generation(account) != *generation {
                        ui.toast("账号或目标已变化，请重新确认").warning();
                    } else {
                        match bridge.test_noticer(account, name, *id) {
                            Ok(()) => {
                                ui.toast("测试通知已入队，不代表 QQ 已送达").success();
                            }
                            Err(error) => {
                                ui.toast(error).warning();
                            }
                        }
                    }
                }
            }
        }
        if action.is_some() {
            self.confirm = None;
        }
    }
}
