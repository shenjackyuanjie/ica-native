//! 白描开发组的合并转发样本：合成协议数据和随包插画，不使用 Bridge。

use std::sync::Arc;

use serde_json::{Value, json};

use super::images::Sample;
use crate::{
    chat::forward,
    ica::types::message::Message as Wire,
    model::{Message, Room},
};

pub fn install_picture(room: &mut Room, resource: &str) {
    if resource == "demo-forward-layout"
        && let Some(row) = room
            .messages
            .iter_mut()
            .find(|m| m.remote_id == "bridge-photo")
        && let Some(pic) = row.images.first_mut()
    {
        *pic = Sample::Forward.picture();
    }
}

pub fn messages() -> [Message; 4] {
    [
        card(
            "layout",
            "白描 · 图文与 Markdown",
            "陈安：请 <IcaAt qq=10007>@许帆</IcaAt> 看桥图和排版",
            "查看 2 条转发消息",
            vec![
                json!({"_id":"layout-note", "senderId":10005, "username":"陈安", "time":1_760_000_000,
                    "content":"# 排版检查\n\n- 确认选词\n- 检查换行\n\n```text\nShift + Enter\n```", "markdown":true}),
                // 「桥图前」3 个 UTF-16 码元，😀 占 2 个；图片应出现在 emoji 之后。
                json!({"_id":"bridge-photo", "senderId":10007, "username":"许帆", "time":1_760_000_030,
                    "content":"桥图前😀桥图后", "files":[{"type":"image/png", "order":5}]}),
            ],
        ),
        input_review(),
        card(
            "empty",
            "白描 · 空记录",
            "没有附带任何记录",
            "查看 0 条转发消息",
            vec![],
        ),
        card(
            "expired",
            "白描 · 失效记录",
            "资源暂不可用",
            "查看转发消息",
            vec![json!({"_id":0, "senderId":0})],
        ),
    ]
}

fn input_review() -> Message {
    Message {
        text: "来源撤回对照".into(),
        ..card(
            "input",
            "白描 · 输入体验验收",
            "许帆：中文和换行都通过了",
            "查看 4 条转发消息",
            vec![
                json!({"_id":"result", "senderId":10007, "username":"许帆", "time":1_760_000_000, "content":"中文和换行都通过了。"}),
                json!({"_id":"valid-quote", "senderId":10006, "username":"阿遥", "time":1_760_000_030,
                    "content":"点击引用，回到本层的验收结果。",
                    "replyMessage":{"_id":"result", "username":"许帆", "content":"中文和换行都通过了。"}}),
                json!({"_id":"missing-quote", "senderId":10006, "username":"阿遥", "time":1_760_000_060,
                    "content":"上一版的验收记录没带进来，这条引用不能跳转。",
                    "replyMessage":{"_id":"old-result", "username":"许帆", "content":"未随记录转发的旧正文"}}),
                json!({"_id":"steps", "senderId":10005, "username":"陈安", "time":1_760_000_090,
                "content":"[NestedForward: steps]", "code":[
                    {"_id":"confirm", "senderId":10007, "username":"许帆", "time":1_759_999_900, "content":"确认选词后，草稿还在。"},
                    {"_id":"newline", "senderId":10007, "username":"许帆", "time":1_759_999_940, "content":"Shift + Enter 可以换行。",
                     "file":{"type":"text/plain", "name":"键盘验收.txt"}}
                ]}),
            ],
        )
    }
}

fn card(id: &str, title: &str, preview: &str, footer: &str, rows: Vec<Value>) -> Message {
    let id = format!("demo-forward-{id}");
    let wire: Wire = serde_json::from_value(json!({
        "_id": id, "senderId": 10001, "username": "我", "content": format!("[Forward: {id}]"),
        "code": {"meta": {"detail": {
            "source": title, "news": [{"text": preview}], "summary": format!("[{footer}]")
        }}}
    }))
    .expect("离线转发卡片元数据有效");
    let mut card = forward::parse(&wire).expect("离线转发标记有效");
    // 卡片摘要走 Bridge 元数据的解析；详情附带本地记录，不触发 Bridge 请求。
    Arc::get_mut(&mut card.0)
        .expect("尚未共享离线转发卡片")
        .inline = Some(rows);
    Message {
        remote_id: wire.msg_id,
        sender_id: wire.sender_id,
        author: wire.sender_name,
        avatar: "我".into(),
        color: crate::model::ACCENT_SELF,
        mine: true,
        text: "[合并转发]".into(),
        forward: Some(card),
        ..Message::default()
    }
}
