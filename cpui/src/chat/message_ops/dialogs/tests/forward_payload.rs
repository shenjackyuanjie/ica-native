use super::*;

#[test]
fn fallback_retains_ordered_media_and_voice_obeys_the_forward_mode() {
    let msg = Message {
        text: "😀尾巴".into(),
        images: vec![Picture::default()],
        reply_files: vec![MessageFile {
            file_type: "image/png".into(),
            order: Some(2),
            ..Default::default()
        }],
        wire: Some(
            json!({"files":[{"type":"image/png","url":"data:image/png;base64,YQ==","order":2}]})
                .into(),
        ),
        raw_msg: Some(json!([{"type":"image","data":{"file":"incomplete"}}])),
        ..Default::default()
    };
    let chain = elements(&msg, false);
    assert_eq!(chain[0]["data"]["text"], "😀");
    assert_eq!(chain[1]["data"]["file"], "base64://YQ==");
    assert_eq!(chain[2]["data"]["text"], "尾巴");

    let msg = Message {
        remote_id: "source-message".into(),
        raw_msg: Some(json!([
            {"type":"reply","data":{"id":"source-reply"}},
            {"type":"at","data":{"qq":1234,"text":"@甲"}},
            {"type":"record","data":{"file":"voice-id"}},
        ])),
        ..Default::default()
    };
    let chain = elements(&msg, false);
    assert_eq!(
        chain,
        [
            text("@甲"),
            json!({"type":"record","data":{"file":"voice-id"}})
        ]
    );
    let node = build_forward_node(&msg, true);
    assert!(node.get("id").is_none());
    assert_eq!(node["consistent"], false);
    assert_eq!(node["message"], json!([text("@甲"), text(MERGED_VOICE)]));
}
