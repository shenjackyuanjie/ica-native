use super::*;
use std::future::ready;
use tokio::sync::mpsc;

const URL: &str = "https://multimedia.nt.qq.com.cn/download?appid=1407&fileid=demo%2Bfile&rkey=old";
const FACE: &str =
    "https://gxh.vip.qq.com/club/item/parcel/item/fa/fa4307862258e3223211b27e0d609620/raw300.gif";
const UGC: &str = "https://qq.ugcimg.cn/v1/i3fm4ao8hogtqnh8kacl8pejfjs1ld6o0r7tairehrbnqk0mooeqn91fff70fjcr1vlh8km667smbqlcrjgvueold2a3g2mcs470501tqafm5k57e7j0i22shnj7v57l/mka3bun9bpjj9p4jhgbfiebvgc";

#[test]
fn image_sources_reject_untrusted_destinations_and_smuggled_resources() {
    // NT 下载地址：只允许受信来源、单一路径与唯一身份字段。
    assert!(Remote::parse(&URL.replace("https:", "http:")).is_none());
    assert!(Remote::parse(&URL.replace("qq.com.cn", "qq.com.cn.invalid")).is_none());
    assert!(Remote::parse(&URL.replace("/download", "/other/../download")).is_none());
    assert!(Remote::parse(&URL.replace("1407", "1000")).is_none());
    assert!(Remote::parse(&format!("{URL}&fileid=another")).is_none());
    // 经典图源：端口、用户信息、路径穿越、摘要格式与查询参数都不能被消息改写。
    assert!(Remote::parse(&CLASSIC.replace("gchat.qpic.cn", "gchat.qpic.cn:8443")).is_none());
    assert!(Remote::parse(&CLASSIC.replace("https://", "https://test@")).is_none());
    assert!(Remote::parse(&CLASSIC.replace("11/", "11/../11/")).is_none());
    assert!(Remote::parse(&CLASSIC.replace("22-33-", "22-abc-")).is_none());
    assert!(Remote::parse(&CLASSIC.replace("abcdef", "abc")).is_none());
    assert!(Remote::parse(&format!("{CLASSIC}?redirect=other")).is_none());
    assert!(Remote::parse(&format!("{CLASSIC}?rkey=demo%0A")).is_none());
    assert!(Remote::parse(&format!("{CLASSIC}?term=1&term=2")).is_none());
    // QQ 小程序预览图：固定官方主机与 /v1 两段标识，不接受查询串、额外路径或相似域名。
    assert!(Remote::parse(UGC).is_some());
    assert!(Remote::parse(&UGC.replace("/v1/", "/fg/v1/")).is_some());
    assert!(Remote::parse(&UGC.replace("https:", "http:")).is_none());
    assert!(Remote::parse(&UGC.replace("qq.ugcimg.cn", "qq.ugcimg.cn.invalid")).is_none());
    assert!(Remote::parse(&UGC.replace("/v1/", "/v1/../")).is_none());
    assert!(Remote::parse(&format!("{UGC}?sign=1")).is_none());
    let long_ugc = format!("https://qq.ugcimg.cn/v1/{}/preview", "a".repeat(666));
    assert!(Remote::parse(&long_ugc).is_some());
    assert!(Remote::parse(&long_ugc.replace(&"a".repeat(666), &"a".repeat(1025))).is_none());
    // QQ 已知图源保持原有官方加载规则。
    for url in [
        "https://qqbot.ugcimg.cn/102076836/adbfbd43/adbfbd43",
        "https://pic.ugcimg.cn/cfd628b62aa309183649c875391e9cec/jpg1",
        "https://mmocgame.qpic.cn/wechatgame/u7rpbMopeACIjHGIhiayoNWQ2qD360nnRYWpRpSk7sG2J7zN2vObKjxarSUhBdWxc/0",
        "https://gzc-download.ftn.qq.com/ftn_handler/abc/?fname=cover.png",
        "https://year.gamecenter.qq.com/xgame/hb2027/collection/biz/4466820/card/5/ark_ask.png?_bid=6098",
        "https://q.qlogo.cn/qqapp/102013125/adbfbd43/100",
    ] {
        assert!(!Remote::parse(url).unwrap().0.public, "{url}");
    }
    assert!(Remote::parse("https://gzc-download.ftn.qq.com/other/abc").is_none());
    let signed_root = format!(
        "https://tjc-download.ftn.qq.com/?ver=2&rkey={}",
        "ab".repeat(64)
    );
    assert!(Remote::parse(&signed_root).is_some());
    assert!(Remote::parse(&signed_root.replace("ver=2", "ver=1")).is_none());
    assert!(Remote::parse(&format!("{signed_root}&redirect=other")).is_none());
    assert!(Remote::parse(&signed_root.replace("qq.com", "qq.com.invalid")).is_none());

    // 不符合自动策略的外链仍可走既有的手动确认通道。
    let external = "https://p1.music.126.net/demo/cover.jpg?imageView=1&type=webp";
    assert!(Remote::parse_external(external).is_some());
    assert!(Remote::parse_external(&external.replace("https:", "http:")).is_some());
    assert!(Remote::parse_external("https://127.0.0.1/a.png").is_some());
    assert!(Remote::parse_external("http://localhost/a.png").is_some());
    assert!(Remote::parse_external("https://printer.local/a.png").is_some());
    assert!(Remote::parse_external("https://test@example.com/a.png").is_some());
    assert!(Remote::parse_external("https://example.com:8443/a.png").is_some());
    assert!(Remote::parse_external("file:///C:/a.png").is_none());
    assert!(Remote::parse_external("https://example.com/a b.png").is_none());
}

