//! 历史分页、撤回与复读、已读同步与服务端失败回执。
//!
//! 这里只改已通过身份门禁的当前代际模型：先登记遮蔽规则再投影到消息，防止同页后到的撤回
//! 或晚加载的引用泄露原文；续传补丁只改补丁实际携带的字段。失败回执只结算与当前房间、
//! 当前在途请求匹配的副本，不自动重发未知是否已提交的消息。

use crate::bridge::events::EventEffect;
use crate::bridge::patch::RenewalPatch;
use crate::bridge::{LatestFetch, Session, messages};
use crate::ica::BridgeEventKind as Event;
use crate::ica::types::message::{Message as WireMessage, message_id, parse_recall_info};
use crate::model::{Redaction, Room, Visibility};
use serde::Deserialize;
use serde_json::Value;

/// 原生连接换代会销毁回调通道；同一 Socket 的重新登录还需区分断线前后的请求。
pub fn current_latest_reply(session: &Session, kind: &Event) -> bool {
    let (Event::SetMessages(payload) | Event::CommandFailed(payload)) = kind else {
        return true;
    };
    let data = payload.get(0).unwrap_or(payload);
    let expected = match kind {
        Event::SetMessages(_) if data["compact"] == true => {
            data["compactRequest"].as_u64().map(LatestFetch::Compact)
        }
        Event::CommandFailed(_) if data["kind"] == "fetchRecentCompact" => {
            data["request"].as_u64().map(LatestFetch::Compact)
        }
        Event::CommandFailed(_) if data["kind"] != "fetchMessages" => return true,
        _ if data["latestFetch"] == true => Some(LatestFetch::Full),
        Event::CommandFailed(_) => return false,
        _ => return true, // 普通 setMessages 广播照常合并，不结算本机请求。
    };
    expected.is_some()
        && data["roomId"]
            .as_i64()
            .and_then(|remote| session.rooms.get(&remote))
            .is_some_and(|state| state.fetching_latest == expected)
}

/// 把 `setMessages` 或 `appendOlderMessages` 的原始页合入已登记的房间。
///
/// `data.roomId` 必须映射到本账号现有会话；更旧的页只在存在已登记在途请求时接受，
/// 匹配到会话后立即消费该请求。本页全部撤回/隐藏标记先入会话规则，再交给消息归并。
/// 格式无效只提示并忽略。成功后 `appendOlderMessages` 按归并后消息数是否增长设置 `has_older`，
/// `setMessages` 则看归并后的房间是否仍非空。
pub fn apply_history(
    session: &mut Session,
    kind: &Event,
    data: &Value,
    rooms: &mut [Room],
    next_message: &mut u64,
    media_changed: &mut bool,
    mut notice: impl FnMut(&str),
) -> EventEffect {
    let started = std::time::Instant::now();
    let kind_name = match kind {
        Event::AppendOlderMessages(_) => "appendOlderMessages",
        Event::SetMessages(_) => "setMessages",
        _ => "history",
    };
    let Some(remote) = data["roomId"].as_i64() else {
        return EventEffect::Ignore;
    };
    let Some((state, room)) = session.find(data, rooms) else {
        return EventEffect::Ignore;
    };
    if matches!(kind, Event::AppendOlderMessages(_))
        && (state.request.is_none()
            || (data.get("request").is_some() && state.request != data["request"].as_u64()))
    {
        return EventEffect::Ignore;
    }
    if matches!(kind, Event::AppendOlderMessages(_)) {
        state.request = None;
    } else if data["latestFetch"] == true || data["compact"] == true {
        state.fetching_latest = None;
    } else if matches!(kind, Event::SetMessages(_))
        && state.fetching_latest == Some(LatestFetch::Full)
        && data["messages"]
            .as_array()
            .is_some_and(|messages| !messages.is_empty())
    {
        // 旧版 Icalingua Bridge 的 fetchHistory 回执只广播 setMessages，未携带
        // latestFetch 标记。首屏仍在等待时，收到非空页即可确认这就是该请求的结果；
        // 空页不在这里结算，避免旁路广播把无消息房间误判为成功。
        state.fetching_latest = None;
    }
    room.loading = state.request.is_some() || state.fetching_latest.is_some();
    let Ok(page) = Vec::<WireMessage>::deserialize(&data["messages"]) else {
        notice("历史消息格式无效，请重新加载");
        return EventEffect::Ignore;
    };
    let page_len = page.len();
    // 已知含大块内嵌图片的历史，下一页提前缩小，不等再次断线才降级。
    if state.older_limit.is_none()
        && page
            .iter()
            .flat_map(|m| &m.files)
            .filter(|f| f.url.starts_with("data:image/"))
            .map(|f| f.url.len())
            .sum::<usize>()
            >= 16 << 20
    {
        state.older_limit = Some(10);
    }
    // 未标记的空广播也可能先于首次打开到达。它不代表首屏已加载，
    // 也不能清空分页状态；仍将事件交给漫游和后台补拉处理。
    if page.is_empty()
        && matches!(kind, Event::SetMessages(_))
        && data["latestFetch"] != true
        && data["compact"] != true
    {
        return EventEffect::Continue;
    }
    // 紧凑重试也走 setMessages：可从返回的首屏往前翻，但不能据此恢复完整首屏自动拉取。
    state.snapshot = true;
    let before = room.messages.len();
    // 同一页中的引用也要服从该页后面才出现的撤回标记。
    let mut changed = false;
    for msg in &page {
        changed |= session.redactions.record(remote, msg);
    }
    if changed {
        *media_changed |= session.redactions.apply(remote, room);
    }
    if data["compact"].as_bool() == Some(true) {
        // 小页与已加载消息不重叠时保留缺口，不把两个区段伪装成连续历史。
        *media_changed |= messages::merge_around(
            room,
            page,
            session.user,
            next_message,
            remote,
            &session.redactions,
        );
    } else {
        messages::merge(
            room,
            page,
            session.user,
            next_message,
            remote,
            &session.redactions,
        );
    }
    room.has_older = if matches!(kind, Event::SetMessages(_)) {
        !room.messages.is_empty()
    } else {
        room.messages.len() > before
    };
    tracing::debug!(
        room = remote,
        kind = kind_name,
        page = page_len,
        before,
        after = room.messages.len(),
        elapsed_ms = started.elapsed().as_millis() as u64,
        "历史消息页面已应用"
    );
    EventEffect::Continue
}

