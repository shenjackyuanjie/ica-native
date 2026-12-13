use super::storage::{safe_name, save, source, validate};
use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

#[test]
fn safe_name_and_url_validation_reject_traversal_and_foreign_hosts() {
    assert!(safe_name("report.pdf"));
    assert!(!safe_name("../evil.txt"));
    assert!(!safe_name("CON.txt"));
    assert!(!safe_name("bad:name.zip"));

    assert!(validate("https://c2cpicdw.qpic.cn/gchatpic_new/file").is_ok());
    assert!(validate("https://evil.example.com/payload.exe").is_err());
    assert!(validate("file:///etc/passwd").is_err());
}

#[test]
fn source_and_save_avoid_overwriting_existing_files() {
    let uniq = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("ica-cpui-tx-{uniq}"));
    fs::create_dir_all(&dir).unwrap();

    let first = save(&dir, "note.txt", b"hello").unwrap();
    let second = save(&dir, "note.txt", b"world").unwrap();
    assert_eq!(first, "note.txt");
    assert_eq!(second, "note (1).txt");
    let first_path = dir.join(&first);
    let (name, size) = source(&first_path).unwrap();
    assert_eq!(name, "note.txt");
    assert_eq!(size, 5);

    let _ = fs::remove_dir_all(&dir);
}
