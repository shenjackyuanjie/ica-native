//! 历史消息、群成员与系统消息的拉取。
//!
//! 与联系人、转发一样采用“带 ACK 的 Socket.IO 请求 + UI 事件回报”的模式；
//! 部分接口（如群成员）只等待 ACK 注册、把实际等待放进后台任务，避免阻塞
//! 同一 Bridge 上的后续聊天命令。

#[cfg(test)]
#[path = "tests/history.rs"]
mod tests;

use super::{ack_payload_first, ack_payload_values, normalize_ack_list};
use crate::ack;
use crate::command::emit_ui_event;
use crate::event::BridgeEvent;
use futures_util::future::BoxFuture;
use rust_socketio::{Payload, asynchronous::Client};
use serde_json::{Value as JsonValue, json};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::mpsc::UnboundedSender;

/// “按发送者检索消息”的请求参数。
///
/// 打包成结构体是为了避免长参数表在调用处传错顺序；`snapshot_time` 为界面
/// 发起检索时的快照时间，`offset` 用于分页。
pub struct FetchMessagesBySenderRequest {
    /// 界面发起的请求 ID，结果原样回传用于匹配。
    pub request_id: u64,
    /// 目标会话；群聊为负群号，私聊为正 QQ 号。
    pub room_id: i64,
    /// 要检索的发送者 QQ 号。
    pub sender_id: i64,
    /// 分页偏移，跳过已有条数。
    pub offset: usize,
    /// 检索快照时间（毫秒时间戳），作为跨请求一致的分页基线。
    pub snapshot_time: i64,
}

/// 从最新位置拉取历史消息。
///
/// 统一使用带 ACK 的 `fetchMessages`：旧版 Bridge 的 `fetchHistory` 需要一个真实消息
/// ID，使用全零占位 ID 会直接被拒绝，且不会回传 `setMessages`，导致界面永久停在加载中。
/// `fetchMessages` 返回的页面由下方统一标记为 `latestFetch`，并可继续通过分页加载更早记录。
pub async fn fetch_latest_history(
    client: &Client,
    event_tx: &Option<UnboundedSender<BridgeEvent>>,
    bridge_key: &str,
    room_id: i64,
    _current_loaded_messages: usize,
) {
    fetch_messages(client, event_tx, bridge_key, room_id).await;
}

/// 拉取会话当前片段的消息；结果以 `setMessages` 事件整体替换界面列表。
///
/// ACK 超时（10 秒）未回会补发 `commandFailed`。
pub async fn fetch_messages(
    client: &Client,
    event_tx: &Option<UnboundedSender<BridgeEvent>>,
    bridge_key: &str,
    room_id: i64,
) {
    let timeout = Duration::from_secs(10);
    let ack_received = Arc::new(AtomicBool::new(false));
    let ack_received_cb = ack_received.clone();
    let tx = event_tx.clone();
    let bridge_id = bridge_key.to_string();

    let result = client
        .emit_with_ack(
            "fetchMessages",
            vec![json!(room_id), json!({})],
            timeout,
            move |payload: Payload, _client: Client| -> BoxFuture<'static, ()> {
                let ack_received = ack_received_cb.clone();
                let tx = tx.clone();
                let bridge_id = bridge_id.clone();
                Box::pin(async move {
                    ack_received.store(true, Ordering::SeqCst);
                    emit_ui_event(
                        &tx,
                        &bridge_id,
                        "setMessages",
                        page_event(
                            json!({"roomId": room_id, "latestFetch": true}),
                            history_page(payload),
                        ),
                    );
                })
            },
        )
        .await;

    match result {
        Ok(()) => {
            let tx = event_tx.clone();
            let bridge_id = bridge_key.to_string();
            tokio::spawn(async move {
                tokio::time::sleep(timeout).await;
                if !ack_received.load(Ordering::SeqCst) {
                    tracing::warn!(bridge = %bridge_id, stage = "fetchMessages", category = "timeout", "加载近期消息超时");
                    emit_ui_event(
                        &tx,
                        &bridge_id,
                        "commandFailed",
                        json!({
                            "kind": "fetchMessages",
                            "latestFetch": true,
                            "roomId": room_id,
                            "message": "fetchMessages 请求超时",
                        }),
                    );
                }
            });
        }
        Err(_) => {
            tracing::warn!(
                bridge = bridge_key,
                stage = "fetchMessages",
                category = "emit_failed",
                "加载近期消息请求未发出"
            );
            emit_ui_event(
                event_tx,
                bridge_key,
                "commandFailed",
                json!({
                    "kind": "fetchMessages",
                            "latestFetch": true,
                    "roomId": room_id,
                    "message": "加载近期消息请求未发出",
                }),
            );
        }
    }
}

