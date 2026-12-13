use super::*;
use std::future::ready;
use tokio::sync::mpsc;

const URL: &str = "https://multimedia.nt.qq.com.cn/download?appid=1407&fileid=demo%2Bfile&rkey=old";

#[test]
fn message_cannot_supply_an_arbitrary_destination_or_ambiguous_identity() {
    assert!(Remote::parse(&URL.replace("https:", "http:")).is_none());
    assert!(Remote::parse(&URL.replace("qq.com.cn", "qq.com.cn.invalid")).is_none());
    assert!(Remote::parse(&URL.replace("/download", "/other/../download")).is_none());
    assert!(Remote::parse(&URL.replace("1407", "1000")).is_none());
    assert!(Remote::parse(&format!("{URL}&fileid=another")).is_none());
}

#[test]
fn small_encoded_file_cannot_bypass_decoder_dimension_limits() {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(16_385, 1)
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    assert!(validate(bytes.into_inner()).is_err());
}

const CLASSIC: &str =
    "https://gchat.qpic.cn/gchatpic_new/11/22-33-0123456789abcdef0123456789abcdef/0";

#[test]
fn classic_links_cannot_change_destination_or_smuggle_another_resource() {
    assert!(Remote::parse(&CLASSIC.replace("gchat.qpic.cn", "gchat.qpic.cn:8443")).is_none());
    assert!(Remote::parse(&CLASSIC.replace("https://", "https://test@")).is_none());
    assert!(Remote::parse(&CLASSIC.replace("11/", "11/../11/")).is_none());
    assert!(Remote::parse(&CLASSIC.replace("22-33-", "22-abc-")).is_none());
    assert!(Remote::parse(&CLASSIC.replace("abcdef", "abc")).is_none());
    assert!(Remote::parse(&format!("{CLASSIC}?redirect=other")).is_none());
    assert!(Remote::parse(&format!("{CLASSIC}?rkey=demo%0A")).is_none());
    assert!(Remote::parse(&format!("{CLASSIC}?term=1&term=2")).is_none());
}

#[tokio::test]
async fn classic_group_query_is_preserved_without_nt_fallback() {
    assert!(
        Remote::parse(
            "https://gchat.qpic.cn/gchatpic_new/0/0-0-0123456789ABCDEF0123456789ABCDEF/0"
        )
        .is_some()
    );
    let url = format!("{CLASSIC}?term=2&is_origin=0&rkey=demo%2Bvalue%3D");
    let remote = Remote::parse(&url).unwrap();
    assert!(Remote::parse(&url.replace("/0?", "/720?")).is_some());
    let (tx, mut rx) = mpsc::unbounded_channel();
    let handle = BridgeHandle::new("1".into(), tx);
    let result = remote
        .recover(&handle, |actual| {
            assert!(actual.as_str() == url);
            ready(Ok(None))
        })
        .await;
    assert!(result.is_err() && rx.try_recv().is_err());
}

#[tokio::test]
async fn expired_link_can_only_refresh_the_original_picture_once() {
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
        .recover(&handle, |url| {
            ready(Ok((url.as_str() == new).then_some(vec![1, 2, 3])))
        })
        .await
        .unwrap();
    assert_eq!(result, [1, 2, 3]);
    let rejected = remote
        .recover(&handle, |url| {
            assert!(url.as_str() == URL, "禁止请求刷新后身份不匹配的地址");
            ready(Ok(None))
        })
        .await;
    assert!(rejected.is_err());
    bridge.await.unwrap();
}
