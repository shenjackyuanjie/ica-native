//! 录音 WAV 编码：单声道、24 kHz、16 位小端 PCM，带抗混叠降采样。
//! 实现在共享的 `crate::ica::wav`，CPUI 录音与 Bridge 复用同一份代码。

pub use crate::ica::wav::{MAX_RECORD_SECONDS, encode};
