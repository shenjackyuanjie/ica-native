//! 公网图片外链与 QQ 协议分开：只走 HTTPS，连接时才解析并筛选实际公网地址。
use reqwest::{
    Url,
    dns::{Addrs, Name, Resolve, Resolving},
};
use std::{io, net::IpAddr};

pub fn parse(raw: &str) -> Option<Url> {
    let url = if let Some(rest) = raw.strip_prefix("http://") {
        let host = rest.split_once('/')?.0;
        // 仅升级已知历史图床，不试探任意 HTTP 服务，也不回退到明文。
        if !matches!(
            host,
            "p1.music.126.net"
                | "p2.music.126.net"
                | "p3.music.126.net"
                | "p4.music.126.net"
                | "p5.music.126.net"
                | "p6.music.126.net"
                | "imgsrc.baidu.com"
                | "tiebapic.baidu.com"
                | "pics3.baidu.com"
                | "t15.baidu.com"
                | "gamecenter.baidu.com"
                | "imge.kugou.com"
                | "singerimg.kugou.com"
                | "mmbiz.qpic.cn"
                | "mmbiz.qlogo.cn"
        ) {
            return None;
        }
        let url = Url::parse(&format!("https://{rest}")).ok()?;
        if url.as_str().strip_prefix("https://") != Some(rest) {
            return None;
        }
        url
    } else {
        Url::parse(raw).ok()?
    };
    (url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.domain().is_some_and(public_name))
    .then_some(url)
}

fn public_name(name: &str) -> bool {
    let name = name.trim_end_matches('.');
    name.rsplit_once('.').is_some_and(|(label, suffix)| {
        !label.is_empty()
            && !matches!(
                suffix,
                "localhost"
                    | "local"
                    | "internal"
                    | "lan"
                    | "home"
                    | "corp"
                    | "intranet"
                    | "test"
                    | "invalid"
                    | "example"
                    | "onion"
            )
    })
}

pub fn public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            !(a == 0
                || a >= 224
                || ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_documentation()
                || (a == 100 && (64..=127).contains(&b))
                || (a == 192 && ((b == 0 && c == 0) || (b == 88 && c == 99)))
                || (a == 198 && matches!(b, 18 | 19)))
        }
        IpAddr::V6(ip) => {
            let [a, b, ..] = ip.segments();
            // 仅当前全球单播前缀；排除保留、隧道及文档网段，同时拒绝 IPv4 映射。
            a & 0xe000 == 0x2000
                && !(a == 0x2001 && (b < 0x0200 || b == 0x0db8))
                && a != 0x2002
                && a != 0x3fff
        }
    }
}

pub struct PublicDns;

impl Resolve for PublicDns {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let name = name.as_str();
            if !public_name(name) {
                return Err(
                    io::Error::new(io::ErrorKind::PermissionDenied, "非公网图片域名").into(),
                );
            }
            // 返回经过筛选的 SocketAddr 给连接器，而不是先检查后让连接器重新查询。
            let qualified = format!("{}.", name.trim_end_matches('.'));
            let addrs = tokio::net::lookup_host((qualified.as_str(), 0))
                .await?
                .filter(|addr| public_ip(addr.ip()))
                .collect::<Vec<_>>();
            if addrs.is_empty() {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "图片域名没有公网地址",
                )
                .into());
            }
            Ok(Box::new(addrs.into_iter()) as Addrs)
        })
    }
}
