use std::{
    env, fs,
    io::{self, BufWriter, Write},
    path::{Path, PathBuf},
};

fn main() -> io::Result<()> {
    let directory = Path::new("assets/face");
    println!("cargo:rerun-if-changed={}", directory.display());

    let mut ids = Vec::new();
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(id) = name
            .to_str()
            .and_then(|name| name.strip_suffix(".apng"))
            .and_then(|stem| stem.parse::<u16>().ok())
        else {
            continue;
        };
        if name != format!("{id:03}.apng").as_str() || !entry.file_type()?.is_file() {
            return Err(io::Error::other(format!("无效的表情资源：{name:?}")));
        }
        ids.push(id);
    }
    ids.sort_unstable();

    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo 提供 OUT_DIR"));
    let mut source = BufWriter::new(fs::File::create(out.join("face_assets.rs"))?);
    // 保持唯一静态存储，避免 const 在不同代码生成单元各自嵌入整套图像。
    writeln!(source, "static FACE_ASSETS: &[(u16, &[u8])] = &[")?;
    for id in ids {
        writeln!(
            source,
            r#"    ({id}, include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/face/{id:03}.apng"))),"#,
        )?;
    }
    writeln!(source, "];")?;
    source.flush()
}
