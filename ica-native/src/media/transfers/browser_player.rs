//! 临时本机播放页：视频由浏览器直接从原链接加载，客户端不代理、不缓存视频。

use std::{
    io,
    net::{Ipv4Addr, TcpListener},
    time::Duration,
};

use axum::{
    Router,
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::IntoResponse,
    routing::get,
};
use rand::distr::{Alphanumeric, SampleString};
use reqwest::Url;
use tokio::sync::Semaphore;

#[cfg(test)]
#[path = "tests/browser_player.rs"]
mod tests;

const PLAYER_HTML: &str = include_str!("browser_player.html");
static PLAYERS: Semaphore = Semaphore::const_new(8);

pub fn start(source: &Url) -> io::Result<Url> {
    let permit = PLAYERS
        .try_acquire()
        .map_err(|_| io::ErrorKind::WouldBlock)?;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    listener.set_nonblocking(true)?;
    let authority = listener.local_addr()?.to_string();
    let path = format!("/play/{}", Alphanumeric.sample_string(&mut rand::rng(), 32));
    let url = Url::parse(&format!("http://{authority}{path}")).map_err(io::Error::other)?;
    let page = PLAYER_HTML.replace("__VIDEO_SOURCE__", &escape_attribute(source.as_str()));
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let router = Router::new().route(&path, get(move |headers: HeaderMap| async move {
        if headers.get(header::HOST).and_then(|value| value.to_str().ok()) != Some(&authority) {
            return StatusCode::NOT_FOUND.into_response();
        }
        tracing::info!("浏览器请求本机视频播放页");
        ([
            (header::CONTENT_TYPE, HeaderValue::from_static("text/html; charset=utf-8")),
            (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
            (header::REFERRER_POLICY, HeaderValue::from_static("no-referrer")),
            (header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff")),
            (header::CONTENT_SECURITY_POLICY, HeaderValue::from_static("default-src 'none'; media-src https: http:; style-src 'unsafe-inline'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'")),
        ], page).into_response()
    }));
    std::thread::Builder::new()
        .name("ica-video-page".into())
        .spawn(move || {
            let _permit = permit;
            runtime.block_on(async {
                match tokio::net::TcpListener::from_std(listener) {
                    Ok(listener) => {
                        // 浏览器加载页面后独立取流，不需要继续保留本地监听。
                        let result = tokio::time::timeout(Duration::from_secs(45), async {
                            axum::serve(listener, router).await
                        })
                        .await;
                        if let Ok(Err(error)) = result {
                            log_server_error(&error);
                        }
                    }
                    Err(error) => log_server_error(&error),
                }
            });
        })?;
    Ok(url)
}

fn log_server_error(error: &io::Error) {
    tracing::warn!(error_kind = ?error.kind(), os_code = ?error.raw_os_error(), "本机视频播放页监听失败");
}

fn escape_attribute(source: &str) -> String {
    source
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
