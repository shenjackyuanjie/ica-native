//! CPUI 偏好存储：在共享的 `ica_native.toml` 中保存模式偏好和独立查看器几何。
//!
//! 模式偏好沿用现有规范化保存，查看器自动保存只修改 `[cpui.viewer]`。配置缺失、损坏
//! 或外部修改时保留当前运行态，保存失败不会覆盖原文件。

use crate::preferences::{Chat, Settings, SettingsExt};
use cpui::Ui;
use ica_config::{ConfigStore, IcaCfg, cpui::ViewerWindow};
use std::{fs, io, path::PathBuf};

/// 偏好序列化上限；下载目录等自由文本超长时宁可拒绝保存，也不写出异常大的配置段。
const MAX_BYTES: usize = 16_384;
const EXTERNAL_CHANGED: &str = "配置文件已在外部修改，请重启后再保存";
const SAVE_FAILED: &str = "偏好保存失败，仅本次生效，请检查权限后重试";
const READ_FAILED: &str = "无法读取配置文件，偏好保存失败";
const WARN_MISSING_CONFIG: &str = "未找到配置文件，偏好仅本次运行生效";
const WARN_BROKEN_CONFIG: &str = "配置文件损坏或无法解析，已保留原文件，偏好仅本次运行生效";
const WARN_INVALID_CONFIG: &str = "配置校验失败，偏好仅本次运行生效";
const WARN_NO_CONFIG: &str = "无法定位配置文件，偏好仅本次运行生效";

#[derive(Default)]
pub struct Store {
    /// 共享配置存储；配置缺失或不可用时保持为 None，偏好仅本次运行生效。
    config: Option<ConfigStore>,
    /// 连接模式（bridge）还是演示/离线模式（demo）。
    connected: bool,
    /// 最近一次确认落盘或加载时的磁盘源文本，用于外部修改检查。
    source: Option<String>,
    /// 已持久化的该模式偏好；`[cpui.<mode>]` 尚未保存时为 None。
    previous: Option<Settings>,
    observed: Settings,
    /// 仍在内存中生效的看图窗口几何；配置缺失或保存失败时也供同进程重开使用。
    viewer: Option<ViewerWindow>,
    /// 最近一次确认落盘的看图窗口几何；失败时不前移，下次关闭可重试。
    persisted_viewer: Option<ViewerWindow>,
    pub warning: Option<&'static str>,
}

pub fn connected_config_path(store: &Store) -> Option<&std::path::Path> {
    if !store.connected {
        return None;
    }
    store
        .config
        .as_ref()
        .map(|config| config.paths().config_file())
}

/// 离线演示、只读模式按启动时选定的配置读取 `[cpui.demo]`；缺失或损坏时仅本次生效。
pub fn load(chat: &mut Chat, path: PathBuf) {
    bind_paths(chat, path, false);
}

/// 连接模式使用启动时一次性读取并校验的共享配置与源文本。
pub fn load_connected(chat: &mut Chat, store: ConfigStore, source: String, connected: bool) {
    bind_loaded(chat, Some(store), Some(source), connected);
}

/// 测试注入入口：`dir` 作为配置目录（读写其中的 `ica_native.toml`）。
#[cfg(test)]
pub fn bind(chat: &mut Chat, dir: Option<PathBuf>, connected: bool) {
    match dir {
        Some(dir) => bind_paths(chat, dir.join(ica_config::DEFAULT_CFG_PATH), connected),
        None => bind_memory(chat, connected, Some(WARN_NO_CONFIG)),
    }
}

fn bind_paths(chat: &mut Chat, path: PathBuf, connected: bool) {
    let source = match fs::read_to_string(&path) {
        Ok(source) => source,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            bind_memory(chat, connected, Some(WARN_MISSING_CONFIG));
            return;
        }
        Err(_) => {
            bind_memory(chat, connected, Some(READ_FAILED));
            return;
        }
    };
    let Ok((migrated, _)) = ica_config::cpui::migrate_theme_source(&source) else {
        bind_memory(chat, connected, Some(WARN_BROKEN_CONFIG));
        return;
    };
    let Ok(cfg) = toml::from_str::<IcaCfg>(&migrated) else {
        bind_memory(chat, connected, Some(WARN_BROKEN_CONFIG));
        return;
    };
    let source = if migrated != source {
        if fs::write(&path, &migrated).is_err() {
            bind_memory(chat, connected, Some(SAVE_FAILED));
            return;
        }
        migrated
    } else {
        source
    };
    if crate::bridge::config::validate_cfg(&cfg).is_err() {
        bind_memory(chat, connected, Some(WARN_INVALID_CONFIG));
        return;
    }
    let store = ConfigStore::from_config(cfg, path);
    bind_loaded(chat, Some(store), Some(source), connected);
}

/// 配置不可用时的降级路径：不写盘，连接模式关闭头像与聊天图片自动请求。
fn bind_memory(chat: &mut Chat, connected: bool, warning: Option<&'static str>) {
    let mut store = Store {
        connected,
        warning,
        ..Store::default()
    };
    conservative(chat, connected);
    chat.viewer.restore_window(None);
    store.observed = Settings::current(chat);
    chat.preferences.store = store;
}

fn conservative(chat: &mut Chat, connected: bool) {
    if connected && let Some(bridge) = &chat.bridge {
        bridge.avatars.set_enabled(false);
        chat.preferences.hide_avatars = true;
        chat.preferences.reading.manual_images = true;
    }
}

