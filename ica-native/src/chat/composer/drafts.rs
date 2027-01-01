//! 草稿落盘有两种粒度：独立草稿按账号和协议会话号保存，平移草稿按账号保存。
//! 平移只交接普通输入内容，引用和编辑目标仍属于原会话。图片保存字节，普通文件
//! 只记录路径与元数据。单份文件损坏不会阻止其他草稿恢复。

use std::{
    collections::HashMap,
    fs,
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
    chat::groups::Groups,
    ica::types::message::Mention,
    model::{Chat, Message, PendingFile, Picture, Room},
};

/// 连续输入时先攒一小段时间再写盘，避免每敲一个字就重写整份带图草稿。
const SAVE_DELAY: Duration = Duration::from_millis(400);
/// 附件以 Base64 持久化，再给正文、引用和其他字段留出空间。
const MAX_BYTES: usize = crate::model::MAX_DRAFT_IMAGE_BYTES.div_ceil(3) * 4 + (8 << 20);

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

/// 平移草稿：每个账号一份全局草稿文件的落盘跟踪。
#[derive(Default)]
struct Carried {
    persisted: Option<u64>,
    since: Option<Duration>,
    /// 当前真正持有该账号全局草稿的房间界面键。
    owner: Option<i64>,
    /// 盘上的全局文件已知对应当前跟踪内容（成功读入/写出或确认缺失）；
    /// 损坏、未读或来源不明的文件保持 false，空稿时不能当作自己的副本清理。
    owned: bool,
}

/// 挂在 [`Chat`] 上的草稿存储。默认只在内存里跟踪；生产入口按环境解析目录，
/// 测试构建必须显式绑定目录，绝不接触真实用户目录。
#[derive(Default)]
pub struct Drafts {
    root: Option<PathBuf>,
    #[cfg(test)]
    keys: HashMap<usize, String>,
    tracked: HashMap<i64, Tracked>,
    carried: HashMap<String, Carried>,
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

    fn carry_place(&self, groups: &Groups, room: &Room) -> Option<(PathBuf, String)> {
        if room.remote_id == 0 {
            return None;
        }
        let root = self.root()?;
        let key = self.key(groups, room.account)?;
        Some((root, key))
    }

    /// 平移模式首次进入账号时读回账号级全局草稿；同一账号切房由 Chat::select 搬运内存草稿。
    fn open_carried(&mut self, groups: &Groups, room: &mut Room) {
        let Some((root, key)) = self.carry_place(groups, room) else {
            return;
        };
        if let Some(entry) = self.carried.get_mut(&key) {
            if entry.owner.is_none() {
                entry.owner = Some(room.id);
            }
            return;
        }
        // 普通草稿才参与平移；引用编辑留在原房间，不挡全局稿读回也不被覆盖。
        let fresh = draft_empties(room);
        let (persisted, owned) = if fresh {
            match read_file(&carry_path(&root, &key)) {
                Ok(Some(mut saved)) => {
                    // 全局平移草稿不携带原会话引用，即使磁盘文件里混入也不恢复、不清理。
                    saved.reply = None;
                    let applied = apply(room, saved).is_ok();
                    if applied {
                        reconcile_reply(room);
                    }
                    (fingerprint_with(room, false), applied)
                }
                // 缺失或损坏文件不因空输入区首次重绘被自动删除；等用户真实编辑时再覆盖。
                Ok(None) => (fingerprint_with(room, false), true),
                Err(_) => (fingerprint_with(room, false), false),
            }
        } else {
            (None, false)
        };
        self.carried.insert(
            key,
            Carried {
                since: persisted.is_none().then_some(Duration::ZERO),
                persisted,
                owner: Some(room.id),
                owned,
            },
        );
    }

