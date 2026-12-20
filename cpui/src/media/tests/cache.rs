use super::Cache;

#[test]
fn disk_cache_keeps_recent_images_across_reopen_and_evicts_to_budget() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("cache.sqlite3");
    let mut cache = Cache::open(&file, 8, 8).unwrap();
    cache.put([1; 32], &[1; 4]).unwrap();
    cache.put([2; 32], &[2; 4]).unwrap();
    cache
        .db
        .execute(
            "UPDATE image SET touched = 0 WHERE key = ?1",
            [&[1u8; 32][..]],
        )
        .unwrap();
    cache.put([3; 32], &[3; 4]).unwrap();
    drop(cache);
    let cache = Cache::open(&file, 8, 8).unwrap();
    assert_eq!(cache.get([1; 32], 8).unwrap(), None);
    assert_eq!(
        cache.get([3; 32], 3).unwrap(),
        None,
        "不能用磁盘命中绕过单图上限"
    );
    assert_eq!(cache.get([3; 32], 4).unwrap().as_deref(), Some(&[3; 4][..]));
}

#[test]
fn offline_samples_reopen_only_their_own_disk_cache() {
    let dir = tempfile::tempdir().unwrap();
    let sample = include_bytes!("../../app/demo/city.png");
    let get = |room| super::get_demo(dir.path(), room, sample);
    assert_eq!(get(17), None);
    assert_eq!(get(17).as_deref(), Some(sample.as_slice()));
    assert_eq!(get(18), None);
    assert!(!dir.path().join("chat-images.sqlite3").exists());
}
