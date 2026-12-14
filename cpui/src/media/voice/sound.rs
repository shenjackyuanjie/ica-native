//! 一次点击对应一个独立任务。丢弃接收端取消下载、停止输出，旧任务无法写入新播放器。

use crate::media::voice::record;
use rodio::Source;
use std::{
    io::Cursor,
    sync::{Arc, mpsc},
    time::Duration,
};
use tokio::sync::oneshot;

#[cfg(not(test))]
const MAX_DOWNLOAD_BYTES: usize = 16 * 1024 * 1024;
const MAX_DECODED_SAMPLES: usize = 16 * 1024 * 1024;
const MAX_PLAY_SECONDS: usize = 600;

pub enum SourceData {
    Url(reqwest::Url),
    Preview(Arc<[u8]>),
}

pub enum Update {
    Playing(Arc<rodio::Player>, Duration),
    Finished,
    Recording(Duration),
    Ready(Arc<[u8]>),
    Failed(String),
}

pub struct Task {
    pub events: mpsc::Receiver<Update>,
    pub stop: Option<oneshot::Sender<()>>,
}

impl Task {
    pub fn start(source: Option<SourceData>, volume: u8) -> Result<Self, String> {
        let (tx, events) = mpsc::channel();
        let (stop, mut cancel) = oneshot::channel();
        std::thread::Builder::new()
            .name("ica-native-voice".into())
            .spawn(move || {
                let result = match source {
                    Some(source) => play(source, volume, &tx, &mut cancel),
                    None => record::capture(&tx, &mut cancel),
                };
                if let Err(error) = result {
                    let _ = tx.send(Update::Failed(error));
                }
            })
            .map_err(|_| "无法启动语音线程")?;
        Ok(Self {
            events,
            stop: Some(stop),
        })
    }
}

fn play(
    source: SourceData,
    volume: u8,
    tx: &mpsc::Sender<Update>,
    cancel: &mut oneshot::Receiver<()>,
) -> Result<(), String> {
    let bytes = match source {
        SourceData::Preview(bytes) => bytes,
        SourceData::Url(url) => tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| "无法启动语音下载任务")?
            .block_on(async {
                tokio::select! {
                    _ = &mut *cancel => Err("已取消语音下载".to_string()),
                    result = download(url) => result,
                }
            })?,
    };
    if !cancel.is_empty() {
        return Ok(());
    }
    let audio = decode(bytes)?;
    let duration = audio.total_duration().unwrap_or_default();
    if !cancel.is_empty() {
        return Ok(());
    }
    let (error, failed) = mpsc::channel::<()>();
    #[cfg(not(test))]
    let stream = {
        let mut stream = rodio::DeviceSinkBuilder::from_default_device()
            .map_err(|_| "没有可用的音频输出设备")?
            .with_error_callback(move |_| {
                let _ = error.send(());
            })
            .open_stream()
            .map_err(|_| "无法打开音频输出设备")?;
        stream.log_on_drop(false);
        stream
    };
    #[cfg(not(test))]
    let mixer = stream.mixer();
    #[cfg(test)]
    let (mixer, mut output) = rodio::mixer::mixer(audio.channels(), audio.sample_rate());
    #[cfg(test)]
    let mixer = {
        drop(error);
        &mixer
    };
    let sink = Arc::new(rodio::Player::connect_new(mixer));
    sink.set_volume(f32::from(volume) / 100.0);
    if !cancel.is_empty() {
        return Ok(());
    }
    sink.append(audio);
    if tx.send(Update::Playing(sink.clone(), duration)).is_err() {
        return Ok(());
    }
    loop {
        if !cancel.is_empty() {
            sink.stop();
            return Ok(());
        }
        if failed.try_recv().is_ok() {
            return Err("音频输出中断，请检查默认设备后重试".into());
        }
        #[cfg(test)]
        {
            let _ = output.by_ref().take(480).count();
        }
        if sink.empty() {
            let _ = tx.send(Update::Finished);
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

pub fn decode(bytes: Arc<[u8]>) -> Result<rodio::buffer::SamplesBuffer, String> {
    let decoder = rodio::Decoder::try_from(Cursor::new(bytes)).map_err(|_| {
        "无法解码语音；支持 WAV、OGG/Vorbis、MP3、FLAC，请等待 Bridge 完成转换".to_string()
    })?;
    let channels = decoder.channels();
    let rate = decoder.sample_rate();
    if channels.get() > 8 || rate.get() > 192_000 {
        return Err("语音的声道数或采样率不受支持".to_string());
    }
    let limit = (usize::from(channels.get()) * rate.get() as usize * MAX_PLAY_SECONDS)
        .min(MAX_DECODED_SAMPLES);
    let samples: Vec<f32> = decoder.take(limit + 1).collect();
    if samples.is_empty() {
        return Err("语音没有可播放的采样数据".to_string());
    }
    if samples.len() > limit {
        return Err("语音超过播放时长或解码内存上限".to_string());
    }
    Ok(rodio::buffer::SamplesBuffer::new(channels, rate, samples))
}

#[cfg(test)]
#[allow(clippy::unused_async)] // 与联网实现保持同一签名，调用点无需区分测试与正式构建。
async fn download(_: reqwest::Url) -> Result<Arc<[u8]>, String> {
    crate::media::voice::wav::encode(&vec![0.1; 24_000], 24_000).map(Arc::from)
}

#[cfg(not(test))]
async fn download(parsed: reqwest::Url) -> Result<Arc<[u8]>, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .connect_timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::limited(3))
        .build()
        .map_err(|_| "无法创建语音下载客户端")?;
    let mut response = client
        .get(parsed)
        .send()
        .await
        .map_err(|_| "语音下载失败，请检查网络后重试")?;
    if !response.status().is_success() {
        return Err(format!("语音下载失败：HTTP {}", response.status()));
    }
    if response
        .content_length()
        .is_some_and(|length| length > MAX_DOWNLOAD_BYTES as u64)
    {
        return Err("语音超过 16 MiB 下载上限".to_string());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| "语音下载中断，请重试")? {
        if chunk.len() > MAX_DOWNLOAD_BYTES - bytes.len() {
            return Err("语音超过 16 MiB 下载上限".to_string());
        }
        bytes.extend_from_slice(&chunk);
    }
    if bytes.is_empty() {
        return Err("语音下载结果为空".to_string());
    }
    Ok(Arc::from(bytes))
}
