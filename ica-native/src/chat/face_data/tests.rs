use super::face_path_in;
use std::fs;
use std::path::Path;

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
