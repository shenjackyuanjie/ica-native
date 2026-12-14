//! 通讯录与群成员导出：CSV 转义与落盘（B17/E14）。

use std::fmt::Write as _;
use std::path::Path;

use serde_json::{Value, json};

use crate::directory::Member;

pub fn escape_csv(field: &str) -> String {
    let safe = if field.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        format!("'{field}")
    } else {
        field.to_owned()
    };
    if safe.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", safe.replace('"', "\"\""))
    } else {
        safe
    }
}

pub fn export_contacts_to(
    path: &Path,
    rows: &[crate::directory::contacts::Contact],
    group: bool,
) -> Result<(), &'static str> {
    let ext_json = path
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("json"));
    let data = if ext_json {
        let items: Vec<Value> = rows
            .iter()
            .map(|c| {
                json!({
                    "id": c.remote.unsigned_abs(),
                    "kind": if group { "group" } else { "friend" },
                    "name": c.name,
                    "original": c.original,
                    "remark": c.remark,
                })
            })
            .collect();
        serde_json::to_vec_pretty(&items).map_err(|_| "编码导出数据失败")?
    } else {
        let mut csv = String::from("id,kind,name,original,remark\n");
        let kind = if group { "group" } else { "friend" };
        for c in rows {
            let _ = writeln!(
                csv,
                "{},{},{},{},{}",
                c.remote.unsigned_abs(),
                kind,
                escape_csv(&c.name),
                escape_csv(&c.original),
                escape_csv(&c.remark),
            );
        }
        csv.into_bytes()
    };
    std::fs::write(path, data).map_err(|_| "写入导出文件失败，请检查权限")
}

pub fn export_members_to(path: &Path, members: &[Member]) -> Result<(), &'static str> {
    let ext_json = path
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("json"));
    let data = if ext_json {
        let items: Vec<Value> = members
            .iter()
            .map(|m| {
                json!({
                    "user_id": m.id,
                    "name": m.name(),
                    "nickname": m.nickname,
                    "card": m.card,
                    "remark": m.remark,
                    "role": m.role,
                    "title": m.title,
                    "level": m.level,
                })
            })
            .collect();
        serde_json::to_vec_pretty(&items).map_err(|_| "编码成员列表失败")?
    } else {
        let mut csv = String::from("user_id,name,nickname,card,remark,role,title,level\n");
        for m in members {
            let _ = writeln!(
                csv,
                "{},{},{},{},{},{},{},{}",
                m.id,
                escape_csv(m.name()),
                escape_csv(&m.nickname),
                escape_csv(&m.card),
                escape_csv(&m.remark),
                escape_csv(&m.role),
                escape_csv(&m.title),
                escape_csv(&m.level),
            );
        }
        csv.into_bytes()
    };
    std::fs::write(path, data).map_err(|_| "写入成员文件失败，请检查权限")
}
