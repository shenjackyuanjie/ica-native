//! 偏好设置里的图片缓存详情页；查询、筛选和元数据修复都在后台线程执行。

use std::sync::mpsc::{self, Receiver, TryRecvError};

use chrono::Local;
use cpui::{Scrollbar, TableColumn, Ui};

use crate::app::i18n::Text;
use crate::media::cache_overview::{self, Inventory, Query, Snapshot, SortField};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Store {
    #[default]
    Ordinary,
    Originals,
}

enum WorkerResult {
    Snapshot(Snapshot),
    Page(Store, Inventory),
    Refreshed(usize),
}

#[derive(Default)]
pub struct Panel {
    visible: bool,
    store: Store,
    pending: Option<Receiver<WorkerResult>>,
    snapshot: Snapshot,
    popout: bool,
    page_size: usize,
    query: Query,
    source_input: String,
    min_size_input: String,
    max_size_input: String,
    min_width_input: String,
    max_width_input: String,
    min_height_input: String,
    max_height_input: String,
    notice: Option<String>,
    ordinary_widths: Vec<f32>,
    original_widths: Vec<f32>,
    #[cfg(test)]
    pub test_root: Option<std::path::PathBuf>,
}

impl Panel {
    pub fn open(&mut self, ui: &mut Ui<'_>) {
        if self.visible {
            return;
        }
        self.visible = true;
        self.store = Store::Ordinary;
        self.page_size = cache_overview::DEFAULT_PAGE_SIZE;
        self.query = Query::page(self.page_size);
        self.notice = None;
        ui.request_repaint();
        self.start_initial(ui);
    }

    pub fn take_popout(&mut self) -> bool {
        std::mem::take(&mut self.popout)
    }

    fn root(&self) -> Option<std::path::PathBuf> {
        #[cfg(test)]
        if self.test_root.is_some() {
            return self.test_root.clone();
        }
        ica_config::paths::DataPaths::current()
            .root()
            .map(std::path::Path::to_path_buf)
    }

    fn start_initial(&mut self, ui: &mut Ui<'_>) {
        if self.pending.is_some() {
            return;
        }
        self.snapshot = Snapshot::default();
        let root = self.root();
        let query = self.query.clone();
        let waker = ui.waker();
        let (send, receive) = mpsc::channel();
        self.pending = std::thread::Builder::new()
            .name("ica-cache-overview".into())
            .spawn(move || {
                let _ = send.send(WorkerResult::Snapshot(cache_overview::read_with_query(
                    root.as_deref(),
                    query,
                )));
                waker.wake();
            })
            .ok()
            .map(|_| receive);
    }

    fn start_page(&mut self, ui: &mut Ui<'_>, append: bool) {
        if self.pending.is_some() {
            return;
        }
        let store = self.store;
        let mut query = self.query.clone();
        if append {
            query.offset = self
                .inventory()
                .map_or(0, |inventory| inventory.recent.len());
        } else {
            query.offset = 0;
        }
        let root = self.root();
        let waker = ui.waker();
        let (send, receive) = mpsc::channel();
        self.pending = std::thread::Builder::new()
            .name("ica-cache-overview-page".into())
            .spawn(move || {
                let page =
                    cache_overview::read_page(root.as_deref(), store == Store::Originals, &query)
                        .unwrap_or_default();
                let _ = send.send(WorkerResult::Page(store, page));
                waker.wake();
            })
            .ok()
            .map(|_| receive);
    }

    fn start_refresh(&mut self, ui: &mut Ui<'_>) {
        if self.pending.is_some() {
            return;
        }
        let root = self.root();
        let waker = ui.waker();
        let (send, receive) = mpsc::channel();
        self.pending = std::thread::Builder::new()
            .name("ica-cache-metadata".into())
            .spawn(move || {
                let changed = cache_overview::refresh_metadata(root.as_deref());
                let _ = send.send(WorkerResult::Refreshed(changed));
                waker.wake();
            })
            .ok()
            .map(|_| receive);
    }

    fn inventory(&self) -> Option<&Inventory> {
        match self.store {
            Store::Ordinary => self.snapshot.ordinary.as_ref(),
            Store::Originals => self.snapshot.originals.as_ref(),
        }
    }