/// 作废可能含原文的列表摘要：清缓存并标脏镜像，把快照水位抬到当前活跃时间。
///
/// 这样同一活跃时间的列表重放不会重新生成摘要；副标题退回不含正文的群聊/好友占位。
pub fn invalidate_summary(room: &mut Room) {
    room.mirror.drop_summary();
    room.snapshot = None;
    room.snapshot_floor_ms = room.snapshot_floor_ms.max(room.activity_ms);
    room.subtitle = if room.group { "群聊" } else { "好友" }.into();
}

/// 应用删除（撤回）或隐藏事件：先登记账号内遮蔽规则，再刷新本账号已加载消息和可疑摘要。
///
/// 消息 ID 可来自 `messageId` 字段或直接载荷；对象载荷缺 `roomId` 时无法限定目标而忽略，
/// 纯字符串 ID 保留旧桥无房间号的兼容路径。撤回原因文本只在删除时解析。
/// 列表摘要只在其仍可能含原文时作废；无房间号且无法定位目标时，保守清理该账号所有仍有摘要的会话。
pub fn apply_redaction(
    session: &mut Session,
    account: usize,
    kind: &Event,
    data: &Value,
    rooms: &mut [Room],
    media_changed: &mut bool,
) -> EventEffect {
    let Some(key) = message_id(data.get("messageId").unwrap_or(data)) else {
        return EventEffect::Ignore;
    };
    let id = key.as_str();
    let scope = data.get("roomId").and_then(Value::as_i64);
    if data.is_object() && scope.is_none() {
        return EventEffect::Ignore;
    }
    let reason = if matches!(kind, Event::DeleteMessage(_)) {
        Redaction::Recalled
    } else {
        Redaction::Hidden
    };
    let recall = if reason == Redaction::Recalled {
        parse_recall_info(data.get("recallInfo").or_else(|| data.get("recall_info")))
    } else {
        None
    };
    session
        .redactions
        .remember_recall(scope, id, reason, recall);
    let snapshot_room = scope.or_else(|| messages::legacy_room(id)).or_else(|| {
        rooms
            .iter()
            .find(|r| r.account == account && r.messages.iter().any(|m| m.remote_id == id))
            .map(|r| r.remote_id)
    });
    for room in rooms
        .iter_mut()
        .filter(|r| r.account == account && scope.is_none_or(|target| r.remote_id == target))
    {
        // 字符串撤回没有房间号。不能定位时保守清除该账号未核实的摘要，
        // 同一活跃时间的列表重放也不能恢复已撤回的原文。
        if snapshot_room.is_none_or(|remote| remote == room.remote_id)
            && (room.snapshot.is_some() || (scope.is_some() && room.messages.is_empty()))
        {
            invalidate_summary(room);
        }
        *media_changed |= session.redactions.apply(room.remote_id, room);
    }
    EventEffect::Continue
}

