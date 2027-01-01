//! 命令分发：把 `IcaCommand` 交给对应领域的实现。
//!
//! `run_bridge` 的内层循环收到命令后调用本模块的 `handle_command`，它只做两件事：
//! 用 `CommandContext` 打包共享依赖，再把命令路由到按领域拆分的子模块
//! （消息、历史、群、房间、转发、账户、桥接 API 等）。
//!
//! 消息发送的公共实现（选 socket 还是 HTTP 通道、失败如何回报）也留在本文件，
//! 因为各领域命令都会复用到它。

mod announcement;
mod contacts;
mod file_upload;
mod forward;
mod history;
mod http_send;
mod message_payload;
// 命令分发的具体实现按领域拆分，本文件只保留「命令 -> 处理函数」的映射。
mod account_commands;
mod audio_commands;
mod bridge_api_commands;
mod context;
mod forward_commands;
mod group_commands;
mod history_commands;
mod image_commands;
mod message_commands;
mod room_commands;

use super::ack::{payload_first as ack_payload_first, payload_values as ack_payload_values};
use super::client;
use super::command::{IcaCommand, emit_ui_event};
use crate::event::BridgeEvent;
use crate::types::message::SendMessage;
use context::CommandContext;
use file_upload::upload_and_send_file;
use http_send::{http_send_message, request_send_token};
use message_payload::build_multi_image_message;
use rust_socketio::asynchronous::Client;
use serde_json::Value as JsonValue;
use serde_json::json;
use tokio::sync::mpsc::UnboundedSender;

/// 把 ACK 回调返回的参数归一成数组。
///
/// Bridge 对"单个返回值"有时直接给值、有时包一层数组，这里统一成数组形状，
/// 让调用方可以用固定下标读取；多参数时原样保留顺序。
fn normalize_ack_list(mut values: Vec<JsonValue>) -> JsonValue {
    if values.len() == 1 {
        return match values.remove(0) {
            JsonValue::Array(items) => JsonValue::Array(items),
            value => JsonValue::Array(vec![value]),
        };
    }
    JsonValue::Array(values)
}

/// 发送一条消息并按通道选择实现，返回可展示的错误文本。
///
/// 含 base64 媒体的消息不能走 socket：payload 过大且 Bridge 需要明确的接收确认，
/// 因此先取一次性 token 再走 HTTP `sendMessage`（202 即视为已接收）。
/// 其余消息仍走 socket，保持既有路径不变。
async fn send_message_result(
    message: SendMessage,
    client: &Client,
    api_base_url: &str,
    http: &crate::http::BridgeHttpClients,
) -> Result<(), String> {
    if message.has_base64_media() {
        let token = request_send_token(client).await?;
        http_send_message(&http.send, api_base_url, &token, &message).await
    } else if client::send_message(client, &message).await {
        Ok(())
    } else {
        Err("sendMessage 失败".to_string())
    }
}

/// 发送一条消息，失败时以 `commandFailed` 事件通知 GUI。
///
/// 命令处理器不直接返回错误：GUI 只需要一个统一的失败通知来弹提示，
/// 因此这里负责把错误包装成事件，字段里的 `kind` 指明是哪个命令出的问题。
async fn send_message(
    message: SendMessage,
    client: &Client,
    event_tx: &Option<UnboundedSender<BridgeEvent>>,
    bridge_key: &str,
    api_base_url: &str,
    http: &crate::http::BridgeHttpClients,
) {
    let room_id = message.room_id;
    let channel = if message.has_base64_media() {
        "http"
    } else {
        "socket"
    };
    if let Err(error) = send_message_result(message, client, api_base_url, http).await {
        tracing::warn!(
            bridge = %bridge_key,
            stage = "send",
            channel,
            category = "submit_failed",
            "消息提交失败"
        );
        emit_ui_event(
            event_tx,
            bridge_key,
            "commandFailed",
            json!({
                "kind": "sendMessage",
                "roomId": room_id,
                "message": error,
            }),
        );
    }
}

