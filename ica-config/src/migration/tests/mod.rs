use super::*;
use crate::paths::{DATA_DIR_ENV, LEGACY_GROUPS_DIR_ENV, LEGACY_LOCK_DIR_ENV, MapEnv, resolve};
use std::sync::atomic::{AtomicU32, Ordering};

static SEQ: AtomicU32 = AtomicU32::new(0);

fn sandbox(case: &str) -> PathBuf {
    let base = std::env::temp_dir().join(format!(
        "ica-config-migration-{case}-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();
    base
}

fn windows_env(base: &Path) -> MapEnv {
    let dir = |name: &str| base.join(name).to_string_lossy().into_owned();
    MapEnv::new(base.join("temp"))
        .with("LOCALAPPDATA", dir("local"))
        .with("APPDATA", dir("roaming"))
        .with("USERPROFILE", dir("profile"))
}

fn write_file(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, bytes).unwrap();
}

fn read_file(path: &Path) -> Vec<u8> {
    fs::read(path).unwrap_or_else(|error| panic!("读取 {} 失败: {error}", path.display()))
}

const COMPONENTS: [&str; 8] = [
    "groups",
    "shortcuts",
    "assistant",
    "lock",
    "room_downloads",
    "drafts",
    "databases",
    "stickers",
];

#[test]
fn full_legacy_root_copies_once_keeps_sources_and_never_overwrites_or_revives_targets() {
    let base = sandbox("full");
    let env = windows_env(&base);
    let paths = resolve(&env, Platform::Windows);
    let old = paths.legacy_cpui_root().unwrap().to_path_buf();
    let root = paths.root().unwrap().to_path_buf();

    let files: &[(&str, &[u8])] = &[
        ("groups/alpha.json", b"{\"groups\":[]}"),
        ("groups/demo.json", b"{\"groups\":[{\"name\":\"demo\"}]}"),
        ("shortcuts.json", b"[[\"alpha\",-7]]"),
        ("assistant.json", b"{\"alpha\":true}"),
        ("lock.json", b"{broken-lock"),
        ("room_downloads.json", b"[[0,-7,{\"auto_download\":true}]]"),
        ("drafts/alpha/-7.json", b"{\"text\":\"hello\"}"),
        ("drafts/beta/42.json", b"{\"text\":\"draft\"}"),
        ("data/databases/10001.db", b"not-a-real-db"),
        ("data/databases/10001.db-wal", b"wal-bytes"),
        ("data/databases/10001.db-shm", b"shm-bytes"),
        ("data/databases/10001.db-journal", b"journal-bytes"),
        ("data/databases/10001.db.tmp", b"ignored-temp"),
        ("stickers/default.png", b"default-image"),
        ("stickers/cat/hello.JPG", b"category-image"),
        ("stickers/cat/readme.txt", b"not-image"),
        ("stickers/cat/nested/deep.png", b"too-deep"),
        ("stickers/cat/temp.png.tmp", b"temp-file"),
        ("stickers/.hidden.png", b"hidden-file"),
        ("stickers/.secret/inside.png", b"hidden-dir"),
    ];
    for (relative, bytes) in files {
        write_file(&old.join(relative), bytes);
    }
    // 目标已有同名文件时保留目标。
    write_file(&root.join("groups/alpha.json"), b"existing-target");

    let report = migrate(&paths, None);
    assert!(report.is_clean(), "{report:?}");
    assert_eq!(report.copied, 13, "{report:?}");

    for (relative, bytes) in files {
        let source = old.join(relative);
        assert_eq!(&read_file(&source), bytes, "源文件不得被修改: {relative}");
    }
    assert_eq!(
        read_file(&root.join("groups/alpha.json")),
        b"existing-target"
    );
    for relative in [
        "groups/demo.json",
        "shortcuts.json",
        "assistant.json",
        "lock.json",
        "room_downloads.json",
        "drafts/alpha/-7.json",
        "drafts/beta/42.json",
        "data/databases/10001.db",
        "data/databases/10001.db-wal",
        "data/databases/10001.db-shm",
        "data/databases/10001.db-journal",
        "stickers/default.png",
        "stickers/cat/hello.JPG",
    ] {
        let expected = files.iter().find(|(name, _)| *name == relative).unwrap().1;
        assert_eq!(
            read_file(&root.join(relative)),
            expected,
            "应复制 {relative}"
        );
        assert_eq!(
            read_file(&old.join(relative)),
            expected,
            "源应保留 {relative}"
        );
    }
    for relative in [
        "data/databases/10001.db.tmp",
        "stickers/cat/readme.txt",
        "stickers/cat/nested/deep.png",
        "stickers/cat/temp.png.tmp",
        "stickers/.hidden.png",
        "stickers/.secret/inside.png",
    ] {
        assert!(
            !root.join(relative).exists(),
            "非法或过深条目不应复制: {relative}"
        );
    }
    for component in COMPONENTS {
        assert!(
            root.join(MIGRATIONS_DIR)
                .join(format!("{component}.done"))
                .is_file(),
            "缺少完成标记: {component}"
        );
    }

    // 用户改过或删过目标，并在旧目录之后新增内容：重跑不得覆盖、复活或补回。
    write_file(&root.join("lock.json"), b"new-target-lock");
    fs::remove_file(root.join("shortcuts.json")).unwrap();
    write_file(&old.join("groups/late.json"), b"{\"late\":true}");
    write_file(&old.join("lock.json"), b"changed-source-lock");
    let again = migrate(&paths, None);
    assert_eq!(again.copied, 0, "{again:?}");
    assert!(again.is_clean(), "{again:?}");
    assert_eq!(read_file(&root.join("lock.json")), b"new-target-lock");
    assert!(!root.join("shortcuts.json").exists());
    assert!(!root.join("groups/late.json").exists());
}

#[test]
fn failed_categories_leave_no_marker_and_retry_without_touching_other_copies() {
    let base = sandbox("retry");
    let env = windows_env(&base);
    let paths = resolve(&env, Platform::Windows);
    let old = paths.legacy_cpui_root().unwrap().to_path_buf();
    let root = paths.root().unwrap().to_path_buf();
    write_file(&old.join("groups/a.json"), b"group");
    write_file(&old.join("lock.json"), b"lock");
    write_file(&old.join("stickers/c.png"), b"stickers");
    // 标记目录被文件占位，贴图目标被文件占位：复制/写标记失败只记录、不崩溃。
    write_file(&root.join(MIGRATIONS_DIR), b"blocked");
    write_file(&root.join("stickers"), b"blocked-target");

    let first = migrate(&paths, None);
    assert!(!first.is_clean());
    assert!(first.failed.contains(&"stickers"), "{first:?}");
    assert!(first.failed.contains(&"groups"), "{first:?}");
    assert_eq!(read_file(&root.join("groups/a.json")), b"group");
    assert!(!root.join("stickers/c.png").exists());

    fs::remove_file(root.join(MIGRATIONS_DIR)).unwrap();
    fs::remove_file(root.join("stickers")).unwrap();
    let second = migrate(&paths, None);
    assert!(second.is_clean(), "{second:?}");
    assert_eq!(read_file(&root.join("groups/a.json")), b"group");
    assert_eq!(read_file(&root.join("stickers/c.png")), b"stickers");
    assert!(root.join(MIGRATIONS_DIR).join("stickers.done").is_file());

    let third = migrate(&paths, None);
    assert_eq!(third.copied, 0, "{third:?}");
}

#[test]
fn explicit_root_skips_all_imports_and_legacy_module_overrides_only_skip_their_own_categories() {
    let base = sandbox("explicit");
    let old = windows_env(&base);
    let default_paths = resolve(&old, Platform::Windows);
    let legacy = default_paths.legacy_cpui_root().unwrap().to_path_buf();
    for name in [
        "groups/a.json",
        "shortcuts.json",
        "assistant.json",
        "lock.json",
        "room_downloads.json",
        "drafts/k/-7.json",
        "data/databases/1.db",
        "stickers/a.png",
    ] {
        write_file(&legacy.join(name), b"legacy");
    }

    let portable = base.join("portable");
    let explicit_env =
        windows_env(&base).with(DATA_DIR_ENV, portable.to_string_lossy().into_owned());
    let explicit_paths = resolve(&explicit_env, Platform::Windows);
    let report = migrate(&explicit_paths, None);
    assert_eq!(report.copied, 0);
    assert!(!portable.exists(), "显式总根不自动导入也不应凭空创建");

    let lock_override = base.join("custom-lock");
    let lock_env = windows_env(&base).with(
        LEGACY_LOCK_DIR_ENV,
        lock_override.to_string_lossy().into_owned(),
    );
    let lock_paths = resolve(&lock_env, Platform::Windows);
    let root = lock_paths.root().unwrap().to_path_buf();
    let report = migrate(&lock_paths, None);
    assert!(report.is_clean(), "{report:?}");
    assert!(
        !lock_override.join("lock.json").exists(),
        "显式目录不得写入旧锁"
    );
    assert!(
        !root.join("lock.json").exists(),
        "显式覆盖的锁类别不导入新根"
    );
    assert!(!root.join(MIGRATIONS_DIR).join("lock.done").exists());
    assert_eq!(read_file(&root.join("groups/a.json")), b"legacy");
    assert_eq!(read_file(&root.join("stickers/a.png")), b"legacy");
    assert_eq!(
        read_file(&legacy.join("lock.json")),
        b"legacy",
        "旧锁源保持不变"
    );
    assert!(root.join(MIGRATIONS_DIR).join("groups.done").is_file());

    let base_two = sandbox("groups-override");
    let legacy_two = resolve(&windows_env(&base_two), Platform::Windows)
        .legacy_cpui_root()
        .unwrap()
        .to_path_buf();
    for name in [
        "groups/a.json",
        "shortcuts.json",
        "assistant.json",
        "lock.json",
    ] {
        write_file(&legacy_two.join(name), b"legacy");
    }
    let custom_groups = base_two.join("custom-root/groups");
    let env = windows_env(&base_two).with(
        LEGACY_GROUPS_DIR_ENV,
        custom_groups.to_string_lossy().into_owned(),
    );
    let paths = resolve(&env, Platform::Windows);
    let root = paths.root().unwrap().to_path_buf();
    let report = migrate(&paths, None);
    assert!(report.is_clean(), "{report:?}");
    assert_eq!(read_file(&root.join("lock.json")), b"legacy");
    for skipped in ["groups/a.json", "shortcuts.json", "assistant.json"] {
        assert!(
            !root.join(skipped).exists(),
            "分组变量覆盖的类别不应导入: {skipped}"
        );
    }
    assert!(!custom_groups.join("a.json").exists());
    for component in ["groups", "shortcuts", "assistant"] {
        assert!(
            !root
                .join(MIGRATIONS_DIR)
                .join(format!("{component}.done"))
                .exists()
        );
    }
}

#[test]
fn stickers_import_from_all_sources_in_priority_order_and_never_revive_after_done() {
    let base = sandbox("stickers");
    let env = windows_env(&base);
    let paths = resolve(&env, Platform::Windows);
    let old_root = paths.legacy_cpui_root().unwrap().join("stickers");
    let config_stickers = base.join("config-stickers");
    let ic_stickers = paths.icalingua_stickers_dir().to_path_buf();
    let legacy_stickers = paths.legacy_client_data_root().join("stickers");
    let target = paths.stickers_dir().unwrap().to_path_buf();

    write_file(&old_root.join("same.png"), b"from-old-cpui");
    write_file(&old_root.join("cat/dup.png"), b"from-old-cpui-dup");
    write_file(&old_root.join("cat/readme.txt"), b"ignored");
    write_file(&old_root.join(".hidden.png"), b"ignored-hidden");
    write_file(&old_root.join("cat/nested/deep.png"), b"ignored-deep");
    write_file(&config_stickers.join("same.png"), b"from-config");
    write_file(
        &config_stickers.join("config-only.jpg"),
        b"from-config-only",
    );
    write_file(&config_stickers.join("cat/dup.png"), b"from-config-dup");
    write_file(&config_stickers.join("notes.txt"), b"ignored");
    write_file(&ic_stickers.join("same.png"), b"from-icalingua");
    write_file(&ic_stickers.join("ic.webp"), b"from-icalingua-webp");
    write_file(&legacy_stickers.join("same.png"), b"from-legacy");
    write_file(&legacy_stickers.join("legacy.gif"), b"from-legacy-gif");
    let config_path = base.join("config/ica_native.toml");
    write_file(
        &config_path,
        format!("sticker_path = '{}'\n", config_stickers.display()).as_bytes(),
    );

    let report = migrate(&paths, Some(&config_path));
    assert!(report.is_clean(), "{report:?}");
    assert_eq!(
        report.copied, 5,
        "旧 CPUI 2 + 配置独有 1 + Icalingua 独有 1 + 旧客户端独有 1: {report:?}"
    );
    assert_eq!(read_file(&target.join("same.png")), b"from-old-cpui");
    assert_eq!(read_file(&target.join("cat/dup.png")), b"from-old-cpui-dup");
    assert_eq!(
        read_file(&target.join("config-only.jpg")),
        b"from-config-only"
    );
    assert_eq!(read_file(&target.join("ic.webp")), b"from-icalingua-webp");
    assert_eq!(read_file(&target.join("legacy.gif")), b"from-legacy-gif");
    for skipped in [
        "cat/readme.txt",
        "cat/nested/deep.png",
        ".hidden.png",
        "notes.txt",
    ] {
        assert!(!target.join(skipped).exists(), "不应复制 {skipped}");
    }
    assert!(
        paths
            .root()
            .unwrap()
            .join(MIGRATIONS_DIR)
            .join("stickers.done")
            .is_file()
    );

    fs::remove_file(target.join("same.png")).unwrap();
    write_file(&old_root.join("late.png"), b"late");
    let again = migrate(&paths, Some(&config_path));
    assert_eq!(again.copied, 0, "{again:?}");
    assert!(!target.join("same.png").exists(), "已删除目标不得复活");
    assert!(!target.join("late.png").exists(), "完成后的新文件不得补入");

    // 同一贴图目录可能同时经旧 CPUI 根与 TOML 配置命中，只复制一次。
    let dedupe_base = sandbox("sticker-dedupe");
    let dedupe_env = windows_env(&dedupe_base);
    let dedupe_paths = resolve(&dedupe_env, Platform::Windows);
    let dedupe_stickers = dedupe_paths.legacy_cpui_root().unwrap().join("stickers");
    write_file(&dedupe_stickers.join("a.png"), b"a");
    write_file(&dedupe_stickers.join("cat/b.png"), b"b");
    let dedupe_config = dedupe_base.join("ica_native.toml");
    write_file(
        &dedupe_config,
        format!("sticker_path = '{}'\n", dedupe_stickers.display()).as_bytes(),
    );
    let dedupe_report = migrate(&dedupe_paths, Some(&dedupe_config));
    assert!(dedupe_report.is_clean(), "{dedupe_report:?}");
    assert_eq!(
        dedupe_report.copied, 2,
        "同一来源经旧根与 TOML 重复命中只复制一次: {dedupe_report:?}"
    );

    // sticker_path 无法解析时只跳过该配置来源，旧根贴图仍正常导入。
    let broken_base = sandbox("sticker-bad-config");
    let broken_env = windows_env(&broken_base);
    let broken_paths = resolve(&broken_env, Platform::Windows);
    write_file(
        &broken_paths
            .legacy_cpui_root()
            .unwrap()
            .join("stickers/c.png"),
        b"c",
    );
    let broken_config = broken_base.join("ica_native.toml");
    write_file(&broken_config, b"sticker_path = [ broken");
    let broken_report = migrate(&broken_paths, Some(&broken_config));
    assert!(broken_report.is_clean(), "{broken_report:?}");
    assert_eq!(
        read_file(&broken_paths.stickers_dir().unwrap().join("c.png")),
        b"c"
    );
}

#[cfg(unix)]
#[test]
fn stickers_skip_symbolic_links() {
    use std::os::unix::fs::symlink;
    let base = sandbox("sticker-symlink");
    let env = windows_env(&base);
    let paths = resolve(&env, Platform::Windows);
    let old_stickers = paths.legacy_cpui_root().unwrap().join("stickers");
    let outside = base.join("outside");
    write_file(&outside.join("secret.png"), b"secret");
    fs::create_dir_all(&old_stickers).unwrap();
    symlink(outside.join("secret.png"), old_stickers.join("link.png")).unwrap();
    symlink(&outside, old_stickers.join("linkcat")).unwrap();
    write_file(&old_stickers.join("real.png"), b"real");
    let report = migrate(&paths, None);
    assert!(report.is_clean(), "{report:?}");
    let target = paths.stickers_dir().unwrap();
    assert_eq!(read_file(&target.join("real.png")), b"real");
    assert!(!target.join("link.png").exists());
    assert!(!target.join("linkcat/secret.png").exists());
}
