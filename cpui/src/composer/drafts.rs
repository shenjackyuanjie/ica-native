//! 草稿落盘：按账号身份与会话协议编号隔离，保留正文、引用、@、附件与表情属性，
//! 重启后在原会话输入区恢复；文件损坏或内容失效时只丢弃该份草稿，不影响其他会话。

use std::{
    collections::HashMap,
    env, fs,
    hash::{DefaultHasher, Hash, Hasher},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use cpui::Ui;
use serde::{Deserialize, Serialize};

use crate::{
    groups::Groups,
    ica::types::message::Mention,
    model::{Chat, Message, PendingFile, Picture, Room},
};

/// 连续输入时先攒一小段时间再写盘，避免每敲一个字就重写整份带图草稿。
const SAVE_DELAY: Duration = Duration::from_millis(400);
/// 单份草稿上限：正文与引用之外，图片最多 32 MiB，Base64 后约 43 MiB。
const MAX_BYTES: usize = 48 * 1024 * 1024;

static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// 输入区内属于某条消息草稿的全部可恢复内容。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedDraft {
    text: String,
    #[serde(default)]
    mentions: Vec<SavedMention>,
    #[serde(default)]
    reply: Option<SavedReply>,
    /// 显式选中的超级表情（编号与整条标记文本，经 `Draft::super_face_intent` 校验）；
    /// 手打同形文本、文本已改动或旧版草稿都没有这一项。
    #[serde(default)]
    super_face: Option<SavedSuperFace>,
    #[serde(default)]
    images: Vec<SavedImage>,
    #[serde(default)]
    file: Option<SavedFile>,
}

