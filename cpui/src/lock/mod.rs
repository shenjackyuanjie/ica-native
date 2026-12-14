//! 应用锁定：口令只以加盐哈希落盘，启动即锁，支持手动锁定与解锁。
//!
//! 锁定是界面访问屏障：数据仍由原模块管理，不宣称加密本地文件。

#[cfg(test)]
mod tests;
pub mod view;

pub use view::{screen, settings, shortcut};

use cpui::Window;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::hash_map::RandomState,
    env, fs,
    hash::{BuildHasher, Hasher},
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

/// 锁定记录文件名，位于 `ica-cpui` 状态目录下。
pub const FILE: &str = "lock.json";
/// 口令长度上限（字符），避免超长输入拖慢派生。
pub const MAX_PASSWORD_CHARS: usize = 128;
/// PBKDF2-HMAC-SHA256 迭代次数；只在设置与解锁时计算，不随帧运行。
#[cfg(not(test))]
pub const ITERATIONS: u32 = 120_000;
/// 测试构建沿用同一算法与记录格式，用较少轮数避免每条用例等待数秒。
#[cfg(test)]
pub const ITERATIONS: u32 = 4_096;
const RECORD_VERSION: u8 = 1;
const MAX_RECORD_BYTES: u64 = 4_096;
const SALT_BYTES: usize = 16;
const HASH_BYTES: usize = 32;
const BLOCK: usize = 64;

#[derive(Serialize, Deserialize)]
struct Record {
    version: u8,
    salt: String,
    hash: String,
    iterations: u32,
}

struct Verifier {
    salt: [u8; SALT_BYTES],
    hash: [u8; HASH_BYTES],
    iterations: u32,
}

#[derive(Default)]
struct SettingsDraft {
    current: String,
    next: String,
    confirm: String,
    error: Option<&'static str>,
}

/// 锁定状态与设置草稿；由 App 持有，不属于任何账号或聊天数据。
#[derive(Default)]
pub struct Lock {
    path: Option<PathBuf>,
    verifier: Option<Verifier>,
    locked: bool,
    unlock_input: String,
    unlock_error: Option<&'static str>,
    settings: Option<SettingsDraft>,
    /// 口令设置对话框属于发起它的窗口，其它窗口不重复绘制。
    settings_window: Option<Window>,
    /// 记录存在但损坏或无法读取：保持锁定并提示恢复，不能当作未设口令放行。
    damaged: bool,
    /// 锁定期间藏起的其它窗口，以及它们在锁定前是否可见。
    hidden: Vec<(Window, bool)>,
    /// 手动锁定后需要把主窗带到前台显示解锁页（可能原本藏在托盘）。
    reveal_main: bool,
}

fn default_dir() -> Option<PathBuf> {
    let path = |name: &str| {
        env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if let Some(dir) = path("ICA_CPUI_LOCK_DIR") {
        return Some(dir);
    }
    #[cfg(windows)]
    let base = path("LOCALAPPDATA")?;
    #[cfg(not(windows))]
    let base = path("XDG_DATA_HOME").or_else(|| path("HOME").map(|p| p.join(".local/share")))?;
    Some(base.join("ica-cpui"))
}

fn load_from(path: Option<&Path>) -> Result<Option<Verifier>, ()> {
    let Some(path) = path else {
        return Ok(None);
    };
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(()),
    };
    let mut bytes = Vec::new();
    file.take(MAX_RECORD_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| ())?;
    if bytes.len() as u64 > MAX_RECORD_BYTES {
        return Err(());
    }
    let record: Record = serde_json::from_slice(&bytes).map_err(|_| ())?;
    if record.version != RECORD_VERSION || record.iterations == 0 || record.iterations > 10_000_000
    {
        return Err(());
    }
    let salt: [u8; SALT_BYTES] = hex::decode(&record.salt)
        .ok()
        .and_then(|v| v.try_into().ok())
        .ok_or(())?;
    let hash: [u8; HASH_BYTES] = hex::decode(&record.hash)
        .ok()
        .and_then(|v| v.try_into().ok())
        .ok_or(())?;
    Ok(Some(Verifier {
        salt,
        hash,
        iterations: record.iterations,
    }))
}

fn temp_path(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .map_or_else(|| "lock.json".into(), |name| name.to_string_lossy());
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    path.with_file_name(format!(".{name}.tmp-{}-{stamp}", std::process::id()))
}

