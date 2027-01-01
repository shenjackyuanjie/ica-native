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
    // 排版只跳过完整标记，关闭超级表情时降级为普通表情编号。
    let text = "前[QLottie: 1,311]后[QLottie: x]";
    let start = text.find("[QLottie: 1,311]").unwrap();
    let spans = spans(text);
    assert_eq!(spans.len(), 1);
    assert_eq!(spans[0], start..start + "[QLottie: 1,311]".len());
    assert_eq!(downgrade(358), "[Face: 358]");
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
        content_with(534, Some(6)).as_deref(),
        Some("[QLottie: 98,534,6]")
    );
    let picked = parse(&content(534).expect("面板能选取 534")).expect("生成的是完整标记");
    assert_eq!(picked.lottie_id, 98);
    assert!(picked.result_id.is_some_and(|id| (1..=6).contains(&id)));
    assert_eq!(
        content_with(311, Some(2)).as_deref(),
        Some("[QLottie: 1,311]")
    );
    assert_eq!(content_with(9999, None), None);
    assert_eq!(lottie_id(114), Some("13"));
}

#[test]
fn retired_super_face_keeps_its_historical_result_and_rendering() {
    assert!(content(502).is_none(), "旧编号不再生成新的超级表情");
    let face = parse("[QLottie: 104,502,1]").expect("旧历史仍能解析");
    assert_eq!(
        (face.lottie_id, face.face_id, face.result_id),
        (104, 502, Some(1))
    );
    assert!(crate::chat::composer::faces::still(face.face_id).is_some());
}