#[test]
fn automatic_https_images_keep_qq_priority_and_reject_nonpublic_connections() {
    let redacted = "http://p1.music.126.net/sample/cover.jpg?imageView=1&type=webp";
    let cover = Remote::parse(redacted).unwrap();
    assert_eq!(
        cover.source_url(),
        "https://p1.music.126.net/sample/cover.jpg?imageView=1&type=webp"
    );
    assert!(cover.0.public && cover.0.pinned && cover.0.nt.is_none());
    assert!(!cover.stream_save_allowed());
    assert_eq!(
        Remote::parse("http://p6.music.126.net/sample/cover.jpg")
            .unwrap()
            .source_url(),
        "https://p6.music.126.net/sample/cover.jpg"
    );
    assert!(
        Remote::parse("http://imgsrc.baidu.com/sample.jpg")
            .unwrap()
            .0
            .public
    );
    assert!(Remote::parse("https://mmbiz.qpic.cn/sample").is_some());
    assert!(
        Remote::parse("https://images.example.org/sample.png")
            .unwrap()
            .0
            .public
    );
    assert!(Remote::parse(URL).unwrap().0.nt.is_some());
    for rejected in [
        "http://images.example.org/sample.png",
        "http://c.hiphotos.baidu.com/sample.png",
        "https://images.example.org:8443/sample.png",
        "https://user@images.example.org/sample.png",
        "https://127.0.0.1/sample.png",
        "https://[::1]/sample.png",
        "https://private.internal/sample.png",
    ] {
        assert!(Remote::parse(rejected).is_none());
    }
    for ip in [
        "127.0.0.1",
        "192.168.1.1",
        "100.64.0.1",
        "169.254.1.1",
        "::ffff:127.0.0.1",
        "fc00::1",
    ] {
        assert!(!public_image::public_ip(ip.parse().unwrap()));
    }
    assert!(public_image::public_ip("8.8.8.8".parse().unwrap()));
    assert!(public_image::public_ip("2606:4700::1".parse().unwrap()));
}

