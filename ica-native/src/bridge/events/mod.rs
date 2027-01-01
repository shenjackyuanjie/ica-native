//! 所有视图状态只在 UI 线程变更。先按独立连接定位账号，再在账号内定位协议会话。

mod apply;
mod connection;
mod messages;
pub use messages::invalidate_summary;
mod rooms;

use crate::bridge::gateway::Gateway;
use crate::bridge::{Conversation, Session};
use crate::ica::BridgeEvent;
use crate::ica::types::room::Room as WireRoom;
use crate::model::Room;
use serde::Deserialize;
use serde_json::Value;

// 排序时同时携带原始字段，避免每个会话都重新遍历整份快照。
fn room_updates(data: &Value, full: bool) -> Option<Vec<(WireRoom, &Value)>> {
    let rows = if full {
        data.as_array()?.as_slice()
    } else {
        std::slice::from_ref(data)
    };
    rows.iter()
        .map(|raw| Some((WireRoom::deserialize(raw).ok()?, raw)))
        .collect()
}

// 处理结果决定是否继续执行就绪同步、选中项刷新和末尾的 UI 路由。
enum EventEffect {
    Continue,
    Refresh,
    Ignore,
    StopAccount,
    // 命令失败但会话已不存在时只转交业务层，不触发会话刷新。
    RouteOnly,
}

fn account_notice(status: &mut String, account: usize, text: &str) {
    *status = format!("账号 {account} · {text}");
}

fn should_route(event: &BridgeEvent) -> bool {
    matches!(
        event.name(),
        "contactsPartResponse"
            | "contactsPartFailed"
            | "groupInfoResponse"
            | "groupInfoFailed"
            | "groupMembersResponse"
            | "groupAnnouncementsResponse"
            | "groupAnnouncementsFailed"
            | "groupBanRequested"
            | "groupAdmin"
            | "groupAnnouncementActionDone"
            | "groupAnnouncementActionFailed"
            | "forwardMessagesResponse"
            | "forwardMessagesFailed"
            | "commandFailed"
            | "fileUploadProgress"
            | "fileUploadCompleted"
            | "searchMessagesResponse"
            | "memberHistoryResponse"
            | "editSendResult"
            | "messageVisibilityResult"
            | "fileManagerResponse"
            | "socketApiResponse"
            | "groupFileUploadCompleted"
            | "voiceSendResult"
            | "deleteMessage"
            | "hideMessage"
            | "revealMessage"
            | "setMessages"
            | "appendOlderMessages"
            | "addMessage"
    )
}

impl Session {
    fn find<'a, 'b>(
        &'a mut self,
        data: &Value,
        rooms: &'b mut [Room],
    ) -> Option<(&'a mut Conversation, &'b mut Room)> {
        let state = self.rooms.get_mut(&data["roomId"].as_i64()?)?;
        let room = rooms.iter_mut().find(|r| r.id == state.local_id)?;
        Some((state, room))
    }

    fn disconnect(&mut self, account: usize, rooms: &mut [Room], gateway: &Gateway) {
        // 新代际开始：旧连接的收发记录不再属于当前窗口。
        self.generation = self.generation.wrapping_add(1);
        self.ready = false;
        self.system_info = Default::default();
        self.capabilities = Default::default();
        self.identity_confirmed = false;
        self.waiting.clear();
        self.changes.reset();
        // 同步清空共享网关的就绪状态与当前代际句柄；新连接会重新安装句柄。
        gateway.reset_connection(account, true);
        for state in self.rooms.values_mut() {
            // 一次断线只消费一次在途请求。重连不重放整页；手动恢复后按更小步长上翻。
            let latest = state.fetching_latest.take().is_some();
            let older = state.request.take().is_some();
            if latest || older {
                state.latest_auto_paused = true;
                state.older_limit = Some(match (older, state.older_limit) {
                    (true, Some(10)) => 5,
                    (true, Some(_)) => 1,
                    (_, limit) => limit.unwrap_or(10),
                });
            }
            state.snapshot = false;
            state.pending.disconnect();
        }
        for room in rooms.iter_mut().filter(|r| r.account == account) {
            room.loading = false;
        }
    }
}
