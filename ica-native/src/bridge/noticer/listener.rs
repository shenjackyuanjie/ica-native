//! 关闭服务代际时一并关闭已接入的 HTTP 连接，包括空闲或阻塞的连接。

use axum::serve::Listener;
use futures_util::future::BoxFuture;
use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;

pub struct RevocableListener(pub TcpListener, pub watch::Receiver<bool>);

impl Listener for RevocableListener {
    type Io = RevocableStream;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        let (stream, addr) = Listener::accept(&mut self.0).await;
        (
            RevocableStream {
                stream,
                stopped: Some(Box::pin(stopped(self.1.clone()))),
            },
            addr,
        )
    }

    fn local_addr(&self) -> io::Result<Self::Addr> {
        self.0.local_addr()
    }
}

pub async fn stopped(mut signal: watch::Receiver<bool>) {
    let _ = signal.wait_for(|&stopped| stopped).await;
}

pub struct RevocableStream {
    stream: TcpStream,
    stopped: Option<BoxFuture<'static, ()>>,
}

impl RevocableStream {
    fn check(&mut self, cx: &mut Context<'_>) -> io::Result<()> {
        if self
            .stopped
            .as_mut()
            .is_none_or(|stopped| stopped.as_mut().poll(cx).is_ready())
        {
            self.stopped = None;
            return Err(io::ErrorKind::ConnectionAborted.into());
        }
        Ok(())
    }
}

impl AsyncRead for RevocableStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        self.check(cx)?;
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}

impl AsyncWrite for RevocableStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.check(cx)?;
        Pin::new(&mut self.stream).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.check(cx)?;
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}
