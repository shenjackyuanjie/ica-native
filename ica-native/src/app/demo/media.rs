//! 随包媒体样片：本地图片、合成附件卡片与一份可另存的随包文档，不提供任何远端地址。

use super::images::Sample;
use super::{RESERVE, origin, stamp, stories::LAKE};
use crate::ica::types::files::MessageFile;
use crate::model::{Message, Mode, Picture, Room};
use chrono::{DateTime, Datelike, Local, Months};

pub const ID: i64 = 17;
const LANTERN: &[u8] = include_bytes!("media-lantern.gif");
pub const VOICE_SAMPLE: &[u8] = include_bytes!("media-chime.wav");
const SAMPLE_NOTE: &[u8] = include_bytes!("media-note.md");
const SAMPLE_NOTE_FID: &str = "demo:media:sample-note";

/// 仅演示模式下、下载地址为空且精确匹配固定合成 fid 时，返回随包文档字节。
pub fn bundled_demo_file(mode: Mode, file: &MessageFile) -> Option<&'static [u8]> {
    (mode == Mode::Demo && file.url.is_empty() && file.fid.as_deref() == Some(SAMPLE_NOTE_FID))
        .then_some(SAMPLE_NOTE)
}

pub fn room(now: DateTime<Local>) -> Room {
    // 从月中倒推日历月，避免月末日期、跨年以及本地换日影响月份对照。
    let middle = now.date_naive().with_day(15).unwrap();
    let month = |back| {
        middle
            .checked_sub_months(Months::new(back))
            .unwrap()
            .and_hms_opt(12, 0, 0)
            .unwrap()
            .and_utc()
            .with_timezone(&Local)
    };

    let city = Picture::local(include_bytes!("city.png").as_slice());
    // 同一组 GIF 字节分别按普通图与表情展示；不把尺寸推断混作分类依据。
    let sticker = Picture::local(LANTERN);
    let gif = Picture {
        sticker: false,
        ..sticker.clone()
    };
    let samples = [
        (
            month(2),
            pictures("往期单图：旧桥原画。", vec![city.clone()]),
        ),
        (month(1), pictures("普通动图：灯船来回移动。", vec![gif])),
        (
            month(1),
            pictures("动图表情：相同的灯船，作为表情。", vec![sticker]),
        ),
        (
            now,
            pictures(
                "大图对照 A：有缩略图，原图超过内置预览限制。点小图看提示。",
                vec![Sample::LargePreview.picture()],
            ),
        ),
        (
            now,
            pictures(
                "大图对照 B：原图超过内置预览限制，且没有缩略图。",
                vec![Sample::LargeBlank.picture()],
            ),
        ),
        (
            now,
            pictures(
                "下载上限对照：模拟 12 MiB。先把单张上限调到 8 MiB 并关闭自动加载，再来点图；提高至 16 MiB 后可手动加载。",
                vec![Sample::Adjustable.picture()],
            ),
        ),
        (
            now,
            pictures(
                "磁盘缓存对照：点图后切去别的会话再回来，观察状态栏是否从演示磁盘缓存恢复。",
                vec![Sample::Cached.picture()],
            ),
        ),
        (
            now,
            attachment(
                "语音样本：试听本地合成的双音提示。",
                "双音提示.wav",
                "audio/wav",
                Some(VOICE_SAMPLE.len() as i64),
                None,
            ),
        ),
        (
            now,
            attachment(
                "视频对照：仅供查看附件信息，没有可播放的文件。",
                "灯船短片.mp4",
                "video/mp4",
                None,
                Some("demo:media:video"),
            ),
        ),
        (
            now,
            attachment(
                "文件对照：仅有附件卡片，不会启动远端下载。",
                "拍摄清单.txt",
                "text/plain",
                None,
                Some("demo:media:file"),
            ),
        ),
        (
            now,
            attachment(
                "可保存文档：随包合成 Markdown，点「另存为」并选择目录后可写入传输列表。",
                "离线样片说明.md",
                "text/markdown",
                Some(SAMPLE_NOTE.len() as i64),
                Some(SAMPLE_NOTE_FID),
            ),
        ),
        (
            now,
            pictures(
                "图片查看与保存：同条内第 1、3 张桥图重复，两个月前也有一张。按 Ctrl+Shift+G 可打开相册。",
                vec![
                    city.clone(),
                    Picture::local(LAKE),
                    city,
                    Picture::local(include_bytes!("summit.png").as_slice()),
                ],
            ),
        ),
    ];
    let messages = samples
        .into_iter()
        .enumerate()
        .map(|(slot, (at, mut message))| {
            stamp(&mut message, origin(ID) + RESERVE + slot as u64, at);
            message
        })
        .collect();
    Room {
        id: ID,
        remote_id: ID,
        name: "离线媒体样片".into(),
        avatar: "媒".into(),
        color: 0x476882,
        subtitle: "3 个月 · 本地媒体、大图与缓存对照".into(),
        group: true,
        priority: 3,
        activity_ms: now.timestamp_millis(),
        messages,
        ..Default::default()
    }
}

fn sample(text: &str) -> Message {
    Message {
        author: "远山".into(),
        avatar: "远".into(),
        sender_id: 10002,
        color: 0x318683,
        text: text.into(),
        ..Default::default()
    }
}

fn pictures(text: &str, images: Vec<Picture>) -> Message {
    Message {
        images,
        ..sample(text)
    }
}

fn attachment(text: &str, name: &str, mime: &str, size: Option<i64>, fid: Option<&str>) -> Message {
    Message {
        downloads: vec![MessageFile {
            name: Some(name.into()),
            file_type: mime.into(),
            size,
            fid: fid.map(str::to_owned),
            ..Default::default()
        }],
        ..sample(text)
    }
}