impl SavedDraft {
    fn is_empty(&self) -> bool {
        self.text.is_empty()
            && self.super_face.is_none()
            && self.images.is_empty()
            && self.file.is_none()
            && self.reply.is_none()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedMention {
    user_id: i64,
    text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedReply {
    id: u64,
    remote_id: String,
    author: String,
    text: String,
    file: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedSuperFace {
    face_id: u32,
    marker: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedImage {
    as_sticker: bool,
    data: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedFile {
    name: String,
    path: String,
    size: u64,
    file_type: String,
}

/// 一个输入区草稿在本进程里的落盘跟踪。
struct Tracked {
    /// 账号键与协议会话编号；会话下标、账号序号和界面键重启后都会变。
    owner: (String, i64),
    /// 已确认在盘上的内容指纹；`None` 表示内存里的内容还没写下去。
    persisted: Option<u64>,
    /// 首次发现改动或上一次失败的时刻，用于节流。
    since: Option<Duration>,
}

/// 挂在 [`Chat`] 上的草稿存储。默认只在内存里跟踪；生产入口按环境解析目录，
/// 测试构建必须显式绑定目录，绝不接触真实用户目录。
#[derive(Default)]
pub struct Drafts {
    root: Option<PathBuf>,
    #[cfg(test)]
    keys: HashMap<usize, String>,
    tracked: HashMap<i64, Tracked>,
}

impl Drafts {
    /// 测试专用：把账号序号绑定到显式的账号键与临时目录，模拟不同登录身份重启。
    #[cfg(test)]
    pub fn bind(&mut self, root: PathBuf, keys: &[(usize, &str)]) {
        self.root = Some(root);
        self.keys = keys
            .iter()
            .map(|(account, key)| (*account, (*key).to_owned()))
            .collect();
        self.tracked.clear();
    }

    fn root(&self) -> Option<PathBuf> {
        if let Some(root) = &self.root {
            return Some(root.clone());
        }
        if cfg!(test) {
            return None;
        }
        directory()
    }

    /// 账号键复用分组与快捷会话的绑定：Bridge 服务地址摘要加登录身份，不含明文。
    /// 身份未确认或本地分组未能载入时没有键，这份草稿只留在内存里，宁可不落盘也不串号。
    fn key(&self, groups: &Groups, account: usize) -> Option<String> {
        #[cfg(test)]
        if let Some(key) = self.keys.get(&account) {
            return valid_component(key).then(|| key.clone());
        }
        groups.local_key(account).filter(|key| valid_component(key))
    }

    fn place(&self, groups: &Groups, room: &Room) -> Option<(PathBuf, String, i64)> {
        if room.remote_id == 0 {
            return None;
        }
        let root = self.root()?;
        let key = self.key(groups, room.account)?;
        Some((root, key, room.remote_id))
    }

    /// 首次接触某个会话时读回磁盘草稿；已经跟踪的会话只做引用校准。
    fn open_room(&mut self, groups: &Groups, room: &mut Room) {
        reconcile_reply(room);
        let Some((root, key, remote)) = self.place(groups, room) else {
            self.tracked.remove(&room.id);
            return;
        };
        let owner = (key.clone(), remote);
        if let Some(tracked) = self.tracked.get(&room.id)
            && tracked.owner == owner
        {
            return;
        }
        let fresh = room.draft.is_empty() && room.reply.is_none();
        let tracked = match read_record(&root, &key, remote) {
            Ok(Some(saved)) if fresh => {
                if apply(room, saved).is_ok() {
                    reconcile_reply(room);
                }
                // 恢复失败（图片损坏等）时不覆盖原文件，等用户下一次编辑再替换。
                Tracked {
                    owner,
                    persisted: fingerprint(room),
                    since: None,
                }
            }
            _ if fresh => Tracked {
                owner,
                persisted: fingerprint(room),
                since: None,
            },
            // 内存里已有更新的草稿，或磁盘文件读不出来：稍后由当前内容覆盖。
            _ => Tracked {
                owner,
                persisted: None,
                since: Some(Duration::ZERO),
            },
        };
        self.tracked.insert(room.id, tracked);
    }

    /// 每帧检查当前草稿是否有改动：清空立即删盘，其余变更节流写出。
    fn touch(&mut self, groups: &Groups, room: &Room, now: Duration) -> Option<Duration> {
        let (root, key, remote) = self.place(groups, room)?;
        let owner = (key.clone(), remote);
        let tracked = self.tracked.get(&room.id)?;
        if tracked.owner != owner {
            return None;
        }
        let current = fingerprint(room)?;
        if tracked.persisted == Some(current) {
            if let Some(tracked) = self.tracked.get_mut(&room.id) {
                tracked.since = None;
            }
            return None;
        }
        let empty = empties(room);
        let tracked = self.tracked.get_mut(&room.id)?;
        if tracked.since.is_none() {
            tracked.since = Some(now);
        }
        if empty {
            if remove_record(&root, &key, remote).is_ok() {
                tracked.persisted = Some(current);
                tracked.since = None;
            } else {
                tracked.since = Some(now);
            }
            return None;
        }
        let since = tracked.since.unwrap_or(now);
        let waited = now.saturating_sub(since);
        if waited < SAVE_DELAY {
            return Some(SAVE_DELAY.saturating_sub(waited));
        }
        if write_record(&root, &key, remote, room).is_ok() {
            tracked.persisted = Some(current);
            tracked.since = None;
        } else {
            // 写盘失败不刷屏重试；下一次编辑、切会话或关窗时再试。
            tracked.since = Some(now);
        }
        None
    }

    /// 关窗或切走会话前无条件写出仍未落盘的改动，不等节流。
    fn flush_room(&mut self, groups: &Groups, room: &Room) {
        let Some((root, key, remote)) = self.place(groups, room) else {
            return;
        };
        let owner = (key.clone(), remote);
        let Some(current) = fingerprint(room) else {
            // 正在编辑重发：正文属于一次编辑操作，不当作新消息草稿落盘。
            return;
        };
        let empty = empties(room);
        let Some(tracked) = self.tracked.get_mut(&room.id) else {
            return;
        };
        if tracked.owner != owner || tracked.persisted == Some(current) {
            return;
        }
        if empty {
            if remove_record(&root, &key, remote).is_ok() {
                tracked.persisted = Some(current);
                tracked.since = None;
            }
            return;
        }
        if write_record(&root, &key, remote, room).is_ok() {
            tracked.persisted = Some(current);
            tracked.since = None;
        }
    }
}

fn directory() -> Option<PathBuf> {
    let path = |name: &str| {
        env::var_os(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    if let Some(dir) = path("ICA_CPUI_DRAFTS_DIR") {
        return Some(dir);
    }
    #[cfg(windows)]
    let base = path("LOCALAPPDATA")?;
    #[cfg(not(windows))]
    let base = path("XDG_DATA_HOME").or_else(|| path("HOME").map(|p| p.join(".local/share")))?;
    Some(base.join("ica-cpui").join("drafts"))
}

/// 账号键与协议编号都会成为路径片段，只接受不会跳出目录的字符。
fn valid_component(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn record_path(root: &Path, key: &str, remote: i64) -> PathBuf {
    root.join(key).join(format!("{remote}.json"))
}

fn read_record(root: &Path, key: &str, remote: i64) -> Result<Option<SavedDraft>, &'static str> {
    let file = match fs::File::open(record_path(root, key, remote)) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("无法读取草稿文件"),
    };
    let mut bytes = Vec::new();
    file.take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "无法读取草稿文件")?;
    if bytes.len() > MAX_BYTES {
        return Err("草稿文件过大");
    }
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|_| "草稿文件损坏")
}

fn write_record(root: &Path, key: &str, remote: i64, room: &Room) -> Result<(), ()> {
    let saved = saved_from(room);
    if saved.is_empty() {
        return Ok(());
    }
    let bytes = serde_json::to_vec(&saved).map_err(|_| ())?;
    if bytes.len() > MAX_BYTES {
        return Err(());
    }
    let dir = root.join(key);
    fs::create_dir_all(&dir).map_err(|_| ())?;
    atomic_write(&dir.join(format!("{remote}.json")), &bytes)
}

fn remove_record(root: &Path, key: &str, remote: i64) -> Result<(), ()> {
    match fs::remove_file(record_path(root, key, remote)) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(()),
    }
}

/// 同目录临时文件写完并刷盘后再原子替换，写到一半中断不会留下截断的草稿。
fn atomic_write(path: &Path, data: &[u8]) -> Result<(), ()> {
    let serial = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let temp = path.with_extension(format!("{}.{serial}.tmp", std::process::id()));
    let mut file = fs::File::create_new(&temp).map_err(|_| ())?;
    let written = file.write_all(data).and_then(|()| file.sync_all());
    drop(file);
    if written.and_then(|()| fs::rename(&temp, path)).is_err() {
        let _ = fs::remove_file(temp);
        return Err(());
    }
    Ok(())
}

fn saved_from(room: &Room) -> SavedDraft {
    let draft = &room.draft;
    SavedDraft {
        text: draft.text.clone(),
        mentions: draft
            .tags
            .outgoing(&draft.text)
            .into_iter()
            .map(|mention| SavedMention {
                user_id: mention.user_id,
                text: mention.text,
            })
            .collect(),
        reply: room.reply.as_ref().map(|reply| SavedReply {
            id: reply.id,
            remote_id: reply.remote_id.clone(),
            author: reply.author.clone(),
            text: reply.text.clone(),
            file: reply.file.clone(),
        }),
        super_face: draft
            .super_face_intent()
            .map(|(face_id, marker)| SavedSuperFace {
                face_id,
                marker: marker.to_owned(),
            }),
        images: draft
            .attachments
            .images
            .iter()
            .map(|image| SavedImage {
                as_sticker: image.as_sticker,
                data: STANDARD.encode(image.bytes.as_ref()),
            })
            .collect(),
        file: draft.attachments.file.as_ref().map(|file| SavedFile {
            name: file.name.clone(),
            path: file.path.to_string_lossy().into_owned(),
            size: file.size,
            file_type: file.file_type.clone(),
        }),
    }
}

/// 把读回的草稿装进空会话；任何一步失败都保持原输入区不变。
fn apply(room: &mut Room, saved: SavedDraft) -> Result<(), ()> {
    let mut images = Vec::with_capacity(saved.images.len());
    for image in saved.images {
        let bytes = STANDARD.decode(image.data.as_bytes()).map_err(|_| ())?;
        images.push(Picture {
            sticker: image.as_sticker,
            bytes: Some(bytes.into()),
            ..Default::default()
        });
    }
    let mentions: Vec<Mention> = saved
        .mentions
        .into_iter()
        .map(|mention| Mention {
            user_id: mention.user_id,
            text: mention.text,
        })
        .collect();
    if !room
        .draft
        .restore_with_mentions(saved.text, images, mentions)
    {
        return Err(());
    }
    // 恢复的草稿不是发送失败后的重试，允许用户直接按回车发送。
    room.draft.retry = false;
    // 只走带校验的恢复入口：编号、整条标记与当前正文必须一致；
    // 旧草稿、手打同形文本或被改过的正文都不会升级成超级表情。
    if let Some(face) = saved.super_face.as_ref() {
        room.draft
            .restore_super_face(face.face_id, face.marker.clone());
    }
    if room.draft.attachments.images.is_empty()
        && let Some(file) = saved.file
        && !file.path.is_empty()
    {
        room.draft.attachments.file = Some(PendingFile {
            name: file.name,
            path: PathBuf::from(file.path),
            size: file.size,
            file_type: file.file_type,
        });
    }
    if let Some(reply) = saved.reply
        && (reply.id != 0 || !reply.remote_id.is_empty())
    {
        room.reply = Some(Message {
            id: reply.id,
            remote_id: reply.remote_id,
            author: reply.author,
            text: reply.text,
            file: reply.file,
            ..Default::default()
        });
    }
    Ok(())
}

/// 重启后本地消息编号会重排；按稳定的协议编号把引用重新指到已加载的原消息。
fn reconcile_reply(room: &mut Room) {
    let fresh = {
        let Some(reply) = &room.reply else {
            return;
        };
        let original = if reply.remote_id.is_empty() {
            room.messages
                .iter()
                .find(|message| !message.system && !message.hidden && message.id == reply.id)
        } else {
            room.messages.iter().find(|message| {
                !message.system && !message.hidden && message.remote_id == reply.remote_id
            })
        };
        let Some(original) = original else {
            return;
        };
        if original.id == reply.id
            && original.remote_id == reply.remote_id
            && original.author == reply.author
            && original.text == reply.text
            && original.file == reply.file
        {
            return;
        }
        original.as_reference()
    };
    room.reply = Some(fresh);
}

fn empties(room: &Room) -> bool {
    room.draft.text.is_empty() && room.draft.attachments.is_empty() && room.reply.is_none()
}

/// 当前输入区内容的轻量指纹：只用来判断是否与已落盘版本不同。
fn fingerprint(room: &Room) -> Option<u64> {
    let draft = &room.draft;
    if draft.editing.is_some() {
        return None;
    }
    let mut hasher = DefaultHasher::new();
    draft.text.hash(&mut hasher);
    match draft.super_face_intent() {
        Some((face_id, marker)) => {
            true.hash(&mut hasher);
            face_id.hash(&mut hasher);
            marker.hash(&mut hasher);
        }
        None => false.hash(&mut hasher),
    }
    let mentions = draft.tags.outgoing(&draft.text);
    mentions.len().hash(&mut hasher);
    for mention in mentions {
        mention.user_id.hash(&mut hasher);
        mention.text.hash(&mut hasher);
    }
    match &room.reply {
        Some(reply) => {
            true.hash(&mut hasher);
            reply.id.hash(&mut hasher);
            reply.remote_id.hash(&mut hasher);
            reply.author.hash(&mut hasher);
            reply.text.hash(&mut hasher);
            reply.file.hash(&mut hasher);
        }
        None => false.hash(&mut hasher),
    }
    let images = &draft.attachments;
    images.images.len().hash(&mut hasher);
    for image in &images.images {
        image.as_sticker.hash(&mut hasher);
        image.bytes.len().hash(&mut hasher);
        (image.bytes.as_ptr() as usize).hash(&mut hasher);
    }
    match &images.file {
        Some(file) => {
            true.hash(&mut hasher);
            file.name.hash(&mut hasher);
            file.path.hash(&mut hasher);
            file.size.hash(&mut hasher);
            file.file_type.hash(&mut hasher);
        }
        None => false.hash(&mut hasher),
    }
    Some(hasher.finish())
}

/// 进入会话或每帧绘制前调用：首次读回磁盘草稿，并校准引用。
pub fn open(chat: &mut Chat, index: usize) {
    let drafts = &mut chat.drafts;
    let groups = &chat.groups;
    if let Some(room) = chat.rooms.get_mut(index) {
        drafts.open_room(groups, room);
    }
}

/// 输入区绘制与发送处理结束后调用：发现变化后立即删空稿，其余节流保存。
pub fn edited(ui: &mut Ui<'_>, chat: &mut Chat, index: usize) {
    let now = ui.elapsed();
    let drafts = &mut chat.drafts;
    let groups = &chat.groups;
    let Some(room) = chat.rooms.get_mut(index) else {
        return;
    };
    if let Some(delay) = drafts.touch(groups, room, now) {
        ui.request_repaint_after(delay);
    }
}

/// 切走会话前只写出当前会话尚未落盘的改动。
pub fn flush_room(chat: &mut Chat, index: usize) {
    let drafts = &mut chat.drafts;
    let groups = &chat.groups;
    if let Some(room) = chat.rooms.get_mut(index) {
        drafts.open_room(groups, room);
        drafts.flush_room(groups, room);
    }
}

/// 关窗或退出前写出所有会话尚未落盘的改动。
pub fn flush(chat: &mut Chat) {
    let drafts = &mut chat.drafts;
    let groups = &chat.groups;
    for room in &mut chat.rooms {
        // 尚未接触过且为空的会话不必为了关窗去解码磁盘上的旧草稿。
        if drafts.tracked.contains_key(&room.id) || !room.draft.is_empty() || room.reply.is_some() {
            drafts.open_room(groups, room);
        }
    }
    for room in &chat.rooms {
        drafts.flush_room(groups, room);
    }
}
