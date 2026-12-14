//! 连接、认证与在线数据事件。

use crate::bridge::Session;
use crate::bridge::events::EventEffect;
use crate::ica::BridgeEventKind as Event;
use crate::model::Room;
use serde_json::Value;

pub fn apply_connection(
    session: &mut Session,
    account: usize,
    kind: &Event,
    data: &Value,
    rooms: &mut [Room],
    selected_account: Option<usize>,
    mut notice: impl FnMut(&str),
) -> Option<EventEffect> {
    let mut refresh = false;
    // 连接状态属于单个账号，不能用最后一个事件覆盖其他窗口。
    let mut connection = |session: &mut Session, text: &'static str| {
        session.connection = text;
        if selected_account.is_none_or(|a| a == 0) {
            notice(text);
        }
    };
    match kind {
        Event::Message(_) => match data.as_str() {
            Some("authSucceed") => {
                session.ready = true;
                refresh = true;
                connection(session, "认证成功");
            }
            Some("authFailed") => {
                session.disconnect(account, rooms);
                connection(session, "认证失败，请检查 Bridge 配置");
            }
            Some("authRequired") => {
                session.disconnect(account, rooms);
                connection(session, "等待认证");
            }
            _ => {}
        },
        Event::AuthSucceed(_) | Event::SetOnline(_) => {
            session.ready = true;
            refresh = true;
            connection(session, "已连接");
        }
        Event::OnlineData(_) => {
            return Some(apply_online_data(session, account, data, rooms, connection));
        }
        Event::SocketConnecting(_) | Event::SocketReconnecting(_) | Event::RequireAuth(_) => {
            if matches!(kind, Event::SocketConnecting(_)) {
                session.rotate();
            }
            session.disconnect(account, rooms);
            connection(session, "连接中");
        }
        Event::AuthFailed(_)
        | Event::RequestSetup(_)
        | Event::SetOffline(_)
        | Event::SocketDisconnected(_)
        | Event::SocketConnectFailed(_)
        | Event::SocketReconnectExhausted(_)
        | Event::Fatal(_) => {
            session.disconnect(account, rooms);
            connection(session, connection_error(kind));
        }
        Event::BridgeProtocolMismatch(_) => {
            connection(session, "协议版本不匹配，请核对客户端及 Bridge 版本");
        }
        Event::BridgeVersionInfo(data) => {
            session.version = data
                .get("version")
                .and_then(Value::as_str)
                .map(str::to_owned);
            session.protocol = data
                .get("protocolVersion")
                .and_then(Value::as_str)
                .map(str::to_owned);
        }
        Event::LoginVerify(_)
        | Event::LoginQrcode(_)
        | Event::LoginSmsCode(_)
        | Event::LoginSlider(_) => connection(session, "需在服务端完成登录验证"),
        Event::LoginError(_) => connection(session, "登录失败，请检查服务端"),
        _ => return None,
    }
    Some(if refresh {
        EventEffect::Refresh
    } else {
        EventEffect::Continue
    })
}

pub fn connection_error(kind: &Event) -> &'static str {
    match kind {
        Event::AuthFailed(_) => "认证失败，请检查 Bridge 配置",
        Event::SocketDisconnected(_) | Event::SocketConnectFailed(_) => "连接中断，等待重新连接",
        Event::SocketReconnectExhausted(_) => "重连已达上限，请检查服务并重新启动",
        Event::SetOffline(_) => "当前账号离线，等待重新登录",
        Event::RequestSetup(_) => "Bridge 尚未登录 QQ，请在 Bridge 或原版客户端完成登录后稍候",
        _ => "连接不可用，请检查服务及配置",
    }
}

pub fn apply_online_data(
    session: &mut Session,
    account: usize,
    data: &Value,
    rooms: &mut [Room],
    mut connection: impl FnMut(&mut Session, &'static str),
) -> EventEffect {
    let identity = data.get("uin").and_then(Value::as_i64).filter(|&id| id > 0);
    session.identity_confirmed = identity.is_some();
    if let Some(user) = identity
        && session.user.replace(user).is_some_and(|prev| prev != user)
    {
        return EventEffect::StopAccount;
    }
    if let Some(online) = data.get("online").and_then(Value::as_bool) {
        if online {
            session.ready = true;
            connection(session, "在线");
        } else {
            session.disconnect(account, rooms);
            connection(session, "离线");
        }
        return EventEffect::Refresh;
    }
    EventEffect::Continue
}
