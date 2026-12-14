use super::*;

#[test]
fn only_whole_two_or_three_part_markers_are_super_faces() {
    assert_eq!(
        parse("[QLottie: 33,358]"),
        Some(SuperFace {
            lottie_id: 33,
            face_id: 358,
            result_id: None,
        })
    );
    assert_eq!(
        parse("[QLottie: 13,114,5]"),
        Some(SuperFace {
            lottie_id: 13,
            face_id: 114,
            result_id: Some(5),
        })
    );
    // 手打普通文本：句中夹带、缺段、多段、非数字、负数、溢出、半截或格式不符都不是超级表情。
    for text in [
        "看[QLottie: 33,358]",
        "[QLottie: 33,358] 完",
        "[QLottie: 33]",
        "[QLottie: 33,358,5,1]",
        "[QLottie: -1,358]",
        "[QLottie: 33,70000]",
        "[QLottie: 33,358",
        "[QLottie: 33,358,abc]",
        "[QLottie:33,358]",
        "[QLottie: 4294967296,358]",
    ] {
        assert_eq!(parse(text), None, "{text}");
    }
}

#[test]
fn layout_keeps_only_complete_markers_and_downgrade_uses_the_plain_face() {
    let text = "前[QLottie: 1,311]后[QLottie: x]";
    let start = text.find("[QLottie: 1,311]").unwrap();
    let spans = spans(text);
    assert_eq!(spans.len(), 1);
    assert_eq!(spans[0], start..start + "[QLottie: 1,311]".len());
    assert_eq!(downgrade(358), "[Face: 358]");
    // 摘要里的名字与普通 QQ 表情一致；句中夹带不改写；未知编号用通用称呼。
    let name = crate::chat::composer::faces::name(311).expect("311 是内置表情");
    assert_eq!(summary("[QLottie: 1,311]").as_ref(), format!("[{name}]"));
    assert_eq!(summary("[QLottie: 1,452]").as_ref(), "[超级表情]");
    assert_eq!(summary("看[QLottie: 1,311]").as_ref(), "看[QLottie: 1,311]");
}

#[test]
fn panel_sends_real_qlottie_text_and_rolls_results_only_for_listed_faces() {
    // lottieId 取自映射表而不是表情编号；普通过场表情始终两段式。
    assert_eq!(content_with(311, None).as_deref(), Some("[QLottie: 1,311]"));
    assert_eq!(
        content_with(358, None).as_deref(),
        Some("[QLottie: 33,358]")
    );
    assert_eq!(content_with(433, None).as_deref(), Some("[QLottie: 1,433]"));
    // 骰子、猜拳与接龙类只在 1..=上限 内附结果段，超界或表外表情忽略结果。
    assert_eq!(
        content_with(358, Some(6)).as_deref(),
        Some("[QLottie: 33,358,6]")
    );
    assert_eq!(
        content_with(358, Some(7)).as_deref(),
        Some("[QLottie: 33,358]")
    );
    assert_eq!(
        content_with(502, Some(1)).as_deref(),
        Some("[QLottie: 104,502,1]")
    );
    assert_eq!(
        content_with(311, Some(2)).as_deref(),
        Some("[QLottie: 1,311]")
    );
    assert_eq!(content_with(9999, None), None);
    assert_eq!(lottie_id(114), Some("13"));
}

#[test]
fn every_listed_face_round_trips_through_the_send_text() {
    for face in faces() {
        let text = content(face).expect("表内表情都能生成发送文本");
        let parsed = parse(&text).expect("生成的是整串合法标记");
        assert_eq!(parsed.face_id, face);
        assert_eq!(parsed.lottie_id.to_string(), lottie_id(face).unwrap());
        match random_results(face) {
            Some(max) => {
                let result = parsed.result_id.expect("随机结果表情带结果段");
                assert!((1..=max).contains(&result), "{face}: {result}");
            }
            None => assert_eq!(parsed.result_id, None, "{face}"),
        }
    }
}
