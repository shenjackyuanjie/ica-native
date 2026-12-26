//! 关于页的软件更新状态。按偏好可在启动后后台检查，下载和安装仍必须由用户确认。

mod github;
mod install;
mod platform;
#[cfg(test)]
mod tests;

use std::ffi::OsString;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use cpui::{IconName, Ui};

use self::github::{Available, Downloaded};
pub use install::restart;

pub fn restart_args(
    mode: crate::model::Mode,
    config: Option<&Path>,
    original: impl IntoIterator<Item = OsString>,
) -> Vec<OsString> {
    match (mode, config) {
        // 即使是从启动页切到离线，重启也不默默连接默认 Bridge。
        (crate::model::Mode::Demo, _) => vec!["--offline".into()],
        (crate::model::Mode::Live, Some(path)) => vec!["--config".into(), path.as_os_str().into()],
        _ => original.into_iter().collect(),
    }
}

#[derive(Default)]
enum State {
    #[default]
    Idle,
    Checking,
    Latest,
    Available(Available),
    Downloading(Available, Arc<AtomicU64>),
    DownloadFailed(Available, &'static str),
    Ready(Downloaded),
    Failed(&'static str),
}

impl State {
    fn failed(&self, error: &'static str) -> Self {
        if let Self::Downloading(item, _) = self {
            Self::DownloadFailed(item.clone(), error)
        } else {
            Self::Failed(error)
        }
    }
}

enum Event {
    Checked(Option<Available>),
    Downloaded(Downloaded),
}

#[derive(Default)]
pub struct Panel {
    state: State,
    pending: Option<Receiver<Result<Event, &'static str>>>,
    install_requested: bool,
    startup_checked: bool,
    startup_notice: Option<String>,
}

impl Panel {
    fn begin<F>(&mut self, ui: &mut Ui<'_>, state: State, task: F)
    where
        F: std::future::Future<Output = Result<Event, &'static str>> + Send + 'static,
    {
        let (send, receive) = mpsc::channel();
        let waker = ui.waker();
        let started = std::thread::Builder::new()
            .name("ica-updater".into())
            .spawn(move || {
                let result = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|_| "无法启动更新任务")
                    .and_then(|rt| rt.block_on(task));
                let _ = send.send(result);
                waker.wake();
            });
        if started.is_ok() {
            self.state = state;
            self.pending = Some(receive);
        } else {
            self.state = state.failed("无法启动更新任务");
        }
    }

    fn poll(&mut self) {
        let Some(receive) = &self.pending else { return };
        self.state = match receive.try_recv() {
            Ok(Ok(Event::Checked(Some(available)))) => {
                if self.startup_checked {
                    self.startup_notice = Some(format!(
                        "发现新版本 {}，可在偏好设置 → 关于中更新",
                        available.version
                    ));
                }
                self.startup_checked = false;
                State::Available(available)
            }
            Ok(Ok(Event::Checked(None))) => {
                self.startup_checked = false;
                State::Latest
            }
            Ok(Ok(Event::Downloaded(file))) => State::Ready(file),
            Ok(Err(error)) => {
                self.startup_checked = false;
                self.state.failed(error)
            }
            Err(TryRecvError::Disconnected) => {
                self.startup_checked = false;
                self.state.failed("更新任务意外结束")
            }
            Err(TryRecvError::Empty) => return,
        };
        self.pending = None;
    }

    /// 按偏好在首个可用界面帧后台检查一次更新；网络失败只保留日志/状态，不阻塞启动。
    pub fn start_if_enabled(&mut self, ui: &mut Ui<'_>, enabled: bool) {
        self.poll();
        if enabled
            && !self.startup_checked
            && self.pending.is_none()
            && matches!(self.state, State::Idle)
        {
            self.startup_checked = true;
            self.begin(ui, State::Checking, async {
                if option_env!("ICA_CHANNEL") == Some("nightly") {
                    github::check_nightly().await.map(Event::Checked)
                } else {
                    github::check().await.map(Event::Checked)
                }
            });
        }
    }

    /// 取出启动检查发现的新版本提示；手动检查不会产生启动提示。
    pub fn take_startup_notice(&mut self) -> Option<String> {
        self.startup_notice.take()
    }

    pub fn show(&mut self, ui: &mut Ui<'_>) {
        let supported = platform::Platform::current().is_some();
        self.poll();
        let (status, label, busy) = if supported {
            match &self.state {
                State::Idle => ("尚未检查更新".into(), "检查更新", false),
                State::Checking => ("正在检查 GitHub 发布…".into(), "检查更新", true),
                State::Latest => ("当前已是本通道的最新版本".into(), "检查更新", false),
                State::Available(item) => match item.package {
                    Some(_) if item.installable => {
                        (format!("有新版本：{}", item.version), "更新", false)
                    }
                    Some(_) => (
                        format!(
                            "有新版本：{}；此安装方式请手动或通过包管理器更新",
                            item.version
                        ),
                        "打开发布页",
                        false,
                    ),
                    None => (
                        format!("{} 没有适用于当前平台且可校验的附件", item.version),
                        "打开发布页",
                        false,
                    ),
                },
                State::Downloading(item, progress) => {
                    let size = item.package.as_ref().map_or(1, |package| package.size);
                    let percent = progress.load(Ordering::Relaxed).saturating_mul(100) / size;
                    (
                        format!("正在下载 {}：{percent}%", item.version),
                        "更新",
                        true,
                    )
                }
                State::DownloadFailed(_, error) => ((*error).into(), "重试下载", false),
                State::Ready(file) => (
                    format!("{} 已下载并通过校验", file.version),
                    "重启并更新",
                    self.install_requested,
                ),
                State::Failed(error) => ((*error).into(), "重试", false),
            }
        } else {
            ("当前平台请从 GitHub 手动更新".into(), "打开发布页", false)
        };
        let clicked = ui.row().w_fill().gap(8).items_center().children(|ui| {
            ui.column().w_fill().gap(2).children(|ui| {
                ui.text("软件更新").font_medium();
                ui.text(&status).text_sm().muted();
            });
            ui.button(label)
                .icon(IconName::Refresh)
                .small()
                .outline()
                .disabled(busy)
                .clicked()
        });
        if let State::Downloading(item, progress) = &self.state
            && let Some(package) = &item.package
        {
            let loaded = progress.load(Ordering::Relaxed).min(package.size);
            ui.progress(loaded as f64 / package.size.max(1) as f64)
                .w_fill();
        }
        if clicked {
            if !supported
                || matches!(&self.state, State::Available(item) if item.package.is_none() || !item.installable)
            {
                if !reqwest::Url::parse(github::RELEASES)
                    .is_ok_and(|url| crate::chat::history::launch_browser(&url).is_ok())
                {
                    ui.toast("无法打开 GitHub 发布页").warning();
                }
            } else if let State::Available(item) | State::DownloadFailed(item, _) = &self.state {
                let item = item.clone();
                let progress = Arc::new(AtomicU64::new(0));
                self.begin(
                    ui,
                    State::Downloading(item.clone(), progress.clone()),
                    async move {
                        github::download(&item, &progress)
                            .await
                            .map(Event::Downloaded)
                    },
                );
            } else if matches!(self.state, State::Ready(_)) {
                self.install_requested = true;
                ui.waker().wake();
            } else if !busy {
                self.begin(ui, State::Checking, async {
                    if option_env!("ICA_CHANNEL") == Some("nightly") {
                        github::check_nightly().await.map(Event::Checked)
                    } else {
                        github::check().await.map(Event::Checked)
                    }
                });
            }
        }
        if self.pending.is_some() {
            ui.request_repaint_after(Duration::from_millis(150));
        }
    }

    /// 在宿主更新阶段消费按钮动作；锁屏时保留下载成果，但要求解锁后重新确认。
    pub fn install_requested(
        &mut self,
        unlocked: bool,
        args: impl FnOnce() -> Vec<OsString>,
    ) -> bool {
        if !std::mem::take(&mut self.install_requested) || !unlocked {
            return false;
        }
        let State::Ready(downloaded) = std::mem::take(&mut self.state) else {
            return false;
        };
        match install::prepare(downloaded, args()) {
            Ok(()) => true,
            Err(error) => {
                self.state = State::Failed(error);
                false
            }
        }
    }
}
