//! 联系人（好友与群列表）拉取。
//!
//! 好友走 `getFriendsFallback`、群走 `getGroups`，两部分都用带 ACK 的
//! Socket.IO 请求，并通过 `contactsPartResponse` / `contactsPartFailed`
//! 事件分部件上报。`emit_with_ack` 只保证请求已发出，因此另起定时任务在
//! 超时未收到 ACK 时补报失败。

#[cfg(test)]
#[path = "tests/contacts.rs"]
mod tests;

use super::{ack_payload_values, normalize_ack_list};
use crate::{command::emit_ui_event, event::BridgeEvent};
use futures_util::future::BoxFuture;
use rust_socketio::{Payload, asynchronous::Client};
use serde_json::json;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::mpsc::UnboundedSender;

/// 单个联系人部件 ACK 的等待上限，同时用作超时补报的判定窗口。
const CONTACTS_TIMEOUT: Duration = Duration::from_secs(15);

/// 联系人接口的 ACK 可能把列表作为唯一参数再包一层；UI 侧始终接收联系人对象数组。
fn contact_ack_items(payload: &Payload) -> serde_json::Value {
    normalize_ack_list(ack_payload_values(payload))
}

/// 拉取一个列表类元数据请求并上报结果。
///
/// 联系人部件带 `part` 字段；群资料只有 `items`。ACK 回调里只负责发事件、
/// 不轮询共享状态，超时未回由后台任务补发失败事件。
#[allow(clippy::too_many_arguments)]
async fn fetch_list(
    client: &Client,
    event_tx: &Option<UnboundedSender<BridgeEvent>>,
    bridge_key: &str,
    request_id: u64,
    event: &'static str,
    response_event: &'static str,
    failed_event: &'static str,
    part: Option<&'static str>,
) {
    let ack_received = Arc::new(AtomicBool::new(false));
    let ack_received_cb = ack_received.clone();
    let tx = event_tx.clone();
    let bridge_id = bridge_key.to_string();

    let result = client
        .emit_with_ack(
            event,
            Vec::<serde_json::Value>::new(),
            CONTACTS_TIMEOUT,
            move |payload: Payload, _client: Client| -> BoxFuture<'static, ()> {
                let ack_received = ack_received_cb.clone();
                let tx = tx.clone();
                let bridge_id = bridge_id.clone();
                Box::pin(async move {
                    ack_received.store(true, Ordering::SeqCst);
                    let mut data = json!({
                        "requestId": request_id,
                        "items": contact_ack_items(&payload),
                    });
                    if let Some(part) = part {
                        data["part"] = json!(part);
                    }
                    emit_ui_event(&tx, &bridge_id, response_event, data);
                })
            },
        )
        .await;

    if let Err(error) = result {
        let mut data = json!({
            "requestId": request_id,
            "message": error.to_string(),
        });
        if let Some(part) = part {
            data["part"] = json!(part);
        }
        emit_ui_event(event_tx, bridge_key, failed_event, data);
        return;
    }

    let tx = event_tx.clone();
    let bridge_id = bridge_key.to_string();
    tokio::spawn(async move {
        tokio::time::sleep(CONTACTS_TIMEOUT).await;
        if !ack_received.load(Ordering::SeqCst) {
            let mut data = json!({
                "requestId": request_id,
                "message": format!("{event} 请求超时"),
            });
            if let Some(part) = part {
                data["part"] = json!(part);
            }
            emit_ui_event(&tx, &bridge_id, failed_event, data);
        }
    });
}

/// 拉取一个联系人部件（好友或群）并上报结果。
///
/// `part` 是界面可见的部件名，`event` 是对应的 Bridge 事件名。
async fn fetch_contact_part(
    client: &Client,
    event_tx: &Option<UnboundedSender<BridgeEvent>>,
    bridge_key: &str,
    request_id: u64,
    part: &'static str,
    event: &'static str,
) {
    fetch_list(
        client,
        event_tx,
        bridge_key,
        request_id,
        event,
        "contactsPartResponse",
        "contactsPartFailed",
        Some(part),
    )
    .await;
}

/// 只拉取群列表元数据（成员数等），不拉取好友与群成员列表。
pub async fn fetch_group_info(
    client: &Client,
    event_tx: &Option<UnboundedSender<BridgeEvent>>,
    bridge_key: &str,
    request_id: u64,
) {
    fetch_list(
        client,
        event_tx,
        bridge_key,
        request_id,
        "getGroups",
        "groupInfoResponse",
        "groupInfoFailed",
        None,
    )
    .await;
}

/// 依次拉取好友与群两个部件，共用同一个 `request_id` 供界面归并结果。
pub async fn fetch_contacts(
    client: &Client,
    event_tx: &Option<UnboundedSender<BridgeEvent>>,
    bridge_key: &str,
    request_id: u64,
) {
    fetch_contact_part(
        client,
        event_tx,
        bridge_key,
        request_id,
        "friends",
        "getFriendsFallback",
    )
    .await;
    fetch_contact_part(
        client,
        event_tx,
        bridge_key,
        request_id,
        "groups",
        "getGroups",
    )
    .await;
}
