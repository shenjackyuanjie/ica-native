//! 应用日志：写入数据目录下的按分钟滚动文件，可通过 `ICA_NATIVE_LOG` / `RUST_LOG` 调整级别。

use std::{
    io,
    path::{Path, PathBuf},
};
use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::EnvFilter;

/// 日志目录：`ICA_NATIVE_DATA_DIR` 或平台数据根下的 `logs/`，没有数据根时退回临时目录。
fn log_dir() -> PathBuf {
    ica_config::paths::DataPaths::current().root().map_or_else(
        || std::env::temp_dir().join("ica-native-logs"),
        |root| root.join("logs"),
    )
}

fn filter() -> EnvFilter {
    let spec = std::env::var("ICA_NATIVE_LOG")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .or_else(|| {
            std::env::var("RUST_LOG")
                .ok()
                .filter(|value| !value.trim().is_empty())
        });
    spec.as_deref()
        .and_then(|value| EnvFilter::try_new(value).ok())
        .unwrap_or_else(|| EnvFilter::new("debug"))
}

/// 请求错误脱敏：去掉可能带账号、路径或查询串的 URL，只保留错误类别。
pub fn request_error(error: reqwest::Error) -> String {
    let timeout = error.is_timeout();
    let connect = error.is_connect();
    let status = error.status().map(|status| status.as_u16());
    let detail = error.without_url();
    format!("{detail} (timeout={timeout}, connect={connect}, status={status:?})")
}

/// 初始化全局订阅器；文件日志使用按分钟滚动并返回 guard，guard 释放时刷新缓冲。
pub fn init() -> LogGuard {
    let directory = log_dir();
    match open_file_layer(&directory) {
        Ok(Some(guard)) => LogGuard(Some(guard)),
        Ok(None) => {
            eprintln!("日志初始化失败，改用标准错误输出");
            install_stderr();
            LogGuard(None)
        }
        Err(error) => {
            eprintln!("无法创建日志文件（{:?}），改用标准错误输出", error.kind());
            install_stderr();
            LogGuard(None)
        }
    }
}

/// 保持非阻塞文件写入线程运行；退出前释放以确保日志落盘。
pub struct LogGuard(Option<WorkerGuard>);

impl Drop for LogGuard {
    fn drop(&mut self) {
        // 取走 guard 会让日志线程在进程退出前刷新完成。
        let _ = self.0.take();
    }
}

fn open_file_layer(directory: &Path) -> io::Result<Option<WorkerGuard>> {
    std::fs::create_dir_all(directory)?;
    // 按分钟切分，避免单个调试日志文件过大；tracing-appender 的后缀格式为
    // `ica-native.log.YYYY-MM-DD-HH-mm`，便于按时间快速定位问题。
    let file_appender = tracing_appender::rolling::minutely(directory, "ica-native.log");
    let (writer, guard) = tracing_appender::non_blocking(file_appender);
    if install(writer, true) {
        Ok(Some(guard))
    } else {
        Ok(None)
    }
}

fn install_stderr() {
    let _ = install(std::io::stderr, false);
}

fn install<W>(writer: W, ansi: bool) -> bool
where
    W: for<'w> tracing_subscriber::fmt::MakeWriter<'w> + Send + Sync + 'static,
{
    tracing_subscriber::fmt()
        .with_env_filter(filter())
        .with_ansi(ansi)
        .with_thread_names(true)
        .with_writer(writer)
        .try_init()
        .is_ok()
}
