//! QQ 超级表情（marketface / QLottie）协议文本的识别与发送映射。
//!
//! 入站：oicq 把 commonElem 53/37 归一成带 qlottie 的 face 元素，Bridge 只在整条消息仅此一个
//! 元素时把正文写成 `[QLottie: lottieId,faceId]`，带结果动画时追加 `,resultId`。出站：Bridge 只把
//! 整串匹配的同样文本还原成 53/37 元素，其余情况按普通文本发送。本模块只管识别、降级与按原版
//! LottieFaceType 表生成发送文本；渲染在历史视图，入口在表情面板。

#[cfg(test)]
mod tests;

use std::borrow::Cow;
use std::ops::Range;

/// 一条超级表情标记：`lottie_id` 是动画编号，`face_id` 是它对应的小表情编号，
/// `result_id` 只出现在带结果动画的超级表情（骰子、猜拳、接龙）里。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SuperFace {
    pub lottie_id: u32,
    pub face_id: u16,
    pub result_id: Option<u32>,
}

const MARKER: &str = "[QLottie: ";

fn number(text: &str) -> Option<u32> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// 取 tail 开头的一个完整标记，返回解析结果与字节长度。字段只认纯数字，段数只认两段或三段。
fn take(tail: &str) -> Option<(SuperFace, usize)> {
    let body = tail.strip_prefix(MARKER)?;
    let end = body.find(']')?;
    let mut fields = body[..end].split(',');
    let lottie_id = number(fields.next()?)?;
    let face_id = u16::try_from(number(fields.next()?)?).ok()?;
    let result_id = match fields.next() {
        Some(text) => Some(number(text)?),
        None => None,
    };
    if fields.next().is_some() {
        return None;
    }
    Some((
        SuperFace {
            lottie_id,
            face_id,
            result_id,
        },
        MARKER.len() + end + 1,
    ))
}

/// 解析整条正文：只有整串恰好是一个标记时才算超级表情，混在文字里按普通文本处理。
pub fn parse(text: &str) -> Option<SuperFace> {
    let (face, len) = take(text)?;
    (len == text.len()).then_some(face)
}

/// 正文里所有超级表情标记的字节区间，供发送排版跳过标记内部。
pub fn spans(text: &str) -> Vec<Range<usize>> {
    let mut spans = Vec::new();
    let mut cursor = 0;
    while let Some(offset) = text[cursor..].find(MARKER) {
        let start = cursor + offset;
        if let Some((_, len)) = take(&text[start..]) {
            spans.push(start..start + len);
            cursor = start + len;
        } else {
            cursor = start + MARKER.len();
        }
    }
    spans
}

/// 不渲染超级表情时（偏好关闭、纯文本布局或缺少资源）退回普通 QQ 表情标记。
pub fn downgrade(face_id: u16) -> String {
    format!("[Face: {face_id}]")
}

/// 整串超级表情标记的摘要文本（`[表情名]`，无名称时 `[超级表情]`）；其余正文返回 None。
#[cfg(any(windows, test))]
pub fn preview(text: &str) -> Option<String> {
    parse(text).map(|_| summary(text).into_owned())
}

/// 单行摘要用的展示文本：整串超级表情标记换成 `[表情名]`（无名称时 `[超级表情]`），
/// 其余正文原样借用。会话列表、系统通知与 Bridge 摘要预览共用这一处。
pub fn summary(text: &str) -> Cow<'_, str> {
    parse(text).map_or(Cow::Borrowed(text), |face| {
        let name = crate::chat::composer::faces::name(face.face_id).unwrap_or("超级表情");
        Cow::Owned(format!("[{name}]"))
    })
}