    fn touch_carried(&mut self, groups: &Groups, room: &Room, now: Duration) -> Option<Duration> {
        let (root, key) = self.carry_place(groups, room)?;
        let current = fingerprint_with(room, false)?;
        let entry = self.carried.entry(key.clone()).or_default();
        if entry.owner.is_none() {
            entry.owner = Some(room.id);
        }
        if entry.owner != Some(room.id) {
            return None;
        }
        if entry.persisted == Some(current) {
            entry.since = None;
            return None;
        }
        let empty = draft_empties(room);
        if empty {
            if entry.owned && remove_file(&carry_path(&root, &key)).is_ok() {
                entry.persisted = Some(current);
                entry.owned = true;
                entry.since = None;
            } else if entry.owned {
                entry.since = Some(now);
            } else {
                // 未读/损坏/来源不明的全局文件不能因为输入区为空就清理。
                entry.since = None;
            }
            return None;
        }
        if entry.since.is_none() {
            entry.since = Some(now);
        }
        let since = entry.since.unwrap_or(now);
        let waited = now.saturating_sub(since);
        if waited < SAVE_DELAY {
            return Some(SAVE_DELAY.saturating_sub(waited));
        }
        if write_file(&carry_path(&root, &key), &saved_from(room, false)).is_ok() {
            entry.persisted = Some(current);
            entry.owned = true;
            entry.since = None;
        } else {
            entry.since = Some(now);
        }
        None
    }

