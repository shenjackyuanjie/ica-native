//! 独立的磁盘缓存浏览器。窗口与偏好草稿分开持有，关闭任一方不影响另一方。

mod duplicates;
mod table;
mod worker;

use crate::app::i18n::{Text, text};
use crate::media::cache_overview::{DEFAULT_PAGE_SIZE, Query};
use cpui::{Key, Ui, Window};
use worker::Page;

#[must_use]
pub fn window() -> Window {
    Window::named("chat-cache-overview")
}

pub fn open(ui: &mut Ui<'_>) {
    let (w, h) = ui.window_monitor().map_or((1320., 820.), |m| {
        (
            (m.work_area.w - 32.).clamp(1., 1320.),
            (m.work_area.h - 56.).clamp(1., 820.),
        )
    });
    let options = crate::app::windows::options(text(ui).cache_overview_title)
        .size(w, h)
        .min_size(w.min(760.), h.min(460.))
        .locale(ui.locale());
    ui.open_window(window(), options);
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Store {
    #[default]
    Ordinary,
    Originals,
}

#[derive(Default)]
pub struct Panel {
    store: Store,
    page: Page,
    duplicates: duplicates::Check,
    generation: u64,
    query: Query,
    source_input: String,
    min_size_input: String,
    max_size_input: String,
    min_width_input: String,
    max_width_input: String,
    min_height_input: String,
    max_height_input: String,
    ordinary_widths: Vec<f32>,
    original_widths: Vec<f32>,
    #[cfg(test)]
    pub test_root: Option<std::path::PathBuf>,
}

impl Panel {
    fn root(&self) -> Option<std::path::PathBuf> {
        #[cfg(test)]
        let root = self.test_root.clone();
        #[cfg(not(test))]
        let root = ica_config::paths::DataPaths::current()
            .root()
            .map(std::path::Path::to_path_buf);
        root
    }

    fn load(&mut self, ui: &mut Ui<'_>, repair: bool) {
        let root = self.root();
        self.generation += 1;
        self.page.load(
            ui,
            root,
            self.store == Store::Originals,
            self.query.clone(),
            repair,
        );
        ui.request_repaint();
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
    }

    pub fn show(&mut self, ui: &mut Ui<'_>) {
        if ui.take_key(Key::Escape) {
            ui.request_close();
            return;
        }
        if self.generation == 0 {
            self.query = Query::page(DEFAULT_PAGE_SIZE);
            self.load(ui, false);
        }
        self.page.poll();
        let tr = text(ui);
        ui.set_title(tr.cache_overview_title);
        ui.column().w_fill().h_fill().p(12).gap(8).children(|ui| {
            let before = self.store;
            let mut reload = false;
            let mut repair = false;
            ui.row().w_fill().gap(8).items_center().children(|ui| {
                ui.segmented(&mut self.store)
                    .w_fill()
                    .aria_label(tr.cache_overview_title)
                    .children(|g| {
                        g.item(Store::Ordinary, tr.cache_overview_ordinary);
                        g.item(Store::Originals, tr.cache_overview_originals);
                    });
                reload = ui
                    .button(tr.cache_overview_reload)
                    .ghost()
                    .disabled(self.page.loading)
                    .clicked();
                if self.store == Store::Ordinary {
                    if ui
                        .button(tr.cache_dedup_check)
                        .ghost()
                        .tooltip(tr.cache_dedup_scope)
                        .disabled(self.duplicates.busy() || self.page.loading)
                        .clicked()
                    {
                        self.duplicates.start(ui, self.root(), None);
                    }
                    repair = ui
                        .button(tr.cache_overview_refresh)
                        .ghost()
                        .disabled(
                            self.page.loading
                                || !matches!(self.duplicates, duplicates::Check::Idle),
                        )
                        .clicked();
                }
            });
            if self.store != before {
                self.clear_filters();
                self.query = Query::page(self.query.limit);
                reload = true;
            }
            // 换库或手动刷新时重新读取原文件；仅排序、翻页和筛选可复用预览。
            if reload || repair {
                self.page.inventory = None;
            }
            let originals = self.store == Store::Originals;
            if !originals {
                reload |= self.duplicates.show(ui, tr, self.root());
                reload |= self.filters(ui, tr);
            }
            if reload || repair {
                self.load(ui, repair);
            }
            if self.page.loading {
                ui.text(tr.cache_overview_loading);
                return;
            }
            let Some(inventory) = &self.page.inventory else {
                ui.text(tr.cache_overview_unavailable);
                return;
            };
            if let Some(count) = self.page.repaired {
                ui.text(format!("{}: {count}", tr.cache_overview_refresh_done))
                    .text_sm()
                    .muted();
            }
            let end = self.query.offset + inventory.recent.len();
            let matched = inventory.matched;
            let pages = matched.div_ceil(self.query.limit).max(1);
            let mut page = self.query.offset / self.query.limit;
            // 浏览期间缓存可能被淘汰，最后一页消失时回到新的末页。
            if page >= pages {
                self.query.offset = (pages - 1) * self.query.limit;
                self.load(ui, false);
                return;
            }
            table::summary(ui, tr, inventory, originals);
            let widths = if originals {
                &mut self.original_widths
            } else {
                &mut self.ordinary_widths
            };
            let mut limit = self.query.limit;
            let mut changed = false;
            if matched == 0 {
                ui.text(if inventory.count == 0 {
                    tr.cache_overview_empty
                } else {
                    tr.cache_overview_no_match
                });
            } else {
                // 新结果使用独立的滚动和选区，拖过的列宽仍由各自的表保留。
                changed = ui.key(("cache-page", self.generation), |ui| {
                    table::show(ui, tr, &mut self.page, &mut self.query, originals, widths)
                });
                ui.row().w_fill().items_center().gap(8).children(|ui| {
                    ui.text(tr.cache_overview_page_size).muted().text_sm();
                    ui.select(
                        &mut limit,
                        &[(20usize, "20"), (50, "50"), (100, "100"), (200, "200")],
                    )
                    .w(86)
                    .aria_label(tr.cache_overview_page_size);
                    ui.text(format!("{}–{} / {matched}", self.query.offset + 1, end))
                        .text_sm()
                        .w_fill();
                    if ui.available_width() < 700. {
                        ui.pagination(&mut page, pages).simple();
                    } else {
                        ui.pagination(&mut page, pages);
                    }
                });
            }
            if changed || limit != self.query.limit {
                page = 0;
            }
            if changed || limit != self.query.limit || page * limit != self.query.offset {
                self.query.offset = page * limit;
                self.query.limit = limit;
                self.load(ui, false);
            }
        });
    }

    fn filters(&mut self, ui: &mut Ui<'_>, tr: &Text) -> bool {
        let mut apply = false;
        let mut clear = false;
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            apply = ui
                .text_input(&mut self.source_input)
                .w_fill()
                .placeholder(tr.cache_overview_source_filter)
                .submitted();
            apply |= ui
                .button(tr.cache_overview_apply_filter)
                .primary()
                .clicked();
            clear = ui.button(tr.cache_overview_clear_filter).ghost().clicked();
        });
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            ui.text(tr.cache_overview_size_filter).text_sm().muted();
            apply |= ui
                .text_input(&mut self.min_size_input)
                .w(82)
                .placeholder(tr.cache_overview_min)
                .submitted();
            ui.text("–").muted();
            apply |= ui
                .text_input(&mut self.max_size_input)
                .w(82)
                .placeholder(tr.cache_overview_max)
                .submitted();

            ui.text(tr.cache_overview_dimensions_filter)
                .text_sm()
                .muted();
            apply |= ui
                .text_input(&mut self.min_width_input)
                .w(56)
                .placeholder(tr.cache_overview_min)
                .submitted();
            ui.text("×").muted();
            apply |= ui
                .text_input(&mut self.min_height_input)
                .w(56)
                .placeholder(tr.cache_overview_min)
                .submitted();
            ui.text("–").muted();
            apply |= ui
                .text_input(&mut self.max_width_input)
                .w(56)
                .placeholder(tr.cache_overview_max)
                .submitted();
            ui.text("×").muted();
            apply |= ui
                .text_input(&mut self.max_height_input)
                .w(56)
                .placeholder(tr.cache_overview_max)
                .submitted();
        });
        if clear {
            self.clear_filters();
        }
        if clear || apply {
            self.apply_filter_inputs();
        }
        clear || apply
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