    fn inventory_mut(&mut self, store: Store) -> &mut Option<Inventory> {
        match store {
            Store::Ordinary => &mut self.snapshot.ordinary,
            Store::Originals => &mut self.snapshot.originals,
        }
    }

    fn apply(&mut self, result: WorkerResult, ui: &mut Ui<'_>) {
        match result {
            WorkerResult::Snapshot(snapshot) => self.snapshot = snapshot,
            WorkerResult::Page(store, mut page) => {
                let inventory = self.inventory_mut(store);
                if let Some(current) = inventory {
                    current.recent.append(&mut page.recent);
                    current.has_more = page.has_more;
                    current.matched = page.matched;
                    current.matched_bytes = page.matched_bytes;
                    current.database_bytes = page.database_bytes;
                    current.wal_bytes = page.wal_bytes;
                    current.journal_mode = page.journal_mode;
                } else {
                    *inventory = Some(page);
                }
            }
            WorkerResult::Refreshed(changed) => {
                self.notice = Some(format!(
                    "{}: {changed}",
                    crate::app::i18n::text(ui).cache_overview_refresh_done
                ));
                self.pending = None;
                self.start_initial(ui);
                return;
            }
        }
        self.pending = None;
    }

    fn apply_filter_inputs(&mut self) {
        self.query.offset = 0;
        self.query.source.clone_from(&self.source_input);
        self.query.min_bytes = parse_size(&self.min_size_input);
        self.query.max_bytes = parse_size(&self.max_size_input);
        self.query.min_width = self.min_width_input.trim().parse().ok();
        self.query.max_width = self.max_width_input.trim().parse().ok();
        self.query.min_height = self.min_height_input.trim().parse().ok();
        self.query.max_height = self.max_height_input.trim().parse().ok();
    }

    fn clear_filters(&mut self) {
        self.source_input.clear();
        self.min_size_input.clear();
        self.max_size_input.clear();
        self.min_width_input.clear();
        self.max_width_input.clear();
        self.min_height_input.clear();
        self.max_height_input.clear();
        self.query.source.clear();
        self.query.min_bytes = None;
        self.query.max_bytes = None;
        self.query.min_width = None;
        self.query.max_width = None;
        self.query.min_height = None;
        self.query.max_height = None;
    }

    pub fn show(&mut self, ui: &mut Ui<'_>) -> bool {
        if let Some(pending) = self.pending.take() {
            match pending.try_recv() {
                Ok(result) => self.apply(result, ui),
                Err(TryRecvError::Disconnected) => {}
                Err(TryRecvError::Empty) => self.pending = Some(pending),
            }
        }
        if !self.visible {
            return false;
        }
        let tr = crate::app::i18n::text(ui);
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            ui.text(tr.cache_overview_title).font_semibold().w_fill();
            let refresh = ui.button(tr.cache_overview_refresh).ghost().clicked();
            if refresh && self.pending.is_none() {
                self.start_refresh(ui);
            }
            if ui.button(tr.cache_overview_popout).ghost().clicked() {
                self.popout = true;
            }
            if ui.button(tr.cache_overview_back).ghost().clicked() {
                self.visible = false;
                ui.request_repaint();
            }
        });
        ui.text(tr.cache_overview_scope).w_fill().muted().text_sm();
        if let Some(notice) = &self.notice {
            ui.text(notice).text_sm().muted();
        }
        ui.segmented(&mut self.store)
            .w_fill()
            .aria_label(tr.cache_overview_title)
            .children(|g| {
                g.item(Store::Ordinary, tr.cache_overview_ordinary);
                g.item(Store::Originals, tr.cache_overview_originals);
            });
        if self.store == Store::Ordinary {
            filter_bar(self, ui, tr);
        } else {
            paging_bar(self, ui, tr);
        }
        let originals = self.store == Store::Originals;
        let (inventory, hint, time) = if originals {
            (
                self.snapshot.originals.as_ref(),
                tr.cache_overview_originals_hint,
                tr.cache_overview_modified,
            )
        } else {
            (
                self.snapshot.ordinary.as_ref(),
                tr.cache_overview_ordinary_hint,
                tr.cache_overview_recent_use,
            )
        };
        let mut widths = if originals {
            std::mem::take(&mut self.original_widths)
        } else {
            std::mem::take(&mut self.ordinary_widths)
        };
        let mut load_more = false;
        ui.key(("cache-overview", originals), |ui| {
            ui.column().w_fill().h_fill().gap(8).children(|ui| {
                ui.text(hint).w_fill().muted().text_sm();
                if self.pending.is_some() {
                    ui.text(tr.cache_overview_loading);
                } else if let Some(inventory) = inventory {
                    load_more = show_inventory(ui, tr, inventory, time, originals, &mut widths);
                } else {
                    ui.text(tr.cache_overview_unavailable);
                }
            });
        });
        if originals {
            self.original_widths = widths;
        } else {
            self.ordinary_widths = widths;
        }
        if load_more && self.pending.is_none() {
            self.start_page(ui, true);
        }
        self.visible
    }
}

