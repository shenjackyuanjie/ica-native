//! 群荣誉：一次拉取当前群的荣誉榜（E16）。

use serde_json::json;

use crate::directory::{Key, group_gin};
use crate::ica::IcaCommand;
use crate::model::Chat;

use cpui::{IconName, Ui};
use serde_json::Value;

#[derive(Default)]
pub struct HonorState {
    pub loaded: bool,
    pub loading: bool,
    pub rows: Vec<(String, String, String)>,
    pub notice: Option<String>,
}

pub fn fetch_honor(chat: &mut Chat, key: Key) {
    let Some(index) = key.index(chat) else {
        return;
    };
    if chat.bridge.is_none() {
        let st = chat.directory.extras.honor.entry(key).or_default();
        st.loaded = true;
        st.loading = false;
        st.rows = vec![
            ("龙王".into(), "星辰".into(), "连续发言".into()),
            ("群聊炽焰".into(), "阿明".into(), "活跃成员".into()),
        ];
        return;
    }
    let Some(gin) = group_gin(key.remote) else {
        return;
    };
    let uid = chat.account_uid(chat.rooms[index].account);
    if chat.send_command(
        uid,
        IcaCommand::SocketApiCall {
            event: "getGroupHonorInfo".into(),
            args: vec![json!(gin), json!("all")],
            expect_ack: true,
        },
    ) {
        let st = chat.directory.extras.honor.entry(key).or_default();
        st.loading = true;
        st.notice = None;
    }
}

pub fn parse_honor_rows(ack: &Value) -> Vec<(String, String, String)> {
    let data = ack.get("data").unwrap_or(ack);
    let mut rows = Vec::new();
    if let Some(cur) = data.get("current_talkative")
        && let Some(nick) = cur.get("nickname").and_then(Value::as_str)
    {
        rows.push(("当前龙王".into(), nick.to_owned(), "今日发言榜首".into()));
    }
    for (field, label) in [
        ("talkative_list", "历史龙王"),
        ("performer_list", "群聊之火"),
        ("legend_list", "群聊炽焰"),
        ("strong_newbie_list", "冒尖小春笋"),
        ("emotion_list", "快乐源泉"),
    ] {
        if let Some(arr) = data.get(field).and_then(Value::as_array) {
            for item in arr.iter().take(10) {
                let nick = item
                    .get("nickname")
                    .and_then(Value::as_str)
                    .unwrap_or("群成员");
                let desc = item
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                rows.push((label.into(), nick.to_owned(), desc.to_owned()));
            }
        }
    }
    rows
}

pub fn show_honor_tab(ui: &mut Ui<'_>, chat: &mut Chat, key: Key) {
    let mut refresh = false;
    {
        let theme = ui.theme();
        let st = chat.directory.extras.honor.entry(key).or_default();
        ui.row().w_fill().items_center().children(|ui| {
            ui.text("群荣誉榜").font_semibold();
            ui.spacer();
            if ui
                .button("刷新")
                .ghost()
                .small()
                .disabled(st.loading)
                .clicked()
            {
                refresh = true;
            }
        });
        if let Some(n) = &st.notice {
            ui.text(n).text_sm().muted();
        }
        if st.loading {
            ui.row().gap(6).items_center().children(|ui| {
                ui.spinner();
                ui.text("正在加载群荣誉…").text_sm().muted();
            });
        }
        let rows = st.rows.clone();
        ui.scroll().fill().gap(6).children(|ui| {
            if rows.is_empty() && !st.loading {
                ui.text(if st.loaded {
                    "当前群暂无荣誉数据"
                } else {
                    "请刷新加载群荣誉数据"
                })
                .muted();
                return;
            }
            for (i, (badge, nick, desc)) in rows.iter().enumerate() {
                ui.key(("honor", i), |ui| {
                    ui.row()
                        .w_fill()
                        .p(6)
                        .gap(8)
                        .rounded(6)
                        .bg(theme.muted)
                        .items_center()
                        .children(|ui| {
                            ui.icon(IconName::Award).size(16).text_color(theme.accent);
                            ui.text(format!("[{badge}] {nick}")).font_medium();
                            ui.spacer();
                            if !desc.is_empty() {
                                ui.text(desc).text_sm().muted();
                            }
                        });
                });
            }
        });
    }
    if refresh {
        fetch_honor(chat, key);
    }
}