#[test]
fn legacy_album_and_private_images_use_only_the_official_https_address() {
    let album = "http://qungz.photo.store.qq.com/album/example/cover/640?size=1&token=demo%2Bvalue";
    let url = Remote::parse(album).unwrap();
    assert_eq!(url.source_url(), album.replacen("http:", "https:", 1));
    assert_eq!(
        url.url(Quality::Original).as_str(),
        url.url(Quality::Preview).as_str()
    );
    assert!(Remote::parse(&album.replace("qq.com", "qq.com.invalid")).is_none());
    assert!(Remote::parse(&album.replace("/album/", "/album/../")).is_none());
    let psc = "https://m.qpic.cn/psc?bo=demo%2Bvalue#preview";
    assert_eq!(
        Remote::parse(psc).unwrap().source_url(),
        "https://m.qpic.cn/psc?bo=demo%2Bvalue"
    );
    assert!(Remote::parse(&psc.replace("/psc", "/other")).is_none());
    assert!(Remote::parse(&psc.replace("m.qpic.cn", "x.qpic.cn")).is_none());

    let private = "https://gchat.qpic.cn/offpic_new/1234567//synthetic-image/0?term=2&is_origin=1";
    let url = Remote::parse(private).unwrap();
    assert_eq!(url.url(Quality::Preview).as_str(), private);
    assert!(url.0.nt.is_none());
    assert!(Remote::parse(&format!("{private}&redirect=elsewhere")).is_none());
    assert!(Remote::parse(&private.replace("//synthetic", "/synthetic")).is_none());
}

#[test]
fn market_face_sources_reject_foreign_hosts_paths_queries_and_sizes() {
    assert!(Remote::parse(FACE).is_some());
    assert!(Remote::parse(&FACE.replace("https:", "http:")).is_none());
    assert!(Remote::parse(&FACE.replace("gxh.vip.qq.com", "gxh.vip.qq.com.invalid")).is_none());
    assert!(Remote::parse(&FACE.replace("/fa/", "/fb/")).is_none());
    assert!(Remote::parse(&FACE.replace("raw300.gif", "raw300.gif?redirect=1")).is_none());
    assert!(Remote::parse(&FACE.replace("raw300.gif", "raw300.exe")).is_none());
    assert!(Remote::parse(&FACE.replace("raw300.gif", "raw0.gif")).is_none());
    assert!(Remote::parse(&FACE.replace("raw300.gif", "raw99999.gif")).is_none());
    assert!(Remote::parse(&FACE.replace("raw300.gif", "../raw300.gif")).is_none());
}

#[test]
fn decode_budget_rejection_offers_the_large_image_path_without_mislabeling_damage() {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(16_385, 1)
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    let policy = LoadPolicy::Chat {
        limit: 32 << 20,
        archive: false,
    };
    let size = bytes.get_ref().len() as u64;
    assert!(size < 1 << 20);
    assert_eq!(
        validation_error(
            validate(bytes.get_ref().clone()).unwrap_err(),
            policy,
            Quality::Original,
            size
        ),
        LoadError::SizedLimit(ChatImageLimit::DecodeBudget, size),
    );
    assert_eq!(
        validation_error(
            validate(bytes.into_inner()).unwrap_err(),
            policy,
            Quality::Preview,
            size
        ),
        LoadError::Limit(ChatImageLimit::DecodeBudget),
    );
    let truncated_png = b"\x89PNG\r\n\x1a\n";
    assert_eq!(
        validation_error(
            validate(truncated_png.to_vec()).unwrap_err(),
            policy,
            Quality::Original,
            truncated_png.len() as u64
        )
        .message(),
        Some("图片无法解码，数据可能不完整或已损坏"),
    );
}

#[test]
fn chat_image_above_the_old_download_limit_still_decodes_within_pixel_budget() {
    use image::{
        ImageEncoder as _,
        codecs::png::{CompressionType, FilterType, PngEncoder},
    };
    let mut body = Vec::new();
    PngEncoder::new_with_quality(
        &mut body,
        CompressionType::Uncompressed,
        FilterType::NoFilter,
    )
    .write_image(
        &vec![24; 3072 * 2048 * 3],
        3072,
        2048,
        image::ExtendedColorType::Rgb8,
    )
    .unwrap();
    assert!(body.len() > MAX_IMAGE_BYTES && body.len() < CHAT_IMAGE_BUFFER_BYTES);
    assert!(validate(body).is_ok());
}

