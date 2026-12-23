use std::fs;
use std::io::Cursor;

use serde_json::{Value, json};

use super::library::StagedPack;
use super::market::{Market, PackKey};
use super::sync::transfer::Plan;
use super::{Scope, StickerHub};
use crate::bridge::Bridge;
use crate::ica::{BridgeEvent, IcaCommand};
use crate::model::{Chat, Room};
use crate::preferences::Reading;

fn png() -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(2, 2, image::Rgba([10, 20, 30, 255]))
        .write_to(&mut out, image::ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

fn id(command: IcaCommand, expected: &str) -> u64 {
    let IcaCommand::SocketApiCallTracked {
        event,
        request_id,
        expect_ack: true,
        ..
    } = command
    else {
        panic!("需要关联回执")
    };
    assert_eq!(event, expected);
    request_id
}

fn search_ack(body: &str) -> serde_json::Value {
    assert!(body.len() < 128);
    let mut data = vec![24, 0, 34, body.len() as u8];
    data.extend(body.as_bytes());
    json!([data])
}

#[test]
fn market_search_is_correlated_and_can_fall_back_to_pack_number() {
    let mut market = Market::default();
    market.query = "  小猫  ".into();
    let command = market.request(false, true).unwrap();
    let IcaCommand::SocketApiCallTracked { args, .. } = &command else {
        panic!()
    };
    let json: serde_json::Value = serde_json::from_str(args[2]["3"].as_str().unwrap()).unwrap();
    assert_eq!(json["query_str"], "小猫");
    let first = id(command, "sendPacket");
    assert!(market.request(false, true).is_none());
    let ack =
        search_ack(r#"{"list":[{"itemid":"9","name":"猫"}],"is_end":false,"page_session":"p2"}"#);
    market.reply(first + 1, Ok(&ack));
    assert!(market.rows.is_empty());
    market.reply(first, Ok(&ack));
    assert_eq!(market.rows[0].key.id, 9);
    let second = id(market.request(true, true).unwrap(), "sendPacket");
    market.reply(second, Ok(&json!([])));
    assert!(market.request(false, true).is_none());
    market.query = "1024".into();
    assert!(market.request(false, false).is_none());
    assert_eq!(market.rows[0].key.id, 1024);
    assert!(!market.has_next());
}

#[test]
fn account_sync_only_sees_complete_market_pack_and_never_the_public_or_other_library() {
    let temp = tempfile::tempdir().unwrap();
    let mut public = StickerHub {
        dir: Some(temp.path().into()),
        ..Default::default()
    };
    fs::write(temp.path().join("公共.png"), png()).unwrap();
    let a = Scope::new(1, 3, 101, "https://bridge.invalid", "a", true);
    let b = Scope::new(2, 1, 101, "https://bridge.invalid", "b", true);
    let empty = json!({"ok":true,"files":[],"dirs":[]});
    let account = public.scoped_hub(&a);
    let root = account.library_root().unwrap();
    let key = PackKey {
        id: 17,
        small: false,
    };
    let mut partial = StagedPack::new(&root, key, 2).unwrap();
    partial.add("001.png", &png()).unwrap();
    account.reload();
    assert!(Plan::new(account, &empty).unwrap().upload.is_empty());
    assert!(partial.publish().is_err());
    let mut pack = StagedPack::new(&root, key, 2).unwrap();
    pack.add("001.png", &png()).unwrap();
    pack.add("002.png", &png()).unwrap();
    let (category, count) = pack.publish().unwrap();
    account.library_changed();
    assert_eq!(count, 2);
    let plan = Plan::new(account, &empty).unwrap();
    assert_eq!(plan.upload.len(), 2);
    assert!(
        plan.upload
            .iter()
            .all(|(name, _)| name.starts_with(&category))
    );
    let b_hub = public.scoped_hub(&b);
    b_hub.reload();
    assert!(Plan::new(b_hub, &empty).unwrap().upload.is_empty());
    public.reload();
    assert_eq!(public.locals[0].rel_path, "公共.png");
    assert_eq!(public.locals.len(), 1);
}

fn pump(chat: &mut Chat) {
    chat.bridge.as_mut().unwrap().poll(
        &mut chat.rooms,
        &mut chat.selected,
        &mut chat.status,
        &mut chat.groups,
    );
    chat.route_updates();
}

fn event(chat: &mut Chat, account: usize, name: &str, data: Value) {
    chat.bridge
        .as_ref()
        .unwrap()
        .inject(BridgeEvent::from_protocol(
            account.to_string(),
            name,
            json!([data]),
        ));
    pump(chat);
}

#[test]
fn auto_and_manual_sync_share_one_flight_and_ignore_previous_account_replies() {
    let temp = tempfile::tempdir().unwrap();
    let (bridge, mut commands) = Bridge::simulated(2);
    let mut chat = Chat::new(Some(bridge));
    chat.favorites.stickers.dir = Some(temp.path().into());
    for account in [1, 2] {
        event(
            &mut chat,
            account,
            "authSucceed",
            json!({"stickerSync":true}),
        );
        event(
            &mut chat,
            account,
            "onlineData",
            json!({"uin":account + 100,"online":true}),
        );
    }
    chat.rooms = [1, 2]
        .map(|account| Room {
            id: account as i64,
            account,
            ..Default::default()
        })
        .into();
    chat.selected = 0;
    let a = Scope::current(&chat, 1).unwrap();
    let b = Scope::current(&chat, 2).unwrap();
    let token_event = "stickerSync:requestToken";
    let manifest_event = "stickerSync:manifest";
    let reply = |request_id| json!({"event": token_event, "requestId": request_id, "ack": [{"ok": true, "token": "synthetic"}]});
    let no_recipient = |cmds: &mut Vec<tokio::sync::mpsc::UnboundedReceiver<IcaCommand>>| {
        assert!(cmds.iter_mut().all(|cmd| cmd.try_recv().is_err()));
    };
    pump(&mut chat);
    no_recipient(&mut commands);
    let manual = chat
        .favorites
        .stickers
        .scoped_hub(&a)
        .manual_sync(true)
        .unwrap();
    chat.dispatch_account(1, manual).unwrap();
    let manual_id = id(commands[0].try_recv().unwrap(), token_event);
    assert!(
        chat.favorites
            .stickers
            .scoped_hub(&a)
            .manual_sync(true)
            .is_none()
    );
    event(&mut chat, 1, "socketApiResponse", reply(manual_id));
    let manual_manifest = id(commands[0].try_recv().unwrap(), manifest_event);
    event(
        &mut chat,
        1,
        "socketApiResponse",
        json!({"event":manifest_event,"requestId":manual_manifest,"ack":[{"ok":false}]}),
    );
    no_recipient(&mut commands);

    chat.preferences.reading = toml::from_str::<Reading>("auto_sticker_sync = true").unwrap();
    pump(&mut chat);
    let first = id(commands[0].try_recv().unwrap(), token_event);
    pump(&mut chat);
    no_recipient(&mut commands);
    chat.selected = 1;
    pump(&mut chat);
    let second = id(commands[1].try_recv().unwrap(), token_event);
    assert!(
        chat.favorites
            .stickers
            .scoped_hub(&b)
            .manual_sync(true)
            .is_none()
    );
    event(&mut chat, 2, "socketApiResponse", reply(first));
    event(&mut chat, 1, "socketApiResponse", reply(first));
    no_recipient(&mut commands);
    assert!(chat.favorites.stickers.scoped_hub(&b).sync_busy());

    chat.preferences.reading.auto_sticker_sync = false;
    event(&mut chat, 2, "socketApiResponse", reply(second));
    no_recipient(&mut commands);
    let manual = chat
        .favorites
        .stickers
        .scoped_hub(&b)
        .manual_sync(true)
        .unwrap();
    chat.dispatch_account(2, manual).unwrap();
    let final_id = id(commands[1].try_recv().unwrap(), token_event);
    event(&mut chat, 2, "socketApiResponse", reply(final_id));
    id(commands[1].try_recv().unwrap(), manifest_event);
    no_recipient(&mut commands);
}