/// 表情编号到 Lottie 编号的映射，与 Electron `LottieFaceType.ts` 一致（原表按 packId 1–7 分组）。
const TABLE: &[(u16, &str)] = &[
    // packId 1
    (311, "1"),
    (312, "2"),
    (314, "4"),
    (317, "7"),
    (318, "8"),
    (319, "9"),
    (320, "10"),
    (324, "12"),
    (114, "13"),
    (325, "14"),
    (326, "15"),
    (5, "16"),
    (53, "17"),
    (137, "18"),
    (333, "19"),
    (338, "20"),
    (339, "21"),
    (337, "22"),
    (341, "24"),
    (346, "25"),
    (342, "26"),
    (343, "27"),
    (344, "28"),
    (345, "29"),
    (351, "30"),
    (350, "31"),
    (349, "32"),
    (358, "33"),
    (359, "34"),
    (74, "35"),
    (75, "36"),
    (181, "37"),
    (392, "38"),
    (393, "39"),
    (394, "40"),
    (395, "41"),
    (415, "43"),
    (416, "44"),
    (417, "45"),
    (418, "46"),
    (419, "47"),
    (420, "48"),
    (421, "49"),
    (422, "50"),
    (423, "51"),
    (424, "52"),
    (425, "53"),
    (426, "54"),
    (427, "55"),
    (429, "56"),
    (430, "57"),
    (431, "58"),
    (432, "59"),
    (452, "60"),
    (450, "61"),
    (451, "62"),
    (453, "63"),
    (454, "64"),
    (455, "65"),
    (456, "66"),
    (457, "67"),
    (458, "68"),
    (459, "69"),
    (460, "70"),
    (461, "71"),
    (462, "72"),
    (485, "87"),
    (486, "88"),
    (487, "89"),
    (488, "90"),
    (500, "102"),
    (501, "103"),
    (502, "104"),
    (503, "105"),
    // packId 2
    (364, "1"),
    (366, "2"),
    (362, "3"),
    (397, "4"),
    (396, "5"),
    (360, "6"),
    (361, "7"),
    (363, "8"),
    (365, "9"),
    (367, "10"),
    // packId 3
    (413, "1"),
    (405, "2"),
    (404, "3"),
    (406, "4"),
    (410, "5"),
    (411, "6"),
    (407, "7"),
    (408, "8"),
    (412, "9"),
    (409, "10"),
    // packId 4
    (403, "1"),
    (402, "2"),
    (390, "3"),
    (391, "4"),
    (388, "5"),
    (389, "6"),
    (386, "7"),
    (385, "8"),
    (384, "9"),
    (387, "10"),
    (463, "11"),
    (464, "12"),
    (465, "13"),
    (466, "14"),
    (467, "15"),
    (468, "16"),
    (469, "17"),
    (472, "74"),
    (474, "76"),
    (475, "77"),
    (476, "78"),
    (477, "79"),
    (478, "80"),
    (479, "81"),
    (480, "82"),
    (481, "83"),
    (482, "84"),
    (483, "85"),
    (484, "86"),
    (489, "91"),
    (490, "92"),
    (491, "93"),
    (492, "94"),
    (493, "95"),
    (494, "96"),
    (495, "97"),
    (496, "98"),
    (497, "99"),
    (498, "100"),
    (499, "101"),
    (504, "106"),
    (505, "107"),
    (506, "108"),
    (507, "109"),
    // packId 5
    (382, "1"),
    (383, "2"),
    (401, "3"),
    (400, "4"),
    (380, "5"),
    (381, "6"),
    (379, "7"),
    (376, "8"),
    (378, "9"),
    (377, "10"),
    // packId 6
    (399, "1"),
    (398, "2"),
    (373, "3"),
    (370, "4"),
    (375, "5"),
    (368, "6"),
    (369, "7"),
    (371, "8"),
    (372, "9"),
    (374, "10"),
    // packId 7
    (433, "1"),
    (442, "2"),
    (439, "3"),
    (440, "5"),
    (437, "6"),
    (436, "7"),
    (438, "8"),
    (435, "9"),
    (441, "10"),
];

/// 可发送的超级表情编号，保持原版面板顺序。
pub fn faces() -> impl Iterator<Item = u16> {
    TABLE.iter().map(|(face, _)| *face)
}

/// 表情对应的 Lottie 动画编号；表外编号没有超级表情形态。
pub fn lottie_id(face_id: u16) -> Option<&'static str> {
    TABLE
        .iter()
        .find(|(face, _)| *face == face_id)
        .map(|(_, lottie)| *lottie)
}

/// 发送时要附带随机结果编号的表情及上限，取自 Electron sendLottie 的 randomList。
const RANDOM_RESULTS: &[(u16, u32)] = &[
    (114, 5),
    (358, 6),
    (359, 3),
    (394, 6),
    (417, 6),
    (421, 6),
    (431, 6),
    (487, 6),
    (502, 6),
];

/// 该表情附带结果编号时的取值范围 1..=上限。
pub fn random_results(face_id: u16) -> Option<u32> {
    RANDOM_RESULTS
        .iter()
        .find(|(face, _)| *face == face_id)
        .map(|(_, max)| *max)
}

/// 用指定结果编号生成发送文本：只有随机结果表内的表情接受 1..=上限 的结果，其余一律两段式。
pub fn content_with(face_id: u16, result: Option<u32>) -> Option<String> {
    let lottie = lottie_id(face_id)?;
    Some(match (random_results(face_id), result) {
        (Some(max), Some(value)) if (1..=max).contains(&value) => {
            format!("[QLottie: {lottie},{face_id},{value}]")
        }
        _ => format!("[QLottie: {lottie},{face_id}]"),
    })
}

/// 面板点击时生成发送文本：随机结果表情从 1..=上限 里取一个结果，其余发两段式。
pub fn content(face_id: u16) -> Option<String> {
    let result = random_results(face_id).map(|max| {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .subsec_nanos();
        (nanos % max) + 1
    });
    content_with(face_id, result)
}
