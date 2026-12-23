use super::show;
use crate::features::resources::browse::{Favorite, FavoritePage, Owner, Query};
use crate::features::resources::{Action, Resources};
use cpui::{App, Ui};
use cpui_test::{Harness, Role, Setup};
use serde_json::json;
use tokio::sync::oneshot;

const OWNER: Owner = Owner { account: 1, uin: 1 };

#[derive(Default)]
struct FavoritesPanel {
    resources: Resources,
    actions: Vec<Action>,
}

impl App for FavoritesPanel {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        // 按独立窗口顶部栏与边距约束内容空间；不构造真实 App 或 Bridge。
        ui.column().fill().pt(70).px(16).pb(16).children(|ui| {
            show(
                ui,
                &mut self.resources,
                Some(OWNER),
                &[],
                true,
                &mut self.actions,
            );
        });
    }
}

#[test]
fn narrow_favorites_returns_to_the_filtered_list_after_viewing_details() {
    let mut panel = FavoritesPanel::default();
    let browse = &mut panel.resources.favorites;
    browse.rebind(Some(OWNER));
    let note = Favorite {
        cid: "note".into(),
        kind: Some(1),
        summary: json!({"text_summary": {"brief": "露营清单"}}),
        ..Default::default()
    };
    let file = Favorite {
        cid: "file".into(),
        kind: Some(6),
        summary: json!({"file_summary": {"file_info": {"name": "营地地图.pdf"}}}),
        ..Default::default()
    };
    browse.apply_page(
        0,
        FavoritePage {
            collection_list: vec![file, note.clone()],
            ..Default::default()
        },
    );
    let mut h = Harness::with(Setup::new().size(420, 420), panel);
    let file_row = "[文件] 营地地图.pdf";
    let note_row = "[文本] 露营清单";
    let body = "手电、帐篷与饮用水";
    h.get(Role::Button, file_row);
    h.click(Role::ComboBox, "收藏筛选类型");
    h.settle();
    h.click(Role::ListBoxOption, "文字");
    h.settle();
    assert!(h.find(Role::Button, file_row).is_none());
    h.click(Role::Button, note_row);
    let [Action::Query(Query::Detail(cid))] = h.app.actions.as_slice() else {
        panic!("仅点击收藏条目时提交详情查询");
    };
    assert_eq!(cid, "note");

    let query = Query::Detail(cid.clone());
    let (tx, rx) = oneshot::channel();
    let browse = &mut h.app.resources.favorites;
    browse.begin(OWNER, query, rx);
    tx.send(Ok(json!({
        "collection": {"cid": note.cid, "type": note.kind, "summary": note.summary},
        "content": {"text_content": {"data": body}},
    })))
    .expect("离屏环境接收模拟详情回包");
    let _ = browse.poll();
    h.settle();
    h.get(Role::Label, body);
    assert!(
        h.find(Role::Button, note_row).is_none(),
        "窄窗口只显示详情页"
    );

    h.resize(920, 680);
    h.settle();
    let row = h.get(Role::Button, note_row).rect();
    let detail = h.get(Role::Label, body).rect();
    assert!(row.x + row.w <= detail.x, "默认尺寸下列表在详情左侧");

    h.resize(420, 420);
    h.settle();
    h.click(Role::Button, "返回列表");
    h.settle();
    h.get(Role::Button, note_row);
    assert!(h.find(Role::Button, file_row).is_none(), "返回时保留筛选");
    assert!(h.find(Role::Label, body).is_none(), "返回后关闭详情页");
}
