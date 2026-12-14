//! Electron 录音格式：单声道、24 kHz、16 位小端 PCM WAV。
//!
//! 该模块位于 `crate::app::audio` 之下，只负责把工作线程采集到的单声道 `f32`
//! 采样重采样到 24 kHz，并打包成与 Electron `WavEncoder` 相同的 16 位 PCM WAV 合同，
//! 从而让原生客户端录出的语音能被同一套 bridge / QQ 链路接收。
//! 实现与 CPUI 共用 `crate::ica::wav`：降采样前先过抗混叠低通，24 kHz 直采逐样本不变。

#[cfg(test)]
#[path = "tests/wav.rs"]
mod tests;

pub use crate::ica::wav::encode;
