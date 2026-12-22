use std::fs;

use super::replace;

#[test]
fn replacement_keeps_original_on_conflict_and_restores_it_if_install_fails() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("current.exe");
    let staged = dir.path().join("update.tmp");
    let backup = dir.path().join("previous.exe");
    fs::write(&target, b"old").unwrap();
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&target, fs::Permissions::from_mode(0o750)).unwrap();
    }
    fs::write(&staged, b"new").unwrap();
    fs::write(&backup, b"earlier").unwrap();
    assert!(replace(&staged, &target, &backup).is_err());
    assert_eq!(fs::read(&target).unwrap(), b"old");
    assert_eq!(fs::read(&backup).unwrap(), b"earlier");
    fs::remove_file(&backup).unwrap();
    fs::remove_file(&staged).unwrap();

    assert!(
        replace(&staged, &target, &backup).is_err(),
        "临时文件丢失时不能丢掉旧程序"
    );
    assert!(!backup.exists());
    assert_eq!(fs::read(&target).unwrap(), b"old");

    fs::write(&staged, b"new").unwrap();
    replace(&staged, &target, &backup).unwrap();
    assert_eq!(fs::read(&target).unwrap(), b"new");
    assert_eq!(fs::read(&backup).unwrap(), b"old");
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&target).unwrap().permissions().mode() & 0o777,
            0o750
        );
    }
}
