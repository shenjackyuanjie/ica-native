//! 应用外壳与宿主集成：启动流程、账号与锁定、窗口、托盘、离线演示、本地存储、国际化与诊断窗口。

pub mod account;
pub mod build_info;
pub mod demo;
pub mod desktop;
pub mod i18n;
pub mod lock;
pub mod logging;
pub mod socket;
pub mod startup;
pub mod storage;
#[cfg(test)]
mod tests;
pub mod updater;
pub mod windows;
