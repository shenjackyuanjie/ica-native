use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::config_editor::{ConfigEditor, save_to};

fn temp_dir() -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("ica-cpui-config-{stamp}"));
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
