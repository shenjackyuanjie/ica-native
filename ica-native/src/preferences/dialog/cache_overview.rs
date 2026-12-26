//! 消息偏好里的只读缓存详情；推送新快照时唤醒窗口，不轮询磁盘。

use std::sync::mpsc::{self, Receiver, TryRecvError};

use chrono::Local;
use cpui::Ui;

use crate::app::i18n::Text;
use crate::media::cache_overview::{self, Inventory, Snapshot};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Store {
    #[default]
    Ordinary,
    Originals,
}

#[derive(Default)]
pub struct Panel {
    visible: bool,
    store: Store,
    pending: Option<Receiver<Snapshot>>,
    snapshot: Snapshot,
    popout: bool,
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
        ui.request_repaint();
        // 返回后立刻重开时接着等同一次读取，不叠加工作线程。
        if self.pending.is_some() {
            return;
        }
        self.snapshot = Snapshot::default();
        #[cfg(test)]
        let root = self.test_root.clone();
        let waker = ui.waker();
        let (send, receive) = mpsc::channel();
        self.pending = std::thread::Builder::new()
            .name("ica-cache-overview".into())
            .spawn(move || {
                #[cfg(not(test))]
                let paths = ica_config::paths::DataPaths::current();
                #[cfg(not(test))]
                let root = paths.root();
                #[cfg(test)]
                let root = root.as_deref();
                let _ = send.send(cache_overview::read(root));
                waker.wake();
            })
            .ok()
            .map(|_| receive);
    }

    pub fn take_popout(&mut self) -> bool {
        std::mem::take(&mut self.popout)
    }

    pub fn show(&mut self, ui: &mut Ui<'_>) -> bool {
        if let Some(pending) = &self.pending {
            match pending.try_recv() {
                Ok(snapshot) => {
                    self.snapshot = snapshot;
                    self.pending = None;
                }
                Err(TryRecvError::Disconnected) => self.pending = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        if !self.visible {
            return false;
        }
        let tr = crate::app::i18n::text(ui);
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            ui.text(tr.cache_overview_title).font_semibold().w_fill();
            if ui.button(tr.cache_overview_popout).ghost().clicked() {
                self.popout = true;
            }
            if ui.button(tr.cache_overview_back).ghost().clicked() {
                self.visible = false;
                ui.request_repaint();
            }
        });
        ui.text(tr.cache_overview_scope).w_fill().muted().text_sm();
        ui.segmented(&mut self.store)
            .w_fill()
            .aria_label(tr.cache_overview_title)
            .children(|g| {
                g.item(Store::Ordinary, tr.cache_overview_ordinary);
                g.item(Store::Originals, tr.cache_overview_originals);
            });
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
        ui.key(("cache-overview", originals), |ui| {
            ui.scroll().fill().gap(8).children(|ui| {
                ui.text(hint).w_fill().muted().text_sm();
                if self.pending.is_some() {
                    ui.text(tr.cache_overview_loading);
                } else if let Some(inventory) = inventory {
                    show_inventory(ui, tr, inventory, time, originals);
                } else {
                    ui.text(tr.cache_overview_unavailable);
                }
            });
        });
        self.visible
    }
}

fn show_inventory(ui: &mut Ui<'_>, tr: &Text, inventory: &Inventory, time: &str, originals: bool) {
    ui.text(format!(
        "{}: {}  ·  {}: {}",
        tr.cache_overview_count,
        inventory.count,
        tr.cache_overview_bytes,
        size(inventory.bytes)
    ))
    .w_fill()
    .font_medium();
    if inventory.count == 0 {
        ui.text(tr.cache_overview_empty);
        return;
    }
    if inventory.recent.len() < inventory.count {
        ui.text(format!(
            "{}: {} / {}",
            tr.cache_overview_recent,
            inventory.recent.len(),
            inventory.count
        ))
        .w_fill()
        .muted()
        .text_sm();
    }
    let border = ui.theme().border;
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        ui.text(time).w_fill().muted().text_sm();
        if !originals {
            ui.text(tr.cache_overview_dimensions)
                .w(90)
                .muted()
                .text_sm();
        }
        if originals {
            ui.text(tr.cache_overview_format).w(52).muted().text_sm();
        }
        if !originals {
            ui.text(tr.cache_overview_source).w(180).muted().text_sm();
        }
        ui.text(tr.cache_overview_bytes).w(68).muted().text_sm();
    });
    for entry in &inventory.recent {
        ui.row().w_fill().h(1).bg(border);
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            let stamp = entry.time.map_or_else(
                || "—".to_owned(),
                |stamp| {
                    stamp
                        .with_timezone(&Local)
                        .format("%Y-%m-%d %H:%M")
                        .to_string()
                },
            );
            ui.text(stamp).w_fill().text_sm();
            if !originals {
                let dimensions = match (entry.width, entry.height) {
                    (Some(width), Some(height)) => format!("{width} × {height}"),
                    _ => tr.cache_overview_unknown.to_owned(),
                };
                ui.text(dimensions).w(90).text_sm();
            }
            if let Some(format) = entry.format {
                ui.text(format).w(52).text_sm();
            }
            if !originals {
                let source = match (entry.account, entry.room, entry.message) {
                    (Some(account), Some(room), Some(message)) => format!(
                        "{} · 账号 {account} · 会话 {room} · 消息 {message}",
                        entry.source.as_deref().unwrap_or(tr.cache_overview_unknown)
                    ),
                    _ => entry
                        .source
                        .clone()
                        .unwrap_or_else(|| tr.cache_overview_unknown.to_owned()),
                };
                ui.text(&source).w(180).truncate().tooltip(&source);
            }
            ui.text(size(entry.bytes)).w(68).text_sm();
        });
    }
}

fn size(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} B"),
        1024..1_048_576 => format!("{:.1} KiB", bytes as f64 / 1024.0),
        1_048_576..1_073_741_824 => format!("{:.2} MiB", bytes as f64 / 1_048_576.0),
        _ => format!("{:.2} GiB", bytes as f64 / 1_073_741_824.0),
    }
}
