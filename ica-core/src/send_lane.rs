//! 每连接一条有序发送通道：耗时的消息发送不占用 run_bridge 事件循环。
//!
//! 同一账号的命令按提交顺序进入有界队列，由独立任务逐条执行；连接结束时
//! 上层会中止该任务并丢弃队列，携带的 oneshot 随之关闭，调用方及时得到失败。

#[cfg(test)]
mod tests;

use crate::BridgeEvent;
use crate::IcaCommand;
use crate::command::emit_ui_event;
use crate::handler;
use crate::http::BridgeHttpClients;
use rust_socketio::asynchronous::Client;
use serde_json::json;
use std::future::Future;
use std::sync::Arc;
use tokio::sync::mpsc::{Receiver, Sender, UnboundedSender, error::TrySendError};

/// 每个连接允许积压的待发送命令数；满时立即拒绝新发送而不是阻塞事件循环。
pub const SEND_LANE_CAPACITY: usize = 64;

/// 该命令是否属于可能耗时、应交给有序发送任务执行的出站发送。
pub fn is_send_command(command: &IcaCommand) -> bool {
    matches!(
        command,
        IcaCommand::SendVoiceMessage { .. }
            | IcaCommand::EditAndResendMessage { .. }
            | IcaCommand::SendMessage(_)
            | IcaCommand::SendImageMessage { .. }
            | IcaCommand::SendMultiImageMessage { .. }
            | IcaCommand::SendNoticerMessage { .. }
            | IcaCommand::SendRawMessage { .. }
            | IcaCommand::SendRawMessageTracked { .. }
            | IcaCommand::SendMergedForward { .. }
            | IcaCommand::UploadGroupFile { .. }
            | IcaCommand::SendFileMessage { .. }
    )
}

/// 尝试把发送命令投进有界发送通道；满或通道已关闭时按原有回执方式拒绝。
pub fn try_submit(
    tx: &Sender<IcaCommand>,
    command: IcaCommand,
    event_tx: &Option<UnboundedSender<BridgeEvent>>,
    bridge_key: &str,
) -> bool {
    match tx.try_send(command) {
        Ok(()) => true,
        Err(error) => {
            let category = match &error {
                TrySendError::Full(_) => "queue_full",
                TrySendError::Closed(_) => "lane_closed",
            };
            let command = match error {
                TrySendError::Full(command) | TrySendError::Closed(command) => command,
            };
            tracing::warn!(bridge = %bridge_key, stage = "enqueue_send", category, "发送命令未进入发送队列");
            reject(command, event_tx, bridge_key);
            false
        }
    }
}

/// 逐条执行发送命令的通用内核，便于在不构造 socket 的测试中验证顺序与清理。
pub async fn run_commands<F, Fut>(mut rx: Receiver<IcaCommand>, mut handle: F)
where
    F: FnMut(IcaCommand) -> Fut,
    Fut: Future<Output = ()>,
{
    while let Some(command) = rx.recv().await {
        handle(command).await;
    }
}

/// 按提交顺序逐条执行发送命令；队列关闭或任务被中止时，未完成命令的 result_tx 被丢弃。
pub async fn run(
    rx: Receiver<IcaCommand>,
    client: Arc<Client>,
    event_tx: Option<UnboundedSender<BridgeEvent>>,
    bridge_key: String,
    socket_url: String,
    api_base_url: String,
    http: BridgeHttpClients,
) {
    run_commands(rx, move |command| {
        let client = Arc::clone(&client);
        let event_tx = event_tx.clone();
        let bridge_key = bridge_key.clone();
        let socket_url = socket_url.clone();
        let api_base_url = api_base_url.clone();
        let http = http.clone();
        async move {
            handler::handle_command(
                command,
                &client,
                &event_tx,
                &bridge_key,
                &socket_url,
                &api_base_url,
                &http,
            )
            .await;
        }
    })
    .await;
}

/// 发送队列已满或发送任务已结束时，按命令原有回执方式明确拒绝新命令。
pub fn reject(
    command: IcaCommand,
    event_tx: &Option<UnboundedSender<BridgeEvent>>,
    bridge_key: &str,
) {
    const FULL: &str = "发送队列已满或连接已断开，请稍后重试";
    let failed = |kind: &str, room_id: i64, receipt: Option<u64>| {
        let mut payload = json!({ "kind": kind, "roomId": room_id, "message": FULL });
        if let Some(receipt) = receipt {
            payload["receipt"] = json!(receipt);
        }
        emit_ui_event(event_tx, bridge_key, "commandFailed", payload);
    };
    match command {
        IcaCommand::SendNoticerMessage { result_tx, .. } => {
            let _ = result_tx.send(Err(FULL.to_string()));
        }
        IcaCommand::SendVoiceMessage {
            request_id,
            room_id,
            ..
        } => emit_ui_event(
            event_tx,
            bridge_key,
            "voiceSendResult",
            json!({
                "requestId": request_id,
                "roomId": room_id,
                "accepted": false,
                "message": format!("语音提交失败：{FULL}"),
            }),
        ),
        IcaCommand::EditAndResendMessage {
            message,
            message_id,
            ..
        } => emit_ui_event(
            event_tx,
            bridge_key,
            "editSendResult",
            json!({
                "roomId": message.room_id,
                "messageId": message_id,
                "accepted": false,
                "error": FULL,
                "message": "编辑重发草稿已保留",
            }),
        ),
        IcaCommand::SendMessage(message) => failed("sendMessage", message.room_id, None),
        IcaCommand::SendImageMessage { room_id, .. } => failed("sendImageMessage", room_id, None),
        IcaCommand::SendMultiImageMessage { room_id, .. } => {
            failed("sendMultiImageMessage", room_id, None)
        }
        IcaCommand::SendRawMessage { room_id, .. } => failed("sendRawMessage", room_id, None),
        IcaCommand::SendRawMessageTracked {
            room_id, receipt, ..
        } => failed("sendRawMessage", room_id, Some(receipt)),
        IcaCommand::SendFileMessage { room_id, .. } => failed("sendFileMessage", room_id, None),
        IcaCommand::SendMergedForward { target_room_id, .. } => {
            failed("makeForward", target_room_id, None)
        }
        IcaCommand::UploadGroupFile { group_id, .. } => failed("uploadGroupFile", -group_id, None),
        _ => {}
    }
}
