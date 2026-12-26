//! 安装产物的命名、架构校验和本机替换权限边界。

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use semver::Version;

#[derive(Clone, Copy)]
pub enum Platform {
    WindowsAmd64,
    WindowsArm64,
    LinuxAmd64,
    LinuxArm64,
    MacArm64,
}

impl Platform {
    pub fn current() -> Option<Self> {
        match (std::env::consts::OS, std::env::consts::ARCH) {
            ("windows", "x86_64") => Some(Self::WindowsAmd64),
            ("windows", "aarch64") => Some(Self::WindowsArm64),
            ("linux", "x86_64") => Some(Self::LinuxAmd64),
            ("linux", "aarch64") => Some(Self::LinuxArm64),
            ("macos", "aarch64") => Some(Self::MacArm64),
            _ => None,
        }
    }

    pub fn asset_name(self, version: &Version) -> String {
        match self {
            Self::WindowsAmd64 => format!("ica-native-windows-amd64-{version}.exe"),
            Self::WindowsArm64 => format!("ica-native-windows-arm64-{version}.exe"),
            Self::LinuxAmd64 => format!("ica-native-linux-amd64-{version}"),
            Self::LinuxArm64 => format!("ica-native-linux-arm64-{version}"),
            Self::MacArm64 => format!("ica-native-macos-arm64-{version}"),
        }
    }

    pub fn nightly_asset_name(self) -> String {
        match self {
            Self::WindowsAmd64 => "ica-native-windows-amd64-nightly.exe".into(),
            Self::WindowsArm64 => "ica-native-windows-arm64-nightly.exe".into(),
            Self::LinuxAmd64 => "ica-native-linux-amd64-nightly".into(),
            Self::LinuxArm64 => "ica-native-linux-arm64-nightly".into(),
            Self::MacArm64 => "ica-native-macos-arm64-nightly".into(),
        }
    }

    pub fn matches_binary(self, file: impl Read + Seek, length: u64) -> bool {
        match self {
            Self::WindowsAmd64 => windows_pe(file, length, 0x8664),
            Self::WindowsArm64 => windows_pe(file, length, 0xaa64),
            Self::LinuxAmd64 => linux_elf(file, length, 62),
            Self::LinuxArm64 => linux_elf(file, length, 183),
            // macOS 此轮只检测并打开发布页，不原位替换签名或 Gatekeeper 管理的程序。
            Self::MacArm64 => false,
        }
    }
}

pub fn installable(path: &Path) -> bool {
    if !path.is_absolute() || !std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file()) {
        return false;
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::MetadataExt;

        // 不接管提权进程、包管理器目录或 AppImage/容器里的其他打包形式。
        // 读取当前进程的有效用户 ID，不更改身份。
        let uid = unsafe { libc::geteuid() };
        if uid == 0
            || std::env::var_os("APPIMAGE").is_some()
            || std::env::var_os("FLATPAK_ID").is_some()
            || std::env::var_os("SNAP").is_some()
            || [
                "/usr",
                "/bin",
                "/sbin",
                "/opt",
                "/nix",
                "/gnu/store",
                "/snap",
                "/app",
                "/var/lib/flatpak",
            ]
            .iter()
            .any(|root| path.starts_with(root))
        {
            return false;
        }
        let owned = |file: &Path| std::fs::metadata(file).is_ok_and(|meta| meta.uid() == uid);
        path.parent().is_some_and(owned) && owned(path)
    }
    #[cfg(not(target_os = "linux"))]
    {
        cfg!(windows)
    }
}

fn linux_elf(mut file: impl Read + Seek, length: u64, machine: u16) -> bool {
    let mut header = [0; 64];
    if length < 64
        || file.seek(SeekFrom::Start(0)).is_err()
        || file.read_exact(&mut header).is_err()
    {
        return false;
    }
    let word = |i: usize| u16::from_le_bytes([header[i], header[i + 1]]);
    header[..7] == *b"\x7fELF\x02\x01\x01"
        && &header[8..10] != b"AI"
        && matches!(word(16), 2 | 3)
        && word(18) == machine
        && header[20..24] == [1, 0, 0, 0]
        && word(52) == 64
        && word(56) > 0
}

fn windows_pe(mut file: impl Read + Seek, length: u64, machine: u16) -> bool {
    let mut dos = [0; 64];
    if file.seek(SeekFrom::Start(0)).is_err()
        || file.read_exact(&mut dos).is_err()
        || &dos[..2] != b"MZ"
    {
        return false;
    }
    let offset = u64::from(u32::from_le_bytes([dos[60], dos[61], dos[62], dos[63]]));
    let mut pe = [0; 26];
    offset >= 64
        && offset + 26 <= length
        && file.seek(SeekFrom::Start(offset)).is_ok()
        && file.read_exact(&mut pe).is_ok()
        && &pe[..4] == b"PE\0\0"
        && u16::from_le_bytes([pe[4], pe[5]]) == machine
        && pe[24..26] == [0x0b, 0x02]
        && pe[23] & 0x20 == 0
}
