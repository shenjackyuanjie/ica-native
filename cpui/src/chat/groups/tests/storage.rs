use crate::chat::groups::{Filter, Groups};
use crate::chat_groups::ChatGroup;
use std::{fs, path::PathBuf};

// 只创建项目内一次性目录，不读取运行环境指定的用户目录。
fn isolated_dir(case: &str) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target");
    fs::create_dir_all(&root).unwrap();
    let dir = root.join(format!("group-{case}-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    dir
}

#[test]
fn local_edits_follow_identity_until_latest_server_snapshot_is_restored() {
    let dir = isolated_dir("edits");
    let mut first = Groups::default();
    first.apply_server(1, vec![ChatGroup::new("午后", vec![-8])]);
    first.load_from(1, "alpha", Some(dir.clone())).unwrap();
    first.toggle(1, 0, -8).unwrap();
    first.toggle(1, 0, 9).unwrap();

    // 重启后账号槽位改变，先恢复本地组，后到的服务端列表只更新备用快照。
    let mut next = Groups::default();
    next.load_from(1, "beta", Some(dir.clone())).unwrap();
    next.load_from(2, "alpha", Some(dir.clone())).unwrap();
    next.apply_server(2, vec![ChatGroup::new("清晨", vec![7])]);
    assert!(next.custom(1).is_empty());
    assert_eq!(next.custom(2)[0].rooms, [9]);
    next.select(2, Filter::Custom(0));
    next.restore(2).unwrap();
    assert_eq!(next.selected(2), Filter::All);
    assert_eq!(next.custom(2)[0].rooms, [7]);
    fs::remove_dir(dir).unwrap();
}

#[test]
fn failed_load_never_overwrites_recoverable_data_with_server_edits() {
    let dir = isolated_dir("damaged");
    let path = dir.join("demo.json");
    let damaged = br#"{"groups":[{"name":"unfinished"#;
    fs::write(&path, damaged).unwrap();
    let mut groups = Groups::default();
    assert!(groups.load_from(0, "demo", Some(dir.clone())).is_err());
    groups.apply_server(0, vec![ChatGroup::new("原组", vec![1])]);
    assert!(groups.toggle(0, 0, 1).is_err());
    assert_eq!(groups.custom(0)[0].rooms, [1]);
    assert_eq!(fs::read(&path).unwrap(), damaged);
    fs::remove_file(path).unwrap();
    fs::remove_dir(dir).unwrap();
}

#[test]
fn damaged_shortcuts_never_hand_a_shortcut_to_another_room() {
    let dir = isolated_dir("shortcuts");
    assert!(
        super::read_shortcuts(Some(&dir)).is_empty(),
        "没有文件时没有快捷会话"
    );
    // 旧版本按账号序号存快捷键，账号顺序一变就指到别人：整份当损坏，不猜不迁移。
    fs::write(dir.join(super::SHORTCUTS_FILE), b"[[1,-8]]").unwrap();
    assert!(super::read_shortcuts(Some(&dir)).is_empty());
    fs::write(dir.join(super::SHORTCUTS_FILE), b"[[1,-8]").unwrap();
    assert!(
        super::read_shortcuts(Some(&dir)).is_empty(),
        "损坏的文件只能退回空表，不能把别的会话顶上来"
    );
    fs::remove_dir_all(dir).unwrap();
}