fn bind_loaded(
    chat: &mut Chat,
    config: Option<ConfigStore>,
    source: Option<String>,
    connected: bool,
) {
    let Some(config) = config else {
        bind_memory(chat, connected, Some(WARN_NO_CONFIG));
        return;
    };
    let cfg = config.snapshot();
    let viewer = cfg.cpui.viewer;
    chat.preferences.config_lang = cfg.lang.clone();
    if let Some(source) = &source {
        chat.preferences.window_geometry = crate::bridge::config::window_geometry(source);
    }
    let mut saved = cfg.cpui.get(connected).cloned();
    if let Some(settings) = &mut saved {
        settings.keep_chat_list_search_on_open = cfg.keep_chat_list_search_on_open;
    }
    let mut settings = saved.clone().unwrap_or_default();
    settings.keep_chat_list_search_on_open = cfg.keep_chat_list_search_on_open;
    let display_changed = settings.display != chat.preferences.display;
    settings.apply(chat);
    chat.viewer.restore_window(viewer);
    let mut store = Store {
        config: Some(config),
        connected,
        source,
        previous: saved.clone(),
        viewer,
        persisted_viewer: viewer,
        ..Store::default()
    };
    chat.preferences.apply_display |= saved.is_some() || display_changed;
    store.observed = Settings::current(chat);
    chat.preferences.store = store;
}

/// 确认磁盘仍是读取或上次写入的同一份内容后，经 ConfigStore 原子写回整份配置。
fn commit_config(
    config: &ConfigStore,
    expected: Option<&str>,
    updated: IcaCfg,
) -> Result<String, &'static str> {
    let path = config.paths().config_file();
    if let Some(expected) = expected {
        let current = fs::read_to_string(path).map_err(|_| READ_FAILED)?;
        if current != expected {
            return Err(EXTERNAL_CHANGED);
        }
    }
    let text = toml::to_string_pretty(&updated).map_err(|_| SAVE_FAILED)?;
    let staging = ConfigStore::from_config(updated.clone(), path);
    staging.save().map_err(|_| SAVE_FAILED)?;
    config.update(|current| *current = updated);
    Ok(text)
}

impl Store {
    pub fn sync(&mut self, ui: &mut Ui<'_>, current: Settings) {
        if self.config.is_some() && self.observed != current {
            self.save(ui, current);
        }
    }

    /// 记住独立看图窗口的正常尺寸与最大化状态。文件缺失、不可用或原子写失败时，
    /// 内存值仍更新以便同进程重开；返回值区分是否已落盘，失败留待下次关闭重试。
    pub fn save_viewer_window(&mut self, geometry: ViewerWindow) -> Result<bool, &'static str> {
        self.viewer = Some(geometry);
        let Some(config) = self.config.clone() else {
            return Ok(false);
        };
        if self.persisted_viewer == Some(geometry) {
            return Ok(true);
        }
        let expected = self.source.as_deref().ok_or(READ_FAILED)?;
        // 自动记忆窗口不能顺带删除与查看器无关的字段或更改主窗几何。
        let mut table = expected.parse::<toml::Table>().map_err(|_| READ_FAILED)?;
        let cpui = table
            .entry("cpui")
            .or_insert_with(|| toml::Value::Table(toml::Table::new()))
            .as_table_mut()
            .ok_or(READ_FAILED)?;
        cpui.insert(
            "viewer".into(),
            toml::Value::try_from(geometry).map_err(|_| SAVE_FAILED)?,
        );
        let source = toml::to_string_pretty(&table).map_err(|_| SAVE_FAILED)?;
        let path = config.paths().config_file();
        if fs::read_to_string(path).map_err(|_| READ_FAILED)? != expected {
            return Err(EXTERNAL_CHANGED);
        }
        super::config_editor::save_to(path, &source).map_err(|_| SAVE_FAILED)?;
        config.update(|current| current.cpui.viewer = Some(geometry));
        self.source = Some(source);
        self.persisted_viewer = Some(geometry);
        Ok(true)
    }

    pub fn save(&mut self, ui: &mut Ui<'_>, current: Settings) {
        // 保存失败后只在下一次编辑或再次点完成时重试，不随每帧重复写盘。
        if let Some(config) = self.config.clone() {
            self.observed = current;
            if self.previous.as_ref() == Some(&self.observed) {
                return;
            }
            let settings = self.observed.clone();
            match self.persist(&config, &settings) {
                Ok(()) => self.previous = Some(settings),
                Err(error) => {
                    ui.toast(error).warning();
                }
            }
        } else if self.warning.is_some() {
            self.observed = current;
            ui.toast("偏好仅本次运行生效").warning();
        }
    }

    fn persist(&mut self, config: &ConfigStore, settings: &Settings) -> Result<(), &'static str> {
        let encoded = toml::to_string_pretty(settings).map_err(|_| SAVE_FAILED)?;
        if encoded.len() > MAX_BYTES {
            return Err("下载目录路径过长，偏好未能保存");
        }
        let mut updated = config.snapshot();
        updated.keep_chat_list_search_on_open = settings.keep_chat_list_search_on_open;
        updated.cpui.set(self.connected, settings.clone());
        let source = commit_config(config, self.source.as_deref(), updated)?;
        self.source = Some(source);
        Ok(())
    }
}

impl super::Preferences {
    #[cfg(test)]
    pub fn viewer_window(&self) -> Option<ViewerWindow> {
        self.store.viewer
    }

    pub fn save_viewer_window(&mut self, geometry: ViewerWindow) -> Result<bool, &'static str> {
        self.store.save_viewer_window(geometry)
    }
}
