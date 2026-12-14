use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::preferences::config_editor::{ConfigEditor, save_to};

fn temp_dir() -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("ica-native-config-{stamp}"));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn temp_target() -> (PathBuf, PathBuf) {
    let dir = temp_dir();
    let path = dir.join("ica_native.toml");
    (dir, path)
}

fn leftovers(dir: &std::path::Path) -> Vec<String> {
    fs::read_dir(dir)
        .unwrap()
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.contains(".tmp-"))
        .collect()
}

#[test]
fn invalid_toml_is_rejected_without_touching_the_file() {
    let (dir, path) = temp_target();
    fs::write(&path, "enabled = true\n").unwrap();
    let result = save_to(&path, "enabled = [\n");
    assert!(result.is_err());
    assert_eq!(fs::read(&path).unwrap(), b"enabled = true\n");
    assert!(leftovers(&dir).is_empty(), "{:?}", leftovers(&dir));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn read_failure_blocks_save_and_keeps_the_target_bytes() {
    let (dir, path) = temp_target();
    let mut editor = ConfigEditor::default();
    editor.open(path.clone());
    assert!(!editor.readable, "不存在的文件必须进入不可编辑状态");
    // 读取失败后目标才出现；保存仍必须被拒绝，不能把文件截断。
    fs::write(&path, "enabled = true\n").unwrap();
    editor.save();
    assert!(editor.error.is_some());
    assert_eq!(fs::read(&path).unwrap(), b"enabled = true\n");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn valid_save_replaces_complete_bytes_and_leaves_no_temp_file() {
    let (dir, path) = temp_target();
    fs::write(&path, "enabled = true\n").unwrap();
    save_to(&path, "enabled = false\nname = \"demo\"\n").unwrap();
    assert_eq!(
        fs::read(&path).unwrap(),
        b"enabled = false\nname = \"demo\"\n"
    );
    assert!(leftovers(&dir).is_empty(), "{:?}", leftovers(&dir));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn staging_keeps_the_target_complete_until_atomic_replace() {
    let (dir, path) = temp_target();
    fs::write(&path, "enabled = true\n").unwrap();
    let temp = super::temp_path(&path, &dir);
    super::stage_text(&temp, "enabled = false\nname = \"demo\"\n").unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"enabled = true\n");
    super::replace_file(&temp, &path).unwrap();
    assert_eq!(
        fs::read(&path).unwrap(),
        b"enabled = false\nname = \"demo\"\n"
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn invalid_schema_endpoint_and_private_key_are_rejected_without_touching_the_file() {
    let (dir, path) = temp_target();
    let original = b"lang = \"zh-CN\"\n";
    fs::write(&path, original).unwrap();

    assert!(save_to(&path, "screen = \"wide\"\n").is_err());
    assert_eq!(fs::read(&path).unwrap(), original);

    let bad_key = "[[bridges]]\nname = \"主账号\"\nurl = \"wss://private-marker.invalid\"\nprivate_key = \"00\"\n";
    let error = save_to(&path, bad_key).unwrap_err();
    assert!(!error.contains("private-marker"), "错误信息不能回显地址");
    assert_eq!(fs::read(&path).unwrap(), original);

    let bad_endpoint = "[[bridges]]\nname = \"主账号\"\nurl = \"http:///private-marker\"\nprivate_key = \"0000000000000000000000000000000000000000000000000000000000000000\"\n";
    let error = save_to(&path, bad_endpoint).unwrap_err();
    assert!(!error.contains("private-marker"), "错误信息不能回显地址");
    assert_eq!(fs::read(&path).unwrap(), original);

    // 注销最后一个账号会留下禁用的空私钥条目，它仍须能通过保存校验。
    let disabled = "[[bridges]]\nname = \"主账号\"\nurl = \"wss://ok.invalid\"\nprivate_key = \"\"\nenable = false\n";
    save_to(&path, disabled).unwrap();
    assert!(
        fs::read_to_string(&path)
            .unwrap()
            .contains("enable = false")
    );
    let _ = fs::remove_dir_all(dir);
}
