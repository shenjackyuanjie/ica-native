//! 表头只改变查询条件，排序由存储层在 LIMIT/OFFSET 之前完成。

use super::Page;
use crate::app::i18n::Text;
use crate::media::cache_overview::{Inventory, Query, SortField};
use chrono::Local;
use cpui::{Scrollbar, Sort, SortDirection, TableColumn, Ui};

pub fn summary(ui: &mut Ui<'_>, tr: &Text, inventory: &Inventory, originals: bool) {
    let matched = inventory.matched;
    ui.row().w_fill().gap(12).items_center().children(|ui| {
        let summary = if matched == inventory.count {
            format!(
                "{}: {}  ·  {}: {}",
                tr.cache_overview_count,
                matched,
                tr.cache_overview_bytes,
                size(inventory.bytes)
            )
        } else {
            format!(
                "{}: {} / {}  ·  {}: {}",
                tr.cache_overview_count,
                matched,
                inventory.count,
                tr.cache_overview_bytes,
                size(inventory.matched_bytes)
            )
        };
        ui.text(summary)
            .font_medium()
            .w_fill()
            .tooltip(if originals {
                tr.cache_overview_originals_hint
            } else {
                tr.cache_overview_ordinary_hint
            });
        if inventory.database_bytes > 0 {
            ui.text(format!(
                "SQLite {} · WAL {}",
                size(inventory.database_bytes),
                size(inventory.wal_bytes)
            ))
            .muted()
            .text_sm();
        }
    });
}

pub fn show(
    ui: &mut Ui<'_>,
    tr: &Text,
    page: &mut Page,
    query: &mut Query,
    originals: bool,
    widths: &mut Vec<f32>,
) -> bool {
    use SortField::{Account, Format, Height, Key, Message, Recent, Room, Size, Source, Width};
    let fields: &[(SortField, &str, f32)] = if originals {
        &[
            (Recent, tr.cache_overview_modified, 195.),
            (Size, tr.cache_overview_bytes, 108.),
            (Format, tr.cache_overview_format, 96.),
            (Key, tr.cache_overview_key, 540.),
        ]
    } else {
        &[
            (Recent, tr.cache_overview_recent_use, 176.),
            (Size, tr.cache_overview_bytes, 100.),
            (Source, tr.cache_overview_source, 186.),
            (Account, tr.cache_overview_account, 114.),
            (Room, tr.cache_overview_room, 126.),
            (Message, tr.cache_overview_message, 175.),
            (Format, tr.cache_overview_format, 76.),
            (Width, tr.cache_overview_width, 70.),
            (Height, tr.cache_overview_height, 70.),
            (Key, tr.cache_overview_key, 200.),
        ]
    };
    let mut columns = vec![TableColumn::new(tr.cache_overview_preview).w(70)];
    let mut sort = None;
    for &(field, label, width) in fields {
        if field == query.sort {
            sort = Some(if query.descending {
                Sort::descending(columns.len())
            } else {
                Sort::ascending(columns.len())
            });
        }
        columns.push(TableColumn::new(label).w(width).sortable().resizable());
    }
    let count = page.inventory.as_ref().unwrap().recent.len();
    let result = ui
        .table(&columns, count)
        .h_fill()
        .row_height(52)
        .scrollbar(Scrollbar::Auto)
        .scrollbar_gutter()
        .column_widths(widths)
        .sort(&mut sort)
        .show(|row, index| {
            row.cell(|ui| page.preview(ui, index, originals, tr.cache_overview_preview));
            let item = &page.inventory.as_ref().unwrap().recent[index];
            for &(field, _, _) in fields {
                let value = match field {
                    Recent => item.time.map(|time| {
                        time.with_timezone(&Local)
                            .format("%Y-%m-%d %H:%M")
                            .to_string()
                    }),
                    Size => Some(size(item.bytes)),
                    Format => item.format.clone(),
                    Source => item.source.clone(),
                    Account => item.account.map(|id| id.to_string()),
                    Room => item.room.map(|id| id.to_string()),
                    Message => item.message.map(|id| id.to_string()),
                    Width => item.width.map(|n| n.to_string()),
                    Height => item.height.map(|n| n.to_string()),
                    Key => Some(item.key.clone()),
                };
                let value = value.as_deref().unwrap_or("—");
                row.text(value).selectable().truncate().tooltip(value);
            }
        });
    if result.sort_changed() {
        // CPUI 第三次点击会清空排序；这里维持同一列升降交替。
        if let Some(sort) = sort {
            query.sort = fields[sort.column - 1].0;
            query.descending = sort.direction == SortDirection::Descending;
        } else {
            query.descending = false;
        }
        return true;
    }
    false
}

pub fn size(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} B"),
        1024..1_048_576 => format!("{:.1} KiB", bytes as f64 / 1024.0),
        1_048_576..1_073_741_824 => format!("{:.2} MiB", bytes as f64 / 1_048_576.0),
        _ => format!("{:.2} GiB", bytes as f64 / 1_073_741_824.0),
    }
}
