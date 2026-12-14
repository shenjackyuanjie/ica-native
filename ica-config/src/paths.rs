//! 统一数据目录解析。
//!
//! CPUI 的长期运行数据都落在平台本地数据根 \`ica-native\` 下；这里只做纯路径推导，
//! 环境变量通过 [\`Environment\`] 注入，生产读进程环境，测试用临时映射。
//!
//! 优先级：\`ICA_NATIVE_DATA_DIR\` 总根 > 模块旧变量（\`ICA_CPUI_*\`，保持旧语义）>
//! 新默认根。显式总根或模块旧变量覆盖的模块不参与自动迁移且不写新根。

#[cfg(test)]
mod tests;

use std::{
    collections::HashMap,
    ffi::OsString,
    path::{Path, PathBuf},
};

/// 统一数据根环境变量：设置后所有模块都落在该根下，并关闭自动导入。
pub const DATA_DIR_ENV: &str = "ICA_NATIVE_DATA_DIR";
/// 默认下载输出目录（最高优先级的目录环境变量）。
pub const DOWNLOADS_DIR_ENV: &str = "ICA_NATIVE_DOWNLOADS_DIR";
/// 旧 CPUI 分组目录；快捷会话与群助手状态沿用其上一级。
pub const LEGACY_GROUPS_DIR_ENV: &str = "ICA_CPUI_GROUPS_DIR";
/// 旧 CPUI 锁定记录目录。
pub const LEGACY_LOCK_DIR_ENV: &str = "ICA_CPUI_LOCK_DIR";
/// 旧 CPUI 草稿目录。
pub const LEGACY_DRAFTS_DIR_ENV: &str = "ICA_CPUI_DRAFTS_DIR";
/// 旧 CPUI 偏好 JSON 目录；历史上也决定会话自动下载规则文件的位置。
pub const LEGACY_PREFERENCES_DIR_ENV: &str = "ICA_CPUI_PREFERENCES_DIR";
/// 旧 CPUI 历史库数据目录（其下 \`databases/<uin>.db\`）。
pub const LEGACY_DATA_DIR_ENV: &str = "ICA_CPUI_DATA_DIR";
/// 旧 CPUI 贴图目录。
pub const LEGACY_STICKERS_DIR_ENV: &str = "ICA_CPUI_STICKERS_DIR";
/// 旧 CPUI 下载输出目录。
pub const LEGACY_DOWNLOADS_DIR_ENV: &str = "ICA_CPUI_DOWNLOADS_DIR";
/// 一次性迁移完成标记所在目录（相对数据根）。
pub const MIGRATIONS_DIR: &str = ".migrations";

const DATA_ROOT_NAME: &str = "ica-native";
const LEGACY_ROOT_NAME: &str = "ica-cpui";

/// 编译目标平台；显式参数便于在任一平台测试各平台规则。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Windows,
    Linux,
    MacOs,
    Other,
}

impl Platform {
    /// 当前运行平台。
    pub const fn current() -> Self {
        #[cfg(target_os = "windows")]
        {
            Self::Windows
        }
        #[cfg(target_os = "linux")]
        {
            Self::Linux
        }
        #[cfg(target_os = "macos")]
        {
            Self::MacOs
        }
        #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
        {
            Self::Other
        }
    }
}

/// 目录解析所需的环境读取能力。
pub trait Environment {
    /// 读取非空环境变量。
    fn var(&self, name: &str) -> Option<OsString>;
    /// 系统临时目录。
    fn temp_dir(&self) -> PathBuf;
}

/// 生产环境：读取真实进程环境。
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemEnv;

impl Environment for SystemEnv {
    fn var(&self, name: &str) -> Option<OsString> {
        std::env::var_os(name).filter(|value| !value.is_empty())
    }

    fn temp_dir(&self) -> PathBuf {
        std::env::temp_dir()
    }
}

/// 可注入的内存环境，供测试固定变量与临时目录，不触碰真实用户目录。
#[derive(Debug, Clone, Default)]
pub struct MapEnv {
    vars: HashMap<String, String>,
    temp: PathBuf,
}

