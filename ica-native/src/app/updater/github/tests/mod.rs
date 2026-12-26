use super::*;
use std::io::Cursor;
use std::sync::Arc;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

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
        published_at: None,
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

// 请求和响应都走真实 HTTP；夹具只监听本机，不访问发布服务。
async fn serve(
    replies: Vec<(Option<&'static str>, String, Vec<u8>)>,
    interruption: Option<Arc<AtomicU64>>,
) -> (Url, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = Url::parse(&format!("http://{}/asset", listener.local_addr().unwrap())).unwrap();
    let server = tokio::spawn(async move {
        for (i, (range, response, bytes)) in replies.into_iter().enumerate() {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                assert!(request.len() < 8192);
                request.push(stream.read_u8().await.unwrap());
            }
            let request = String::from_utf8(request).unwrap().to_ascii_lowercase();
            let got_range = request
                .lines()
                .find_map(|line| line.strip_prefix("range: "));
            assert_eq!(got_range, range);
            stream.write_all(response.as_bytes()).await.unwrap();
            stream.write_all(&bytes).await.unwrap();
            if i == 0
                && let Some(progress) = &interruption
            {
                // 等客户端确实写入前缀后再断开，不依赖固定延时或 TCP 分包。
                tokio::time::timeout(Duration::from_secs(3), async {
                    while progress.load(Ordering::Relaxed) != bytes.len() as u64 {
                        tokio::time::sleep(Duration::from_millis(1)).await;
                    }
                })
                .await
                .unwrap();
            }
        }
    });
    (url, server)
}

fn full(bytes: [u8; 100]) -> (Option<&'static str>, String, Vec<u8>) {
    reply(None, "200 OK", bytes.len(), "", &bytes)
}

fn reply(
    range: Option<&'static str>,
    status: &str,
    advertised: usize,
    extra_headers: &str,
    bytes: &[u8],
) -> (Option<&'static str>, String, Vec<u8>) {
    let headers = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {advertised}\r\nConnection: close\r\n{extra_headers}\r\n"
    );
    (range, headers, bytes.to_vec())
}

fn update_fixture() -> [u8; 100] {
    let mut pe = [0; 100];
    pe[..2].copy_from_slice(b"MZ");
    pe[60] = 64;
    pe[64..70].copy_from_slice(b"PE\0\0\x64\x86");
    pe[88..90].copy_from_slice(&[0x0b, 0x02]);
    pe
}

fn update_package(url: Url, fixture: [u8; 100]) -> Package {
    Package {
        url,
        size: fixture.len() as u64,
        digest: Sha256::digest(fixture).into(),
        platform: Platform::WindowsAmd64,
    }
}

async fn fetch(
    package: &Package,
    target: &Path,
    progress: &AtomicU64,
) -> Result<Downloaded, &'static str> {
    let client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    download_to(
        &client,
        Version::new(1, 0, 0),
        package,
        target.to_owned(),
        progress,
    )
    .await
}

#[tokio::test]
async fn interrupted_update_resumes_from_the_saved_offset_on_a_later_attempt() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("ica-native.exe");
    let fixture = update_fixture();
    let progress = Arc::new(AtomicU64::new(0));
    let (url, server) = serve(
        vec![
            reply(None, "200 OK", 100, "", &fixture[..40]),
            reply(
                Some("bytes=40-"),
                "206 Partial Content",
                60,
                "Content-Range: bytes 40-99/100\r\n",
                &fixture[40..],
            ),
        ],
        Some(progress.clone()),
    )
    .await;
    let package = update_package(url, fixture);
    assert!(fetch(&package, &target, &progress).await.is_err());
    assert_eq!(progress.load(Ordering::Relaxed), 40);
    // 新客户端和进度状态仍能从磁盘恢复，不依赖上一轮任务的状态。
    let downloaded = fetch(&package, &target, &AtomicU64::new(0)).await.unwrap();
    server.await.unwrap();
    assert_eq!(fs::read(&downloaded.staged).unwrap(), fixture);
    assert!(downloaded.recheck().is_ok());
    assert!(
        !target
            .with_file_name("ica-native.exe.ica-update.part")
            .exists()
    );
}

#[tokio::test]
async fn another_release_digest_never_uses_a_cached_prefix_from_the_same_url() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("ica-native.exe");
    let old = update_fixture();
    let mut new = old;
    new[12] = 3;
    let progress = Arc::new(AtomicU64::new(0));
    let (url, server) = serve(
        vec![reply(None, "200 OK", 100, "", &old[..40]), full(new)],
        Some(progress.clone()),
    )
    .await;
    assert!(
        fetch(&update_package(url.clone(), old), &target, &progress)
            .await
            .is_err()
    );
    let downloaded = fetch(&update_package(url, new), &target, &AtomicU64::new(0))
        .await
        .unwrap();
    server.await.unwrap();
    assert_eq!(fs::read(&downloaded.staged).unwrap(), new);
}

#[tokio::test]
async fn full_response_to_a_range_replaces_the_prefix_instead_of_appending() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("ica-native.exe");
    let fixture = update_fixture();
    let mut outdated = fixture;
    outdated[12] = 7;
    let progress = Arc::new(AtomicU64::new(0));
    let (url, server) = serve(
        vec![
            reply(None, "200 OK", 100, "", &outdated[..40]),
            reply(Some("bytes=40-"), "200 OK", 100, "", &fixture),
        ],
        Some(progress.clone()),
    )
    .await;
    let package = update_package(url, fixture);
    assert!(fetch(&package, &target, &progress).await.is_err());
    let downloaded = fetch(&package, &target, &AtomicU64::new(0)).await.unwrap();
    server.await.unwrap();
    assert_eq!(fs::read(&downloaded.staged).unwrap(), fixture);
}

#[tokio::test]
async fn changed_content_retries_from_zero_and_never_stages_an_invalid_update() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("ica-native.exe");
    fs::write(&target, b"original").unwrap();
    let fixture = update_fixture();
    let mut changed = fixture;
    changed[99] = 1;
    let progress = Arc::new(AtomicU64::new(0));
    let (url, server) = serve(
        vec![
            reply(None, "200 OK", 100, "", &fixture[..40]),
            reply(
                Some("bytes=40-"),
                "206 Partial Content",
                60,
                "Content-Range: bytes 40-99/100\r\n",
                &changed[40..],
            ),
            full(changed),
        ],
        Some(progress.clone()),
    )
    .await;
    let package = update_package(url, fixture);
    assert!(fetch(&package, &target, &progress).await.is_err());
    assert_eq!(
        fetch(&package, &target, &AtomicU64::new(0)).await.err(),
        Some("更新校验失败：长度或 SHA-256 不符")
    );
    server.await.unwrap();
    assert_eq!(fs::read(&target).unwrap(), b"original");
    assert_eq!(
        fs::read_dir(dir.path()).unwrap().count(),
        1,
        "失败后不留下可安装的暂存或无效缓存"
    );
}