fn filter_bar(panel: &mut Panel, ui: &mut Ui<'_>, tr: &Text) {
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        ui.text_input(&mut panel.source_input)
            .w_fill()
            .placeholder(tr.cache_overview_source_filter);
        ui.select(
            &mut panel.page_size,
            &[
                (20usize, "20"),
                (50, "50"),
                (100, "100"),
                (200, "200"),
                (cache_overview::MAX_PAGE_SIZE, tr.cache_overview_all),
            ],
        )
        .w(96)
        .aria_label(tr.cache_overview_page_size);
        ui.select(
            &mut panel.query.sort,
            &[
                (SortField::Recent, tr.cache_overview_sort_recent),
                (SortField::Size, tr.cache_overview_sort_size),
                (SortField::Width, tr.cache_overview_sort_width),
                (SortField::Height, tr.cache_overview_sort_height),
                (SortField::Source, tr.cache_overview_sort_source),
            ],
        )
        .w(130)
        .aria_label(tr.cache_overview_sort);
        if ui
            .button(if panel.query.descending {
                tr.cache_overview_descending
            } else {
                tr.cache_overview_ascending
            })
            .small()
            .clicked()
        {
            panel.query.descending = !panel.query.descending;
        }
    });
    ui.row().w_fill().gap(6).items_center().children(|ui| {
        ui.text(tr.cache_overview_size_filter).text_sm().muted();
        ui.text_input(&mut panel.min_size_input)
            .w(82)
            .placeholder(tr.cache_overview_min);
        ui.text("–").muted();
        ui.text_input(&mut panel.max_size_input)
            .w(82)
            .placeholder(tr.cache_overview_max);
        ui.text(tr.cache_overview_mib).muted().text_sm();
        ui.text(tr.cache_overview_dimensions_filter)
            .text_sm()
            .muted();
        ui.text_input(&mut panel.min_width_input)
            .w(56)
            .placeholder(tr.cache_overview_min);
        ui.text("×").muted();
        ui.text_input(&mut panel.min_height_input)
            .w(56)
            .placeholder(tr.cache_overview_min);
        ui.text("–").muted();
        ui.text_input(&mut panel.max_width_input)
            .w(56)
            .placeholder(tr.cache_overview_max);
        ui.text("×").muted();
        ui.text_input(&mut panel.max_height_input)
            .w(56)
            .placeholder(tr.cache_overview_max);
    });
    ui.row().w_fill().gap(8).children(|ui| {
        if ui
            .button(tr.cache_overview_apply_filter)
            .primary()
            .clicked()
        {
            panel.apply_filter_inputs();
            panel.query.limit = panel.page_size;
            panel.start_page(ui, false);
        }
        if ui.button(tr.cache_overview_clear_filter).ghost().clicked() {
            panel.clear_filters();
            panel.query.limit = panel.page_size;
            panel.start_page(ui, false);
        }
    });
}

