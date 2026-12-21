//! Bridge 返回的语音要么已有 HTTP 地址，要么是属于该账号的 `/records` 文件名。

use reqwest::Url;

pub fn is_record_name(value: &str) -> bool {
    value
        .trim()
        .strip_suffix(".ogg")
        .is_some_and(|name| name.len() == 32 && name.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

/// 只在对应账号的 Bridge 下解析裸语音缓存文件名，不把任意相对路径当作地址。
pub fn voice_url(value: &str, bridge: Option<&str>) -> Result<Url, &'static str> {
    let value = value.trim();
    let http_url = |url: &Url| {
        matches!(url.scheme(), "http" | "https")
            && url.has_host()
            && url.username().is_empty()
            && url.password().is_none()
    };
    if let Ok(url) = Url::parse(value) {
        return http_url(&url)
            .then_some(url)
            .ok_or("语音地址不是 HTTP 或 HTTPS");
    }
    if value.is_empty() || value == "decoding" {
        return Err("Bridge 还在转换语音，请稍后重试");
    }
    // 上游将转换结果命名为内容摘要加 .ogg；不接受路径分隔符、查询参数或编码过的路径。
    if !is_record_name(value) {
        return Err("语音地址格式无效");
    }
    let mut base = bridge
        .and_then(|value| Url::parse(value).ok())
        .filter(http_url)
        .ok_or("需要连接这条语音所属的 Bridge")?;
    base.set_query(None);
    base.set_fragment(None);
    base.path_segments_mut()
        .map_err(|()| "无法定位 Bridge 语音目录")?
        .pop_if_empty()
        .push("records")
        .push(value);
    Ok(base)
}
