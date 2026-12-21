//! 图片 URL 恢复只等待注册 ACK，避免阻塞其他聊天命令。

use super::context::CommandContext;
use crate::ack;
use serde_json::json;
use std::time::Duration;
use tokio::sync::oneshot;

/// 刷新单张图片的访问 URL。
///
/// 只等待 ACK 注册，实际等待在后台任务中进行，结果经 `result_tx` 回传；
/// Bridge 返回空地址或等待失败都会转成错误字符串。
pub async fn refresh_image_url(
    ctx: CommandContext<'_>,
    file_id: String,
    app_id: String,
    result_tx: oneshot::Sender<Result<String, String>>,
) {
    request_url(
        ctx,
        "getNTPicURLbyFileid",
        vec![json!(file_id), json!(app_id)],
        result_tx,
    )
    .await;
}

pub async fn refresh_message_file_url(
    ctx: CommandContext<'_>,
    message_id: String,
    result_tx: oneshot::Sender<Result<String, String>>,
) {
    request_url(ctx, "getMsgNewURL", vec![json!(message_id)], result_tx).await;
}

async fn request_url(
    ctx: CommandContext<'_>,
    event: &'static str,
    args: Vec<serde_json::Value>,
    result_tx: oneshot::Sender<Result<String, String>>,
) {
    let pending = ack::start(ctx.client, event, args, Duration::from_secs(12)).await;
    tokio::spawn(async move {
        let result = match pending {
            Ok(pending) => pending
                .receive()
                .await
                .map_err(|error| error.to_string())
                .and_then(|payload| {
                    ack::nonempty_string(&payload, event)
                        .map_err(|_| "Bridge 未能刷新图片地址".to_string())
                }),
            Err(error) => Err(error.to_string()),
        };
        let _ = result_tx.send(result);
    });
}
