//! 参照 Electron 616627f4 的商城应答与官方公开清单格式。

use serde_json::Value;

use super::{CDN, MAX_MANIFEST, PackKey, PackRow, SearchPage, pack_id};

pub fn pack_url(key: PackKey) -> String {
    if key.small {
        format!("{}xydata.json", small_base(key.id))
    } else {
        format!("{CDN}/club/item/parcel/{}/{}.json", key.id % 10, key.id)
    }
}

fn small_base(id: u64) -> String {
    format!("{CDN}/qqshow/admindata/comdata/vipSmallEmoji_item_{id}/")
}

fn number(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| value.as_str()?.parse().ok())
}

pub fn assets(key: PackKey, data: &Value) -> Result<Vec<(String, String)>, &'static str> {
    let mut files = Vec::new();
    if key.small {
        let data = &data["data"];
        if data["baseInfo"][0]["name"]
            .as_str()
            .is_none_or(str::is_empty)
        {
            return Err("小表情包清单无效");
        }
        for (index, item) in items(&data["itemInfo"])?.iter().enumerate() {
            let default_asset = format!("{}.png", item["id"].as_str().unwrap_or_default());
            let name = ["gif", "apng", "png"]
                .into_iter()
                .find_map(|key| item[key].as_str().filter(|s| !s.is_empty()))
                .unwrap_or(&default_asset);
            let (stem, ext) = name.split_once('.').ok_or("表情资源名无效")?;
            if stem.is_empty()
                || stem.len() > 128
                || !stem
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
                || !matches!(ext.to_ascii_lowercase().as_str(), "png" | "gif")
            {
                return Err("表情资源名无效");
            }
            files.push((
                format!("{:03}.{}", index + 1, ext),
                format!("{}{name}", small_base(key.id)),
            ));
        }
    } else {
        if number(&data["id"]) != Some(key.id) || data["name"].as_str().is_none_or(str::is_empty) {
            return Err("表情包清单与查询编号不符");
        }
        let kind = number(&data["type"])
            .filter(|kind| (1..=4).contains(kind))
            .ok_or("暂不支持此表情包类型")?;
        let height = data["supportSize"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|size| size["Height"].as_u64())
            .filter(|height| (1..=300).contains(height))
            .max()
            .unwrap_or(if matches!(kind, 1 | 4) { 200 } else { 300 });
        let ext = if kind == 2 { "png" } else { "gif" };
        for (index, item) in items(&data["imgs"])?.iter().enumerate() {
            let id = item["id"]
                .as_str()
                .filter(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
                .ok_or("表情图片编号无效")?;
            files.push((
                format!("{:03}.{ext}", index + 1),
                format!(
                    "{CDN}/club/item/parcel/item/{}/{id}/raw{height}.{ext}",
                    &id[..2]
                ),
            ));
        }
    }
    Ok(files)
}

fn items(value: &Value) -> Result<&[Value], &'static str> {
    value
        .as_array()
        .filter(|list| (1..=256).contains(&list.len()))
        .map(Vec::as_slice)
        .ok_or("表情包清单没有有效图片或图片数量超限")
}

pub fn decode_search(ack: &Value) -> Result<SearchPage, &'static str> {
    let bytes = ack
        .get(0)
        .and_then(Value::as_array)
        .filter(|a| (1..=MAX_MANIFEST).contains(&a.len()))
        .or_else(|| {
            ack.as_array().filter(|a| {
                (1..=MAX_MANIFEST).contains(&a.len()) && a.first().is_some_and(Value::is_u64)
            })
        })
        .ok_or("商城搜索应答没有有效数据")?;
    let bytes: Vec<u8> = bytes
        .iter()
        .map(|value| u8::try_from(value.as_u64()?).ok())
        .collect::<Option<_>>()
        .ok_or("商城搜索应答无效")?;
    let json = search_body(&bytes).ok_or("商城搜索协议应答无效")?;
    let response: Value = serde_json::from_slice(json).map_err(|_| "商城搜索数据无效")?;
    for entry in [&response, &response["data"]] {
        let code = &entry["ErrorCode"];
        if entry["ActionStatus"] == "FAIL"
            || code
                .as_i64()
                .or_else(|| code.as_str()?.parse().ok())
                .is_some_and(|code| code != 0)
            || entry["ret"].as_i64().is_some_and(|code| code != 0)
        {
            return Err("QQ 商城拒绝了当前搜索请求");
        }
    }
    let data = response
        .get("data")
        .filter(|data| data.is_object())
        .unwrap_or(&response);
    let entries = data["list"]
        .as_array()
        .filter(|list| list.len() <= 256)
        .ok_or("商城搜索列表无效")?;
    let next = match data["is_end"].as_bool() {
        Some(true) => None,
        Some(false) => Some(
            data["page_session"]
                .as_str()
                .filter(|s| !s.is_empty() && s.len() <= 4096)
                .ok_or("商城分页会话无效")?
                .to_owned(),
        ),
        None => return Err("商城搜索没有返回分页状态"),
    };
    let mut rows = Vec::new();
    for entry in entries {
        let app = number(&entry["appid"]).unwrap_or(0);
        if !matches!(app, 0 | 1 | 10) {
            continue;
        }
        let id = number(&entry["itemid"])
            .and_then(pack_id)
            .ok_or("商城搜索返回无效编号")?;
        let name: String = entry["name"]
            .as_str()
            .unwrap_or_default()
            .chars()
            .filter(|c| !c.is_control())
            .take(80)
            .collect();
        rows.push(PackRow {
            key: PackKey {
                id,
                small: app == 10 || number(&entry["type"]) == Some(5),
            },
            name: if name.is_empty() {
                format!("表情包 #{id}")
            } else {
                name
            },
        });
    }
    Ok(SearchPage { rows, next })
}

// WebSsoResponse 这里只读取结果码（字段 3）和 JSON（字段 4），不暴露通用协议指令。
fn search_body(mut bytes: &[u8]) -> Option<&[u8]> {
    let mut body = None;
    while !bytes.is_empty() {
        let tag = varint(&mut bytes)?;
        if tag >> 3 == 0 {
            return None;
        }
        match (tag >> 3, tag & 7) {
            (3, 0) if varint(&mut bytes)? != 0 => return None,
            (3, 0) => {}
            (4, 2) => {
                let len = usize::try_from(varint(&mut bytes)?).ok()?;
                let (payload, rest) = bytes.split_at_checked(len)?;
                body = Some(payload);
                bytes = rest;
            }
            (_, 0) => {
                varint(&mut bytes)?;
            }
            (_, kind @ (1 | 2 | 5)) => {
                let len = match kind {
                    1 => 8,
                    5 => 4,
                    _ => usize::try_from(varint(&mut bytes)?).ok()?,
                };
                bytes = bytes.get(len..)?;
            }
            _ => return None,
        }
    }
    body
}

fn varint(bytes: &mut &[u8]) -> Option<u64> {
    let mut result = 0;
    for shift in (0..64).step_by(7) {
        let (&byte, rest) = bytes.split_first()?;
        if shift == 63 && byte > 1 {
            return None;
        }
        *bytes = rest;
        result |= u64::from(byte & 127) << shift;
        if byte < 128 {
            return Some(result);
        }
    }
    None
}