impl MapEnv {
    pub fn new(temp_dir: impl Into<PathBuf>) -> Self {
        Self {
            vars: HashMap::new(),
            temp: temp_dir.into(),
        }
    }

    pub fn with(mut self, key: &str, value: impl Into<String>) -> Self {
        self.vars.insert(key.to_owned(), value.into());
        self
    }
}

impl Environment for MapEnv {
    fn var(&self, name: &str) -> Option<OsString> {
        self.vars
            .get(name)
            .filter(|value| !value.is_empty())
            .map(OsString::from)
    }

    fn temp_dir(&self) -> PathBuf {
        self.temp.clone()
    }
}

/// 数据根下可被旧模块变量显式覆盖的类别。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Component {
    Groups,
    Shortcuts,
    Assistant,
    Lock,
    RoomDownloads,
    Drafts,
    Databases,
    Stickers,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Overrides {
    groups: bool,
    lock: bool,
    drafts: bool,
    data: bool,
    stickers: bool,
    rules: bool,
}

/// 解析后的全部运行数据路径。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DataPaths {
    root: Option<PathBuf>,
    root_explicit: bool,
    groups_dir: Option<PathBuf>,
    state_dir: Option<PathBuf>,
    lock_dir: Option<PathBuf>,
    drafts_dir: Option<PathBuf>,
    data_dir: Option<PathBuf>,
    stickers_dir: Option<PathBuf>,
    room_downloads_file: Option<PathBuf>,
    downloads_dir: PathBuf,
    images_temp_dir: PathBuf,
    legacy_cpui_root: Option<PathBuf>,
    legacy_client_data_root: PathBuf,
    icalingua_stickers_dir: PathBuf,
    overrides: Overrides,
}

impl DataPaths {
    /// 读取当前进程环境与平台。
    pub fn current() -> Self {
        resolve(&SystemEnv, Platform::current())
    }

    /// 当前数据根；基础环境缺失且没有显式总根时为 \`None\`。
    pub fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    /// 数据根是否来自 \`ICA_NATIVE_DATA_DIR\` 显式指定。
    pub fn is_root_explicit(&self) -> bool {
        self.root_explicit
    }

    /// 分组本地覆盖目录。
    pub fn groups_dir(&self) -> Option<&Path> {
        self.groups_dir.as_deref()
    }

    /// 会话级状态目录：\`shortcuts.json\` 与 \`assistant.json\` 所在处。
    pub fn state_dir(&self) -> Option<&Path> {
        self.state_dir.as_deref()
    }

    /// 应用锁记录目录。
    pub fn lock_dir(&self) -> Option<&Path> {
        self.lock_dir.as_deref()
    }

    /// 草稿根目录。
    pub fn drafts_dir(&self) -> Option<&Path> {
        self.drafts_dir.as_deref()
    }

    /// 本地历史库根目录（其下 \`databases/<uin>.db\`）。
    pub fn data_dir(&self) -> Option<&Path> {
        self.data_dir.as_deref()
    }

    /// 本地贴图根目录。
    pub fn stickers_dir(&self) -> Option<&Path> {
        self.stickers_dir.as_deref()
    }

    /// 会话自动下载规则文件。
    pub fn room_downloads_file(&self) -> Option<&Path> {
        self.room_downloads_file.as_deref()
    }

    /// 默认下载输出目录。
    pub fn downloads_dir(&self) -> &Path {
        &self.downloads_dir
    }

    /// 系统图片查看器使用的临时副本目录。
    pub fn images_temp_dir(&self) -> &Path {
        &self.images_temp_dir
    }

    /// 旧 CPUI 数据根（\`ica-cpui\`），仅作为一次性迁移来源。
    pub fn legacy_cpui_root(&self) -> Option<&Path> {
        self.legacy_cpui_root.as_deref()
    }

    /// 旧版客户端的数据根（路径仍为 \`ica-native\`），仅用于贴图回退目录候选。
    pub fn legacy_client_data_root(&self) -> &Path {
        &self.legacy_client_data_root
    }

