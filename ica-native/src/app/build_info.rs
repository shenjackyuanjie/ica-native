//! 编译产物的版本身份：区分调试、测试和正式构建，并保留 CI 来源。
//!
//! 正式构建必须来自名称与 `CARGO_PKG_VERSION` 相同的 Git 标签；其他 release 构建
//! 只代表测试版本。GitHub Actions 会提供 `GITHUB_REF_NAME`、`GITHUB_SHA`，发布流程
//! 另写入 `ICA_BUILD_TIME`；本地构建缺少这些环境变量时显示为本地构建，不猜测仓库状态。

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    Debug,
    Test,
    Production,
}

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub fn channel() -> Channel {
    if cfg!(debug_assertions) {
        Channel::Debug
    } else if is_production() {
        Channel::Production
    } else {
        Channel::Test
    }
}

pub fn is_production() -> bool {
    option_env!("GITHUB_REF_TYPE") == Some("tag") && option_env!("GITHUB_REF_NAME") == Some(VERSION)
}

pub fn reference() -> &'static str {
    option_env!("GITHUB_REF_NAME").unwrap_or("local")
}

pub fn commit() -> &'static str {
    option_env!("GITHUB_SHA").unwrap_or("local")
}

pub fn commit_short() -> &'static str {
    let commit = commit();
    commit.get(..7).unwrap_or(commit)
}

pub fn build_time() -> &'static str {
    option_env!("ICA_BUILD_TIME").unwrap_or("local")
}
