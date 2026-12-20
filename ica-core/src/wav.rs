//! 录音 WAV 编码（CPUI 与 Bridge 共用）：单声道、24 kHz、16 位小端 PCM。
//! 麦克风常用 44.1/48 kHz 等更高采样率，降采样前先过加窗 sinc 低通，
//! 避免高于输出奈奎斯特的声音折回可听频段；24 kHz 直采逐样本不变。

/// Bridge 与 CPUI 约定的输出采样率；最终 WAV 固定为单声道 16 位 PCM。
pub const SAMPLE_RATE: u32 = 24_000;
/// 输入音频按原始采样率计的最短时长；不足时 [`encode`] 拒绝，避免发送极短误触录音。
pub const MIN_RECORD_MILLIS: u64 = 200;
/// 输入音频按原始采样率计的最长时长；超过时 [`encode`] 拒绝，而不是截断后悄悄发送。
pub const MAX_RECORD_SECONDS: u64 = 60;

/// 低通核单侧跨度（输入采样数）。Blackman 窗的旁瓣衰减约 74 dB，跨度 32 时 48 kHz 下的
/// 过渡带约 ±2.2 kHz，18 kHz 这类远高于截止频率的成分能被压到 -60 dB 以下。
const TAPS: i64 = 32;
/// 截止频率相对输出奈奎斯特的回退，给窗函数过渡带留余量，通带尽量平坦。
const ROLLOFF: f64 = 0.94;
/// 相位表的上限：常见麦克风采样率与 24 kHz 的最大公约数都较大，分母很小；
/// 分母过大时逐样本现算，避免为一次录音分配过大的表。
const MAX_PHASES: u64 = 512;

fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

fn sinc(x: f64) -> f64 {
    if x.abs() < 1e-9 {
        1.0
    } else {
        let px = std::f64::consts::PI * x;
        px.sin() / px
    }
}

/// 某个小数相位上的归一化抽头权重：`weights[m + TAPS]` 对应输出点前第 `m` 个输入采样。
fn kernel(phase: u64, phases: u64, cutoff: f64) -> Vec<f64> {
    let frac = phase as f64 / phases as f64;
    let width = TAPS as f64;
    let mut weights = Vec::with_capacity(2 * TAPS as usize + 1);
    let mut sum = 0.0;
    for m in -TAPS..=TAPS {
        let x = m as f64 - frac;
        let window = 0.42
            + 0.5 * (std::f64::consts::PI * x / width).cos()
            + 0.08 * (2.0 * std::f64::consts::PI * x / width).cos();
        let weight = window * sinc(cutoff * x);
        weights.push(weight);
        sum += weight;
    }
    // 归一化保证直流增益为 1，也补偿窗口边缘被截断的部分。
    if sum.abs() > f64::EPSILON {
        for weight in &mut weights {
            *weight /= sum;
        }
    }
    weights
}

/// 带抗混叠低通的重采样到 24 kHz。输入输出采样率相同时只做拷贝。
pub fn resample(samples: &[f32], input_rate: u32) -> Vec<f32> {
    if samples.is_empty() {
        return Vec::new();
    }
    let output_len = (samples.len() as u64 * u64::from(SAMPLE_RATE) + u64::from(input_rate) / 2)
        / u64::from(input_rate);
    let output_len = output_len as usize;
    if input_rate == SAMPLE_RATE {
        return samples[..output_len.min(samples.len())].to_vec();
    }
    let common = gcd(u64::from(input_rate), u64::from(SAMPLE_RATE));
    let step_num = u64::from(input_rate) / common;
    let step_den = u64::from(SAMPLE_RATE) / common;
    // 降采样时截止频率取输出奈奎斯特，升采样时输入里本就没有更高的成分，取输入奈奎斯特。
    let cutoff = ROLLOFF * (f64::from(SAMPLE_RATE) / f64::from(input_rate)).min(1.0);
    let fast = step_den <= MAX_PHASES;
    let table: Vec<Vec<f64>> = if fast {
        (0..step_den)
            .map(|phase| kernel(phase, step_den, cutoff))
            .collect()
    } else {
        Vec::new()
    };
    let last = samples.len() as i64 - 1;
    let mut output = Vec::with_capacity(output_len);
    for i in 0..output_len {
        let position = i as u64 * step_num;
        let base = (position / step_den) as i64;
        let phase = position % step_den;
        let owned;
        let weights: &[f64] = if fast {
            &table[phase as usize]
        } else {
            owned = kernel(phase, step_den, cutoff);
            &owned
        };
        let mut value = 0.0;
        for (tap, weight) in weights.iter().enumerate() {
            let index = (base + tap as i64 - TAPS).clamp(0, last);
            value += f64::from(samples[index as usize]) * weight;
        }
        output.push(value as f32);
    }
    output
}

/// 重采样到 24 kHz 并打包成 16 位 PCM WAV；超幅值钳到满量程，非有限值记 0。
pub fn encode(samples: &[f32], input_rate: u32) -> Result<Vec<u8>, String> {
    if !(8_000..=192_000).contains(&input_rate) {
        return Err("不支持的麦克风采样率".to_string());
    }
    if samples.len() < input_rate as usize * MIN_RECORD_MILLIS as usize / 1000 {
        return Err("录音不足 0.2 秒，请重新录制".to_string());
    }
    if samples.len() > input_rate as usize * MAX_RECORD_SECONDS as usize {
        return Err("录音超过 60 秒".to_string());
    }
    let resampled = resample(samples, input_rate);
    let data_len = resampled.len() as u32 * 2;
    let mut bytes = Vec::with_capacity(44 + data_len as usize);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16_u32.to_le_bytes());
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    bytes.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    bytes.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
    bytes.extend_from_slice(&2_u16.to_le_bytes());
    bytes.extend_from_slice(&16_u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data_len.to_le_bytes());
    for value in resampled {
        let value = if value.is_finite() {
            value.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        let sample = (value * if value < 0.0 { 32768.0 } else { 32767.0 }) as i16;
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    Ok(bytes)
}