fn write_record(path: &Path, record: &Record) -> Result<(), &'static str> {
    const FAILED: &str = "无法保存锁定口令，请检查目录权限";
    let bytes = serde_json::to_vec_pretty(record).map_err(|_| FAILED)?;
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent).map_err(|_| FAILED)?;
    }
    let temp = temp_path(path);
    let stage = || -> std::io::Result<()> {
        let mut file = fs::File::create_new(&temp)?;
        file.write_all(&bytes)?;
        file.sync_all()
    };
    if stage().is_err() {
        let _ = fs::remove_file(&temp);
        return Err(FAILED);
    }
    if fs::rename(&temp, path).is_err() {
        let _ = fs::remove_file(&temp);
        return Err(FAILED);
    }
    Ok(())
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; HASH_BYTES] {
    let mut block = [0u8; BLOCK];
    if key.len() > BLOCK {
        block[..HASH_BYTES].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    let mut pad = [0u8; BLOCK];
    for (slot, byte) in pad.iter_mut().zip(block) {
        *slot = byte ^ 0x36;
    }
    inner.update(pad);
    inner.update(data);
    let inner = inner.finalize();
    for (slot, byte) in pad.iter_mut().zip(block) {
        *slot = byte ^ 0x5c;
    }
    let mut outer = Sha256::new();
    outer.update(pad);
    outer.update(inner);
    outer.finalize().into()
}

/// PBKDF2-HMAC-SHA256 派生单个 32 字节块。
fn derive(password: &[u8], salt: &[u8], iterations: u32) -> [u8; HASH_BYTES] {
    let mut message = Vec::with_capacity(salt.len() + 4);
    message.extend_from_slice(salt);
    message.extend_from_slice(&1u32.to_be_bytes());
    let mut current = hmac_sha256(password, &message);
    let mut output = current;
    for _ in 1..iterations {
        current = hmac_sha256(password, &current);
        for (slot, byte) in output.iter_mut().zip(current) {
            *slot ^= byte;
        }
    }
    output
}

fn random_salt() -> [u8; SALT_BYTES] {
    let mut seed = Sha256::new();
    seed.update(b"ica-cpui lock salt");
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    seed.update(now.to_le_bytes());
    seed.update(std::process::id().to_le_bytes());
    for round in 0..4u64 {
        let mut hasher = RandomState::new().build_hasher();
        hasher.write_u64(round);
        seed.update(hasher.finish().to_le_bytes());
    }
    let digest = seed.finalize();
    let mut salt = [0u8; SALT_BYTES];
    salt.copy_from_slice(&digest[..SALT_BYTES]);
    salt
}

fn same(a: &[u8; HASH_BYTES], b: &[u8; HASH_BYTES]) -> bool {
    a.iter()
        .zip(b)
        .fold(0u8, |diff, (left, right)| diff | (left ^ right))
        == 0
}

fn validate_password(password: &str) -> Result<(), &'static str> {
    if password.is_empty() {
        return Err("口令不能为空");
    }
    if password.chars().count() > MAX_PASSWORD_CHARS {
        return Err("口令过长，最多 128 个字符");
    }
    Ok(())
}

impl Lock {
    /// 启动时读取本机锁定记录；存在口令时立即进入锁定状态。
    pub fn load() -> Self {
        if cfg!(test) {
            return Self::default();
        }
        Self::bind(default_dir())
    }

    /// 绑定存储目录并读取其中的口令记录；目录为空时只保留内存状态。
    pub fn bind(dir: Option<PathBuf>) -> Self {
        let mut lock = Self {
            path: dir.map(|dir| dir.join(FILE)),
            ..Self::default()
        };
        match load_from(lock.path.as_deref()) {
            Ok(Some(verifier)) => {
                lock.verifier = Some(verifier);
                lock.locked = true;
            }
            Ok(None) => {}
            Err(()) => {
                // fail-closed：读不出口令记录时同样阻止进入，直到文件被修复或移除后重试。
                lock.verifier = None;
                lock.locked = true;
                lock.damaged = true;
            }
        }
        lock
    }

    pub fn is_locked(&self) -> bool {
        self.locked
    }

    pub fn is_damaged(&self) -> bool {
        self.damaged
    }

    pub fn has_password(&self) -> bool {
        self.verifier.is_some() || self.damaged
    }

