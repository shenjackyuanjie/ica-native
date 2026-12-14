use super::*;

#[test]
fn official_source_uses_only_a_positive_sender_or_signed_room_id() {
    assert_eq!(
        Key::new(1, -8, true).unwrap().address(),
        "https://p.qlogo.cn/gh/8/8/100"
    );
    assert_eq!(
        Key::new(1, 8, false).unwrap().address(),
        "https://q1.qlogo.cn/g?b=qq&nk=8&s=140"
    );
    assert!(Key::new(1, -8, false).is_none());
}

#[test]
fn a_large_group_list_only_requests_avatars_near_the_viewport() {
    use crate::{App, ica::BridgeEvent, model::Chat};
    use cpui_test::{Harness, Setup};
    use serde_json::json;

    let (bridge, _commands) = Bridge::simulated(1);
    let rooms: Vec<_> = (1..=1000)
        .map(|i| {
            json!({
                "roomId":-i, "roomName":"测试群", "index":0, "unreadCount":0,
                "priority":1, "utime":i, "lastMessage":{"userId":10000+i,"username":"发言人","content":"最新消息"}
            })
        })
        .collect();
    bridge.inject(BridgeEvent::from_protocol(
        "1",
        "onlineData",
        json!([{"uin":1,"online":true}]),
    ));
    bridge.inject(BridgeEvent::from_protocol(
        "1",
        "setAllRooms",
        json!([rooms]),
    ));
    let mut app = App {
        chat: Chat::new(Some(bridge)),
        ..Default::default()
    };
    cpui::doctest::update(|control| cpui::App::update(&mut app, control));
    assert_eq!(app.chat.rooms.len(), 1000);
    let mut h = Harness::with(Setup::new().size(1180, 780), app);
    // 失败的模拟请求也会进入冷却缓存，和在途请求一起代表实际申请过的身份。
    let count = |app: &App| {
        let state = app.chat.bridge.as_ref().unwrap().avatars.0.borrow();
        let c = state.as_ref().unwrap();
        assert!(c.pending.len() <= 3);
        let speakers = c
            .entries
            .iter()
            .map(|(key, _)| key.id)
            .chain(c.pending.iter().map(|p| p.key.id))
            .filter(|id| *id > 10000)
            .count();
        (c.entries.len() + c.pending.len(), speakers)
    };
    for _ in 0..24 {
        h.frame();
    }
    let (first, first_speakers) = count(&h.app);
    assert!(
        first_speakers > 0 && first <= 48,
        "首屏仅申请可见群和末条发言人"
    );
    h.scroll_at((202.0, 398.0), 0.0, 1400.0);
    for _ in 0..24 {
        h.frame();
    }
    let (next, speakers) = count(&h.app);
    assert!(
        speakers > first_speakers && next > first && next <= 96,
        "滚动后只应增加附近的群和发言人头像"
    );
}

#[test]
fn visible_avatars_are_deduplicated_and_discarded_on_disable_or_sign_out() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let avatars = Avatars::default();
    let get = |account| avatars.get(&runtime, Arc::new(|| {}), account, 42, false);
    assert!(get(1).is_none() && get(1).is_none());
    let (tx, rx) = oneshot::channel();
    {
        let mut state = avatars.0.borrow_mut();
        let pending = &mut state.as_mut().unwrap().pending;
        assert_eq!(pending.len(), 1);
        pending[0].result = rx;
    }
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(128, 128)
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    tx.send(thumbnail(bytes.get_ref())).unwrap();
    assert_eq!(get(1).unwrap().size(), (96, 96));
    assert!(get(2).is_none());
    avatars.cancel(1);
    assert!(get(1).is_none());
    let jobs: Vec<_> = avatars
        .0
        .borrow()
        .as_ref()
        .unwrap()
        .pending
        .iter()
        .map(|p| p.abort.clone())
        .collect();
    avatars.set_enabled(false);
    runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(2), async {
            while jobs.iter().any(|job| !job.is_finished()) {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
    });
    assert!(get(2).is_none() && !avatars.enabled());
    avatars.set_enabled(true);
    assert!(get(1).is_none());
}
