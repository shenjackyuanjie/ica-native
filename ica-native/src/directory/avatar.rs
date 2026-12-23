//! 资料卡头像的大图和另存共用经过校验的原图来源。
use std::{io::Cursor, path::PathBuf};

use cpui::{FileDialog, FileDialogOutcome, Ui};

use super::{Key, demo, images};
use crate::{media::viewer, model::Chat};

#[derive(Default)]
pub struct Avatar {
    dialog: bool,
    work: Option<(images::Job<Vec<u8>>, Intent)>,
}

enum Intent {
    View,
    Save(PathBuf),
}

impl Avatar {
    pub fn controls(&mut self, ui: &mut Ui<'_>, chat: &Chat, key: Key, group: bool) {
        let id = ("directory-avatar-save", key);
        if self.dialog {
            match ui.file_dialog_outcome(id) {
                Some(FileDialogOutcome::Chosen(paths)) => {
                    self.dialog = false;
                    if let Some(path) = paths.first() {
                        self.start(ui, chat, key, group, Intent::Save(path.clone()));
                    }
                }
                Some(FileDialogOutcome::Cancelled | FileDialogOutcome::Unavailable) => {
                    self.dialog = false;
                }
                Some(_) | None => {}
            }
        }
        if let Some((job, _)) = &mut self.work
            && let Some(result) = job.poll()
        {
            let (_, intent) = self.work.take().unwrap();
            report(ui, result.and_then(|bytes| finish(intent, &bytes)));
        }
        let disabled = self.dialog || self.work.is_some();
        if ui
            .button("查看头像大图")
            .small()
            .ghost()
            .disabled(disabled)
            .clicked()
        {
            self.start(ui, chat, key, group, Intent::View);
        }
        if ui
            .button(if group { "存头像" } else { "保存头像" })
            .small()
            .ghost()
            .disabled(disabled)
            .clicked()
        {
            let name = if group {
                format!("group-{}.png", key.remote.unsigned_abs())
            } else {
                let remote = if chat.is_demo() {
                    demo::member_id(key.remote)
                } else {
                    key.remote
                };
                format!("avatar-{remote}.png")
            };
            self.dialog = true;
            let dialog = FileDialog::save_file()
                .title(if group {
                    "保存群头像"
                } else {
                    "保存好友头像"
                })
                .file_name(name);
            ui.show_file_dialog(
                id,
                if chat.is_demo() {
                    dialog.filter("PNG 图片", &["png"])
                } else {
                    dialog
                },
            );
        }
        if self.work.is_some() {
            ui.text("正在加载头像大图…").text_sm().muted();
        }
    }

    fn start(&mut self, ui: &mut Ui<'_>, chat: &Chat, key: Key, group: bool, intent: Intent) {
        let result = if chat.is_demo() {
            match intent {
                Intent::View => {
                    demo_png(key.remote, group).and_then(|bytes| finish(Intent::View, &bytes))
                }
                Intent::Save(path) => {
                    demo::save_avatar(&path, key.remote, group).map(|()| "已保存本地演示头像")
                }
            }
        } else {
            let target = key.index(chat).and_then(|index| chat.rooms.get(index));
            if !target.is_some_and(|room| {
                room.group == group
                    && chat
                        .bridge
                        .as_ref()
                        .is_none_or(|bridge| bridge.can_dispatch(room))
            }) {
                report(ui, Err("账号或会话不可用"));
                return;
            }
            let job = images::avatar(key.remote, group)
                .ok_or("头像身份无效")
                .and_then(|url| {
                    images::load(url, ui.waker(), |bytes| {
                        viewer::bounded_decode(&bytes, 8192, 16_777_216)
                            .ok_or("头像格式不受支持或尺寸过大")?;
                        Ok(bytes)
                    })
                });
            match job {
                Ok(job) => {
                    self.work = Some((job, intent));
                    return;
                }
                Err(error) => Err(error),
            }
        };
        report(ui, result);
    }
}

fn report(ui: &mut Ui<'_>, result: Result<&'static str, &'static str>) {
    match result {
        Ok(message) => {
            ui.toast(message).success();
        }
        Err(error) => {
            ui.toast(error).warning();
        }
    }
}

fn finish(intent: Intent, bytes: &[u8]) -> Result<&'static str, &'static str> {
    match intent {
        Intent::View => {
            open_preview(bytes)?;
            Ok("已交给系统图片查看器")
        }
        Intent::Save(path) => {
            std::fs::write(path, bytes).map_err(|_| "保存头像失败，请检查文件权限")?;
            Ok("已保存头像")
        }
    }
}

#[cfg(not(test))]
fn open_preview(bytes: &[u8]) -> Result<(), &'static str> {
    viewer::open_in_system_viewer(bytes)
}

#[cfg(test)]
fn open_preview(bytes: &[u8]) -> Result<(), &'static str> {
    // 离屏测试只替换启动系统应用的边界，不读取用户目录、不打开本机窗口。
    viewer::decode(bytes).map(|_| ()).ok_or("头像无法解码")
}

fn demo_png(remote: i64, group: bool) -> Result<Vec<u8>, &'static str> {
    let id = if group {
        remote
    } else {
        demo::member_id(remote)
    };
    let bitmap = crate::app::demo::avatar(id, group).ok_or("此联系人没有内置演示头像")?;
    let (width, height) = bitmap.size();
    let image = image::RgbaImage::from_raw(width, height, bitmap.rgba().to_vec())
        .ok_or("演示头像格式无效")?;
    let mut bytes = Cursor::new(Vec::new());
    image
        .write_to(&mut bytes, image::ImageFormat::Png)
        .map_err(|_| "无法解码演示头像")?;
    Ok(bytes.into_inner())
}
