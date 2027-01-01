//! 账号专属令牌与房间别名编辑。

use cpui::Ui;
use ica_config::{NoticerBridgeConfig, NoticerRoom, noticer::HARD_MAX_TOKEN_LENGTH};

use crate::model::Room;

#[cfg(test)]
mod tests;

#[derive(Default)]
pub struct Accounts {
    account: Option<usize>,
    token_edit: Option<TokenEdit>,
    room_edit: Option<RoomEdit>,
}

enum TokenEdit {
    Manual(String),
    Generate,
    Clear,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum RoomKind {
    #[default]
    Group,
    Private,
}

#[derive(Default)]
struct RoomEdit {
    original: Option<String>,
    alias: String,
    description: String,
    query: String,
    kind: RoomKind,
    number: String,
    error: Option<&'static str>,
    scroll_on_open: bool,
}

impl Accounts {
    /// 保存、切换账号或从会话跳转前，须先确认或取消正在编辑的内容。
    #[must_use]
    pub fn unfinished(&self) -> bool {
        self.room_edit.is_some()
            || matches!(&self.token_edit, Some(TokenEdit::Manual(input)) if !input.is_empty())
    }

    /// 从会话右键入口打开新增草稿，不覆盖正在编辑的内容。
    pub fn select_room(&mut self, account: usize, id: i64, name: &str) {
        if id == 0 || self.unfinished() || !self.bind(account) {
            return;
        }
        let mut draft = RoomEdit::new();
        draft.use_room(id, name);
        self.room_edit = Some(draft);
    }

    pub fn show(
        &mut self,
        ui: &mut Ui<'_>,
        account: usize,
        config: &mut NoticerBridgeConfig,
        rooms: &[Room],
    ) {
        if !self.bind(account) {
            ui.text("请返回原账号，先完成或取消正在编辑的内容。")
                .w_fill()
                .text_sm();
            return;
        }
        ui.key(("noticer-account", account), |ui| {
            ui.column().w_fill().gap(8).children(|ui| {
                self.show_token(ui, config);
                let border = ui.theme().border;
                ui.row().w_fill().h(1).bg(border);
                self.show_rooms(ui, account, config, rooms);
            });
        });
    }

    fn bind(&mut self, account: usize) -> bool {
        if account == 0 {
            return false;
        }
        if self.account != Some(account) {
            if self.unfinished() {
                return false;
            }
            *self = Self {
                account: Some(account),
                ..Self::default()
            };
        }
        true
    }

    fn show_token(&mut self, ui: &mut Ui<'_>, config: &mut NoticerBridgeConfig) {
        ui.text("账号令牌").font_medium();
        ui.text_input(&mut config.token)
            .w_fill()
            .password()
            .read_only()
            .aria_label("账号令牌")
            .aria_description("令牌始终隐藏，仅在你点击复制令牌时写入剪贴板。")
            .placeholder("未设置令牌");
        if let Some(edit) = &mut self.token_edit {
            if edit.show(ui, config) {
                self.token_edit = None;
            }
            return;
        }

        ui.row().gap(6).children(|ui| {
            if ui.button("手填令牌").small().clicked() {
                self.token_edit = Some(TokenEdit::Manual(String::new()));
            }
            if ui.button("生成令牌").small().clicked() {
                self.token_edit = Some(TokenEdit::Generate);
            }
        });
        ui.row().gap(6).children(|ui| {
            let effective = config.effective_token();
            if ui
                .button("复制令牌")
                .small()
                .disabled(effective.is_none())
                .clicked()
                && let Some(token) = effective
            {
                ui.copy_text(token);
                ui.toast("已复制账号令牌，请勿分享剪贴板内容。").success();
            }
            if ui
                .button("清除令牌")
                .small()
                .disabled(config.token.is_empty() || !config.rooms.is_empty())
                .clicked()
            {
                self.token_edit = Some(TokenEdit::Clear);
            }
        });
        ui.text(if config.rooms.is_empty() {
            "通知客户端使用此账号的令牌登录，请妥善保管。"
        } else {
            "可直接更换令牌；如需清除，请先移除此账号的所有房间别名。"
        })
        .w_fill()
        .text_sm()
        .muted();
    }