/// 只在显式恢复时读最近一条普通消息，不走完整首屏或标记已读。
pub async fn fetch_recent_compact(
    client: &Client,
    event_tx: &Option<UnboundedSender<BridgeEvent>>,
    bridge_key: &str,
    room_id: i64,
    request_id: u64,
) {
    let deadline = Duration::from_secs(8);
    let anchor = ack::start(
        client,
        "resolveUnreadTargetMessageId",
        vec![json!(room_id), json!(1)],
        deadline,
    )
    .await;
    let tx = event_tx.clone();
    let bridge = bridge_key.to_owned();
    let socket = client.clone();
    tokio::spawn(async move {
        let read = async {
            let resolved = ack_payload_first(&anchor?.receive().await?);
            let id = match resolved {
                Some(JsonValue::String(id)) if !id.is_empty() => id,
                Some(JsonValue::Number(id)) if id.is_i64() || id.is_u64() => id.to_string(),
                _ => {
                    return Err(ack::AckError::invalid(
                        "resolveUnreadTargetMessageId",
                        "未取得最近消息定位点",
                    ));
                }
            };
            let response = ack::start(
                &socket,
                "fetchMessagesAround",
                vec![json!(room_id), json!(&id), json!(0), json!(0)],
                deadline,
            )
            .await?
            .receive()
            .await?;
            let page = history_page(response);
            if !page
                .as_array()
                .is_some_and(|rows| rows.len() == 1 && matches_anchor(&rows[0], &id))
            {
                return Err(ack::AckError::invalid(
                    "fetchMessagesAround",
                    "近期消息回包无效",
                ));
            }
            Ok(page)
        };
        match read.await {
            Ok(messages) => emit_ui_event(
                &tx,
                &bridge,
                "setMessages",
                page_event(
                    json!({"roomId":room_id,"compact":true,"compactRequest":request_id}),
                    messages,
                ),
            ),
            Err(error) => {
                tracing::warn!(bridge = %bridge, stage = "fetchRecentCompact", %error, "读取最近一条消息失败");
                emit_ui_event(
                    &tx,
                    &bridge,
                    "commandFailed",
                    json!({
                        "kind": "fetchRecentCompact",
                        "roomId": room_id,
                        "request": request_id,
                        "message": error.to_string(),
                    }),
                );
            }
        }
    });
}

// 消费 ACK 而非克隆整页。兼容两层参数包装，只丢弃完全相同的旧版内嵌附件。
fn history_page(payload: Payload) -> JsonValue {
    let Payload::Text(mut values) = payload else {
        return JsonValue::Null;
    };
    for _ in 0..2 {
        if values.len() != 1 || !values[0].is_array() {
            break;
        }
        let Some(JsonValue::Array(inner)) = values.pop() else {
            unreachable!()
        };
        values = inner;
    }
    for row in &mut values {
        if let Some(fields) = row.as_object_mut()
            && let Some(file) = fields.get("file")
            && file["url"]
                .as_str()
                .is_some_and(|url| url.starts_with("data:image/"))
            && fields
                .get("files")
                .and_then(JsonValue::as_array)
                .is_some_and(|files| files.contains(file))
        {
            fields.remove("file");
        }
    }
    JsonValue::Array(values)
}

// json! 对表达式按引用序列化，会额外复制整页 Base64。这里只移动消息数组。
fn page_event(mut meta: JsonValue, messages: JsonValue) -> JsonValue {
    meta["messages"] = messages;
    JsonValue::Array(vec![meta])
}

fn matches_anchor(message: &JsonValue, id: &str) -> bool {
    match &message["_id"] {
        JsonValue::String(value) => value == id,
        JsonValue::Number(value) if value.is_i64() || value.is_u64() => value.to_string() == id,
        _ => false,
    }
}