/// 把一条 GUI 命令交给对应领域的实现。
///
/// 这里刻意保持穷尽匹配：新增 IcaCommand 变体时会在本函数编译失败，
/// 提醒补上对应的处理函数，而不会被默认分支悄悄吞掉。
///
/// 参数均由 `run_bridge` 从当前连接捕获后传入：`client` 是主 socket，
/// `event_tx` / `bridge_key` 用于把结果发回正确的 bridge，`socket_url` 与
/// `api_base_url` 分别供 fileMgr 短连接与 HTTP 发送使用，`http` 是复用的客户端。
pub async fn handle_command(
    command: IcaCommand,
    client: &Client,
    event_tx: &Option<UnboundedSender<BridgeEvent>>,
    bridge_key: &str,
    socket_url: &str,
    api_base_url: &str,
    http: &crate::http::BridgeHttpClients,
) {
    let ctx = CommandContext {
        client,
        event_tx,
        bridge_key,
        socket_url,
        api_base_url,
        http,
    };
    match command {
        IcaCommand::SendVoiceMessage {
            request_id,
            room_id,
            audio_data,
        } => audio_commands::send_voice_message(ctx, request_id, room_id, audio_data).await,
        IcaCommand::RefreshImageUrl {
            file_id,
            app_id,
            result_tx,
        } => image_commands::refresh_image_url(ctx, file_id, app_id, result_tx).await,
        IcaCommand::RefreshMessageFileUrl {
            message_id,
            result_tx,
        } => {
            image_commands::refresh_message_file_url(ctx, message_id, result_tx).await;
        }
        IcaCommand::FetchMessages(room_id) => history_commands::fetch_messages(ctx, room_id).await,
        IcaCommand::FetchRecentCompact {
            room_id,
            request_id,
        } => {
            history_commands::fetch_recent_compact(ctx, room_id, request_id).await;
        }
        IcaCommand::FetchLatestHistory {
            room_id,
            current_loaded_messages,
        } => history_commands::fetch_latest_history(ctx, room_id, current_loaded_messages).await,
        IcaCommand::FetchOlderCompact {
            room_id,
            before_id,
            count,
            request_id,
        } => {
            history::fetch_older_compact(ctx, room_id, before_id, count, request_id).await;
        }
        IcaCommand::FetchOlderMessages {
            room_id,
            before_time,
            before_id,
        } => history_commands::fetch_older_messages(ctx, room_id, before_time, before_id).await,
        IcaCommand::FetchGroupMembers { room_id } => {
            history_commands::fetch_group_members(ctx, room_id).await
        }
        IcaCommand::FetchGroupAnnouncements {
            request_id,
            room_id,
            bkn,
        } => group_commands::fetch_group_announcements(ctx, request_id, room_id, bkn).await,
        IcaCommand::PublishGroupAnnouncement {
            request_id,
            room_id,
            bkn,
            draft,
        } => group_commands::publish_group_announcement(ctx, request_id, room_id, bkn, draft).await,
        IcaCommand::DeleteGroupAnnouncement {
            request_id,
            room_id,
            bkn,
            fid,
        } => group_commands::delete_group_announcement(ctx, request_id, room_id, bkn, fid).await,
        IcaCommand::FetchMessagesBySender {
            request_id,
            room_id,
            sender_id,
            offset,
            snapshot_time,
        } => {
            history_commands::fetch_messages_by_sender(
                ctx,
                request_id,
                room_id,
                sender_id,
                offset,
                snapshot_time,
            )
            .await
        }
        IcaCommand::SetGroupBan {
            room_id,
            target_id,
            duration,
        } => group_commands::set_group_ban(ctx, room_id, target_id, duration).await,
        IcaCommand::GetSystemMsg => account_commands::get_system_msg(ctx).await,
        IcaCommand::FetchContacts { request_id } => {
            account_commands::fetch_contacts(ctx, request_id).await
        }
        IcaCommand::FetchGroupInfo { request_id } => {
            account_commands::fetch_group_info(ctx, request_id).await
        }
        IcaCommand::AddRoom(room) => room_commands::add_room(ctx, room).await,
        IcaCommand::SendMessage(message) => message_commands::send_chat_message(ctx, message).await,
        IcaCommand::EditAndResendMessage {
            message,
            images,
            message_id,
        } => message_commands::edit_and_resend_message(ctx, message, images, message_id).await,
        IcaCommand::SendImageMessage {
            room_id,
            content,
            reply_to,
            mentions,
            image_type,
            image_data,
            order,
            as_sticker,
        } => {
            message_commands::send_image_message(
                ctx, room_id, content, reply_to, mentions, image_type, image_data, order,
                as_sticker,
            )
            .await
        }
        IcaCommand::SendMultiImageMessage {
            room_id,
            content,
            reply_to,
            mentions,
            images,
            orders,
        } => {
            message_commands::send_multi_image_message(
                ctx, room_id, content, reply_to, mentions, images, orders,
            )
            .await
        }
        IcaCommand::SendNoticerMessage { payload, result_tx } => {
            // Noticer 的表情发送只取第一张图（与 set_img 的"覆盖"语义一致），
            // 普通发送则按顺序追加全部图片。
            let mut message = SendMessage::new(payload.content, payload.room_id, None);
            if payload.as_sticker {
                if let Some(image) = payload.images.first() {
                    message.set_img(&image.data, &image.mime, true);
                }
            } else {
                for image in payload.images {
                    message.add_img(&image.data, &image.mime);
                }
            }
            let result = send_message_result(message, client, api_base_url, http).await;
            let _ = result_tx.send(result);
        }
        IcaCommand::SendRawMessage { room_id, content } => {
            message_commands::send_raw_message(ctx, room_id, content, None).await
        }
        IcaCommand::SendRawMessageTracked {
            room_id,
            content,
            receipt,
        } => message_commands::send_raw_message(ctx, room_id, content, Some(receipt)).await,
        IcaCommand::SearchMessages(request) => {
            history_commands::search_messages(ctx, request).await
        }
        IcaCommand::FetchForwardMessages {
            request_id,
            res_id,
            file_name,
            fallback_res_id,
        } => {
            forward_commands::fetch_forward_messages(
                ctx,
                request_id,
                res_id,
                file_name,
                fallback_res_id,
            )
            .await
        }
        IcaCommand::SendMergedForward {
            nodes,
            direct_message,
            origin,
            target_room_id,
        } => {
            forward_commands::send_merged_forward(
                ctx,
                nodes,
                direct_message,
                origin,
                target_room_id,
            )
            .await
        }
        IcaCommand::SocketApiCall {
            event,
            args,
            expect_ack,
        } => bridge_api_commands::socket_api_call(ctx, event, args, expect_ack, None).await,
        IcaCommand::SocketApiCallTracked {
            event,
            args,
            expect_ack,
            request_id,
        } => {
            bridge_api_commands::socket_api_call(ctx, event, args, expect_ack, Some(request_id))
                .await
        }
        IcaCommand::QueryResource {
            event,
            request,
            result_tx,
        } => bridge_api_commands::query_resource(ctx, event, request, result_tx).await,
        IcaCommand::FileManagerCall {
            gin,
            event,
            args,
            expect_ack,
        } => bridge_api_commands::file_manager_call(ctx, gin, event, args, expect_ack).await,
        IcaCommand::UploadGroupFile {
            group_id,
            parent_id,
            file_name,
            file_data,
        } => {
            group_commands::upload_group_file(ctx, group_id, parent_id, file_name, file_data).await
        }
        IcaCommand::PinRoom { room_id, pin } => room_commands::pin_room(ctx, room_id, pin).await,
        IcaCommand::RemoveChat(room_id) => room_commands::remove_chat(ctx, room_id).await,
        IcaCommand::IgnoreChat { room_id, room_name } => {
            room_commands::ignore_chat(ctx, room_id, room_name).await
        }
        IcaCommand::RemoveIgnoredChat(room_id) => {
            room_commands::remove_ignored_chat(ctx, room_id).await
        }
        IcaCommand::SetRoomPriority { room_id, priority } => {
            room_commands::set_room_priority(ctx, room_id, priority).await
        }
        IcaCommand::ClearRoomUnread { room_id } => {
            room_commands::clear_room_unread(ctx, room_id).await
        }
        IcaCommand::ReportRead {
            room_id,
            message_id,
        } => room_commands::report_read(ctx, room_id, message_id).await,
        IcaCommand::SetOnlineStatus(status) => {
            account_commands::set_online_status(ctx, status).await
        }
        IcaCommand::SendGroupSign { room_id } => {
            group_commands::send_group_sign(ctx, room_id).await
        }
        IcaCommand::SendGroupPoke { room_id, target_id } => {
            group_commands::send_group_poke(ctx, room_id, target_id).await
        }
        IcaCommand::StopFetchingHistory => history_commands::stop_fetching_history(ctx).await,
        IcaCommand::HideMessage {
            room_id,
            message_id,
        } => message_commands::hide_message(ctx, room_id, message_id).await,
        IcaCommand::RevealMessage {
            room_id,
            message_id,
        } => message_commands::reveal_message(ctx, room_id, message_id).await,
        IcaCommand::RenewMessage {
            room_id,
            message_id,
            message,
        } => message_commands::renew_message(ctx, room_id, message_id, message).await,
        IcaCommand::DeleteMessage(message) => message_commands::delete_message(ctx, message).await,
        IcaCommand::AddChatGroup {
            name,
            rooms,
            include_all_personal,
        } => room_commands::add_chat_group(ctx, name, rooms, include_all_personal).await,
        IcaCommand::RemoveChatGroup { name } => room_commands::remove_chat_group(ctx, name).await,
        IcaCommand::UpdateChatGroup {
            name,
            rooms,
            include_all_personal,
        } => room_commands::update_chat_group(ctx, name, rooms, include_all_personal).await,
        IcaCommand::HandleRequest {
            request_type,
            flag,
            accept,
        } => account_commands::handle_request(ctx, request_type, flag, accept).await,
        IcaCommand::SendFileMessage {
            room_id,
            content,
            reply_to,
            mentions,
            file_name,
            file_type,
            file,
            file_size,
        } => {
            message_commands::send_file_message(
                ctx,
                room_id,
                content,
                reply_to,
                mentions,
                message_commands::OutgoingFile {
                    name: file_name,
                    file_type,
                    source: file,
                    size: file_size,
                },
            )
            .await
        }
    }
}