    /// Icalingua++ 共享贴图目录，仅用于迁移候选。
    pub fn icalingua_stickers_dir(&self) -> &Path {
        &self.icalingua_stickers_dir
    }

    /// 该类别是否被显式总根或旧模块变量覆盖，覆盖时不做自动导入。
    pub fn is_explicit(&self, component: Component) -> bool {
        if self.root_explicit {
            return true;
        }
        match component {
            Component::Groups | Component::Shortcuts | Component::Assistant => {
                self.overrides.groups
            }
            Component::Lock => self.overrides.lock,
            Component::RoomDownloads => self.overrides.rules,
            Component::Drafts => self.overrides.drafts,
            Component::Databases => self.overrides.data,
            Component::Stickers => self.overrides.stickers,
        }
    }
}

fn env_path(env: &dyn Environment, name: &str) -> Option<PathBuf> {
    env.var(name).map(PathBuf::from)
}

fn default_root(env: &dyn Environment, platform: Platform, temp: &Path) -> Option<PathBuf> {
    match platform {
        Platform::Windows => env_path(env, "LOCALAPPDATA").map(|base| base.join(DATA_ROOT_NAME)),
        Platform::Linux => env_path(env, "XDG_DATA_HOME")
            .or_else(|| env_path(env, "HOME").map(|home| home.join(".local/share")))
            .map(|base| base.join(DATA_ROOT_NAME)),
        Platform::MacOs => env_path(env, "HOME").map(|home| {
            home.join("Library/Application Support")
                .join(DATA_ROOT_NAME)
        }),
        Platform::Other => Some(temp.join(DATA_ROOT_NAME)),
    }
}

fn legacy_cpui_root(env: &dyn Environment, platform: Platform) -> Option<PathBuf> {
    match platform {
        Platform::Windows => env_path(env, "LOCALAPPDATA").map(|base| base.join(LEGACY_ROOT_NAME)),
        Platform::Linux | Platform::MacOs | Platform::Other => env_path(env, "XDG_DATA_HOME")
            .or_else(|| env_path(env, "HOME").map(|home| home.join(".local/share")))
            .map(|base| base.join(LEGACY_ROOT_NAME)),
    }
}

fn legacy_client_data_root(env: &dyn Environment, platform: Platform, temp: &Path) -> PathBuf {
    match platform {
        Platform::Windows => env_path(env, "APPDATA")
            .map(|base| base.join(DATA_ROOT_NAME))
            .unwrap_or_else(|| temp.join(DATA_ROOT_NAME)),
        Platform::Linux => env_path(env, "XDG_DATA_HOME")
            .or_else(|| env_path(env, "HOME").map(|home| home.join(".local/share")))
            .map(|base| base.join(DATA_ROOT_NAME))
            .unwrap_or_else(|| temp.join(DATA_ROOT_NAME)),
        Platform::MacOs => env_path(env, "HOME")
            .map(|home| {
                home.join("Library/Application Support")
                    .join(DATA_ROOT_NAME)
            })
            .unwrap_or_else(|| temp.join(DATA_ROOT_NAME)),
        Platform::Other => temp.join(DATA_ROOT_NAME),
    }
}

fn icalingua_stickers_dir(env: &dyn Environment, platform: Platform, temp: &Path) -> PathBuf {
    match platform {
        Platform::Windows => env_path(env, "APPDATA")
            .map(|base| base.join("icalingua").join("stickers"))
            .unwrap_or_else(|| temp.join("icalingua").join("stickers")),
        Platform::Linux => env_path(env, "XDG_CONFIG_HOME")
            .or_else(|| env_path(env, "HOME").map(|home| home.join(".config")))
            .map(|base| base.join("icalingua").join("stickers"))
            .unwrap_or_else(|| temp.join("icalingua").join("stickers")),
        Platform::MacOs => env_path(env, "HOME")
            .map(|home| home.join("Library/Application Support/icalingua/stickers"))
            .unwrap_or_else(|| temp.join("icalingua").join("stickers")),
        Platform::Other => temp.join("icalingua").join("stickers"),
    }
}