    fn show_rooms(
        &mut self,
        ui: &mut Ui<'_>,
        account: usize,
        config: &mut NoticerBridgeConfig,
        rooms: &[Room],
    ) {
        ui.text("房间别名").font_medium();
        if config.effective_token().is_none() {
            ui.text("保存房间前，请为本账号设置令牌。")
                .w_fill()
                .text_sm()
                .muted();
        }
        if let Some(edit) = &mut self.room_edit {
            if edit.show(ui, account, config, rooms) {
                self.room_edit = None;
            }
            return;
        }

        ui.text("通知客户端用别名选择本账号下的收件会话。")
            .w_fill()
            .text_sm()
            .muted();
        if ui.button("添加房间").small().clicked() {
            self.room_edit = Some(RoomEdit::new());
        }
        if config.rooms.is_empty() {
            ui.text("尚未添加房间别名").text_sm().muted();
        }
        for (alias, room) in &config.rooms {
            ui.key(alias, |ui| {
                ui.row().w_fill().gap(6).items_center().children(|ui| {
                    ui.column().w_fill().gap(2).children(|ui| {
                        ui.text(alias).w_fill().truncate().tooltip(alias);
                        ui.text(room_label(room.room_id)).text_sm().muted();
                        if !room.description.is_empty() {
                            ui.text(&room.description)
                                .w_fill()
                                .truncate()
                                .tooltip(&room.description)
                                .text_sm()
                                .muted();
                        }
                    });
                    if ui
                        .button("编辑")
                        .small()
                        .aria_label(format!("编辑房间：{alias}"))
                        .clicked()
                    {
                        let mut edit = RoomEdit {
                            original: Some(alias.clone()),
                            description: room.description.clone(),
                            ..RoomEdit::new()
                        };
                        edit.use_room(room.room_id, alias);
                        self.room_edit = Some(edit);
                    }
                });
            });
        }
    }
}

impl TokenEdit {
    fn show(&mut self, ui: &mut Ui<'_>, config: &mut NoticerBridgeConfig) -> bool {
        let mut done = false;
        match self {
            Self::Manual(input) => {
                ui.text_input(input)
                    .w_fill()
                    .password()
                    .max_length(HARD_MAX_TOKEN_LENGTH)
                    .aria_label("新令牌")
                    .placeholder("输入或粘贴新令牌");
                let token = input.trim();
                let valid = !token.is_empty()
                    && token.is_ascii()
                    && !token.bytes().any(|byte| byte.is_ascii_control());
                let hint = if !input.is_empty() && !valid {
                    "令牌不能为空，只能使用可打印的 ASCII 字符。"
                } else if config.token.is_empty() {
                    "建议使用随机生成的令牌。"
                } else {
                    "使用新令牌后，原令牌将在设置生效时失效。"
                };
                ui.text(hint).w_fill().text_sm().muted();
                ui.row().gap(6).children(|ui| {
                    if ui
                        .button("使用新令牌")
                        .small()
                        .primary()
                        .disabled(!valid)
                        .clicked()
                    {
                        config.token = token.to_owned();
                        done = true;
                    }
                    done |= ui.button("取消令牌编辑").small().clicked();
                });
            }
            Self::Generate | Self::Clear => {
                let clearing = matches!(self, Self::Clear);
                let (hint, label) = if clearing {
                    ("清除后，此账号将不再参与通知服务。", "确认清除")
                } else if config.token.is_empty() {
                    ("为此账号生成随机令牌。", "确认生成")
                } else {
                    (
                        "生成新令牌会替换原令牌；设置生效后客户端需使用新令牌。",
                        "确认重置",
                    )
                };
                ui.text(hint).w_fill().text_sm();
                let allowed = !clearing || config.rooms.is_empty();
                if !allowed {
                    ui.text("请先删除此账号的房间别名，再清除令牌。")
                        .w_fill()
                        .text_sm();
                }
                ui.row().gap(6).children(|ui| {
                    if ui
                        .button(label)
                        .small()
                        .primary()
                        .disabled(!allowed)
                        .clicked()
                    {
                        if clearing {
                            config.token.clear();
                            config.allow_direct = false;
                        } else {
                            // 32 字节来自 rand 的线程级密码学安全随机数生成器。
                            config.token = hex::encode(rand::random::<[u8; 32]>());
                        }
                        done = true;
                    }
                    done |= ui.button("取消令牌编辑").small().clicked();
                });
            }
        }
        done
    }
}

impl RoomEdit {
    fn new() -> Self {
        Self {
            scroll_on_open: true,
            ..Self::default()
        }
    }

    fn use_room(&mut self, id: i64, name: &str) {
        self.kind = if id > 0 {
            RoomKind::Private
        } else {
            RoomKind::Group
        };
        self.number = id.unsigned_abs().to_string();
        if self.alias.trim().is_empty() {
            self.alias = name.trim().to_owned();
        }
    }

