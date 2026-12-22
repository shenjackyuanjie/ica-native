//! 麦克风采集线程：仅在用户点击开始录音后打开默认输入设备。

use crate::media::voice::sound::Update;
use crate::media::voice::wav::{self, MAX_RECORD_SECONDS};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};
use tokio::sync::oneshot;

#[derive(Default)]
struct CaptureBuffer {
    samples: Vec<f32>,
    error: Option<String>,
}

pub fn capture(
    tx: &mpsc::Sender<Update>,
    cancel: &mut oneshot::Receiver<()>,
) -> Result<(), String> {
    match cancel.try_recv() {
        Ok(()) => {
            tracing::debug!(
                task = "录音",
                stage = "初始化麦克风",
                "录音在麦克风就绪前已停止"
            );
            let _ = tx.send(Update::Failed(
                "录音在麦克风就绪前已停止，请重新录制".into(),
            ));
            return Ok(());
        }
        Err(oneshot::error::TryRecvError::Closed) => return Ok(()),
        Err(oneshot::error::TryRecvError::Empty) => {}
    }
    let device = cpal::default_host()
        .default_input_device()
        .ok_or_else(|| "没有可用的麦克风，请检查系统输入设备".to_string())?;
    let config = device
        .default_input_config()
        .map_err(|_| "无法读取麦克风配置，请检查系统录音权限".to_string())?;
    let sample_rate = config.sample_rate();
    if !(8_000..=192_000).contains(&sample_rate) || !(1..=32).contains(&config.channels()) {
        return Err("麦克风默认采样率或声道数不受支持".to_string());
    }
    let sample_format = config.sample_format();
    let stream_config: cpal::StreamConfig = config.into();
    let buffer = Arc::new(Mutex::new(CaptureBuffer::default()));
    let stream = match sample_format {
        cpal::SampleFormat::F32 => input_stream::<f32>(&device, stream_config, buffer.clone()),
        cpal::SampleFormat::F64 => input_stream::<f64>(&device, stream_config, buffer.clone()),
        cpal::SampleFormat::I8 => input_stream::<i8>(&device, stream_config, buffer.clone()),
        cpal::SampleFormat::I16 => input_stream::<i16>(&device, stream_config, buffer.clone()),
        cpal::SampleFormat::I32 => input_stream::<i32>(&device, stream_config, buffer.clone()),
        cpal::SampleFormat::I64 => input_stream::<i64>(&device, stream_config, buffer.clone()),
        cpal::SampleFormat::U8 => input_stream::<u8>(&device, stream_config, buffer.clone()),
        cpal::SampleFormat::U16 => input_stream::<u16>(&device, stream_config, buffer.clone()),
        cpal::SampleFormat::U32 => input_stream::<u32>(&device, stream_config, buffer.clone()),
        cpal::SampleFormat::U64 => input_stream::<u64>(&device, stream_config, buffer.clone()),
        _ => return Err("麦克风默认采样格式不受支持".to_string()),
    }
    .map_err(|_| "无法打开麦克风，请检查录音权限或设备占用".to_string())?;
    stream
        .play()
        .map_err(|_| "无法启动麦克风录音".to_string())?;

    let started = Instant::now();
    let mut metered_samples = 0;
    loop {
        match cancel.try_recv() {
            Ok(()) => break,
            Err(oneshot::error::TryRecvError::Closed) => return Ok(()),
            Err(oneshot::error::TryRecvError::Empty) => {}
        }
        let (len, level, err) = {
            let guard = buffer.lock().unwrap_or_else(|p| p.into_inner());
            let level = input_level(&guard.samples[metered_samples..]);
            metered_samples = guard.samples.len();
            (metered_samples, level, guard.error.clone())
        };
        if let Some(e) = err {
            return Err(e);
        }
        let dur = Duration::from_secs_f64(len as f64 / f64::from(sample_rate));
        let _ = tx.send(Update::Recording(dur, level));
        if dur >= Duration::from_secs(MAX_RECORD_SECONDS)
            || started.elapsed() >= Duration::from_secs(MAX_RECORD_SECONDS + 1)
        {
            break;
        }
        if len == 0 && started.elapsed() >= Duration::from_secs(5) {
            return Err("麦克风未返回采样数据，请检查系统权限".to_string());
        }
        std::thread::sleep(Duration::from_millis(50));
    }

    // 在采集线程关闭设备，无需 UI 等待设备回调或重采样。
    let _ = tx.send(Update::Encoding);
    drop(stream);
    let samples = {
        let mut guard = buffer.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(e) = guard.error.take() {
            return Err(e);
        }
        std::mem::take(&mut guard.samples)
    };
    complete(tx, &samples, sample_rate)
}

