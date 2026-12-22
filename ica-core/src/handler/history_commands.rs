//! 历史消息、群成员与消息检索类命令。

use super::context::CommandContext;
use super::{ack_payload_values, history, normalize_ack_list};
use crate::command::{SearchRequest, emit_ui_event};
use crate::types::RoomId;
use futures_util::future::BoxFuture;
use rust_socketio::Payload;
use rust_socketio::asynchronous::Client;
use serde_json::Value as JsonValue;
use serde_json::json;
use std::time::Duration;

/// 拉取会话当前片段消息，转交 `history` 模块。
pub async fn fetch_messages(ctx: CommandContext<'_>, room_id: RoomId) {
    let CommandContext {
        client,
        event_tx,
        bridge_key,
        ..
    } = ctx;
    history::fetch_messages(client, event_tx, bridge_key, room_id).await
}

pub async fn fetch_recent_compact(ctx: CommandContext<'_>, room_id: RoomId, request_id: u64) {
    history::fetch_recent_compact(
        ctx.client,
        ctx.event_tx,
        ctx.bridge_key,
        room_id,
        request_id,
    )
    .await;
}

/// 从最新位置拉取漫游历史，转交 `history` 模块。
pub async fn fetch_latest_history(
    ctx: CommandContext<'_>,
    room_id: RoomId,
    current_loaded_messages: usize,
) {
    let CommandContext {
        client,
        event_tx,
        bridge_key,
        ..
    } = ctx;
    history::fetch_latest_history(
        client,
        event_tx,
        bridge_key,
        room_id,
        current_loaded_messages,
    )
    .await
}

/// 向前分页拉取更早消息，转交 `history` 模块。
pub async fn fetch_older_messages(
    ctx: CommandContext<'_>,
    room_id: RoomId,
    before_time: i64,
    before_id: String,
) {
    let CommandContext {
        client,
        event_tx,
        bridge_key,
        ..
    } = ctx;
    history::fetch_older_messages(
        client,
        event_tx,
        bridge_key,
        room_id,
        before_time,
        before_id,
    )
    .await
}

/// 拉取群成员列表，转交 `history` 模块。
pub async fn fetch_group_members(ctx: CommandContext<'_>, room_id: RoomId) {
    let CommandContext {
        client,
        event_tx,
        bridge_key,
        ..
    } = ctx;
    history::fetch_group_members(client, event_tx, bridge_key, room_id).await
}

/// 分页检索指定发送者的发言，转交 `history` 模块。
pub async fn fetch_messages_by_sender(
    ctx: CommandContext<'_>,
    request_id: u64,
    room_id: RoomId,
    sender_id: i64,
    offset: usize,
    snapshot_time: i64,
) {
    let CommandContext {
        client,
        event_tx,
        bridge_key,
        ..
    } = ctx;
    history::fetch_messages_by_sender(
        client,
        event_tx,
        bridge_key,
        history::FetchMessagesBySenderRequest {
            request_id,
            room_id,
            sender_id,
            offset,
            snapshot_time,
        },
    )
    .await
}

/// 原版固定六个参数，旧桥只将第三个参数降级为累计偏移。
pub fn search_args(request: &SearchRequest) -> Vec<JsonValue> {
    let pagination = match &request.cursor {
        Some(cursor) => json!({
            "time": cursor.time,
            "roomId": cursor.room_id,
            "id": cursor.id,
            "offset": request.offset,
        }),
        None => json!(request.offset),
    };
    vec![
        json!(request.room_id),
        json!(request.keyword),
        pagination,
        json!(request.sender_id),
        json!(request.start_time),
        json!(request.end_time),
    ]
}

/// 搜索结果与失败都携带相同的本地请求号，避免旧查询影响新窗口。
pub async fn search_messages(ctx: CommandContext<'_>, request: SearchRequest) {
    let CommandContext {
        client,
        event_tx,
        bridge_key,
        ..
    } = ctx;
    let tx = event_tx.clone();
    let bridge_id = bridge_key.to_string();
    let args = search_args(&request);
    let SearchRequest {
        request_id,
        room_id,
        keyword,
        offset,
        sender_id,
        ..
    } = request;
    if let Err(e) = client
        .emit_with_ack(
            "searchMessages",
            args,
            Duration::from_secs(15),
            move |payload: Payload, _client: Client| -> BoxFuture<'static, ()> {
                let tx = tx.clone();
                let bridge_id = bridge_id.clone();
                let keyword = keyword.clone();
                Box::pin(async move {
                    emit_ui_event(
                        &tx,
                        &bridge_id,
                        "searchMessagesResponse",
                        json!({
                            "roomId": room_id,
                            "requestId": request_id,
                            "senderId": sender_id,
                            "keyword": keyword,
                            "offset": offset,
                            "messages": normalize_ack_list(ack_payload_values(&payload)),
                        }),
                    );
                })
            },
        )
        .await
    {
        emit_ui_event(
            event_tx,
            bridge_key,
            "commandFailed",
            json!({
                "kind": "searchMessages",
                "requestId": request_id,
                "roomId": room_id,
                "message": e.to_string(),
            }),
        );
    }
}

/// 通知 Bridge 停止拉取历史；失败只记警告，不影响界面。
pub async fn stop_fetching_history(ctx: CommandContext<'_>) {
    let CommandContext { client, .. } = ctx;
    if let Err(e) = client.emit("stopFetchingHistory", json!(null)).await {
        tracing::warn!(error = %e, "发送 stopFetchingHistory 事件失败");
    }
}
