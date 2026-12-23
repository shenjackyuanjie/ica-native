//! 群公告仅在用户切换到公告页时加载；读写请求各自匹配账号、会话和请求号。
use crate::ica::types::announcement::{
    GroupAnnouncement, GroupAnnouncementDraft as Draft, GroupAnnouncementImage,
    parse_announcement_list,
};
use cpui::{Bitmap, Ui};

use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use crate::directory::{Key, images, panel};
use crate::ica::IcaCommand;
use crate::model::Chat;

#[derive(Default)]
pub struct Board {
    items: Vec<GroupAnnouncement>,
    fetch: Option<u64>,
    write: Option<u64>,
    error: Option<&'static str>,
    draft: Option<Draft>,
    confirm: Option<Change>,
    page: usize,
}

#[derive(Clone)]
enum Change {
    Publish(Draft),
    Delete(String),
}
impl Change {
    fn label(&self) -> &'static str {
        match self {
            Self::Delete(_) => "删除公告",
            Self::Publish(d) if d.is_edit() => "修改公告",
            Self::Publish(_) => "发布公告",
        }
    }
}

pub fn fetch(chat: &mut Chat, key: Key) -> Result<(), &'static str> {
    let index = key.index(chat).ok_or("群聊已失效")?;
    if chat.is_demo() {
        let board = chat.directory.boards.entry(key).or_default();
        board.items = parse_announcement_list(&json!({
            "feeds": [{"fid":"demo-welcome","u":10001,"pinned":1,"read_num":4,
                "msg":{"title":"本周安排","text":"活动前请查看群文件里的备忘。改期时在群内留言。",
                    "pics":[{"id":"demo-bridge"}]}}],
            "inst": [{"fid":"demo-new","u":10001,
                "msg":{"title":"欢迎新成员","text":"可按备注或头衔搜索群成员。"}}]
        }))
        .unwrap_or_default();
        return Ok(());
    }
    let request_id = chat.directory.request();
    let b = chat.directory.boards.entry(key).or_default();
    if b.write.is_some() || b.fetch.is_some() {
        return Ok(());
    }
    chat.dispatch(index, |room_id| IcaCommand::FetchGroupAnnouncements {
        request_id,
        room_id,
        bkn: 0,
    })?;
    let b = chat.directory.boards.get_mut(&key).unwrap();
    b.fetch = Some(request_id);
    b.error = None;
    b.confirm = None;
    Ok(())
}

pub fn receive(chat: &mut Chat, key: Key, name: &str, data: &Value) {
    let Some(b) = chat.directory.boards.get_mut(&key) else {
        return;
    };
    let Some(id) = data["requestId"].as_u64() else {
        return;
    };
    match name {
        "groupAnnouncementsResponse" | "groupAnnouncementsFailed" if b.fetch == Some(id) => {
            b.fetch = None;
            if name == "groupAnnouncementsResponse"
                && data["body"].is_object()
                && let Ok(items) = parse_announcement_list(&data["body"])
            {
                b.items = items;
                b.page = 0;
                b.error = None;
            } else {
                b.error = Some("公告加载失败，请核对登录状态与群权限后刷新");
            }
        }
        "groupAnnouncementActionDone" | "groupAnnouncementActionFailed" if b.write == Some(id) => {
            b.write = None;
            if name == "groupAnnouncementActionDone" {
                b.draft = None;
                b.items.clear();
                if let Err(error) = fetch(chat, key) {
                    chat.directory.boards.get_mut(&key).unwrap().error = Some(error);
                }
            } else {
                b.error = Some("公告操作失败，请核对权限并刷新确认结果");
            }
        }
        _ => {}
    }
}

fn allowed(chat: &Chat, key: Key) -> bool {
    let Some(uid) = chat.account_uid(key.account) else {
        return false;
    };
    chat.bridge.is_some()
        && chat.directory.groups.get(&key).is_some_and(|r| {
            !r.loading && r.error.is_none() && r.find(uid).is_some_and(|m| m.role_rank() > 0)
        })
}