fn default_downloads_dir(env: &dyn Environment, platform: Platform, temp: &Path) -> PathBuf {
    match platform {
        Platform::Windows => env_path(env, "USERPROFILE")
            .map(|profile| profile.join("Downloads").join(DATA_ROOT_NAME))
            .unwrap_or_else(|| temp.join("ica-native-downloads")),
        Platform::Linux | Platform::MacOs | Platform::Other => temp.join("ica-native-downloads"),
    }
}

/// 按注入环境与平台解析全部路径。
pub fn resolve(env: &dyn Environment, platform: Platform) -> DataPaths {
    let temp = env.temp_dir();
    let legacy_cpui_root = legacy_cpui_root(env, platform);
    let legacy_client_data_root = legacy_client_data_root(env, platform, &temp);
    let icalingua_stickers_dir = icalingua_stickers_dir(env, platform, &temp);
    let downloads_dir = env_path(env, DOWNLOADS_DIR_ENV)
        .or_else(|| env_path(env, LEGACY_DOWNLOADS_DIR_ENV))
        .unwrap_or_else(|| default_downloads_dir(env, platform, &temp));
    let images_temp_dir = temp.join("ica-native-images");

    if let Some(root) = env_path(env, DATA_DIR_ENV) {
        return DataPaths {
            groups_dir: Some(root.join("groups")),
            state_dir: Some(root.clone()),
            lock_dir: Some(root.clone()),
            drafts_dir: Some(root.join("drafts")),
            data_dir: Some(root.join("data")),
            stickers_dir: Some(root.join("stickers")),
            room_downloads_file: Some(root.join("room_downloads.json")),
            root: Some(root),
            root_explicit: true,
            downloads_dir,
            images_temp_dir,
            legacy_cpui_root,
            legacy_client_data_root,
            icalingua_stickers_dir,
            overrides: Overrides::default(),
        };
    }

    let root = default_root(env, platform, &temp);
    let mut overrides = Overrides::default();

    let groups_override = env_path(env, LEGACY_GROUPS_DIR_ENV);
    let (groups_dir, state_dir) = if let Some(dir) = groups_override {
        overrides.groups = true;
        let parent = dir
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .map(Path::to_path_buf);
        (Some(dir), parent)
    } else {
        (root.as_ref().map(|root| root.join("groups")), root.clone())
    };

    let lock_dir = if let Some(dir) = env_path(env, LEGACY_LOCK_DIR_ENV) {
        overrides.lock = true;
        Some(dir)
    } else {
        root.clone()
    };
    let drafts_dir = if let Some(dir) = env_path(env, LEGACY_DRAFTS_DIR_ENV) {
        overrides.drafts = true;
        Some(dir)
    } else {
        root.as_ref().map(|root| root.join("drafts"))
    };
    let data_dir = if let Some(dir) = env_path(env, LEGACY_DATA_DIR_ENV) {
        overrides.data = true;
        Some(dir)
    } else {
        root.as_ref().map(|root| root.join("data"))
    };
    let stickers_dir = if let Some(dir) = env_path(env, LEGACY_STICKERS_DIR_ENV) {
        overrides.stickers = true;
        Some(dir)
    } else {
        root.as_ref().map(|root| root.join("stickers"))
    };
    let room_downloads_file = if let Some(dir) = env_path(env, LEGACY_PREFERENCES_DIR_ENV) {
        overrides.rules = true;
        Some(dir.join("room_downloads.json"))
    } else {
        root.as_ref().map(|root| root.join("room_downloads.json"))
    };

    DataPaths {
        root,
        root_explicit: false,
        groups_dir,
        state_dir,
        lock_dir,
        drafts_dir,
        data_dir,
        stickers_dir,
        room_downloads_file,
        downloads_dir,
        images_temp_dir,
        legacy_cpui_root,
        legacy_client_data_root,
        icalingua_stickers_dir,
        overrides,
    }
}