/// 用已显示的最早消息作锚点，取紧邻它的较小一页；锚点本身不重复插入。
pub async fn fetch_older_compact(
    ctx: super::context::CommandContext<'_>,
    room_id: i64,
    before_id: String,
    count: u8,
    request_id: u64,
) {
    let count = count.clamp(1, 10);
    let pending = ack::start(
        ctx.client,
        "fetchMessagesAround",
        vec![json!(room_id), json!(&before_id), json!(count), json!(0)],
        Duration::from_secs(10),
    )
    .await;
    let tx = ctx.event_tx.clone();
    let bridge = ctx.bridge_key.to_owned();
    tokio::spawn(async move {
        let read = async {
            let mut page = history_page(pending?.receive().await?);
            if let Some(rows) = page.as_array_mut()
                && rows.len() <= usize::from(count) + 1
                && rows.last().is_some_and(|m| matches_anchor(m, &before_id))
            {
                rows.pop();
                return Ok(page);
            }
            Err(ack::AckError::invalid(
                "fetchMessagesAround",
                "历史分页锚点无效",
            ))
        };
        match read.await {
            Ok(page) => emit_ui_event(
                &tx,
                &bridge,
                "appendOlderMessages",
                page_event(json!({"roomId":room_id, "request":request_id}), page),
            ),
            Err(_) => emit_ui_event(
                &tx,
                &bridge,
                "commandFailed",
                json!({"kind":"fetchOlderMessages", "roomId":room_id, "request":request_id, "message":"加载更早消息失败"}),
            ),
        }
    });
}

/// 按 `before_time` / `before_id` 向前分页拉取更早的消息。
///
/// 仅在收到 ACK 后用 `appendOlderMessages` 前插；空页代表已到最早消息，
/// 提交失败必须另报 `commandFailed`，保留手动重试入口。
pub async fn fetch_older_messages(
    client: &Client,
    event_tx: &Option<UnboundedSender<BridgeEvent>>,
    bridge_key: &str,
    room_id: i64,
    before_time: i64,
    before_id: String,
) {
    let timeout = Duration::from_secs(10);
    let tx = event_tx.clone();
    let bridge_id = bridge_key.to_string();

    let result = client
        .emit_with_ack(
            "fetchMessages",
            vec![
                json!(room_id),
                json!({ "before": { "time": before_time, "id": before_id } }),
            ],
            timeout,
            move |payload: Payload, _client: Client| -> BoxFuture<'static, ()> {
                let tx = tx.clone();
                let bridge_id = bridge_id.clone();
                Box::pin(async move {
                    emit_ui_event(
                        &tx,
                        &bridge_id,
                        "appendOlderMessages",
                        page_event(json!({"roomId":room_id}), history_page(payload)),
                    );
                })
            },
        )
        .await;

    if result.is_err() {
        tracing::warn!(
            bridge = bridge_key,
            stage = "fetchOlderMessages",
            category = "emit_failed",
            "加载更早消息请求未发出"
        );
        emit_ui_event(
            event_tx,
            bridge_key,
            "commandFailed",
            json!({
                "kind": "fetchOlderMessages",
                "roomId": room_id,
                "message": "加载更早消息请求未发出",
            }),
        );
    }
}

/// 拉取群成员列表。
///
/// ACK 等待放在后台任务里，不阻塞同一 Bridge 的后续聊天命令。
pub async fn fetch_group_members(
    client: &Client,
    event_tx: &Option<UnboundedSender<BridgeEvent>>,
    bridge_key: &str,
    room_id: i64,
) {
    let Some(group_id) = room_id.checked_abs() else {
        emit_ui_event(
            event_tx,
            bridge_key,
            "commandFailed",
            json!({"kind":"fetchGroupMembers", "roomId":room_id, "message":"群号超出支持范围"}),
        );
        return;
    };
    let pending = crate::ack::start(
        client,
        "getGroupMembers",
        vec![json!(group_id)],
        Duration::from_secs(15),
    )
    .await;
    let tx = event_tx.clone();
    let bridge_id = bridge_key.to_string();
    // 只等待注册，不把 15 秒 ACK 等待放进串行聊天命令分派。
    tokio::spawn(async move {
        let result = match pending {
            Ok(pending) => pending.receive().await,
            Err(error) => Err(error),
        };
        match result {
            Ok(payload) => emit_ui_event(
                &tx,
                &bridge_id,
                "groupMembersResponse",
                json!({
                    "roomId":room_id, "members":normalize_ack_list(ack_payload_values(&payload)),
                }),
            ),
            Err(error) => emit_ui_event(
                &tx,
                &bridge_id,
                "commandFailed",
                json!({
                    "kind":"fetchGroupMembers", "roomId":room_id, "message":error.to_string(),
                }),
            ),
        }
    });
}