    /// 记录所在路径，供恢复提示指出要修复或移除的文件。
    pub fn record_path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// 锁定记录损坏后的显式恢复：重新读取文件。修复为合法记录则回到口令解锁页，
    /// 移除记录则视为用户已清除口令；仍无法读取时继续保持锁定。
    pub fn retry_record(&mut self) -> bool {
        if !self.damaged {
            return true;
        }
        match load_from(self.path.as_deref()) {
            Ok(Some(verifier)) => {
                self.verifier = Some(verifier);
                self.damaged = false;
                self.locked = true;
                self.unlock_input.clear();
                self.unlock_error = None;
                true
            }
            Ok(None) => {
                self.verifier = None;
                self.damaged = false;
                self.locked = false;
                self.unlock_input.clear();
                self.unlock_error = None;
                true
            }
            Err(()) => {
                self.unlock_error = Some("锁定记录仍无法读取，请修复或删除后重试");
                false
            }
        }
    }

    /// 校验口令；比较完整派生结果且不提前返回。
    pub fn verify(&self, password: &str) -> bool {
        let Some(verifier) = &self.verifier else {
            return false;
        };
        let derived = derive(password.as_bytes(), &verifier.salt, verifier.iterations);
        same(&verifier.hash, &derived)
    }

    /// 设置或替换口令。只有新记录写盘成功才更新内存状态。
    pub fn set_password(&mut self, password: &str) -> Result<(), &'static str> {
        validate_password(password)?;
        let Some(path) = self.path.clone() else {
            return Err("无法定位锁定口令存储目录");
        };
        let salt = random_salt();
        let hash = derive(password.as_bytes(), &salt, ITERATIONS);
        let record = Record {
            version: RECORD_VERSION,
            salt: hex::encode(salt),
            hash: hex::encode(hash),
            iterations: ITERATIONS,
        };
        write_record(&path, &record)?;
        self.verifier = Some(Verifier {
            salt,
            hash,
            iterations: ITERATIONS,
        });
        Ok(())
    }

    /// 移除锁定口令并删除本机记录；失败时保留原状态。
    pub fn remove_password(&mut self) -> Result<(), &'static str> {
        let Some(path) = &self.path else {
            return Err("无法定位锁定口令存储目录");
        };
        match fs::remove_file(path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err("无法移除锁定口令文件，请检查目录权限"),
        }
        self.verifier = None;
        self.locked = false;
        self.unlock_input.clear();
        self.unlock_error = None;
        Ok(())
    }

    /// 手动锁定：只有已设置口令时生效。
    pub fn lock_now(&mut self) {
        if self.verifier.is_none() {
            return;
        }
        self.locked = true;
        self.unlock_input.clear();
        self.unlock_error = None;
        self.settings = None;
        self.settings_window = None;
        self.reveal_main = true;
    }

    /// 尝试解锁；失败时保留锁定并给出提示。
    pub fn unlock(&mut self, password: &str) -> bool {
        if self.damaged {
            self.unlock_error = Some("锁定记录无法读取，无法校验口令");
            self.unlock_input.clear();
            return false;
        }
        let ok = self.verify(password);
        if ok {
            self.locked = false;
            self.unlock_error = None;
        } else {
            self.unlock_error = Some("解锁失败：口令不正确");
        }
        self.unlock_input.clear();
        ok
    }

    /// 锁定期间隐藏主窗之外的窗口并记住各自原来的可见性；解锁时只恢复原本可见且仍打开的。
    pub fn sync_windows(&mut self, app: &mut cpui::AppControl<'_>) {
        if self.locked {
            if std::mem::take(&mut self.reveal_main) && app.windows().contains(&Window::MAIN) {
                app.show_window(Window::MAIN);
                app.focus_window(Window::MAIN);
            }
            let open = app.windows().to_vec();
            for window in open {
                if window == Window::MAIN || self.hidden.iter().any(|(hidden, _)| *hidden == window)
                {
                    continue;
                }
                let was_visible = app.is_window_visible(window);
                app.hide_window(window);
                self.hidden.push((window, was_visible));
            }
        } else if !self.hidden.is_empty() {
            for (window, was_visible) in std::mem::take(&mut self.hidden) {
                if was_visible && app.windows().contains(&window) {
                    app.show_window(window);
                }
            }
        }
    }
}
