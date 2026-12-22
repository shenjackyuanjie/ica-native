mod image_filename;
mod interaction;
mod notifications;
mod persistence;

use std::fs;
use std::path::Path;

use tempfile::TempDir;

fn config_dir(case: &str) -> TempDir {
    let dir = tempfile::Builder::new()
        .prefix(&format!("preferences-{case}-"))
        .tempdir()
        .unwrap();
    fs::write(dir.path().join("ica_native.toml"), "lang = \"zh-CN\"\n").unwrap();
    dir
}

fn config_text(dir: &Path) -> String {
    fs::read_to_string(dir.join("ica_native.toml")).unwrap()
}