/// 分页检索指定发送者在会话内的发言，结果以 `memberHistoryResponse` 返回。
pub async fn fetch_messages_by_sender(
    client: &Client,
    event_tx: &Option<UnboundedSender<BridgeEvent>>,
    bridge_key: &str,
    request: FetchMessagesBySenderRequest,
) {
    let FetchMessagesBySenderRequest {
        request_id,
        room_id,
        sender_id,
        offset,
        snapshot_time,
    } = request;
    let tx = event_tx.clone();
    let bridge_id = bridge_key.to_string();
    let result = client
        .emit_with_ack(
            "fetchMessagesBySender",
            vec![
                json!(room_id),
                json!(sender_id),
                json!(offset),
                json!(snapshot_time),
            ],
            Duration::from_secs(20),
            move |payload: Payload, _client: Client| -> BoxFuture<'static, ()> {
                let tx = tx.clone();
                let bridge_id = bridge_id.clone();
                Box::pin(async move {
                    emit_ui_event(
                        &tx,
                        &bridge_id,
                        "memberHistoryResponse",
                        json!({
                            "requestId": request_id,
                            "roomId": room_id,
                            "senderId": sender_id,
                            "offset": offset,
                            "messages": normalize_ack_list(ack_payload_values(&payload)),
                        }),
                    );
                })
            },
        )
        .await;
    if let Err(error) = result {
        emit_ui_event(
            event_tx,
            bridge_key,
            "commandFailed",
            json!({
                "kind": "fetchMessagesBySender",
                "requestId": request_id,
                "roomId": room_id,
                "message": error.to_string(),
            }),
        );
    }
}

/// 拉取系统验证消息；结果以 `setSystemMessages` 交给界面，超时会上报失败。
pub async fn get_system_messages(
    client: &Client,
    event_tx: &Option<UnboundedSender<BridgeEvent>>,
    bridge_key: &str,
) {
    let timeout = Duration::from_secs(10);
    let ack_received = Arc::new(AtomicBool::new(false));
    let ack_received_cb = ack_received.clone();
    let tx = event_tx.clone();
    let bridge_id = bridge_key.to_string();

    let result = client
        .emit_with_ack(
            "getSystemMsg",
            Vec::<JsonValue>::new(),
            timeout,
            move |payload: Payload, _client: Client| -> BoxFuture<'static, ()> {
                let ack_received = ack_received_cb.clone();
                let tx = tx.clone();
                let bridge_id = bridge_id.clone();
                Box::pin(async move {
                    ack_received.store(true, Ordering::SeqCst);
                    emit_ui_event(
                        &tx,
                        &bridge_id,
                        "setSystemMessages",
                        ack_payload_first(&payload).unwrap_or(JsonValue::Null),
                    );
                })
            },
        )
        .await;

    match result {
        Ok(()) => {
            let tx = event_tx.clone();
            let bridge_id = bridge_key.to_string();
            tokio::spawn(async move {
                tokio::time::sleep(timeout).await;
                if !ack_received.load(Ordering::SeqCst) {
                    emit_ui_event(
                        &tx,
                        &bridge_id,
                        "commandFailed",
                        json!({
                            "kind": "getSystemMsg",
                            "message": "getSystemMsg 请求超时",
                        }),
                    );
                }
            });
        }
        Err(e) => {
            emit_ui_event(
                event_tx,
                bridge_key,
                "commandFailed",
                json!({
                    "kind": "getSystemMsg",
                    "message": e.to_string(),
                }),
            );
        }
    }
}