#[tokio::test]
async fn chat_download_rejects_both_declared_and_streamed_oversize_responses() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = Url::parse(&format!("http://{}/image", listener.local_addr().unwrap())).unwrap();
    let serve = tokio::spawn(async move {
        for response in [
            b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 20\r\n\r\n12345678901234567890".as_slice(),
            b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 20\r\n\r\n12345678901234567890".as_slice(),
            b"HTTP/1.1 200 OK\r\nConnection: close\r\nTransfer-Encoding: chunked\r\n\r\n5\r\n12345\r\n5\r\n67890\r\n0\r\n\r\n".as_slice(),
            b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 9437184\r\n\r\n".as_slice(),
            b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 20971520\r\n\r\n".as_slice(),
        ] {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = [0u8; 1024];
            assert_ne!(socket.read(&mut request).await.unwrap(), 0);
            socket.write_all(response).await.unwrap();
        }
    });
    let client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(3))
        .build()
        .unwrap();
    for (quality, expected) in [
        (
            Quality::Original,
            LoadError::SizedLimit(ChatImageLimit::Configured(8), 20),
        ),
        (
            Quality::Preview,
            LoadError::Limit(ChatImageLimit::Configured(8)),
        ),
        (
            Quality::Original,
            LoadError::Limit(ChatImageLimit::Configured(8)),
        ),
    ] {
        let result =
            download_limited(&client, endpoint.clone(), DownloadLimit::chat(8), quality).await;
        assert_eq!(result, Err(expected));
    }
    // 服务先后声明 9 MiB 和 20 MiB；+1 在读取响应正文前分别触发配置限额和发送上限。
    let config_limit = 8 << 20;
    assert_eq!(
        download_limited(
            &client,
            endpoint.clone(),
            DownloadLimit::repeat(config_limit),
            Quality::Original,
        )
        .await,
        Err(LoadError::SizedLimit(
            ChatImageLimit::Configured(config_limit),
            9 << 20
        ))
    );
    assert_eq!(
        download_limited(
            &client,
            endpoint,
            DownloadLimit::repeat(64 << 20),
            Quality::Original
        )
        .await,
        Err(LoadError::Legacy(REPEAT_SEND_LIMIT))
    );
    serve.await.unwrap();
}

#[test]
fn cached_archive_reports_original_file_size_not_generated_preview_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("original.png");
    let mut original = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(1300, 12)
        .write_to(&mut original, image::ImageFormat::Png)
        .unwrap();
    let original = original.into_inner();
    std::fs::write(&path, &original).unwrap();
    let Some(LoadedImage::Archived {
        original_size,
        preview: Some(preview),
        staged: None,
    }) = cached_archive(&path, 1 << 20)
    else {
        panic!("已缓存原图应能生成缩小预览");
    };
    assert_eq!(original_size, original.len() as u64);
    assert_ne!(original_size, preview.len() as u64);
}

const CLASSIC: &str =
    "https://gchat.qpic.cn/gchatpic_new/11/22-33-0123456789abcdef0123456789abcdef/0";

#[tokio::test]
async fn manual_ftn_load_renews_once_and_refuses_a_non_qq_reply() {
    let signed = |key: &str| {
        format!(
            "https://tjc-download.ftn.qq.com/?ver=2&rkey={}",
            key.repeat(64)
        )
    };
    let old = signed("aa");
    let fresh = signed("bb");
    let remote = Remote::parse(&old).unwrap();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let handle = BridgeHandle::new("1".into(), tx);
    assert_eq!(
        remote
            .recover::<(), _, _>(&handle, Quality::Preview, |_, _| ready(Ok(None)))
            .await,
        Err(LoadError::Unavailable)
    );
    assert!(rx.try_recv().is_err(), "自动加载不向 Bridge 刷新 FTN 附件");
    let good = fresh.clone();
    let responder = tokio::spawn(async move {
        for reply in [good, "https://third-party.invalid/image.jpg".into()] {
            let Some(IcaCommand::RefreshMessageFileUrl {
                message_id,
                result_tx,
            }) = rx.recv().await
            else {
                panic!("应刷新原消息的单一文件附件");
            };
            assert_eq!(message_id, "synthetic-original");
            result_tx.send(Ok(reply)).unwrap();
        }
    });
    let mut paths = Vec::new();
    let loaded = remote
        .recover_with_file(
            &handle,
            Quality::Original,
            Some("synthetic-original"),
            |url, quality| {
                assert_eq!(quality, Quality::Original);
                paths.push(url.to_string());
                ready(Ok((url.as_str() == fresh).then_some(42)))
            },
        )
        .await;
    assert_eq!(loaded, Ok((42, Quality::Original)));
    assert_eq!(paths, [old.clone(), fresh]);
    let rejected = remote
        .recover_with_file::<(), _, _>(
            &handle,
            Quality::Original,
            Some("synthetic-original"),
            |url, _| {
                assert_eq!(url.as_str(), old);
                ready(Ok(None))
            },
        )
        .await;
    assert_eq!(rejected, Err(LoadError::RefreshFailed));
    responder.await.unwrap();
}