fn paging_bar(panel: &mut Panel, ui: &mut Ui<'_>, tr: &Text) {
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        ui.text(tr.cache_overview_page_size).text_sm().muted();
        ui.select(
            &mut panel.page_size,
            &[
                (20usize, "20"),
                (50, "50"),
                (100, "100"),
                (200, "200"),
                (cache_overview::MAX_PAGE_SIZE, tr.cache_overview_all),
            ],
        )
        .w(96);
        if ui.button(tr.cache_overview_reload).ghost().clicked() {
            panel.query.limit = panel.page_size;
            panel.start_page(ui, false);
        }
    });
}

fn show_inventory(
    ui: &mut Ui<'_>,
    tr: &Text,
    inventory: &Inventory,
    time: &str,
    originals: bool,
    widths: &mut Vec<f32>,
) -> bool {
    let matched = if inventory.matched == 0 && inventory.count > 0 {
        inventory.count
    } else {
        inventory.matched
    };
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
        ui.text(summary).font_medium().w_fill();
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
    if inventory.count == 0 {
        ui.text(tr.cache_overview_empty);
        return false;
    }
    ui.text(format!(
        "{}: {} / {}",
        tr.cache_overview_recent,
        inventory.recent.len(),
        matched
    ))
    .w_fill()
    .muted()
    .text_sm();
    let columns = if originals {
        vec![
            TableColumn::new(time).w(160).resizable(),
            TableColumn::new(tr.cache_overview_format)
                .w(100)
                .resizable(),
            TableColumn::new(tr.cache_overview_bytes).w(110).resizable(),
        ]
    } else {
        vec![
            TableColumn::new(time).w(160).resizable(),
            TableColumn::new(tr.cache_overview_dimensions)
                .w(130)
                .resizable(),
            TableColumn::new(tr.cache_overview_format)
                .w(100)
                .resizable(),
            TableColumn::new(tr.cache_overview_source)
                .w(320)
                .resizable(),
            TableColumn::new(tr.cache_overview_key).w(180).resizable(),
            TableColumn::new(tr.cache_overview_bytes).w(110).resizable(),
        ]
    };
    ui.table(&columns, inventory.recent.len())
        .h_fill()
        .row_height(28)
        .scrollbar(Scrollbar::Auto)
        .scrollbar_gutter()
        .column_widths(widths)
        .show(|row, index| {
            let entry = &inventory.recent[index];
            let stamp = entry.time.map_or_else(
                || "—".to_owned(),
                |stamp| {
                    stamp
                        .with_timezone(&Local)
                        .format("%Y-%m-%d %H:%M")
                        .to_string()
                },
            );
            row.text(stamp);
            if !originals {
                let dimensions = match (entry.width, entry.height) {
                    (Some(width), Some(height)) => format!("{width} × {height}"),
                    _ => tr.cache_overview_unknown.to_owned(),
                };
                row.text(dimensions);
            }
            row.text(entry.format.as_deref().unwrap_or(tr.cache_overview_unknown));
            if !originals {
                let source = source_text(entry, tr);
                row.text(source).truncate();
            }
            if !originals {
                row.text(entry.key.as_str()).truncate().tooltip(&entry.key);
            }
            row.text(size(entry.bytes));
        });
    inventory.has_more && ui.button(tr.cache_overview_load_more).clicked()
}

fn source_text(entry: &cache_overview::Entry, tr: &Text) -> String {
    match (entry.account, entry.room, entry.message) {
        (Some(account), Some(room), Some(message)) => format!(
            "{} · 账号 {account} · 会话 {room} · 消息 {message}",
            entry.source.as_deref().unwrap_or(tr.cache_overview_unknown)
        ),
        _ => entry
            .source
            .clone()
            .unwrap_or_else(|| tr.cache_overview_unknown.to_owned()),
    }
}

fn parse_size(value: &str) -> Option<u64> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    value
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite() && *value >= 0.0)
        .map(|value| (value * 1024.0 * 1024.0) as u64)
}

fn size(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} B"),
        1024..1_048_576 => format!("{:.1} KiB", bytes as f64 / 1024.0),
        1_048_576..1_073_741_824 => format!("{:.2} MiB", bytes as f64 / 1_048_576.0),
        _ => format!("{:.2} GiB", bytes as f64 / 1_073_741_824.0),
    }
}