pub fn input_level(samples: &[f32]) -> u8 {
    let mean_square =
        samples.iter().map(|sample| sample * sample).sum::<f32>() / samples.len().max(1) as f32;
    level_from_rms(mean_square.sqrt())
}

fn level_from_rms(rms: f32) -> u8 {
    // 低音量也要看得出变化，同时保留真正的静音基线。
    (rms.clamp(0.0, 1.0).sqrt() * 100.0).round() as u8
}

fn demo_gain(seconds: f32) -> f32 {
    (seconds * std::f32::consts::TAU * 1.4).sin().powi(4) * 0.24
}

pub fn complete(
    tx: &mpsc::Sender<Update>,
    samples: &[f32],
    sample_rate: u32,
) -> Result<(), String> {
    if !samples.is_empty() {
        let (min, max) = samples
            .iter()
            .fold((1.0_f32, -1.0_f32), |(min, max), &sample| {
                (min.min(sample), max.max(sample))
            });
        if max - min <= 2.0 / 32768.0 {
            return Err("没有录到可听的声音，请检查麦克风或输入设备后重录".into());
        }
    }
    let encoded = wav::encode(samples, sample_rate)?;
    let duration = Duration::from_secs_f64(samples.len() as f64 / f64::from(sample_rate));
    let _ = tx.send(Update::Ready(Arc::from(encoded), duration));
    Ok(())
}

/// 演示只模拟采集端，停止信号、编码与结果接收和真实录音共用。
pub fn capture_demo(
    tx: &mpsc::Sender<Update>,
    cancel: &mut oneshot::Receiver<()>,
) -> Result<(), String> {
    const RATE: u32 = 24_000;
    let started = Instant::now();
    loop {
        match cancel.try_recv() {
            Ok(()) => break,
            Err(oneshot::error::TryRecvError::Closed) => return Ok(()),
            Err(oneshot::error::TryRecvError::Empty) => {}
        }
        let elapsed = started.elapsed();
        if elapsed >= Duration::from_secs(MAX_RECORD_SECONDS) {
            break;
        }
        let level =
            level_from_rms(demo_gain(elapsed.as_secs_f32()) * std::f32::consts::FRAC_1_SQRT_2);
        let _ = tx.send(Update::Recording(elapsed, level));
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = tx.send(Update::Encoding);
    let length = (started
        .elapsed()
        .as_secs_f32()
        .clamp(0.25, MAX_RECORD_SECONDS as f32)
        * RATE as f32) as usize;
    let samples = (0..length)
        .map(|index| {
            let seconds = index as f32 / RATE as f32;
            (seconds * 440.0 * std::f32::consts::TAU).sin() * demo_gain(seconds)
        })
        .collect::<Vec<_>>();
    complete(tx, &samples, RATE)
}

fn input_stream<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    buffer: Arc<Mutex<CaptureBuffer>>,
) -> Result<cpal::Stream, cpal::Error>
where
    T: cpal::SizedSample,
    f32: cpal::FromSample<T>,
{
    let channels = usize::from(config.channels);
    let max_samples = config.sample_rate as usize * MAX_RECORD_SECONDS as usize;
    let on_err = buffer.clone();
    device.build_input_stream(
        config,
        move |input: &[T], _| {
            let mut guard = buffer.lock().unwrap_or_else(|p| p.into_inner());
            if channels == 0 {
                return;
            }
            let remaining = max_samples.saturating_sub(guard.samples.len());
            guard
                .samples
                .extend(input.chunks_exact(channels).take(remaining).map(|frame| {
                    frame
                        .iter()
                        .map(|s| {
                            let v: f32 = s.to_sample();
                            if v.is_finite() {
                                v.clamp(-1.0, 1.0)
                            } else {
                                0.0
                            }
                        })
                        .sum::<f32>()
                        / channels as f32
                }));
        },
        move |_| {
            on_err.lock().unwrap_or_else(|p| p.into_inner()).error =
                Some("麦克风设备中断，请重新录制".to_string());
        },
        None,
    )
}