#[test]
fn nt_cache_identity_survives_refresh_without_crossing_accounts_rooms_or_quality() {
    let old = Remote::parse(URL).unwrap();
    let current =
        Remote::parse("https://gchat.qpic.cn/download?appid=1407&fileid=demo%2Bfile&rkey=new")
            .unwrap();
    let key = old.cache_keys(1, -2, Quality::Preview);
    assert_eq!(
        key.stable,
        current.cache_keys(1, -2, Quality::Preview).stable
    );
    assert_ne!(
        key.legacy,
        current.cache_keys(1, -2, Quality::Preview).legacy
    );
    for changed in [
        current.cache_keys(2, -2, Quality::Preview),
        current.cache_keys(1, -3, Quality::Preview),
        current.cache_keys(1, -2, Quality::Original),
        Remote::parse(&URL.replace("demo", "other"))
            .unwrap()
            .cache_keys(1, -2, Quality::Preview),
    ] {
        assert_ne!(key.stable, changed.stable);
    }
}

#[tokio::test]
async fn recover_preserves_signed_queries_and_only_refreshes_the_original_once() {
    // 经典图源：允许全零模板和大写摘要，预览缺失时按原查询串取原图，不发送 NT 刷新命令。
    assert!(
        Remote::parse(
            "https://gchat.qpic.cn/gchatpic_new/0/0-0-0123456789ABCDEF0123456789ABCDEF/0"
        )
        .is_some()
    );
    let classic = format!("{CLASSIC}?term=2&is_origin=0&rkey=demo%2Bvalue%3D");
    let remote = Remote::parse(&classic).unwrap();
    assert!(Remote::parse(&classic.replace("/0?", "/720?")).is_some());
    let (tx, mut rx) = mpsc::unbounded_channel();
    let handle = BridgeHandle::new("1".into(), tx);
    let preview = remote
        .recover(&handle, Quality::Preview, |_, actual| {
            assert_eq!(actual, Quality::Preview, "已有 CDN 预览时不能请求原图落盘");
            ready(Ok(Some(vec![9])))
        })
        .await
        .unwrap();
    assert_eq!(preview, (vec![9], Quality::Preview));
    let result = remote
        .recover(&handle, Quality::Preview, |actual, _| {
            if actual.as_str() == classic.replace("/0?", "/720?") {
                return ready(Ok(None));
            }
            assert_eq!(actual.as_str(), classic);
            ready(Ok(Some(vec![1])))
        })
        .await
        .unwrap();
    assert_eq!(result, (vec![1], Quality::Original));
    assert!(rx.try_recv().is_err());

    // 商城表情固定地址：任意质量都只取同一次原始资源，不套规格也不触发刷新。
    let face = Remote::parse(FACE).unwrap();
    assert_eq!(face.url(Quality::Preview), face.url(Quality::Original));
    let mut face_calls = 0;
    let result = face
        .recover(&handle, Quality::Preview, |url, _| {
            face_calls += 1;
            assert_eq!(url.as_str(), FACE);
            ready(Ok(Some(vec![1])))
        })
        .await
        .unwrap();
    assert_eq!(result, (vec![1], Quality::Original));
    assert_eq!(face_calls, 1);

    // NT 地址：规格字段原地改写，其它已编码参数逐字保留；传输错误不自动重试。
    let remote = Remote::parse(&format!("{URL}&Spec=198&spec=0&x=a%20b")).unwrap();
    let (tx, _) = mpsc::unbounded_channel();
    let handle = BridgeHandle::new("1".into(), tx);
    let mut calls = 0;
    let result: Result<((), Quality), _> = remote
        .recover(&handle, Quality::Preview, |url, _| {
            calls += 1;
            assert_eq!(url.as_str(), format!("{URL}&spec=720&x=a%20b"));
            ready(Err(LoadError::DownloadFailed))
        })
        .await;
    assert_eq!(result, Err(LoadError::DownloadFailed));
    assert_eq!(calls, 1);

    // 过期地址：只按原图身份刷新一次，刷新后的地址仍须属于同一文件且不同于旧地址。
    let remote = Remote::parse(URL).unwrap();
    let new = "https://gchat.qpic.cn/download?fileid=demo%2Bfile&rkey=new";
    let (tx, mut rx) = mpsc::unbounded_channel();
    let handle = BridgeHandle::new("1".into(), tx);
    let bridge = tokio::spawn(async move {
        for reply in [new.to_owned(), new.replace("demo", "other")] {
            let Some(IcaCommand::RefreshImageUrl {
                file_id,
                app_id,
                result_tx,
            }) = rx.recv().await
            else {
                panic!("应通过图片所属账号刷新");
            };
            assert!(file_id == "demo+file" && app_id == "1407");
            assert!(result_tx.send(Ok(reply)).is_ok());
        }
    });
    let result = remote
        .recover(&handle, Quality::Original, |url, _| {
            ready(Ok(
                (url.as_str() == format!("{new}&spec=0")).then_some(vec![1, 2, 3])
            ))
        })
        .await
        .unwrap();
    assert_eq!(result, (vec![1, 2, 3], Quality::Original));
    let rejected: Result<((), Quality), _> = remote
        .recover(&handle, Quality::Original, |url, _| {
            assert!(
                url.as_str() == format!("{URL}&spec=0"),
                "禁止请求刷新后身份不匹配的地址"
            );
            ready(Ok(None))
        })
        .await;
    assert_eq!(rejected, Err(LoadError::RefreshFailed));
    bridge.await.unwrap();
}

