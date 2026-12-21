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
    Metadata(Duration),
    Finished,
    Recording(Duration, u8),
    Encoding,
    Ready(Arc<[u8]>, Duration),
    Failed(String),
}

pub struct Task {
    pub events: mpsc::Receiver<Update>,
    pub stop: Option<oneshot::Sender<()>>,
}

impl Task {
    pub fn probe(url: reqwest::Url, wake: impl FnOnce() + Send + 'static) -> Result<Self, String> {
        Self::spawn(
            "时长探测",
            move |tx, cancel| {
                let Some(bytes) = load(SourceData::Url(url), cancel, "时长探测", false)? else {
                    return Ok(());
                };
                let decoded = decode(bytes)?;
                if let Some(duration) = decoded.total_duration() {
                    let _ = tx.send(Update::Metadata(duration));
                }
                Ok(())
            },
            wake,
        )
    }

    pub fn start(source: SourceData, volume: u8) -> Result<Self, String> {
        let kind = match &source {
            SourceData::Url(_) => "播放",
            SourceData::Preview(_) => "试听",
        };
        Self::spawn(
            kind,
            move |tx, cancel| play(source, volume, tx, cancel, kind),
            || {},
        )
    }

    pub fn start_recording(wake: impl FnOnce() + Send + 'static) -> Result<Self, String> {
        Self::spawn("录音", record::capture, wake)
    }

    pub fn start_demo_recording(wake: impl FnOnce() + Send + 'static) -> Result<Self, String> {
        Self::spawn("演示录音", record::capture_demo, wake)
    }

    pub fn signal_stop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }

    fn spawn(
        kind: &'static str,
        run: impl FnOnce(&mpsc::Sender<Update>, &mut oneshot::Receiver<()>) -> Result<(), String>
        + Send
        + 'static,
        wake: impl FnOnce() + Send + 'static,
    ) -> Result<Self, String> {
        let (tx, events) = mpsc::channel();
        let (stop, mut cancel) = oneshot::channel();
        std::thread::Builder::new()
            .name("ica-native-voice".into())
            .spawn(move || {
                if let Err(error) = run(&tx, &mut cancel) {
                    if kind == "时长探测" {
                        tracing::debug!(task = kind, reason = %error, "未能后台读取语音时长");
                    } else {
                        tracing::warn!(task = kind, reason = %error, "语音任务失败");
                    }
                    let _ = tx.send(Update::Failed(error));
                }
                // 先发布结果/关闭通道，再唤醒宿主，避免更新时还看不到终态。
                drop(tx);
                wake();
            })
            .map_err(|error| {
                tracing::error!(task = kind, stage = "启动后台任务", error_kind = ?error.kind(), "无法启动语音任务线程");
                "无法启动语音线程"
            })?;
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
    kind: &'static str,
) -> Result<(), String> {
    let Some(bytes) = load(source, cancel, kind, true)? else {
        return Ok(());
    };
    if !cancel.is_empty() {
        return Ok(());
    }
    let bytes_len = bytes.len();
    let audio = decode(bytes).inspect_err(|_| {
        tracing::debug!(
            task = kind,
            stage = "解码",
            bytes = bytes_len,
            "语音解码失败"
        );
    })?;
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
            tracing::debug!(task = kind, stage = "输出", "已取消语音任务");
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

fn load(
    source: SourceData,
    cancel: &mut oneshot::Receiver<()>,
    kind: &'static str,
    follow_redirects: bool,
) -> Result<Option<Arc<[u8]>>, String> {
    match source {
        SourceData::Preview(bytes) => Ok(Some(bytes)),
        SourceData::Url(url) => tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| "无法启动语音下载任务")?
            .block_on(async {
                tokio::select! {
                    biased;
                    _ = &mut *cancel => {
                        tracing::debug!(task = kind, stage = "下载", "已取消语音任务");
                        Ok(None)
                    }
                    result = download(url, follow_redirects) => result.map(Some),
                }
            }),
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
async fn download(_: reqwest::Url, _: bool) -> Result<Arc<[u8]>, String> {
    crate::media::voice::wav::encode(&vec![0.1; 24_000], 24_000).map(Arc::from)
}

#[cfg(not(test))]
async fn download(parsed: reqwest::Url, follow_redirects: bool) -> Result<Arc<[u8]>, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .connect_timeout(Duration::from_secs(10))
        .redirect(if follow_redirects {
            reqwest::redirect::Policy::limited(3)
        } else {
            reqwest::redirect::Policy::none()
        })
        .build()
        .map_err(|_| "无法创建语音下载客户端")?;
    let mut response = client.get(parsed).send().await.map_err(|error| {
        tracing::debug!(
            stage = "请求",
            timeout = error.is_timeout(),
            connect = error.is_connect(),
            "语音下载请求失败"
        );
        "语音下载失败，请检查网络后重试"
    })?;
    if !response.status().is_success() {
        return Err(format!("语音下载失败：HTTP {}", response.status()));
    }
    if response
        .content_length()
        .is_some_and(|length| length > MAX_DOWNLOAD_BYTES as u64)
    {
        tracing::debug!(
            stage = "响应头",
            bytes = response.content_length().unwrap_or_default(),
            limit = MAX_DOWNLOAD_BYTES,
            "语音响应超过下载大小限制"
        );
        return Err("语音超过 16 MiB 下载上限".to_string());
    }
    let mut bytes = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) => {
                if chunk.len() > MAX_DOWNLOAD_BYTES - bytes.len() {
                    tracing::debug!(
                        stage = "读取响应",
                        bytes = bytes.len(),
                        limit = MAX_DOWNLOAD_BYTES,
                        "语音下载数据超过大小限制"
                    );
                    return Err("语音超过 16 MiB 下载上限".to_string());
                }
                bytes.extend_from_slice(&chunk);
            }
            Ok(None) => break,
            Err(error) => {
                tracing::debug!(
                    stage = "读取响应",
                    bytes = bytes.len(),
                    timeout = error.is_timeout(),
                    "语音下载中断"
                );
                return Err("语音下载中断，请重试".to_string());
            }
        }
    }
    if bytes.is_empty() {
        return Err("语音下载结果为空".to_string());
    }
    tracing::debug!(stage = "下载", bytes = bytes.len(), "语音下载完成");
    Ok(Arc::from(bytes))
}