fn submit(chat: &mut Chat, key: Key, change: Change) -> Result<(), &'static str> {
    let index = key.index(chat).ok_or("会话已失效")?;
    if !allowed(chat, key) {
        return Err("仅群主或管理员可操作，请刷新成员权限");
    }
    let b = chat.directory.boards.get(&key).ok_or("公告页已关闭")?;
    if b.fetch.is_some() || b.write.is_some() {
        return Err("公告请求处理中");
    }
    let fid = match &change {
        Change::Delete(fid) => Some(fid),
        Change::Publish(d) if d.text.trim().is_empty() => return Err("请填写公告正文"),
        Change::Publish(d) => d.fid.as_ref(),
    };
    if let Some(fid) = fid
        && (fid.is_empty() || !b.items.iter().any(|a| a.fid == *fid))
    {
        return Err("公告已变更，请刷新");
    }
    let request_id = chat.directory.request();
    chat.dispatch(index, |room_id| match change {
        Change::Publish(draft) => IcaCommand::PublishGroupAnnouncement {
            room_id,
            request_id,
            bkn: 0,
            draft,
        },
        Change::Delete(fid) => IcaCommand::DeleteGroupAnnouncement {
            room_id,
            request_id,
            bkn: 0,
            fid,
        },
    })?;
    let b = chat.directory.boards.get_mut(&key).unwrap();
    b.write = Some(request_id);
    b.error = None;
    Ok(())
}

enum PictureState {
    Loading(images::Job<Bitmap>),
    Ready(Bitmap),
    Failed,
}

#[derive(Default)]
pub struct NoticeImages(HashMap<String, PictureState>);

const DISPLAY_IMAGES_PER_NOTICE: usize = 6;

impl NoticeImages {
    fn prepare(&mut self, items: &[GroupAnnouncement]) {
        let visible: HashSet<_> = items
            .iter()
            .flat_map(|a| a.images.iter().take(DISPLAY_IMAGES_PER_NOTICE))
            .map(|picture| picture.id.as_str())
            .collect();
        self.0.retain(|id, _| visible.contains(id.as_str()));
        for state in self.0.values_mut() {
            if let PictureState::Loading(job) = state
                && let Some(result) = job.poll()
            {
                *state = result.map_or(PictureState::Failed, PictureState::Ready);
            }
        }
    }

    fn show(&mut self, ui: &mut Ui<'_>, picture: &GroupAnnouncementImage, label: &str, demo: bool) {
        if demo {
            static SAMPLE: OnceLock<Option<Bitmap>> = OnceLock::new();
            if picture.id == "demo-bridge"
                && let Some(image) = SAMPLE.get_or_init(|| {
                    images::announcement_bitmap(
                        crate::app::demo::images::Sample::RepeatBridge.original(),
                    )
                })
            {
                show_picture(ui, image, label);
            }
            return;
        }
        let Some(url) = images::announcement(picture) else {
            ui.text("配图标识不受支持").text_sm().muted();
            return;
        };
        let busy = self
            .0
            .values()
            .filter(|state| matches!(state, PictureState::Loading(_)))
            .count();
        if !self.0.contains_key(&picture.id) && busy < 2 {
            let state = images::load(url, ui.waker(), |bytes| {
                images::announcement_bitmap(&bytes).ok_or("无法解码公告图片")
            })
            .map_or(PictureState::Failed, PictureState::Loading);
            self.0.insert(picture.id.clone(), state);
        }
        match self.0.get(&picture.id) {
            Some(PictureState::Ready(image)) => show_picture(ui, image, label),
            Some(PictureState::Failed) => {
                if ui.button("重试配图").small().outline().clicked() {
                    self.0.remove(&picture.id);
                    ui.waker().wake();
                }
            }
            Some(PictureState::Loading(_)) | None => {
                ui.text("正在加载配图…").text_sm().muted();
            }
        }
        if ui
            .button(format!("复制{label}链接"))
            .ghost()
            .small()
            .clicked()
        {
            ui.copy_text(picture.original_url());
        }
    }
}

fn show_picture(ui: &mut Ui<'_>, image: &Bitmap, label: &str) {
    let (width, height) = image.size();
    let width_limit = (ui.window_size().0 - 96.0).clamp(120.0, 320.0);
    let scale = (width_limit / width as f32)
        .min(220.0 / height as f32)
        .min(1.0);
    ui.image(image)
        .size(width as f32 * scale, height as f32 * scale)
        .alt(label);
}

