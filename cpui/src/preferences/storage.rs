//! CPUI 偏好存储：读写共享的 `ica_native.toml` 中 `[cpui.demo]` / `[cpui.bridge]` 段。
//!
//! 正常保存只经 `ConfigStore` 原子写回整份配置；旧版 JSON 仅在对应 TOML 段缺失时
//! 读取一次并迁移写回，之后不再读取或写入。配置缺失/损坏/外部修改时给出警告，
//! 当前运行态偏好保持不变，保存失败不会覆盖原文件。

use crate::preferences::{Chat, Settings, SettingsExt};
use cpui::Ui;
use ica_config::{ConfigStore, IcaCfg};
use std::{
    env, fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

/// 偏好序列化上限；下载目录等自由文本超长时宁可拒绝保存，也不写出异常大的配置段。
const MAX_BYTES: usize = 16_384;
const EXTERNAL_CHANGED: &str = "配置文件已在外部修改，请重启后再保存";
const SAVE_FAILED: &str = "偏好保存失败，仅本次生效，请检查权限后重试";
const READ_FAILED: &str = "无法读取配置文件，偏好保存失败";
const WARN_MISSING_CONFIG: &str = "未找到配置文件，偏好仅本次运行生效";
const WARN_BROKEN_CONFIG: &str = "配置文件损坏或无法解析，已保留原文件，偏好仅本次运行生效";
const WARN_INVALID_CONFIG: &str = "配置校验失败，偏好仅本次运行生效";
const WARN_NO_CONFIG: &str = "无法定位配置文件，偏好仅本次运行生效";
const WARN_MIGRATION: &str = "旧版偏好写回配置失败，请稍后重试保存";

#[derive(Default)]
pub struct Store {
    /// 共享配置存储；配置缺失或旧 JSON 损坏时保持为 None，仅本次运行生效。
    config: Option<ConfigStore>,
    /// 旧版 CPUI JSON 偏好目录；保存时也需判定另一模式是否仍有待迁移 JSON。
    legacy_dir: Option<PathBuf>,
    /// 连接模式（bridge）还是演示/离线模式（demo）。
    connected: bool,
    /// 最近一次确认落盘或加载时的磁盘源文本，用于外部修改检查。
    source: Option<String>,
    /// 已持久化的该模式偏好；旧顶层字段回退没有落盘段时为 None。
    previous: Option<Settings>,
    observed: Settings,
    pub warning: Option<&'static str>,
}

/// 旧版 CPUI JSON 偏好目录；仅迁移阶段读取。
pub fn legacy_directory() -> Option<PathBuf> {
    let path = |name: &str| {
        env::var_os(name)
            .filter(|value| !value.is_empty())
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

/// 与宿主一致的默认配置路径：环境变量优先，其次工作目录的 `ica_native.toml`。
pub fn default_config_path() -> PathBuf {
    env::var_os(ica_config::CFG_ENV_VAR)
        .filter(|path| !path.is_empty())
        .map_or_else(
            || PathBuf::from(ica_config::DEFAULT_CFG_PATH),
            PathBuf::from,
        )
}

/// 离线演示、只读模式按默认配置路径读取 `[cpui.demo]`；缺失或损坏时仅本次生效。
pub fn load(chat: &mut Chat, connected: bool) {
    bind_paths(
        chat,
        Some(default_config_path()),
        legacy_directory(),
        connected,
    );
}

/// 连接模式使用启动时一次性读取并校验的共享配置与源文本。
pub fn load_connected(chat: &mut Chat, store: ConfigStore, source: String, connected: bool) {
    bind_loaded(
        chat,
        Some(store),
        Some(source),
        legacy_directory(),
        connected,
    );
}

/// 测试注入入口：`dir` 作为配置目录（写入 `ica_native.toml`），同时作为旧 JSON 目录。
#[cfg(test)]
pub fn bind(chat: &mut Chat, dir: Option<PathBuf>, connected: bool) {
    let Some(dir) = dir else {
        bind_memory(chat, connected, None, Some(WARN_NO_CONFIG));
        return;
    };
    let path = dir.join(ica_config::DEFAULT_CFG_PATH);
    bind_paths(chat, Some(path), Some(dir), connected);
}

fn bind_paths(
    chat: &mut Chat,
    path: Option<PathBuf>,
    legacy_dir: Option<PathBuf>,
    connected: bool,
) {
    let Some(path) = path else {
        bind_memory(chat, connected, legacy_dir, Some(WARN_NO_CONFIG));
        return;
    };
    let source = match fs::read_to_string(&path) {
        Ok(source) => source,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            bind_memory(chat, connected, legacy_dir, Some(WARN_MISSING_CONFIG));
            return;
        }
        Err(_) => {
            bind_memory(chat, connected, legacy_dir, Some(READ_FAILED));
            return;
        }
    };
    let Ok(cfg) = toml::from_str::<IcaCfg>(&source) else {
        bind_memory(chat, connected, legacy_dir, Some(WARN_BROKEN_CONFIG));
        return;
    };
    if crate::bridge::config::validate_cfg(&cfg).is_err() {
        bind_memory(chat, connected, legacy_dir, Some(WARN_INVALID_CONFIG));
        return;
    }
    let store = ConfigStore::from_config(cfg, path);
    bind_loaded(chat, Some(store), Some(source), legacy_dir, connected);
}

/// 配置不可写时的降级路径：若旧 JSON 还在就按旧策略读入运行态，但绝不写盘。
fn bind_memory(
    chat: &mut Chat,
    connected: bool,
    legacy_dir: Option<PathBuf>,
    warning: Option<&'static str>,
) {
    let mut store = Store {
        connected,
        warning,
        legacy_dir: legacy_dir.clone(),
        ..Store::default()
    };
    let legacy = legacy_path(legacy_dir.as_deref(), connected);
    let result = match legacy.as_deref() {
        Some(path) => read_legacy(path),
        None => Ok(None),
    };
    match result {
        Ok(Some(legacy)) => {
            let mut settings = legacy.settings;
            settings.normalize();
            settings.apply(chat);
            chat.preferences.apply_display = true;
        }
        Ok(None) => {}
        Err(error) => {
            // 旧偏好不可读时沿用保守策略：禁用头像与聊天图片自动请求。
            conservative(chat, connected);
            store.warning = Some(error);
        }
    }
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

fn legacy_path(dir: Option<&Path>, connected: bool) -> Option<PathBuf> {
    dir.map(|d| {
        d.join(if connected {
            "bridge.json"
        } else {
            "demo.json"
        })
    })
}

fn bind_loaded(
    chat: &mut Chat,
    config: Option<ConfigStore>,
    source: Option<String>,
    legacy_dir: Option<PathBuf>,
    connected: bool,
) {
    let mut store = Store {
        connected,
        legacy_dir: legacy_dir.clone(),
        ..Store::default()
    };
    let Some(config) = config else {
        bind_memory(chat, connected, legacy_dir, Some(WARN_NO_CONFIG));
        return;
    };
    let cfg = config.snapshot();
    chat.preferences.config_lang = cfg.lang.clone();
    if let Some(source) = &source {
        chat.preferences.window_geometry = crate::bridge::config::window_geometry(source);
    }
    let source_text = source.as_deref().unwrap_or_default();
    let mut apply_display = false;
    if let Some(mut settings) = cfg.cpui.get(connected).cloned() {
        // 显式 [cpui.<mode>] 段始终优先：不读旧 JSON；但缺 relation_network 字段时
        // 继承旧 ui_setting 中显式写出的自定义值，避免保存时被默认结构体覆盖。
        ica_config::cpui::inherit_legacy_relation_network(
            &mut settings,
            ica_config::cpui::cpui_section_has_relation_network(source_text, connected),
            &cfg,
            source_text,
        );
        settings.apply(chat);
        apply_display = true;
        store.config = Some(config);
        store.source = source;
        store.previous = Some(settings);
    } else {
        let legacy = legacy_path(legacy_dir.as_deref(), connected);
        let result = match legacy.as_deref() {
            Some(path) => read_legacy(path),
            None => Ok(None),
        };
        match result {
            Ok(Some(legacy)) => {
                let mut settings = legacy.settings;
                ica_config::cpui::inherit_legacy_relation_network(
                    &mut settings,
                    legacy.relation_network_explicit,
                    &cfg,
                    source_text,
                );
                settings.normalize();
                settings.apply(chat);
                apply_display = true;
                // 迁移写回只新增 [cpui.<mode>] 段，不改动用户原有顶层字段。
                let mut updated = cfg;
                updated.cpui.set(connected, settings.clone());
                if let Ok(new_source) = commit_config(&config, source.as_deref(), updated) {
                    store.config = Some(config);
                    store.source = Some(new_source);
                    store.previous = Some(settings);
                } else {
                    // 写回失败仍可在后续保存时重试，不覆盖原文件。
                    store.config = Some(config);
                    store.source = source;
                    store.warning = Some(WARN_MIGRATION);
                }
            }
            Ok(None) => {
                let settings = ica_config::cpui::settings_from_source(&cfg, source_text);
                let display_changed = settings.display != chat.preferences.display;
                settings.apply(chat);
                apply_display = display_changed;
                store.config = Some(config);
                store.source = source;
                // 尚未落盘 [cpui.<mode>]：首次保存（含未改动直接点完成）即接管。
                store.previous = None;
            }
            Err(error) => {
                conservative(chat, connected);
                store.warning = Some(error);
            }
        }
    }
    chat.preferences.apply_display |= apply_display;
    store.observed = Settings::current(chat);
    chat.preferences.store = store;
}

/// 读入的旧版 JSON 偏好及其中 relation_network 是否显式给出的存在性信息。
struct Legacy {
    settings: Settings,
    relation_network_explicit: bool,
}

fn read_legacy(path: &Path) -> Result<Option<Legacy>, &'static str> {
    const FAILED: &str = "无法读取偏好文件，请检查目录权限";
    const INVALID: &str = "偏好文件损坏或版本不兼容，已保留原文件";
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(FAILED),
    };
    // 设置只有几个固定选项，异常的大文件不应拖垮启动或迁移。
    let mut bytes = Vec::new();
    file.take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| FAILED)?;
    if bytes.len() > MAX_BYTES {
        return Err(INVALID);
    }
    let value: serde_json::Value = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
    let relation_network_explicit = value.get("relation_network").is_some();
    let settings: Settings = serde_json::from_value(value).map_err(|_| INVALID)?;
    Ok(Some(Legacy {
        settings,
        relation_network_explicit,
    }))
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
        // 另一模式尚未显式保存时，先迁移判定它自己的旧 JSON，再把当前旧顶层字段映射
        // 固化，最后同步本次模式的新值到旧字段，避免两个 CPUI 模式的独立偏好通过共享
        // 旧字段互相污染，也避免预填段让另一模式的旧 JSON 迁移或损坏告警被永久跳过。
        let other = !self.connected;
        if updated.cpui.get(other).is_none() {
            let source_text = self.source.as_deref().unwrap_or_default();
            let other_legacy = legacy_path(self.legacy_dir.as_deref(), other);
            let result = match other_legacy.as_deref() {
                Some(path) => read_legacy(path),
                None => Ok(None),
            };
            match result {
                Ok(Some(legacy)) => {
                    let mut settings = legacy.settings;
                    ica_config::cpui::inherit_legacy_relation_network(
                        &mut settings,
                        legacy.relation_network_explicit,
                        &updated,
                        source_text,
                    );
                    settings.normalize();
                    updated.cpui.set(other, settings);
                }
                Ok(None) => {
                    let legacy = ica_config::cpui::settings_from_source(&updated, source_text);
                    updated.cpui.set(other, legacy);
                }
                Err(_) => {
                    // 另一模式旧 JSON 损坏：不伪造已迁移段，留给该模式启动时告警并启用保守限制。
                }
            }
        }
        updated.cpui.set(self.connected, settings.clone());
        ica_config::cpui::sync_legacy_fields(&mut updated, settings);
        let source = commit_config(config, self.source.as_deref(), updated)?;
        self.source = Some(source);
        Ok(())
    }
}
