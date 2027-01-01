//! 检查和合并是两次独立的用户操作，重新查询或切换排序都不会触发写入。

use super::table::size;
use crate::{
    app::i18n::Text,
    media::cache_overview::duplicates::{self, Plan, Summary},
};
use cpui::Ui;
use std::{
    path::PathBuf,
    sync::mpsc::{self, Receiver, TryRecvError},
};

#[derive(Default)]
pub enum Check {
    #[default]
    Idle,
    Running {
        merging: bool,
        result: Receiver<Self>,
    },
    Preview(Plan),
    Finished(Summary, bool),
    Failed,
}

impl Check {
    pub fn busy(&self) -> bool {
        matches!(self, Self::Running { .. })
    }

    pub fn start(&mut self, ui: &Ui<'_>, root: Option<PathBuf>, plan: Option<Plan>) {
        let Some(root) = root else {
            *self = Self::Failed;
            return;
        };
        let merging = plan.is_some();
        let waker = ui.waker();
        let (sender, result) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("ica-cache-dedup".into())
            .spawn(move || {
                let state = if let Some(plan) = plan {
                    let expected = plan.summary.groups;
                    match duplicates::merge(&root, plan) {
                        Ok(done) => {
                            let complete = done.groups == expected;
                            Self::Finished(done, complete)
                        }
                        Err(done) => Self::Finished(done, false),
                    }
                } else {
                    duplicates::scan(&root).map_or(Self::Failed, Self::Preview)
                };
                let _ = sender.send(state);
                waker.wake();
            });
        *self = if spawned.is_ok() {
            Self::Running { merging, result }
        } else {
            Self::Failed
        };
    }

    /// 只有合并结束才需要刷新列表，包含部分成功和缓存变更跳过的情况。
    pub fn show(&mut self, ui: &mut Ui<'_>, tr: &Text, root: Option<PathBuf>) -> bool {
        let mut reload = false;
        if let Self::Running { result, merging } = self {
            match result.try_recv() {
                Ok(state) => {
                    reload = *merging;
                    *self = state;
                }
                Err(TryRecvError::Disconnected) => {
                    reload = *merging;
                    *self = Self::Failed;
                }
                Err(TryRecvError::Empty) => {
                    ui.text(if *merging {
                        tr.cache_dedup_merging
                    } else {
                        tr.cache_dedup_scanning
                    })
                    .muted();
                    return false;
                }
            }
        }
        let mut confirm = false;
        let mut close = false;
        let message = match self {
            Self::Idle | Self::Running { .. } => return false,
            Self::Failed => tr.cache_dedup_error.to_owned(),
            Self::Preview(plan) if plan.summary.copies == 0 => tr.cache_dedup_none.to_owned(),
            Self::Preview(plan) => {
                ui.text(tr.cache_dedup_scope).text_sm().muted().w_fill();
                describe(tr.cache_dedup_estimate, &plan.summary)
            }
            Self::Finished(done, complete) => {
                if !*complete {
                    ui.text(tr.cache_dedup_error).w_fill();
                }
                describe(tr.cache_dedup_done, done)
            }
        };
        let can_merge = matches!(self,Self::Preview(plan) if plan.summary.copies>0);
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            ui.text(message).w_fill();
            if can_merge {
                confirm = ui.button(tr.cache_dedup_merge).primary().clicked();
            }
            close = ui
                .button(if can_merge {
                    tr.preferences_cancel
                } else {
                    tr.account_devices_close
                })
                .ghost()
                .clicked();
        });
        if close {
            *self = Self::Idle;
        }
        if confirm && let Self::Preview(plan) = std::mem::take(self) {
            self.start(ui, root, Some(plan));
        }
        reload
    }
}

fn describe(template: &str, summary: &Summary) -> String {
    template
        .replace("{groups}", &summary.groups.to_string())
        .replace("{copies}", &summary.copies.to_string())
        .replace("{size}", &size(summary.bytes))
}