    fn flush_carried(&mut self, groups: &Groups, room: &Room) {
        let Some((root, key)) = self.carry_place(groups, room) else {
            return;
        };
        let Some(current) = fingerprint_with(room, false) else {
            return;
        };
        let empty = draft_empties(room);
        let entry = self.carried.entry(key.clone()).or_default();
        if entry.owner.is_none() {
            entry.owner = Some(room.id);
        }
        if entry.owner != Some(room.id) {
            return;
        }
        if entry.persisted == Some(current) {
            return;
        }
        if empty {
            if entry.owned && remove_file(&carry_path(&root, &key)).is_ok() {
                entry.persisted = Some(current);
                entry.owned = true;
                entry.since = None;
            }
            return;
        }
        if write_file(&carry_path(&root, &key), &saved_from(room, false)).is_ok() {
            entry.persisted = Some(current);
            entry.owned = true;
            entry.since = None;
        }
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
    ica_config::paths::DataPaths::current()
        .drafts_dir()
        .map(Path::to_path_buf)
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
    read_file(&record_path(root, key, remote))
}

fn carry_path(root: &Path, key: &str) -> PathBuf {
    root.join(key).join("carry.json")
}

fn read_file(path: &Path) -> Result<Option<SavedDraft>, &'static str> {
    let file = match fs::File::open(path) {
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
    let saved = saved_from(room, true);
    write_file(&record_path(root, key, remote), &saved)
}

fn write_file(path: &Path, saved: &SavedDraft) -> Result<(), ()> {
    if saved.is_empty() {
        return Ok(());
    }
    let bytes = serde_json::to_vec(&saved).map_err(|_| ())?;
    if bytes.len() > MAX_BYTES {
        return Err(());
    }
    let dir = path.parent().ok_or(())?;
    fs::create_dir_all(dir).map_err(|_| ())?;
    atomic_write(path, &bytes)
}

fn remove_record(root: &Path, key: &str, remote: i64) -> Result<(), ()> {
    remove_file(&record_path(root, key, remote))
}

fn remove_file(path: &Path) -> Result<(), ()> {
    match fs::remove_file(path) {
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

fn saved_from(room: &Room, include_reply: bool) -> SavedDraft {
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
        reply: if include_reply {
            room.reply.as_ref().map(|reply| SavedReply {
                id: reply.id,
                remote_id: reply.remote_id.clone(),
                author: reply.author.clone(),
                text: reply.text.clone(),
                file: reply.file.clone(),
            })
        } else {
            None
        },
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

fn draft_empties(room: &Room) -> bool {
    room.draft.text.is_empty() && room.draft.attachments.is_empty()
}

/// 当前输入区内容的轻量指纹：只用来判断是否与已落盘版本不同。
fn fingerprint(room: &Room) -> Option<u64> {
    fingerprint_with(room, true)
}

fn fingerprint_with(room: &Room, include_reply: bool) -> Option<u64> {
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
    match (include_reply, &room.reply) {
        (true, Some(reply)) => {
            true.hash(&mut hasher);
            reply.id.hash(&mut hasher);
            reply.remote_id.hash(&mut hasher);
            reply.author.hash(&mut hasher);
            reply.text.hash(&mut hasher);
            reply.file.hash(&mut hasher);
        }
        _ => false.hash(&mut hasher),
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
    open_window(chat, index, true);
}

/// 独立聊天窗始终按会话保存自己的草稿，不与主窗账号级平移文件争用。
pub fn open_window(chat: &mut Chat, index: usize, main: bool) {
    let carry = main && chat.preferences.committed_reading().carry_draft;
    if carry {
        let stale = chat.rooms.get(index).and_then(|room| {
            let key = chat.drafts.key(&chat.groups, room.account)?;
            chat.drafts
                .carried
                .get(&key)
                .and_then(|entry| entry.owner)
                .is_some_and(|owner| chat.rooms.iter().all(|room| room.id != owner))
                .then_some(key)
        });
        if let Some(key) = stale {
            chat.drafts.carried.remove(&key);
        }
    }
    let drafts = &mut chat.drafts;
    let groups = &chat.groups;
    if let Some(room) = chat.rooms.get_mut(index) {
        if carry {
            drafts.open_carried(groups, room);
        } else {
            drafts.open_room(groups, room);
        }
    }
}

/// 输入区绘制与发送处理结束后调用：发现变化后立即删空稿，其余节流保存。
/// `main` 为假时独立聊天窗始终写自己的会话文件，不碰主窗账号级平移文件。
pub fn edited_window(ui: &mut Ui<'_>, chat: &mut Chat, index: usize, main: bool) {
    let now = ui.elapsed();
    let carry = main && chat.preferences.committed_reading().carry_draft;
    let drafts = &mut chat.drafts;
    let groups = &chat.groups;
    let Some(room) = chat.rooms.get_mut(index) else {
        return;
    };
    let delay = if carry {
        drafts.touch_carried(groups, room, now)
    } else {
        drafts.touch(groups, room, now)
    };
    if let Some(delay) = delay {
        ui.request_repaint_after(delay);
    }
}

/// 切换主窗会话时先保存来源，再按目标账号查找草稿持有者。
///
/// 例如从账号甲切到乙，再切回甲的另一个会话，此时 `from` 属于乙，
/// 可交接的却是甲上次离开时的草稿。两个账号都未确认身份时也不能视作同一账号。
pub fn switch(chat: &mut Chat, from: usize, to: usize) {
    let carry = chat.preferences.committed_reading().carry_draft;
    if !carry {
        flush_room(chat, from);
        return;
    }
    let same_account = {
        let drafts = &chat.drafts;
        let groups = &chat.groups;
        let old = chat
            .rooms
            .get(from)
            .and_then(|room| drafts.key(groups, room.account));
        let new = chat
            .rooms
            .get(to)
            .and_then(|room| drafts.key(groups, room.account));
        old.is_some() && old == new
    };
    flush_room(chat, from);
    let old_key = {
        let drafts = &chat.drafts;
        let groups = &chat.groups;
        chat.rooms
            .get(from)
            .and_then(|room| drafts.key(groups, room.account))
    };
    if let Some(key) = &old_key {
        let old_id = chat.rooms[from].id;
        let entry = chat.drafts.carried.entry(key.clone()).or_default();
        if entry.owner.is_none() {
            entry.owner = Some(old_id);
        }
    }
    if same_account && let Some(key) = &old_key {
        take_carried(chat, key, to);
    } else if let Some(key) = chat
        .rooms
        .get(to)
        .and_then(|room| chat.drafts.key(&chat.groups, room.account))
    {
        take_carried(chat, &key, to);
    }
}

fn take_carried(chat: &mut Chat, key: &str, target: usize) {
    let target_id = chat.rooms[target].id;
    let Some(owner_id) = chat.drafts.carried.get(key).and_then(|entry| entry.owner) else {
        return;
    };
    if owner_id == target_id {
        return;
    }
    let Some(owner) = chat.rooms.iter().position(|room| room.id == owner_id) else {
        chat.drafts.carried.remove(key);
        return;
    };
    // 编辑重发不参与搬运，也不抢走 owner；等编辑结束后再由普通输入接管。
    if chat.rooms[owner].draft.editing.is_some() || chat.rooms[target].draft.editing.is_some() {
        return;
    }
    // 独立窗口占用来源输入区、或目标已有自己的普通稿：不能强行覆盖。
    // 来源平移稿必须先可靠写回来源房间独立草稿，失败就不交接、不清理任何来源。
    if chat.windows.has_room(owner_id) || !chat.rooms[target].draft.is_empty() {
        if !stash_room(chat, owner) {
            return;
        }
        if let Some(entry) = chat.drafts.carried.get_mut(key) {
            entry.owner = Some(target_id);
            entry.persisted = None;
            entry.since = None;
            // 旧全局副本的内容已安全留存到来源房间独立文件，目标空稿可以清理它。
            entry.owned = true;
        }
        return;
    }
    let mut moved = std::mem::take(&mut chat.rooms[owner].draft);
    moved.prepare_carry();
    chat.rooms[target].draft = moved;
    // 引用编辑属于各自房间：不随普通草稿搬移，也不清掉来源或目标已有的引用。
    chat.drafts.tracked.remove(&owner_id);
    chat.drafts.tracked.remove(&target_id);
    if let Some(entry) = chat.drafts.carried.get_mut(key) {
        entry.owner = Some(target_id);
    }
}

fn stash_room(chat: &mut Chat, index: usize) -> bool {
    let Some(room) = chat.rooms.get(index) else {
        return false;
    };
    if room.draft.editing.is_some() {
        return false;
    }
    let place = {
        let drafts = &chat.drafts;
        let groups = &chat.groups;
        drafts.place(groups, room)
    };
    let Some((root, key, remote)) = place else {
        return false;
    };
    let room = &mut chat.rooms[index];
    let room_id = room.id;
    if empties(room) {
        // 空稿没有需要暂存的内容；不清理可能属于未读草稿、损坏文件或独立窗口的旧文件。
        return true;
    }
    let saved = saved_from(room, true);
    match read_file(&record_path(&root, &key, remote)) {
        // 已有另一份非空独立草稿或损坏文件时拒绝覆盖，交给调用方保留全局来源。
        Ok(Some(existing)) if !existing.is_empty() && existing != saved => return false,
        Err(_) => return false,
        _ => {}
    }
    if write_file(&record_path(&root, &key, remote), &saved).is_err() {
        return false;
    }
    chat.drafts.tracked.insert(
        room_id,
        Tracked {
            owner: (key, remote),
            persisted: fingerprint(room),
            since: None,
        },
    );
    true
}

/// 切走会话前只写出当前会话尚未落盘的改动。
pub fn flush_room(chat: &mut Chat, index: usize) {
    let carry = chat.preferences.committed_reading().carry_draft;
    let drafts = &mut chat.drafts;
    let groups = &chat.groups;
    if let Some(room) = chat.rooms.get_mut(index) {
        if carry {
            drafts.open_carried(groups, room);
            drafts.flush_carried(groups, room);
        } else {
            drafts.open_room(groups, room);
            drafts.flush_room(groups, room);
        }
    }
}

/// 关窗或退出前写出所有会话尚未落盘的改动。
pub fn mode_changed(chat: &mut Chat, old: bool, next: bool) {
    if old == next || chat.rooms.is_empty() {
        return;
    }
    let selected = chat.selected.min(chat.rooms.len() - 1);
    let selected_id = chat.rooms[selected].id;
    if next {
        // 关闭 -> 平移：当前普通稿转交账号全局文件；编辑重发不参与迁移。
        if chat.rooms[selected].draft.editing.is_some() {
            return;
        }
        let place = {
            let drafts = &chat.drafts;
            let groups = &chat.groups;
            drafts.place(groups, &chat.rooms[selected])
        };
        let Some((root, key, remote)) = place else {
            return;
        };
        let room = &mut chat.rooms[selected];
        if draft_empties(room) {
            // 空稿启用平移：不删除已有全局文件；有效未读平移稿读回空输入区，损坏文件原样保留。
            let (persisted, owned) = match read_file(&carry_path(&root, &key)) {
                Ok(Some(mut saved)) => {
                    saved.reply = None;
                    let applied = apply(room, saved).is_ok();
                    if applied {
                        reconcile_reply(room);
                    }
                    (fingerprint_with(room, false), applied)
                }
                Ok(None) => (fingerprint_with(room, false), true),
                Err(_) => (fingerprint_with(room, false), false),
            };
            chat.drafts.carried.insert(
                key,
                Carried {
                    persisted,
                    since: persisted.is_none().then_some(Duration::ZERO),
                    owner: Some(selected_id),
                    owned,
                },
            );
            return;
        }
        let current = fingerprint_with(room, false);
        let written = write_file(&carry_path(&root, &key), &saved_from(room, false)).is_ok();
        if written {
            // 只在全局副本确认写成功后才清理/收敛来源独立文件；损坏来源不作为已迁移清理。
            match read_record(&root, &key, remote) {
                Err(_) => {}
                Ok(_) if room.reply.is_some() => {
                    // 引用编辑归房间：来源独立文件只保留引用，不丢失会话引用。
                    let mut reply_only = saved_from(room, true);
                    reply_only.text.clear();
                    reply_only.mentions.clear();
                    reply_only.super_face = None;
                    reply_only.images.clear();
                    reply_only.file = None;
                    let _ = write_file(&record_path(&root, &key, remote), &reply_only);
                    chat.drafts.tracked.remove(&selected_id);
                }
                Ok(_) => {
                    let _ = remove_file(&record_path(&root, &key, remote));
                    chat.drafts.tracked.remove(&selected_id);
                }
            }
        }
        chat.drafts.carried.insert(
            key,
            Carried {
                persisted: if written { current } else { None },
                since: (!written).then_some(Duration::ZERO),
                owner: Some(selected_id),
                owned: written,
            },
        );
        return;
    }
    // 平移 -> 关闭：逐账号把实际持稿房迁回独立文件；失败或编辑中保留全局来源。
    let entries: Vec<(String, Option<i64>)> = chat
        .drafts
        .carried
        .iter()
        .map(|(key, entry)| (key.clone(), entry.owner))
        .collect();
    let mut restore_selected = false;
    for (key, owner) in entries {
        let Some(owner_id) = owner else {
            continue;
        };
        let Some(index) = chat.rooms.iter().position(|room| room.id == owner_id) else {
            continue;
        };
        if chat.rooms[index].draft.editing.is_some() {
            continue;
        }
        if draft_empties(&chat.rooms[index]) {
            // 只有已知属于自己的全局副本才删除；损坏或未读文件原样留在盘上。
            let owned = chat
                .drafts
                .carried
                .get(&key)
                .is_some_and(|entry| entry.owned);
            let place = {
                let drafts = &chat.drafts;
                let groups = &chat.groups;
                drafts.place(groups, &chat.rooms[index])
            };
            if owned && let Some((root, place_key, _)) = place {
                let _ = remove_file(&carry_path(&root, &place_key));
            }
            chat.drafts.carried.remove(&key);
            chat.drafts.tracked.remove(&owner_id);
            if owner_id == selected_id {
                restore_selected = true;
            }
            continue;
        }
        // 先把最新普通稿落盘到全局文件，再尝试可靠暂存回独立文件；暂存失败保留两份来源。
        {
            let drafts = &mut chat.drafts;
            let groups = &chat.groups;
            drafts.flush_carried(groups, &chat.rooms[index]);
        }
        if stash_room(chat, index) {
            let place = {
                let drafts = &chat.drafts;
                let groups = &chat.groups;
                drafts.place(groups, &chat.rooms[index])
            };
            if let Some((root, place_key, _)) = place {
                let _ = remove_file(&carry_path(&root, &place_key));
            }
            chat.drafts.carried.remove(&key);
        }
    }
    if restore_selected {
        let drafts = &mut chat.drafts;
        let groups = &chat.groups;
        if let Some(room) = chat.rooms.get_mut(selected) {
            drafts.open_room(groups, room);
        }
    }
}

pub fn flush(chat: &mut Chat) {
    let carry = chat.preferences.committed_reading().carry_draft;
    let selected = chat.selected;
    let drafts = &mut chat.drafts;
    let groups = &chat.groups;
    if carry {
        let owners: std::collections::HashSet<i64> = drafts
            .carried
            .values()
            .filter_map(|entry| entry.owner)
            .collect();
        for (index, room) in chat.rooms.iter_mut().enumerate() {
            let carried_owner = index == selected || owners.contains(&room.id);
            if !carried_owner && !drafts.tracked.contains_key(&room.id) {
                continue;
            }
            if carried_owner {
                drafts.open_carried(groups, room);
                drafts.flush_carried(groups, room);
            } else {
                drafts.flush_room(groups, room);
            }
        }
        return;
    }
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
