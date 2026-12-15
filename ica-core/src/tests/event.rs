use super::{BridgeEvent, BridgeEventKind};
use serde_json::json;

#[test]
fn wire_events_map_known_variants_and_preserve_unknown_payloads() {
    let event = BridgeEvent::from_wire_value(json!({
        "bridge": "primary",
        "event": "setAllRooms",
        "payload": [[{"roomId": 1}]],
    }))
    .unwrap();
    assert_eq!(event.bridge_key, "primary");
    assert!(matches!(event.kind, BridgeEventKind::SetAllRooms(_)));

    // 未登记的协议事件保留原名与完整载荷，供 Bridge 升级后继续兼容。
    let payload = json!({"future": true});
    let event = BridgeEvent::from_protocol("primary", "futureEvent", payload.clone());
    assert!(matches!(
        event.kind,
        BridgeEventKind::Unknown { ref name, payload: ref kept }
            if name == "futureEvent" && kept == &payload
    ));
}