pub fn show(ui: &mut Ui<'_>, chat: &mut Chat, key: Key, images: &mut NoticeImages) {
    let can_write = allowed(chat, key);
    let demo = chat.is_demo();
    let b = chat.directory.boards.entry(key).or_default();
    if let Some(msg) = b.error {
        ui.text(msg).text_sm();
    }
    if b.write.is_some() {
        ui.text("正在提交公告，请勿重复操作…");
        return;
    }
    if let Some(change) = b.confirm.as_ref() {
        ui.text(format!(
            "确认在群 {} {}？",
            key.remote.unsigned_abs(),
            change.label()
        ))
        .font_semibold();
        let preview = match change {
            Change::Publish(d) => d.text.as_str(),
            Change::Delete(fid) => b
                .items
                .iter()
                .find(|a| a.fid == *fid)
                .map_or("", |a| a.text.as_str()),
        };
        ui.scroll().fill().children(|ui| {
            ui.text(preview).selectable();
        });
        if ui.row().gap(6).children(|ui| {
            if ui.button("取消").clicked() {
                b.confirm = None;
            }
            ui.button("确认操作").primary().clicked()
        }) && let Some(change) = b.confirm.take()
            && let Err(e) = submit(chat, key, change)
        {
            ui.toast(e).warning();
        }
        return;
    }
    if let Some(d) = &mut b.draft {
        ui.textarea(&mut d.text)
            .aria_label("公告正文")
            .placeholder("公告正文")
            .w_fill()
            .h_fill();
        ui.row().gap(8).children(|ui| {
            ui.checkbox(&mut d.pinned, "置顶");
            ui.checkbox(&mut d.to_new, "发给新成员");
            ui.checkbox(&mut d.confirm_required, "需确认");
        });
        ui.row().gap(8).children(|ui| {
            ui.checkbox(&mut d.show_edit_card, "允许改名片");
            let mut popup = d.tip_window_type == 0;
            if ui.checkbox(&mut popup, "弹窗提醒").changed() {
                d.tip_window_type = i64::from(!popup);
            }
        });
        let mut cancel = false;
        ui.row().gap(6).children(|ui| {
            cancel = ui.button("放弃编辑").clicked();
            if ui
                .button(if d.is_edit() {
                    "保存修改"
                } else {
                    "发布"
                })
                .primary()
                .disabled(d.text.trim().is_empty() || !can_write)
                .clicked()
            {
                b.confirm = Some(Change::Publish(d.clone()));
            }
        });
        if cancel {
            b.draft = None;
        }
        return;
    }
    if ui.row().gap(6).items_center().children(|ui| {
        if can_write
            && ui
                .button("新建公告")
                .disabled(b.fetch.is_some())
                .small()
                .clicked()
        {
            b.draft = Some(Draft::default());
        }
        if !can_write {
            ui.text(if demo {
                "离线仅浏览示例公告；在线时仅群主、管理员可编辑"
            } else {
                "仅群主、管理员可编辑"
            })
            .text_sm()
            .muted();
        }
        ui.spacer();
        ui.button("刷新公告")
            .disabled(b.fetch.is_some())
            .small()
            .clicked()
    }) {
        *images = NoticeImages::default();
        if let Err(e) = fetch(chat, key) {
            ui.toast(e).warning();
        }
        return;
    }
    if b.fetch.is_some() {
        ui.text("正在加载公告…").muted();
        return;
    }
    if b.items.is_empty() {
        if b.error.is_none() {
            ui.text("暂无公告").muted();
        }
        return;
    }
    let range = panel::pages(ui, &mut b.page, b.items.len(), 5);
    let page_items = &b.items[range];
    images.prepare(page_items);
    ui.key(("announcements", key, b.page), |ui| {
        ui.scroll().fill().gap(6).children(|ui| {
            for a in page_items {
                let when = chrono::DateTime::from_timestamp(a.publish_time, 0)
                    .filter(|_| a.publish_time > 0)
                    .map_or_default(|t| {
                        t.with_timezone(&chrono::Local)
                            .format("%Y-%m-%d %H:%M")
                            .to_string()
                    });
                ui.text(format!(
                    "{}{}{} · {} {when}",
                    if a.pinned { "[置顶] " } else { "" },
                    if a.to_new { "[新成员] " } else { "" },
                    a.title,
                    a.sender_id
                ))
                .font_semibold();
                ui.text(&a.text).selectable();
                if let Some(count) = a.read_count {
                    ui.text(format!("{count} 人已读")).text_sm().muted();
                }
                for (i, picture) in a.images.iter().take(DISPLAY_IMAGES_PER_NOTICE).enumerate() {
                    images.show(ui, picture, &format!("公告配图 {}", i + 1), demo);
                }
                if a.images.len() > DISPLAY_IMAGES_PER_NOTICE {
                    ui.text("还有配图，未在此页展开").text_sm().muted();
                }
                ui.row().gap(6).children(|ui| {
                    if ui.button("复制正文").small().clicked() {
                        ui.copy_text(&a.text);
                    }
                    if can_write && !a.fid.is_empty() {
                        if ui
                            .button("编辑")
                            .small()
                            .disabled(!a.images.is_empty())
                            .tooltip("暂只支持编辑纯文本公告")
                            .clicked()
                        {
                            b.draft = Some(Draft::from_announcement(a));
                        }
                        if ui.button("删除").small().clicked() {
                            b.confirm = Some(Change::Delete(a.fid.clone()));
                        }
                    }
                });
            }
        });
    });
}
