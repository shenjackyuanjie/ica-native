use super::*;
use std::io::Cursor;

fn release(tag: &str, prerelease: bool, digest: Option<String>) -> Release {
    Release {
        tag_name: tag.into(),
        draft: false,
        prerelease,
        assets: vec![Asset {
            name: format!("ica-native-windows-amd64-{tag}.exe"),
            size: 100,
            digest,
            state: "uploaded".into(),
        }],
    }
}

#[test]
fn update_channels_choose_by_semver_and_never_offer_a_downgrade() {
    let releases = || {
        vec![
            release("0.2.10-rc.9", true, None),
            release("0.1.22", false, None),
            release(
                "0.2.10-rc.10",
                true,
                Some(format!("sha256:{}", "ab".repeat(32))),
            ),
            Release {
                draft: true,
                ..release("9.9.9", false, None)
            },
        ]
    };
    let pick = |releases, current: &Version| super::pick(releases, current, Platform::WindowsAmd64);
    let rc = pick(releases(), &Version::parse("0.2.10-rc.6").unwrap()).unwrap();
    assert_eq!(rc.version.to_string(), "0.2.10-rc.10");
    let package = rc.package.unwrap();
    assert_eq!(
        package.url.as_str(),
        "https://github.com/shenjackyuanjie/ica-native/releases/download/0.2.10-rc.10/ica-native-windows-amd64-0.2.10-rc.10.exe"
    );
    assert!(pick(releases(), &Version::parse("0.2.9").unwrap()).is_none());
    assert!(pick(releases(), &Version::parse("0.2.10-rc.12").unwrap()).is_none());
    let newest = pick(
        vec![release("0.2.10", false, None)],
        &Version::parse("0.2.10-rc.6").unwrap(),
    )
    .unwrap();
    assert!(newest.package.is_none(), "缺摘要只能提示打开发布页");
}

#[test]
fn changing_a_staged_package_after_download_blocks_installation() {
    let dir = tempfile::tempdir().unwrap();
    let mut staged = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
    let mut fixture = [0; 100];
    fixture[..2].copy_from_slice(b"MZ");
    fixture[60] = 64;
    fixture[64..70].copy_from_slice(b"PE\0\0\x64\x86");
    fixture[88..90].copy_from_slice(&[0x0b, 0x02]);
    let platform = Platform::WindowsAmd64;
    assert!(platform.matches_binary(Cursor::new(&fixture), 100));
    assert!(!Platform::WindowsArm64.matches_binary(Cursor::new(&fixture), 100));
    staged.write_all(&fixture).unwrap();
    let downloaded = Downloaded {
        version: Version::new(1, 0, 0),
        target: dir.path().join("ica-native.exe"),
        staged: staged.into_temp_path(),
        package: Package {
            url: Url::parse(RELEASES).unwrap(),
            size: 100,
            digest: Sha256::digest(fixture).into(),
            platform,
        },
    };
    assert!(downloaded.recheck().is_ok());
    fixture[69] = 0xaa;
    std::fs::write(&downloaded.staged, fixture).unwrap();
    assert!(!platform.matches_binary(Cursor::new(&fixture), 100));
    assert!(Platform::WindowsArm64.matches_binary(Cursor::new(&fixture), 100));
    assert!(downloaded.recheck().is_err());
    assert!(!downloaded.target.exists());
}

#[test]
fn linux_never_accepts_windows_or_the_other_architecture() {
    let version = Version::new(1, 0, 0);
    let amd64 = Platform::LinuxAmd64;
    let arm64 = Platform::LinuxArm64;
    let digest = Some(format!("sha256:{}", "ab".repeat(32)));
    let mut newer = release("1.0.0", false, digest);
    assert!(package(&version, &newer, amd64).is_none());
    newer.assets[0].name = amd64.asset_name(&version);
    assert!(package(&version, &newer, amd64).is_some());
    assert!(package(&version, &newer, arm64).is_none());

    let mut elf = [0; 120];
    elf[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    elf[16] = 3;
    elf[18] = 62;
    elf[20] = 1;
    elf[52] = 64;
    elf[56] = 1;
    assert!(amd64.matches_binary(Cursor::new(elf), 120));
    assert!(!arm64.matches_binary(Cursor::new(elf), 120));
    elf[18] = 183;
    assert!(arm64.matches_binary(Cursor::new(elf), 120));
    elf[8..10].copy_from_slice(b"AI");
    assert!(!arm64.matches_binary(Cursor::new(elf), 120));
}
