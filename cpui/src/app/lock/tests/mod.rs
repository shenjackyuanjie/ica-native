//! 锁定口令派生、存储与界面流程回归。

use super::{FILE, Lock, derive};
use crate::App;
use cpui::{Key, Shortcut};
use cpui_test::{Harness, Role, Setup};
use std::{fs, path::PathBuf};

fn isolated(case: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../target")
        .join(format!("lock-{case}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

#[test]
fn migrated_lock_record_still_requires_unlocking_and_damaged_record_stays_fail_closed() {
    use ica_config::migration::migrate_with;
    use ica_config::paths::{MapEnv, Platform, resolve};

    let base = isolated("migration-valid");
    let local = base.join("local");
    let legacy_dir = local.join("ica-cpui");
    let new_dir = local.join("ica-native");
    fs::create_dir_all(&legacy_dir).unwrap();
    let env =
        MapEnv::new(base.join("temp")).with("LOCALAPPDATA", local.to_string_lossy().into_owned());
    let paths = resolve(&env, Platform::Windows);
    let mut source = Lock::bind(Some(legacy_dir.clone()));
    source.set_password("secret").unwrap();
    let raw = fs::read(legacy_dir.join(FILE)).unwrap();

    let report = migrate_with(&env, Platform::Windows, None);
    assert!(report.is_clean(), "{report:?}");
    assert_eq!(fs::read(new_dir.join(FILE)).unwrap(), raw);
    let mut migrated = Lock::bind(paths.lock_dir().map(PathBuf::from));
    assert!(migrated.is_locked() && migrated.has_password() && !migrated.is_damaged());
    assert!(migrated.verify("secret"));
    assert!(!migrated.unlock("wrong"));
    assert!(migrated.unlock("secret"));
    let _ = fs::remove_dir_all(&base);

    let base = isolated("migration-damaged");
    let local = base.join("local");
    let legacy_dir = local.join("ica-cpui");
    let new_dir = local.join("ica-native");
    fs::create_dir_all(&legacy_dir).unwrap();
    fs::write(legacy_dir.join(FILE), b"{broken-lock").unwrap();
    let env =
        MapEnv::new(base.join("temp")).with("LOCALAPPDATA", local.to_string_lossy().into_owned());
    let paths = resolve(&env, Platform::Windows);
    let report = migrate_with(&env, Platform::Windows, None);
    assert!(report.is_clean(), "{report:?}");
    assert_eq!(fs::read(new_dir.join(FILE)).unwrap(), b"{broken-lock");
    let mut damaged = Lock::bind(paths.lock_dir().map(PathBuf::from));
    assert!(damaged.is_locked() && damaged.has_password() && damaged.is_damaged());
    assert!(!damaged.unlock("anything"));
    assert!(damaged.is_locked());
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn password_derivation_matches_pbkdf2_hmac_sha256_vectors() {
    // RFC 7914 / 常见 PBKDF2-HMAC-SHA256 测试向量：口令、盐、迭代次数与 32 字节结果。
    let encode = |password: &[u8], salt: &[u8], iterations: u32| {
        hex::encode(derive(password, salt, iterations))
    };
    assert_eq!(
        encode(b"password", b"salt", 1),
        "120fb6cffcf8b32c43e7225256c4f837a86548c92ccc35480805987cb70be17b"
    );
    assert_eq!(
        encode(b"password", b"salt", 2),
        "ae4d0c95af6b46d32d0adff928f06dd02a303f8ef3c251dfd6e2d85a95474c43"
    );
    assert_eq!(
        encode(b"password", b"salt", 4096),
        "c5e478d59288c841aa530db6845c4c8d962893a001ce4e11a4963873aa98134a"
    );
}

#[test]
fn salted_record_locks_on_load_and_rejects_wrong_passwords() {
    let dir = isolated("store");
    let path = dir.join(FILE);
    let mut lock = Lock::bind(Some(dir.clone()));
    assert!(!lock.is_locked() && !lock.has_password());
    lock.set_password("p@ssw0rd").unwrap();
    assert!(lock.has_password() && !lock.is_locked());
    assert!(lock.verify("p@ssw0rd") && !lock.verify("p@ssw0rd "));
    let raw = fs::read_to_string(&path).unwrap();
    assert!(!raw.contains("p@ssw0rd"), "记录中不得出现明文口令");
    let first: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(first["salt"].as_str().unwrap().len(), 32);
    assert_eq!(first["hash"].as_str().unwrap().len(), 64);
    // 同一口令再次设置应生成新的盐与哈希。
    lock.set_password("p@ssw0rd").unwrap();
    let second: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_ne!(first["salt"], second["salt"]);
    assert_ne!(first["hash"], second["hash"]);

    // 重新加载等同重启：存在口令即进入锁定，错误口令保持锁定，正确口令解锁。
    let mut restarted = Lock::bind(Some(dir.clone()));
    assert!(restarted.is_locked() && restarted.has_password());
    assert!(!restarted.unlock("wrong"));
    assert!(restarted.is_locked());
    assert_eq!(restarted.unlock_error, Some("解锁失败：口令不正确"));
    assert!(restarted.unlock("p@ssw0rd"));
    assert!(!restarted.is_locked() && restarted.unlock_error.is_none());
    restarted.lock_now();
    assert!(restarted.is_locked());
    restarted.remove_password().unwrap();
    assert!(restarted.remove_password().is_ok());
    assert!(!restarted.has_password() && !restarted.is_locked());
    assert!(!path.exists());
    let fresh = Lock::bind(Some(dir.clone()));
    assert!(!fresh.has_password() && !fresh.is_locked());
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn corrupt_record_stays_locked_and_recovers_only_after_repair_or_removal() {
    let dir = isolated("corrupt");
    let path = dir.join(FILE);
    fs::write(&path, b"{\"version\":1,\"salt\":\"zz\"").unwrap();
    let mut lock = Lock::bind(Some(dir.clone()));
    assert!(lock.has_password() && lock.is_locked() && lock.is_damaged());
    assert!(!lock.verify("anything") && !lock.unlock("anything"));
    assert!(lock.is_locked() && lock.is_damaged());
    // 文件仍损坏时重试继续锁定，并留下提示。
    assert!(!lock.retry_record());
    assert!(lock.is_locked() && lock.is_damaged());
    assert!(lock.unlock_error.is_some());
    // 修复成合法记录：重试后回到普通口令解锁页。
    let good_dir = isolated("corrupt-good");
    let mut good = Lock::bind(Some(good_dir.clone()));
    good.set_password("repaired-01").unwrap();
    let good_bytes = fs::read(good_dir.join(FILE)).unwrap();
    fs::write(&path, &good_bytes).unwrap();
    assert!(lock.retry_record());
    assert!(lock.is_locked() && !lock.is_damaged() && lock.has_password());
    assert!(lock.unlock("repaired-01") && !lock.is_locked());
    // 另一种恢复：移除损坏文件后重试，视为用户主动清除了锁定。
    fs::write(&path, b"not json").unwrap();
    let mut broken = Lock::bind(Some(dir.clone()));
    assert!(broken.is_locked() && broken.is_damaged());
    fs::remove_file(&path).unwrap();
    assert!(broken.retry_record());
    assert!(!broken.is_locked() && !broken.is_damaged() && !broken.has_password());
    fs::remove_dir_all(&dir).unwrap();
    fs::remove_dir_all(&good_dir).unwrap();
}

#[test]
fn damaged_record_screen_blocks_chat_until_the_file_is_removed_and_retried() {
    let dir = isolated("damaged-ui");
    let path = dir.join(FILE);
    fs::write(&path, b"not a lock record").unwrap();
    let app = App {
        lock: Lock::bind(Some(dir.clone())),
        ..Default::default()
    };
    let mut h = Harness::with(Setup::new().size(920, 680), app);
    h.get(Role::Label, "Icalingua 已锁定");
    h.get(
        Role::Label,
        "锁定口令记录无法读取或已损坏。为保护隐私，已阻止进入聊天界面。",
    );
    assert!(h.find(Role::Button, "偏好设置").is_none());
    assert!(h.find(Role::PasswordInput, "锁定口令").is_none());
    // 文件未修复时点重试仍然停留在锁定页并提示。
    h.click(Role::Button, "重试读取");
    h.settle();
    assert!(h.app.lock.is_locked() && h.app.lock.is_damaged());
    h.get(Role::Label, "锁定记录仍无法读取，请修复或删除后重试");
    assert!(h.find(Role::Button, "偏好设置").is_none());
    fs::remove_file(&path).unwrap();
    h.click(Role::Button, "重试读取");
    h.settle();
    assert!(!h.app.lock.is_locked() && !h.app.lock.is_damaged());
    h.get(Role::Button, "偏好设置");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn setup_validates_and_lock_screen_guards_until_the_password_matches() {
    let dir = isolated("ui");
    let app = App {
        lock: Lock::bind(Some(dir.clone())),
        ..Default::default()
    };
    let mut h = Harness::with(Setup::new().size(920, 680), app);
    h.get(Role::Button, "偏好设置");

    // 未设口令时 Ctrl+L 先打开设置；两次不一致给出提示且不落盘。
    h.shortcut(Shortcut::command('l'));
    h.settle();
    h.click(Role::PasswordInput, "新口令");
    h.type_text("alpha-01");
    h.click(Role::PasswordInput, "确认新口令");
    h.type_text("alpha-02");
    h.click(Role::Button, "保存口令");
    h.settle();
    h.get(Role::Label, "两次输入的新口令不一致");
    assert!(!h.app.lock.has_password());
    assert!(!dir.join(FILE).exists());
    h.key(Key::Escape);
    h.settle();
    assert!(h.find(Role::Button, "保存口令").is_none());
    assert!(!h.app.lock.has_password());

    h.shortcut(Shortcut::command('l'));
    h.settle();
    h.click(Role::PasswordInput, "新口令");
    h.type_text("alpha-01");
    h.click(Role::PasswordInput, "确认新口令");
    h.type_text("alpha-01");
    h.click(Role::Button, "保存口令");
    h.settle();
    assert!(h.app.lock.has_password());
    assert!(!h.app.lock.is_locked());
    assert!(h.find(Role::Button, "保存口令").is_none());
    assert!(dir.join(FILE).exists());
    assert!(
        !fs::read_to_string(dir.join(FILE))
            .unwrap()
            .contains("alpha-01")
    );

    // 重启后的首屏直接是锁定页，不绘制任何聊天或偏好入口。
    let restarted = App {
        lock: Lock::bind(Some(dir.clone())),
        ..Default::default()
    };
    let mut r = Harness::with(Setup::new().size(920, 680), restarted);
    assert!(r.app.lock.is_locked());
    r.get(Role::Label, "Icalingua 已锁定");
    assert!(r.find(Role::Button, "偏好设置").is_none());
    r.click(Role::PasswordInput, "锁定口令");
    r.type_text("wrong");
    r.key(Key::Enter);
    r.settle();
    r.get(Role::Label, "解锁失败：口令不正确");
    assert!(r.app.lock.is_locked());
    assert!(r.find(Role::Button, "偏好设置").is_none());
    r.click(Role::PasswordInput, "锁定口令");
    r.type_text("alpha-01");
    r.key(Key::Enter);
    r.settle();
    assert!(!r.app.lock.is_locked());
    r.get(Role::Button, "偏好设置");

    // 手动锁定：账号菜单可锁定，解锁后从菜单修改口令需要当前口令。
    h.click(Role::Button, "账号菜单");
    h.get(Role::MenuItem, "锁定");
    h.click(Role::MenuItem, "锁定");
    h.settle();
    assert!(h.app.lock.is_locked());
    assert!(h.find(Role::Button, "偏好设置").is_none());
    h.click(Role::PasswordInput, "锁定口令");
    h.type_text("alpha-01");
    h.key(Key::Enter);
    h.settle();
    assert!(!h.app.lock.is_locked());
    h.click(Role::Button, "账号菜单");
    h.click(Role::MenuItem, "修改锁定口令…");
    h.settle();
    h.click(Role::PasswordInput, "当前口令");
    h.type_text("not-it");
    h.click(Role::PasswordInput, "新口令");
    h.type_text("beta-0202");
    h.click(Role::PasswordInput, "确认新口令");
    h.type_text("beta-0202");
    h.click(Role::Button, "保存口令");
    h.settle();
    h.get(Role::Label, "当前口令不正确");
    assert!(h.app.lock.verify("alpha-01"));
    h.click(Role::PasswordInput, "当前口令");
    h.type_text("alpha-01");
    h.click(Role::Button, "保存口令");
    h.settle();
    assert!(h.find(Role::Button, "保存口令").is_none());
    assert!(h.app.lock.verify("beta-0202") && !h.app.lock.verify("alpha-01"));

    // 移除口令同样要先验证当前口令，成功后文件删除、Ctrl+L 回到设置入口。
    h.click(Role::Button, "账号菜单");
    h.click(Role::MenuItem, "修改锁定口令…");
    h.settle();
    h.click(Role::PasswordInput, "当前口令");
    h.type_text("beta-0202");
    h.click(Role::Button, "移除口令");
    h.settle();
    assert!(!h.app.lock.has_password() && !h.app.lock.is_locked());
    assert!(!dir.join(FILE).exists());
    h.shortcut(Shortcut::command('l'));
    h.settle();
    h.get(Role::Button, "保存口令");
    h.key(Key::Escape);
    h.settle();
    assert!(!h.app.lock.is_locked());
    assert!(h.find(Role::Button, "保存口令").is_none());
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn shortcut_works_in_detached_windows_and_settings_follow_their_owner_window() {
    // 无口令时在独立窗口按 Ctrl+L：设置框属于该窗口，主窗不重复绘制。
    let dir = isolated("other-window");
    let app = App {
        lock: Lock::bind(Some(dir.clone())),
        ..Default::default()
    };
    let mut h = Harness::with(Setup::new().size(920, 700), app);
    let other = cpui::Window::named("lookup-detached");
    let both = [cpui::Window::MAIN, other];
    h.ctx.set_windows(other, &both);
    h.settle();
    h.shortcut(Shortcut::command('l'));
    h.settle();
    h.get(Role::Button, "保存口令");
    // 同一上下文切到主窗时不再绘制属于独立窗口的设置框。
    h.ctx.set_windows(cpui::Window::MAIN, &both);
    h.settle();
    assert!(h.find(Role::Button, "保存口令").is_none());

    // 已设口令时独立窗口同样能触发锁定，整个应用进入锁定页。
    let mut lock = Lock::bind(Some(dir.clone()));
    lock.set_password("detached-01").unwrap();
    let app = App {
        lock,
        ..Default::default()
    };
    let mut h = Harness::with(Setup::new().size(920, 700), app);
    h.ctx.set_windows(other, &both);
    h.settle();
    h.shortcut(Shortcut::command('l'));
    h.settle();
    assert!(h.app.lock.is_locked());
    h.get(Role::Label, "Icalingua 已锁定");
    assert!(h.find(Role::Button, "偏好设置").is_none());
    fs::remove_dir_all(&dir).unwrap();
}