/// 应用显式恢复显示事件，更新规则并刷新本账号匹配房间中的已加载消息。
///
/// 事件要求消息 ID，对象载荷必须带 `roomId`。物理删除墓碑中的 ID 直接跳过；仍是隐藏占位的
/// 消息不让本事件把它变成可见原文，实际恢复需要带新内容/附件的续传补丁。
pub fn apply_reveal(
    session: &mut Session,
    account: usize,
    data: &Value,
    rooms: &mut [Room],
) -> EventEffect {
    let Some(key) = message_id(data.get("messageId").unwrap_or(data)) else {
        return EventEffect::Ignore;
    };
    let id = key.as_str();
    let scope = data.get("roomId").and_then(Value::as_i64);
    if data.is_object() && scope.is_none() {
        return EventEffect::Ignore;
    }
    session
        .redactions
        .update(scope, id, Visibility::default(), Some(true), None);
    for room in rooms
        .iter_mut()
        .filter(|r| r.account == account && scope.is_none_or(|target| r.remote_id == target))
    {
        if session.redactions.removed(room.remote_id, id) {
            continue;
        }
        if let Some(index) = room.messages.iter().position(|m| m.remote_id == id) {
            let message = &mut room.messages[index];
            if !message.hidden {
                message.set_visibility(Visibility {
                    reveal: true,
                    ..message.visibility
                });
                messages::revised(room, index);
            }
            room.mirror.changed();
        }
    }
    EventEffect::Continue
}

/// 将同一条已解析的续传补丁投影到遮蔽规则和原消息，不重新解析载荷。
///
/// 补丁没有目标房间时忽略；有房间号就先更新该房间的显隐/撤回规则，即使本地尚无对应房间行。
/// 命中已加载消息时，系统占位、闪照与未满足恢复条件的隐藏占位不接受正文替换；隐藏占位只有补丁
/// 显式要求恢复且同时带来正文或附件时，才先解除遮蔽再应用更新。其余消息只覆盖补丁携带的正文字段，
/// 正文替换会清掉旧转发卡，附件、引用、扩展数据和原始协议对象各自按需更新，并重新计算派生显示。
pub fn apply_renewal(
    session: &mut Session,
    renewal: Option<&RenewalPatch>,
    rooms: &mut [Room],
    media_changed: &mut bool,
) -> EventEffect {
    let Some(renewal) = renewal else {
        return EventEffect::Ignore;
    };
    let Some(remote) = renewal.room_id else {
        return EventEffect::Ignore;
    };
    let id = &renewal.message_id;
    let patch = &renewal.patch;
    let changed = session.redactions.update(
        Some(remote),
        id,
        patch.visibility(),
        patch
            .reveal
            .or_else(|| patch.redaction_reason().map(|_| false)),
        patch.recall_info.clone(),
    );
    let Some(local) = session.rooms.get(&remote).map(|s| s.local_id) else {
        return EventEffect::Continue;
    };
    let Some(room) = rooms.iter_mut().find(|r| r.id == local) else {
        return EventEffect::Continue;
    };
    if session.redactions.reason(remote, id).is_some()
        && (room.snapshot.is_some() || room.messages.is_empty())
    {
        invalidate_summary(room);
    }
    if changed {
        *media_changed |= session.redactions.apply(remote, room);
    }
    let Some(index) = room.messages.iter().position(|m| m.remote_id == *id) else {
        return EventEffect::Continue;
    };
    let message = &mut room.messages[index];
    if message.hidden
        && patch.reveal == Some(true)
        && (patch.content.is_some() || patch.files.is_some())
    {
        message.set_visibility(Visibility {
            reveal: true,
            ..message.visibility
        });
    }
    if message.protocol_system || message.hidden || message.visibility.flash {
        return EventEffect::Continue;
    }
    let content_changed = patch
        .content
        .as_ref()
        .is_some_and(|text| text != &message.text);
    let chain_changed = patch.contains("message");
    let files_changed = patch.files.is_some();
    let code_changed = patch.contains("code");
    let payload_changed =
        content_changed || chain_changed || files_changed || code_changed || patch.reply_present;
    if payload_changed {
        message.content_version = message.content_version.wrapping_add(1);
        message.raw_msg = patch
            .get("message")
            .filter(|raw| match raw {
                Value::Array(items) => !items.is_empty(),
                Value::Object(object) => object.get("type").is_some_and(Value::is_string),
                _ => false,
            })
            .cloned();
    }
    if content_changed || code_changed {
        message.forward = None;
        if !code_changed {
            message.code = None;
        }
    }
    if let Some(content) = &patch.content {
        message.set_content(content.clone());
    }
    if let Some(files) = &patch.files {
        messages::apply_files(message, files.clone());
        *media_changed = true;
    }
    if patch.reply_present {
        messages::apply_quote(message, patch.reply.clone(), remote, &session.redactions);
    }
    if let Some(code) = patch.get("code") {
        message.code = (!code.is_null()).then(|| code.clone());
    }
    messages::apply_extras(message, &patch.fields);
    if let Some(title) = patch.get("title").and_then(Value::as_str) {
        message.title = title.to_owned();
    }
    if let Some(wire) = message.wire.as_mut() {
        let value = std::sync::Arc::make_mut(wire);
        if let Some(object) = value.as_object_mut() {
            if files_changed {
                object.remove("file");
                object.remove("files");
            }
            if payload_changed {
                object.remove("message");
            }
            if content_changed && !code_changed {
                object.remove("code");
            }
            for (key, field) in &patch.fields {
                object.insert(key.clone(), field.clone());
            }
        }
    }
    messages::revised(room, index);
    EventEffect::Continue
}