#[tokio::test]
async fn qq_expired_key_response_refreshes_before_requesting_the_original() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/image", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        for body in [
            r#"{"retcode":-5503007,"retmsg":"rkey expired"}"#,
            r#"{"retcode":-1}"#,
        ] {
            let (mut socket, _) = listener.accept().await.unwrap();
            assert_ne!(socket.read(&mut [0; 1024]).await.unwrap(), 0);
            let response = format!(
                "HTTP/1.1 400 Bad Request\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(response.as_bytes()).await.unwrap();
        }
    });
    let client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(3))
        .build()
        .unwrap();
    let old = URL.replace("multimedia.nt.qq.com.cn", "gchat.qpic.cn");
    let remote = Remote::parse(&old).unwrap();
    let new = URL.replace("rkey=old", "rkey=new");
    let expected_new = format!("{new}&spec=720");
    let (tx, mut rx) = mpsc::unbounded_channel();
    let handle = BridgeHandle::new("1".into(), tx);
    let bridge = async {
        let Some(IcaCommand::RefreshImageUrl {
            file_id,
            app_id,
            result_tx,
        }) = rx.recv().await
        else {
            panic!("QQ 返回凭据过期时应请求 Bridge 刷新");
        };
        assert_eq!((file_id.as_str(), app_id.as_str()), ("demo+file", "1407"));
        result_tx.send(Ok(new)).unwrap();
    };
    let load = || {
        remote.recover(&handle, Quality::Preview, |url, actual| {
            let client = &client;
            let endpoint = &endpoint;
            let expected_new = &expected_new;
            let old = &old;
            async move {
                assert_eq!(actual, Quality::Preview, "凭据过期后不应请求旧原图");
                if url.as_str() == expected_new {
                    return Ok(Some(vec![7]));
                }
                assert_eq!(url.as_str(), format!("{old}&spec=720"));
                let response = client.get(endpoint).send().await.unwrap();
                check_image_response(response, true).await?;
                Ok(None)
            }
        })
    };
    let (recovered, ()) = tokio::time::timeout(Duration::from_secs(4), async {
        tokio::join!(load(), bridge)
    })
    .await
    .unwrap();
    assert_eq!(recovered, Ok((vec![7], Quality::Preview)));
    assert_eq!(load().await, Err(LoadError::DownloadFailed));
    assert!(rx.try_recv().is_err(), "普通 HTTP 400 不应触发刷新");
    server.await.unwrap();
}
