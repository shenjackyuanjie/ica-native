use super::*;

// 合成 1×1 PNG，测试不读取本机媒体文件或访问网络。
const PNG: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/q1sAAAAASUVORK5CYII=";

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
            json!({"files":[{"type":"image/png","url":format!("data:image/png;base64,{PNG}"),"order":2}]})
                .into(),
        ),
        raw_msg: Some(json!([{"type":"image","data":{"file":"incomplete"}}])),
        ..Default::default()
    };
    let chain = elements(&msg, false);
    assert_eq!(chain[0]["data"]["text"], "😀");
    assert_eq!(chain[1]["data"]["file"], format!("base64://{PNG}"));
    assert_eq!(chain[2]["data"]["text"], "尾巴");

    let voice = format!("base64://{}", STANDARD.encode(b"#!AMR\n\x7c"));
    let msg = Message {
        remote_id: "source-message".into(),
        raw_msg: Some(json!([
            {"type":"reply","data":{"id":"source-reply"}},
            {"type":"at","data":{"qq":1234,"text":"@甲"}},
            {"type":"record","data":{"file":voice}},
        ])),
        ..Default::default()
    };
    let chain = elements(&msg, false);
    assert_eq!(
        chain,
        [text("@甲"), json!({"type":"record","data":{"file":voice}})]
    );
    let node = build_forward_node(&msg, true);
    assert!(node.get("id").is_none());
    assert_eq!(node["consistent"], false);
    assert_eq!(node["message"], json!([text("@甲"), text(MERGED_VOICE)]));
}

#[test]
fn forwarding_never_sends_unverified_media_sources_as_bridge_attachments() {
    let public = "https://images.example.org/sample.png";
    let qq = "https://multimedia.nt.qq.com.cn/download?appid=1407&fileid=sample&rkey=demo";
    let bytes = STANDARD.decode(PNG).unwrap();
    let msg = Message {
        images: vec![
            Picture::default(),
            Picture::default(),
            Picture::local(bytes),
        ],
        raw_msg: Some(json!([
            {"type":"image","data":{"url":public,"file":"sample.png"}},
            {"type":"image","data":{"file":qq,"url":public}},
            {"type":"image","data":{"file":qq}},
            {"type":"image","data":{"file":"data:image/png;base64,YQ=="}},
            {"type":"record","data":{"file":"sample.ogg"}},
        ])),
        ..Default::default()
    };
    let expected = [
        text(UNAVAILABLE_IMAGE),
        json!({"type":"image", "data":{"file":qq,"type":"image"}}),
        json!({"type":"image", "data":{"file":format!("base64://{PNG}"),"type":"image"}}),
        text(UNAVAILABLE_IMAGE),
        text(UNSUPPORTED),
    ];
    assert_eq!(elements(&msg, false), expected);

    let msg = Message {
        images: vec![Picture {
            remote: Remote::parse(public),
            ..Default::default()
        }],
        downloads: vec![MessageFile {
            file_type: "audio/ogg".into(),
            fid: Some(format!("{}.ogg", "0".repeat(32))),
            url: "https://audio.example.org/sample.ogg".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    assert_eq!(
        elements(&msg, false),
        [text(UNAVAILABLE_IMAGE), text(UNSUPPORTED)]
    );
}