    fn show(
        &mut self,
        ui: &mut Ui<'_>,
        account: usize,
        config: &mut NoticerBridgeConfig,
        rooms: &[Room],
    ) -> bool {
        let alias = ui
            .text_input(&mut self.alias)
            .w_fill()
            .aria_label("房间别名")
            .placeholder("别名（必填）")
            .response();
        if std::mem::take(&mut self.scroll_on_open) {
            ui.scroll_into_view(&alias);
        }
        ui.text_input(&mut self.description)
            .w_fill()
            .aria_label("房间说明")
            .placeholder("说明（选填）");
        self.show_search(ui, account, rooms);
        ui.segmented(&mut self.kind)
            .w_fill()
            .aria_label("会话类型")
            .children(|group| {
                group.item(RoomKind::Group, "群聊");
                group.item(RoomKind::Private, "私聊");
            });
        ui.text_input(&mut self.number)
            .w_fill()
            .aria_label("群号或私聊账号")
            .max_length(19)
            .placeholder(match self.kind {
                RoomKind::Group => "群号（填写数字，不加负号）",
                RoomKind::Private => "私聊账号（填写数字）",
            });
        if let Some(error) = self.error {
            let color = ui.theme().danger;
            ui.text(error).w_fill().text_sm().text_color(color);
        }
        let mut done = false;
        ui.row().gap(6).children(|ui| {
            if ui.button("确认房间").small().primary().clicked() {
                match self.commit(config) {
                    Ok(()) => done = true,
                    Err(error) => self.error = Some(error),
                }
            }
            done |= ui.button("取消房间编辑").small().clicked();
            if let Some(original) = &self.original
                && ui.button("移除房间").small().clicked()
            {
                config.rooms.remove(original);
                done = true;
            }
        });
        done
    }

    fn show_search(&mut self, ui: &mut Ui<'_>, account: usize, rooms: &[Room]) {
        ui.text_input(&mut self.query)
            .w_fill()
            .aria_label("搜索本账号已加载会话")
            .placeholder("搜索已加载会话，或在下方手填号码");
        let query = self.query.trim().to_lowercase();
        if query.is_empty() {
            return;
        }
        let mut matches = rooms
            .iter()
            .filter(|room| {
                room.account == account
                    && room.remote_id != 0
                    && (room.name.to_lowercase().contains(&query)
                        || room.remote_id.to_string().contains(&query))
            })
            .peekable();
        if matches.peek().is_none() {
            ui.text("本账号无匹配的已加载会话，可手填号码。")
                .w_fill()
                .text_sm()
                .muted();
            return;
        }
        for room in matches.by_ref().take(5) {
            let name = room.name.as_str();
            let target = room_label(room.remote_id);
            let label = format!("{name} · {target}");
            let chosen = ui.key(room.id, |ui| {
                ui.row().w_fill().gap(6).items_center().children(|ui| {
                    ui.text(&label).w_fill().truncate().tooltip(&label);
                    ui.button("选择")
                        .small()
                        .aria_label(format!("选择会话：{label}"))
                        .clicked()
                })
            });
            if chosen {
                self.use_room(room.remote_id, name);
                self.query.clear();
                self.error = None;
                return;
            }
        }
        if matches.next().is_some() {
            ui.text("还有更多匹配，请缩小搜索范围。")
                .w_fill()
                .text_sm()
                .muted();
        }
    }

    fn commit(&self, config: &mut NoticerBridgeConfig) -> Result<(), &'static str> {
        let alias = self.alias.trim();
        if alias.is_empty() {
            return Err("房间别名不能为空。");
        }
        let original = self.original.as_deref();
        if original != Some(alias) && config.rooms.contains_key(alias) {
            return Err("此账号已有同名房间，请换一个别名。");
        }
        let room_id = self.room_id().ok_or("请输入有效的非零群号或私聊账号。")?;
        if let Some(original) = original.filter(|&original| original != alias) {
            config.rooms.remove(original);
        }
        config.rooms.insert(
            alias.to_owned(),
            NoticerRoom {
                room_id,
                description: self.description.trim().to_owned(),
            },
        );
        Ok(())
    }

    fn room_id(&self) -> Option<i64> {
        let number = self.number.trim();
        if !number.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let id = match self.kind {
            RoomKind::Group => format!("-{number}").parse::<i64>().ok()?,
            RoomKind::Private => number.parse::<i64>().ok()?,
        };
        (id != 0).then_some(id)
    }
}

fn room_label(id: i64) -> String {
    match id {
        0 => "未设置会话".to_owned(),
        1.. => format!("私聊 {id}"),
        _ => format!("群聊 {}", id.unsigned_abs()),
    }
}
