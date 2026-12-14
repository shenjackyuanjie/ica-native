//! 仅启动入口绑定存储；测试夹具和其他 Chat 实例默认只用内存。

use crate::preferences::{Chat, Settings};

/// 偏好文件上限；下载目录等自由文本超长时宁可拒绝保存，也不写出读不回的文件。
const MAX_BYTES: usize = 16_384;
use cpui::Ui;
use std::{
    env, fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

#[derive(Default)]
pub struct Store {
    path: Option<PathBuf>,
    previous: Option<Settings>,
    observed: Settings,
    pub warning: Option<&'static str>,
}

fn directory() -> Option<PathBuf> {
    let path = |name: &str| {
        env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if let Some(dir) = path("ICA_CPUI_PREFERENCES_DIR") {
        return Some(dir);
    }
    #[cfg(windows)]
    let base = path("LOCALAPPDATA")?;
    #[cfg(not(windows))]
    let base = path("XDG_DATA_HOME").or_else(|| path("HOME").map(|p| p.join(".local/share")))?;
    Some(base.join("ica-cpui").join("preferences"))
}

pub fn load(chat: &mut Chat, connected: bool) {
    bind(chat, directory(), connected);
}

pub fn bind(chat: &mut Chat, dir: Option<PathBuf>, connected: bool) {
    let path = dir.map(|d| {
        d.join(if connected {
            "bridge.json"
        } else {
            "demo.json"
        })
    });
    let mut store = Store::default();
    match path
        .as_deref()
        .ok_or("无法定位偏好目录，仅本次运行生效")
        .and_then(read)
    {
        Ok(settings) => {
            if let Some(loaded) = &settings {
                loaded.apply(chat);
                chat.preferences.apply_display = true;
            }
            store.path = path;
            store.previous = settings;
        }
        Err(error) => {
            // 偏好不可读时，保守禁用头像与聊天图片自动请求。
            if connected && let Some(bridge) = &chat.bridge {
                bridge.avatars.set_enabled(false);
                chat.preferences.hide_avatars = true;
                chat.preferences.reading.manual_images = true;
            }
            store.warning = Some(error);
        }
    }
    store.observed = Settings::current(chat);
    chat.preferences.store = store;
}

fn read(path: &Path) -> Result<Option<Settings>, &'static str> {
    const FAILED: &str = "无法读取偏好文件，请检查目录权限";
    const INVALID: &str = "偏好文件损坏或版本不兼容，已保留原文件";
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(FAILED),
    };
    // 设置只有几个固定选项，异常的大文件不应拖垮启动或保存。
    let mut bytes = Vec::new();
    file.take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| FAILED)?;
    if bytes.len() > MAX_BYTES {
        return Err(INVALID);
    }
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|_| INVALID)
}

impl Store {
    pub fn sync(&mut self, ui: &mut Ui<'_>, current: Settings) {
        if self.path.is_some() && self.observed != current {
            self.save(ui, current);
        }
    }

    pub fn save(&mut self, ui: &mut Ui<'_>, current: Settings) {
        // 保存失败后只在下一次编辑或再次点完成时重试，不随每帧重复写盘。
        if let Some(path) = &self.path {
            self.observed = current;
            if self.previous.as_ref() == Some(&self.observed) {
                return;
            }
            match replace(path, self.previous.as_ref(), &self.observed) {
                Ok(()) => self.previous = Some(self.observed.clone()),
                Err(error) => {
                    ui.toast(error).warning();
                }
            }
        } else if self.warning.is_some() {
            self.observed = current;
            ui.toast("偏好仅本次运行生效").warning();
        }
    }
}

fn replace(
    path: &Path,
    previous: Option<&Settings>,
    settings: &Settings,
) -> Result<(), &'static str> {
    const FAILED: &str = "偏好保存失败，仅本次生效，请检查权限后重试";
    let bytes = serde_json::to_vec_pretty(&settings).map_err(|_| FAILED)?;
    if bytes.len() > MAX_BYTES {
        return Err("下载目录路径过长，偏好未能保存");
    }
    fs::create_dir_all(path.parent().ok_or(FAILED)?).map_err(|_| FAILED)?;
    // 先完成同目录临时文件；其他实例修改或文件损坏时不覆盖旧内容。
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut file = fs::File::create_new(&tmp).map_err(|_| FAILED)?;
    let written = file.write_all(&bytes).and_then(|()| file.sync_all());
    drop(file);
    let result = written.map_err(|_| FAILED).and_then(|()| {
        if read(path)?.as_ref() != previous {
            return Err("偏好文件已在外部修改，请重启后再保存");
        }
        fs::rename(&tmp, path).map_err(|_| FAILED)
    });
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}
