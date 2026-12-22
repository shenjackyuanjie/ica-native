use super::show;
use crate::features::resources::Resources;
use cpui::{App, Ui};
use cpui_test::{Harness, Role, Setup};
use serde_json::json;

struct RequestPanel {
    resources: Resources,
    accounts: [(usize, String); 2],
}

impl App for RequestPanel {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        show(
            ui,
            &mut self.resources,
            &self.accounts,
            true,
            &mut Vec::new(),
        );
    }
}

impl RequestPanel {
    fn snapshot(&mut self, account: usize, nickname: &str) {
        self.resources.requests.receive(
            account,
            "setSystemMessages",
            &json!([{"flag": "same-flag", "request_type": "friend", "nickname": nickname}]),
        );
    }
}

#[test]
fn request_groups_keep_independent_expansion_until_their_bridge_disconnects() {
    let mut panel = RequestPanel {
        resources: Resources::default(),
        accounts: [(1, "Bridge A".into()), (2, "Bridge B".into())],
    };
    panel.snapshot(1, "甲");
    panel.snapshot(2, "乙");
    let mut h = Harness::with(Setup::new().size(900, 700), panel);
    let bridge_a = "Bridge A · 1 条";
    let bridge_b = "Bridge B · 1 条";
    h.get(Role::Label, "申请人：甲");
    h.get(Role::Label, "申请人：乙");

    h.click(Role::Button, bridge_a);
    assert!(h.find(Role::Label, "申请人：甲").is_none());
    h.get(Role::Label, "申请人：乙");

    h.app.resources.requests.begin(1);
    h.settle();
    h.get(Role::Button, "Bridge A · 1 条 · 查询中…");
    assert!(h.find(Role::Label, "申请人：甲").is_none());
    h.app.snapshot(1, "刷新后的甲");
    h.settle();
    assert!(h.find(Role::Label, "申请人：刷新后的甲").is_none());
    h.click(Role::Button, bridge_a);
    h.get(Role::Label, "申请人：刷新后的甲");

    h.click(Role::Button, bridge_a);
    h.click(Role::Button, bridge_b);
    h.app.resources.reset(1, false);
    h.settle();
    assert!(h.find(Role::Button, bridge_a).is_none());
    h.app.snapshot(1, "新登录账号的申请人");
    h.settle();
    h.get(Role::Label, "申请人：新登录账号的申请人");
    h.get(Role::Button, bridge_b);
    assert!(h.find(Role::Label, "申请人：乙").is_none());
}