/// 应用另一端已读：载荷是协议房间号，命中后把已读水位推到当前活跃时间并清零本端未读。
///
/// 同时清除未读请求、手动未读与 @ 提醒，并标脏房间镜像；不会修改活跃时间或消息列表。
pub fn apply_sync_read(session: &Session, data: &Value, rooms: &mut [Room]) -> EventEffect {
    if let Some(c) = data.as_i64().and_then(|id| session.rooms.get(&id))
        && let Some(room) = rooms.iter_mut().find(|r| r.id == c.local_id)
    {
        room.read_through_ms = room.read_through_ms.max(room.activity_ms);
        room.unread_request = None;
        room.manual_unread = false;
        room.unread = 0;
        room.at_me = false;
        room.at_all = false;
        room.mention_target = None;
        room.mirror.read();
    }
    EventEffect::Continue
}

/// 按 `commandFailed` 的类别结算当前房间的请求或待确认发送。
///
/// 无法定位账号会话时返回 `RouteOnly`，让上层仍可按当前登录身份匹配请求；`olderTimeout`
/// 只有请求号等于当前在途值才结算，避免旧超时结束新分页。文本/图片发送失败只结算对应待核队列，
/// 由队列决定安全回填草稿或标记待核实；文件消息始终提示人工处理且不自动重发。raw 失败只有携带
/// 本地回执号时才结算精确匹配的文字副本；直发或其他无回执 raw 错误只给固定提示。
pub fn apply_command_failed(
    session: &mut Session,
    data: &Value,
    rooms: &mut [Room],
    mut notice: impl FnMut(&str),
) -> EventEffect {
    let Some((state, room)) = session.find(data, rooms) else {
        return EventEffect::RouteOnly;
    };
    match data["kind"].as_str() {
        Some("fetchMessages" | "fetchRecentCompact") => {
            state.fetching_latest = None;
            room.loading = false;
            notice("加载失败，请重试");
        }
        Some(kind @ ("fetchOlderMessages" | "olderTimeout")) if state.request.is_some() => {
            if (kind == "olderTimeout" || data.get("request").is_some())
                && state.request != data["request"].as_u64()
            {
                return EventEffect::Ignore;
            }
            if kind == "olderTimeout" {
                tracing::warn!(
                    bridge = room.account,
                    stage = "fetchOlderMessages",
                    category = "timeout",
                    "加载更早消息超时"
                );
            }
            state.request = None;
            room.loading = false;
            notice("加载失败，请重试");
        }
        Some("sendMessage" | "sendImageMessage" | "sendMultiImageMessage") => {
            notice(state.pending.failed(room));
        }
        // 文件事件不参与文本/图片的无流水号回退，更不自动重新提交附件。
        Some("sendFileMessage") => notice(if data["status"] == "submissionUnknown" {
            "文件消息提交结果不明，请先核实聊天记录"
        } else {
            "文件未提交，请检查连接和本地附件后重试"
        }),
        // raw 直发与 Bridge 事后回报没有界面流水号：只提示失败，不触碰任何待核副本。
        // 本地拒绝或发送原语失败会带回回执号，此时才结算对应的手打超级表情副本。
        Some("sendRawMessage") => {
            let matched = data["receipt"]
                .as_u64()
                .and_then(|receipt| state.pending.raw_failed(receipt, room));
            notice(matched.unwrap_or("原始消息发送失败，请核实聊天记录"));
        }
        Some("makeForward") => {
            notice("合并转发提交失败，请检查连接后重试");
        }
        _ => {}
    }
    EventEffect::Continue
}
