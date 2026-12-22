use super::start;
use reqwest::{Client, StatusCode, Url, header};

#[tokio::test]
async fn player_serves_a_private_page_that_embeds_the_original_url() {
    let source =
        Url::parse("https://example.invalid/download?file=sample%2Bvideo&token=test%3D").unwrap();
    let player = start(&source).unwrap();
    let client = Client::builder().no_proxy().build().unwrap();
    assert_eq!(player.host_str(), Some("127.0.0.1"));
    let response = client.get(player.clone()).send().await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(response.headers()[header::REFERRER_POLICY], "no-referrer");
    assert!(
        response
            .headers()
            .get(header::CONTENT_DISPOSITION)
            .is_none()
    );
    let html = response.text().await.unwrap();
    assert!(html.contains(
        r#"<video src="https://example.invalid/download?file=sample%2Bvideo&amp;token=test%3D""#
    ));
    assert!(!html.contains("__VIDEO_SOURCE__"));
    let wrong_host = client
        .get(player.clone())
        .header(header::HOST, "example.invalid")
        .send()
        .await
        .unwrap();
    assert_eq!(wrong_host.status(), StatusCode::NOT_FOUND);
    let mut wrong_path = player;
    wrong_path.set_path("/play/incorrect");
    let wrong_token = client.get(wrong_path).send().await.unwrap();
    assert_eq!(wrong_token.status(), StatusCode::NOT_FOUND);
}
