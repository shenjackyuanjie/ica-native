use super::face_path_in;
use std::fs;
use std::path::Path;

#[test]
fn synced_static_face_is_searchable_and_decodes_without_a_resource_directory() {
    assert!(super::all_face_ids().any(|id| id == 470));
    assert_eq!(super::get_face_name(470), Some("马到成功"));
    let embedded = super::load_with_override(470, None).expect("单文件发布版携带新表情");
    assert!(crate::media::viewer::decode(&embedded).is_some());
}

#[test]
fn face_path_prefers_assets_next_to_the_executable_and_falls_back_to_manifest() {
    let root = std::env::temp_dir().join(format!("ica-face-path-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let exe = root.join("release");
    let manifest = root.join("cpui");
    fs::create_dir_all(exe.join("assets/face")).unwrap();
    fs::create_dir_all(manifest.join("assets/face")).unwrap();
    fs::write(exe.join("assets/face/014.apng"), b"exe").unwrap();
    fs::write(manifest.join("assets/face/014.apng"), b"manifest").unwrap();
    fs::write(manifest.join("assets/face/001.apng"), b"manifest-only").unwrap();
    assert_eq!(
        face_path_in(Some(&exe), &manifest, "014.apng"),
        Some(exe.join("assets/face/014.apng"))
    );
    let path = face_path_in(Some(&exe), &manifest, "014.apng");
    assert_eq!(
        super::load_with_override(14, path.as_deref()).as_deref(),
        Some(b"exe".as_slice())
    );
    let oversized = exe.join("assets/face/014.apng");
    fs::File::create(&oversized)
        .unwrap()
        .set_len(crate::model::MAX_IMAGE_BYTES as u64 + 1)
        .unwrap();
    let fallback = super::load_with_override(14, Some(&oversized)).expect("超限时回退到内置表情");
    assert!(crate::media::viewer::decode(&fallback).is_some());
    assert_eq!(
        face_path_in(Some(&exe), &manifest, "001.apng"),
        Some(manifest.join("assets/face/001.apng"))
    );
    assert_eq!(face_path_in(Some(&exe), &manifest, "999.apng"), None);
    assert_eq!(
        face_path_in(None, Path::new(&manifest), "014.apng"),
        Some(manifest.join("assets/face/014.apng"))
    );
    let _ = fs::remove_dir_all(&root);
}
