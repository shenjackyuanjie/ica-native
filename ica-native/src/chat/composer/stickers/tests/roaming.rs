use std::time::{Duration, Instant};

use cpui::{App, Ui};
use cpui_test::{Harness, Role, Setup};
use serde_json::{Value, json};

use super::{MAX_PENDING, Roaming, make_thumb};
use crate::bridge::Bridge;
use crate::chat::composer::faces;
use crate::ica::{BridgeEvent, IcaCommand};
use crate::model::{Chat, Room};

struct SidePanel {
    chat: Chat,
    open: bool,
}

impl App for SidePanel {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        if self.open {
            self.chat.favorites.toggle_open(ui.window());
            self.open = false;
        }
        let selected = self.chat.selected;
        faces::show_layout(ui, &mut self.chat, selected, |ui, _| {
            ui.column().fill();
        });
    }
}

fn pump(chat: &mut Chat, until: impl Fn(&Chat) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while !until(chat) {
        chat.bridge.as_mut().unwrap().poll(
            &mut chat.rooms,
            &mut chat.selected,
            &mut chat.status,
            &mut chat.groups,
        );
        chat.route_updates();
        assert!(Instant::now() < deadline, "模拟 Bridge 事件未到达");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn deliver(chat: &mut Chat, account: usize, urls: Vec<Value>) {
    chat.bridge
        .as_ref()
        .unwrap()
        .inject(BridgeEvent::from_protocol(
            account.to_string(),
            "socketApiResponse",
            json!([{"event":"getRoamingStamp", "ack":[urls]}]),
        ));
    pump(chat, |chat| {
        !chat.favorites.stickers.roaming.libraries[&account].loading
    });
}

fn roaming(h: &mut Harness<SidePanel>) -> &mut Roaming {
    &mut h.app.chat.favorites.stickers.roaming
}

#[test]
fn roaming_tab_loads_visible_batches_without_retries_or_cross_account_results() {
    let (bridge, mut commands) = Bridge::simulated(2);
    for account in [1, 2] {
        // 两条 Bridge 连接甚至可以服务同一个 QQ 号；分发和下载仍按连接槽隔离。
        bridge.inject(BridgeEvent::from_protocol(
            account.to_string(),
            "onlineData",
            json!([{"uin":23,"online":true}]),
        ));
    }
    let mut chat = Chat::new(Some(bridge));
    pump(&mut chat, |chat| {
        chat.account_uid(1).is_some() && chat.account_uid(2).is_some()
    });
    chat.rooms = [1, 2]
        .map(|account| Room {
            id: account as i64,
            account,
            ..Room::default()
        })
        .into();
    let mut h = Harness::with(Setup::new().size(900, 420), SidePanel { chat, open: true });
    h.click(Role::Button, "漫游");
    assert!(matches!(commands[0].try_recv(),
        Ok(IcaCommand::SocketApiCall { event, .. }) if event == "getRoamingStamp"));
    assert!(commands[1].try_recv().is_err());

    let url = |i: usize| format!("https://gchat.qpic.cn/roaming/{i}");
    let mut first_page = vec![json!({"url":"https://untrusted.invalid/not-auto"})];
    first_page.extend((1..160).map(|i| json!({"url":url(i)})));
    deliver(&mut h.app.chat, 1, first_page);
    h.settle();
    assert_eq!(roaming(&mut h).pending.len(), MAX_PENDING);
    assert!(
        roaming(&mut h)
            .pending
            .iter()
            .all(|req| req.account == Some(1))
    );
    let first = roaming(&mut h)
        .pending
        .iter()
        .map(|req| req.url.clone())
        .collect::<Vec<_>>();
    assert_eq!(first, (1..=MAX_PENDING).map(url).collect::<Vec<_>>());
    h.frame();
    assert_eq!(
        roaming(&mut h).pending.len(),
        MAX_PENDING,
        "在途请求不能逐帧重复"
    );
    roaming(&mut h).pending[0]
        .test_completion
        .send(None)
        .unwrap();
    h.settle();
    assert!(
        roaming(&mut h)
            .pending
            .iter()
            .all(|req| req.url != first[0]),
        "失败后不自动重试"
    );

    let tile = h.get(Role::Button, "载入 #1").rect();
    h.scroll_at((tile.x + 4., tile.y + 4.), 0., 950.);
    for req in &roaming(&mut h).pending {
        req.test_completion.send(None).unwrap();
    }
    h.settle();
    assert_eq!(roaming(&mut h).pending.len(), MAX_PENDING);
    assert!(
        roaming(&mut h).pending.iter().all(|req| {
            req.url
                .rsplit_once('/')
                .unwrap()
                .1
                .parse::<usize>()
                .unwrap()
                > 30
        }),
        "下滚只调度新视口附近的格子"
    );

    let same_url = roaming(&mut h).pending[0].url.clone();
    h.app.chat.preferences.reading.manual_images = true;
    h.app.chat.select(1);
    h.settle();
    assert!(matches!(commands[1].try_recv(),
        Ok(IcaCommand::SocketApiCall { event, .. }) if event == "getRoamingStamp"));
    deliver(&mut h.app.chat, 2, vec![json!({"url":same_url})]);
    let png = include_bytes!("../../../../../assets/face/212.apng");
    let ready = (png.as_slice().into(), make_thumb(png).unwrap());
    roaming(&mut h).pending[0]
        .test_completion
        .send(Some(ready.clone()))
        .unwrap();
    h.settle();
    h.get(Role::Button, "载入 #1");
    assert!(
        h.find(Role::Image, "表情 #1").is_none(),
        "相同 URL 的晚到结果不能串号"
    );
    assert!(
        roaming(&mut h)
            .pending
            .iter()
            .all(|req| req.account != Some(2)),
        "手动偏好阻止自动下载"
    );
    h.click(Role::Button, "载入 #1");
    roaming(&mut h)
        .pending
        .iter()
        .find(|req| req.account == Some(2))
        .unwrap()
        .test_completion
        .send(Some(ready))
        .unwrap();
    h.settle();
    h.get(Role::Image, "表情 #1");
    assert!(
        h.app.chat.rooms.iter().all(|room| room.draft.is_empty()),
        "载入和回包都不发送或添加附件"
    );
    h.click(Role::Button, "表情 #1");
    assert!(
        !h.app.chat.room().draft.is_empty(),
        "加载后的格子仍可点选到草稿"
    );

    h.click(Role::Button, "Emoji");
    h.app.chat.preferences.reading.manual_images = false;
    h.app.chat.select(0);
    for req in &roaming(&mut h).pending {
        req.test_completion.send(None).unwrap();
    }
    roaming(&mut h).poll();
    h.settle();
    assert!(roaming(&mut h).pending.is_empty(), "离开漫游后不补发剩余页");
}
