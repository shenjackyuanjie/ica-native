//! 语音录制、试听重录、发送与消息语音解码播放（C14, D17）。

mod metadata;
mod record;
mod sound;
mod source;
mod wav;

#[cfg(test)]
mod tests;

use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
    mpsc::TryRecvError,
};
use std::time::Duration;

use cpui::{IconName, Shortcut, Ui};

use crate::ica::{BridgeEvent, IcaCommand, types::files::MessageFile};
use crate::model::{Chat, Message};

static NEXT_REQ: AtomicU64 = AtomicU64::new(1);
const METER_BARS: usize = 28;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PlayStage {
    Loading,
    Playing,
    Paused,
    Finished,
    Failed,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum PlayTarget {
    Preview,
    Message(usize, i64, u64, usize),
}

pub struct Playback {
    pub target: PlayTarget,
    name: String,
    pub stage: PlayStage,
    pub duration: Duration,
    pub error: Option<String>,
    player: Option<Arc<rodio::Player>>,
}

/// 语音气泡按实际附件槽位显示时长与位置，不使用缓存文件名充当正文。
pub struct Tile {
    pub stage: Option<PlayStage>,
    pub duration: Option<Duration>,
    pub position: Duration,
    pub error: Option<String>,
}

pub fn is_audio(file: &MessageFile) -> bool {
    let mime = file.file_type.to_ascii_lowercase();
    let name = file
        .name
        .as_deref()
        .unwrap_or_default()
        .to_ascii_lowercase();
    mime.starts_with("audio/")
        || matches!(mime.as_str(), "record" | "audio")
        || [".amr", ".silk", ".mp3", ".wav", ".ogg", ".flac", ".m4a"]
            .iter()
            .any(|ext| name.ends_with(ext))
}

pub fn clock(duration: Duration, round_up: bool) -> String {
    let seconds = duration.as_secs() + u64::from(round_up && duration.subsec_nanos() != 0);
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RecordStage {
    Idle,
    Recording,
    Stopping,
    Ready,
    Sending,
}

pub struct Recorder {
    pub open: bool,
    pub account: usize,
    pub room_id: i64,
    pub stage: RecordStage,
    pub duration: Duration,
    levels: [u8; METER_BARS],
    pub wav: Option<Arc<[u8]>>,
    pub request_id: Option<u64>,
    pub error: Option<String>,
}

impl Recorder {
    /// 录音器是否还留着属于某个会话的内容：录音中、待发送、发送中，或已录好的 WAV。
    /// 空录音器可以按当前窗口重新绑定会话，有内容时绑定关系保持不变。
    pub fn holds(&self) -> bool {
        self.wav.is_some() || self.stage != RecordStage::Idle || self.request_id.is_some()
    }
}

impl Default for Recorder {
    fn default() -> Self {
        Self {
            open: false,
            account: 0,
            room_id: 0,
            stage: RecordStage::Idle,
            duration: Duration::ZERO,
            levels: [0; METER_BARS],
            wav: None,
            request_id: None,
            error: None,
        }
    }
}

pub struct Voice {
    pub volume: u8,
    pub recorder: Recorder,
    pub playback: Option<Playback>,
    metadata: metadata::Metadata,
    task: Option<sound::Task>,
    rec_task: Option<sound::Task>,
}

impl Default for Voice {
    fn default() -> Self {
        Self {
            volume: 100,
            recorder: Recorder::default(),
            playback: None,
            metadata: Default::default(),
            task: None,
            rec_task: None,
        }
    }
}

impl Voice {
    pub fn tile(
        &mut self,
        ui: &Ui<'_>,
        target: PlayTarget,
        url: &str,
        bridge: Option<&str>,
    ) -> Tile {
        let playback = self
            .playback
            .as_ref()
            .filter(|pb| pb.target == target && pb.name == url);
        let duration = playback
            .filter(|pb| !pb.duration.is_zero())
            .map(|pb| pb.duration)
            .or_else(|| {
                // 已点击播放时复用播放器读取，避免第二次下载同一份录音。
                if playback.is_some() {
                    return None;
                }
                let waker = ui.waker();
                self.metadata
                    .duration(target, url, bridge, move || waker.wake())
            });
        let position = playback.map_or(Duration::ZERO, |pb| {
            if pb.stage == PlayStage::Finished {
                pb.duration
            } else {
                pb.player
                    .as_ref()
                    .map_or(Duration::ZERO, |p| p.get_pos().min(pb.duration))
            }
        });
        Tile {
            stage: playback.map(|pb| pb.stage),
            duration,
            position,
            error: playback.and_then(|pb| pb.error.clone()),
        }
    }

    pub fn poll_tasks(&mut self) {
        self.metadata.poll();
        if let Some(task) = &self.rec_task {
            loop {
                match task.events.try_recv() {
                    Ok(sound::Update::Recording(dur, level)) => {
                        self.recorder.duration = dur;
                        self.recorder.levels.rotate_left(1);
                        self.recorder.levels[METER_BARS - 1] = level;
                    }
                    Ok(sound::Update::Encoding) => self.recorder.stage = RecordStage::Stopping,
                    Ok(sound::Update::Ready(bytes, duration)) => {
                        self.recorder.wav = Some(bytes);
                        self.recorder.duration = duration;
                        self.recorder.stage = RecordStage::Ready;
                        self.recorder.error = None;
                        self.rec_task = None;
                        break;
                    }
                    Ok(sound::Update::Failed(error)) => {
                        self.recorder.error = Some(error);
                        self.recorder.stage = RecordStage::Idle;
                        self.rec_task = None;
                        break;
                    }
                    Err(TryRecvError::Disconnected) => {
                        self.recorder.error = Some("录音任务意外结束，请重新录制".into());
                        self.recorder.stage = RecordStage::Idle;
                        self.rec_task = None;
                        break;
                    }
                    Err(TryRecvError::Empty) => break,
                    _ => {}
                }
            }
        }
        if let Some(task) = &self.task {
            let mut clear = false;
            while let Ok(ev) = task.events.try_recv() {
                match ev {
                    sound::Update::Playing(player, dur) => {
                        if let Some(pb) = &mut self.playback {
                            pb.stage = PlayStage::Playing;
                            pb.duration = dur;
                            pb.player = Some(player);
                            if matches!(pb.target, PlayTarget::Message(..)) {
                                self.metadata.remember(
                                    pb.target.clone(),
                                    pb.name.clone(),
                                    Some(dur),
                                );
                            }
                        }
                    }
                    sound::Update::Finished => {
                        if let Some(pb) = &mut self.playback {
                            pb.stage = PlayStage::Finished;
                            pb.player = None;
                        }
                        clear = true;
                    }
                    sound::Update::Failed(err) => {
                        if let Some(pb) = &mut self.playback {
                            pb.stage = PlayStage::Failed;
                            pb.error = Some(err);
                            pb.player = None;
                        }
                        clear = true;
                    }
                    _ => {}
                }
            }
            if clear {
                self.task = None;
            }
        }
    }

    pub fn reset(&mut self, account: usize, _removed: bool) {
        self.metadata.reset(account);
        if self.recorder.account == account {
            self.stop_preview();
            self.stop_record_task();
            self.recorder = Recorder::default();
        }
        if self
            .playback
            .as_ref()
            .is_some_and(|p| matches!(p.target, PlayTarget::Message(acc, ..) if acc == account))
        {
            self.stop_playback();
        }
    }

    fn finish_recording(&mut self) {
        if self.recorder.stage == RecordStage::Recording
            && let Some(task) = &mut self.rec_task
        {
            // 停止采集后仍保留接收端，等工作线程交回 WAV 或错误。
            self.recorder.stage = RecordStage::Stopping;
            task.signal_stop();
        }
    }

    fn stop_record_task(&mut self) {
        // 丢弃任务会关闭停止通道；采集线程直接退出，不必为弃录编码。
        self.rec_task = None;
    }

    /// 关闭录音面板。没送出的录音随之作废，不再留给别的会话；发送中的请求仍绑定原账号，
    /// 等 `voiceSendResult` 回来收尾。
    pub fn close_recorder(&mut self) {
        self.stop_preview();
        self.stop_record_task();
        self.recorder.open = false;
        if self.recorder.stage != RecordStage::Sending {
            self.recorder.stage = RecordStage::Idle;
            self.recorder.wav = None;
            self.recorder.duration = Duration::ZERO;
            self.recorder.error = None;
            self.recorder.request_id = None;
        }
    }

    fn stop_preview(&mut self) {
        if self
            .playback
            .as_ref()
            .is_some_and(|p| p.target == PlayTarget::Preview)
        {
            self.stop_playback();
        }
    }

    pub fn stop_playback(&mut self) {
        if let Some(mut t) = self.task.take()
            && let Some(stop) = t.stop.take()
        {
            let _ = stop.send(());
        }
        self.playback = None;
    }
}

/// 打开录音面板。一份录音只属于开始时所在的账号与会话：里面还有内容时，
/// 别的窗口不能把它重绑到自己的会话，必须先回到原会话发送或关闭作废。
pub fn open_recorder(chat: &mut Chat, index: usize) -> Result<(), &'static str> {
    let Some(room) = chat.rooms.get(index) else {
        return Err("会话已失效，无法打开录音");
    };
    let bound = (room.account, room.id);
    let recorder = &mut chat.voice.recorder;
    if recorder.holds() && (recorder.account, recorder.room_id) != bound {
        return Err("另一会话还有未发送的录音，请回到原会话发送或关闭");
    }
    recorder.account = bound.0;
    recorder.room_id = bound.1;
    recorder.open = true;
    recorder.error = None;
    Ok(())
}

/// 录音原属的会话下标：按录音开始时记下的账号与本地会话 id 找回，
/// 不看当前窗口或当前选中的会话。
pub fn recorded_room(chat: &Chat) -> Result<usize, &'static str> {
    let recorder = &chat.voice.recorder;
    chat.rooms
        .iter()
        .position(|room| room.account == recorder.account && room.id == recorder.room_id)
        .ok_or("录音所属的会话已关闭，无法发送")
}

/// 送出当前录音。派发目标只由录音自己的来源决定：按原账号确认登录身份，
/// 经 `Chat::dispatch` 定向交给该账号、该会话，绝不回退到其它在线账号。
pub fn send_recording(chat: &mut Chat) -> Result<(), &'static str> {
    let wav = chat
        .voice
        .recorder
        .wav
        .clone()
        .ok_or("还没有可发送的录音")?;
    if chat.voice.recorder.stage != RecordStage::Ready {
        return Err("当前录音不能发送");
    }
    let origin = recorded_room(chat)?;
    let account = chat.voice.recorder.account;
    if chat.bridge.is_none() {
        // 只读历史库没有发送通道：明确失败，不能悄悄吞掉录音。
        if !chat.is_demo() {
            return Err("只读历史库不能发送语音");
        }
        let secs = chat.voice.recorder.duration.as_secs().max(1);
        let message = Message {
            text: format!("[语音 {secs}s]"),
            downloads: vec![MessageFile {
                file_type: "audio/wav".into(),
                url: String::new(),
                size: Some(wav.len() as i64),
                name: Some(format!("voice-{secs}s.wav")),
                fid: None,
                ..Default::default()
            }],
            ..Default::default()
        };
        if !chat.send_at(origin, message) {
            return Err("发送语音失败，请检查会话是否仍可用");
        }
        chat.voice.close_recorder();
        return Ok(());
    }
    if chat.account_uid(account).is_none() {
        return Err("录音所属账号未登录，无法发送");
    }
    let request_id = NEXT_REQ.fetch_add(1, Ordering::Relaxed);
    chat.dispatch(origin, |room_id| IcaCommand::SendVoiceMessage {
        request_id,
        room_id,
        audio_data: wav,
    })
    .map_err(|_| "发送语音失败，请检查该账号与 Bridge 的连接")?;
    chat.voice.recorder.request_id = Some(request_id);
    chat.voice.recorder.stage = RecordStage::Sending;
    chat.voice.recorder.error = None;
    chat.voice.stop_preview();
    Ok(())
}

pub fn toggle_message_voice(
    ui: &mut Ui<'_>,
    chat: &mut Chat,
    index: usize,
    msg_id: u64,
    slot: usize,
    url: &str,
) {
    let Some(room) = chat.rooms.get(index) else {
        return;
    };
    let target = PlayTarget::Message(room.account, room.id, msg_id, slot);
    if let Some(pb) = &mut chat.voice.playback
        && pb.target == target
        && pb.name == url
    {
        match pb.stage {
            PlayStage::Playing => {
                if let Some(player) = &pb.player {
                    player.pause();
                }
                pb.stage = PlayStage::Paused;
                return;
            }
            PlayStage::Paused => {
                if let Some(player) = &pb.player {
                    player.play();
                }
                pb.stage = PlayStage::Playing;
                return;
            }
            PlayStage::Loading => {
                chat.voice.stop_playback();
                return;
            }
            PlayStage::Finished | PlayStage::Failed => {}
        }
    }

    chat.voice.stop_playback();
    chat.voice.metadata.suspend_for_playback(&target);
    if chat.bridge.is_none() {
        if chat.is_demo() && url.trim().is_empty() {
            start_preview_play(
                &mut chat.voice,
                target,
                Arc::from(crate::app::demo::VOICE_SAMPLE),
            );
        } else {
            ui.toast("离线模式不能下载聊天语音").warning();
        }
        return;
    }
    let bridge = chat
        .bridge
        .as_ref()
        .and_then(|bridge| bridge.http_url(room.account));
    let playback = source::voice_url(url, bridge)
        .map_err(String::from)
        .and_then(|parsed| sound::Task::start(sound::SourceData::Url(parsed), chat.voice.volume));
    match playback {
        Ok(task) => {
            chat.voice.task = Some(task);
            chat.voice.playback = Some(Playback {
                target,
                name: url.to_owned(),
                stage: PlayStage::Loading,
                duration: Duration::ZERO,
                error: None,
                player: None,
            });
        }
        Err(error) => {
            chat.voice.playback = Some(Playback {
                target,
                name: url.to_owned(),
                stage: PlayStage::Failed,
                duration: Duration::ZERO,
                error: Some(error),
                player: None,
            });
        }
    }
}

fn start_preview_play(voice: &mut Voice, target: PlayTarget, bytes: Arc<[u8]>) {
    voice.stop_playback();
    match sound::Task::start(sound::SourceData::Preview(bytes), voice.volume) {
        Ok(task) => {
            voice.task = Some(task);
            voice.playback = Some(Playback {
                target,
                name: String::new(),
                stage: PlayStage::Loading,
                duration: Duration::ZERO,
                error: None,
                player: None,
            });
        }
        Err(err) => {
            voice.recorder.error = Some(err);
        }
    }
}

pub fn on_event(chat: &mut Chat, uin: i64, event: &BridgeEvent) {
    if event.name() != "voiceSendResult" {
        return;
    }
    let payload = event.payload();
    let data = payload.get(0).unwrap_or(payload);
    let req_id = data["requestId"].as_u64();
    let accepted = data["accepted"].as_bool().unwrap_or(false);
    let msg = data["message"].as_str().unwrap_or("语音发送已处理");
    if chat.voice.recorder.stage == RecordStage::Sending
        && req_id == chat.voice.recorder.request_id
        && chat.account_uid(chat.voice.recorder.account) == Some(uin)
    {
        chat.voice.recorder.request_id = None;
        if accepted {
            chat.voice.recorder.stage = RecordStage::Idle;
            chat.voice.recorder.wav = None;
            chat.voice.recorder.open = false;
            chat.status = msg.to_owned();
        } else {
            chat.voice.recorder.stage = RecordStage::Ready;
            chat.voice.recorder.error = Some(msg.to_owned());
        }
    }
}

/// 窗口切换不会改变归属；只有会话从模型中移除时才丢弃未发录音。
pub fn maintain(chat: &mut Chat) {
    if chat.voice.recorder.open && recorded_room(chat).is_err() {
        chat.voice.close_recorder();
    }
}

pub fn show_composer(ui: &mut Ui<'_>, chat: &mut Chat, index: usize) {
    #[derive(Clone, Copy)]
    enum Action {
        Start,
        Stop,
        Preview,
        Rerecord,
        Send,
        Demo,
        Cancel,
    }
    if !chat.is_read_only()
        && ui.shortcut_pressed(Shortcut::command('r').shift())
        && let Err(error) = open_recorder(chat, index)
    {
        ui.toast(error).warning();
    }
    let voice = &chat.voice;
    if !voice.recorder.open
        || !chat.rooms.get(index).is_some_and(|room| {
            (room.account, room.id) == (voice.recorder.account, voice.recorder.room_id)
        })
    {
        return;
    }

    let stage = voice.recorder.stage;
    let duration = voice.recorder.duration.as_secs_f32();
    let preview = voice
        .playback
        .as_ref()
        .filter(|p| p.target == PlayTarget::Preview);
    let preview_active =
        preview.is_some_and(|p| matches!(p.stage, PlayStage::Loading | PlayStage::Playing));
    if matches!(stage, RecordStage::Recording | RecordStage::Stopping) || preview_active {
        ui.request_repaint_after(Duration::from_millis(80));
    }
    let error = voice
        .recorder
        .error
        .as_deref()
        .or_else(|| preview.and_then(|p| p.error.as_deref()));
    let demo = chat.is_demo();
    let mut action = None;
    ui.key("voice-recorder", |ui| {
        ui.column()
            .w_fill()
            .px(8)
            .py(4)
            .gap(4)
            .bg_muted()
            .rounded_md()
            .children(|ui| {
                let label = match stage {
                    RecordStage::Idle => "语音录制 · 最长 60 秒".into(),
                    RecordStage::Recording => format!("正在录音 · {duration:.1} 秒"),
                    RecordStage::Stopping => "正在停止录音并处理音频…".into(),
                    RecordStage::Ready if preview_active => format!("正在试听 · {duration:.1} 秒"),
                    RecordStage::Ready => format!("录音已就绪 · {duration:.1} 秒"),
                    RecordStage::Sending => "正在发送语音…".into(),
                };
                ui.text(label).text_sm().font_semibold();
                if stage == RecordStage::Recording {
                    let theme = ui.theme();
                    ui.row().h(22).gap(3).items_center().children(|ui| {
                        ui.text(crate::app::i18n::text(ui).recording_input_level)
                            .muted()
                            .text_sm();
                        for level in voice.recorder.levels {
                            ui.row()
                                .w(3)
                                .h(2.0 + f32::from(level) * 0.18)
                                .rounded_sm()
                                .bg(if level > 0 {
                                    theme.accent
                                } else {
                                    theme.border_strong
                                });
                        }
                    });
                }
                if let Some(error) = error {
                    let danger = ui.theme().danger;
                    ui.text(error).text_sm().text_color(danger);
                }
                ui.row().w_fill().gap(6).items_center().children(|ui| {
                    match stage {
                        RecordStage::Idle => {
                            if ui
                                .button("开始录音")
                                .primary()
                                .icon(IconName::Mic)
                                .clicked()
                            {
                                action = Some(Action::Start);
                            }
                            if demo && ui.button("演示语音").outline().clicked() {
                                action = Some(Action::Demo);
                            }
                        }
                        RecordStage::Recording => {
                            if ui
                                .button("停止录音")
                                .primary()
                                .icon(IconName::Stop)
                                .clicked()
                            {
                                action = Some(Action::Stop);
                            }
                        }
                        RecordStage::Ready => {
                            if ui
                                .button(if preview_active {
                                    "停止试听"
                                } else {
                                    "试听"
                                })
                                .outline()
                                .clicked()
                            {
                                action = Some(Action::Preview);
                            }
                            if ui.button("重录").ghost().clicked() {
                                action = Some(Action::Rerecord);
                            }
                            if ui.button("发送语音").primary().clicked() {
                                action = Some(Action::Send);
                            }
                        }
                        RecordStage::Stopping | RecordStage::Sending => {
                            ui.spinner();
                        }
                    }
                    if stage != RecordStage::Sending && ui.button("取消").ghost().clicked() {
                        action = Some(Action::Cancel);
                    }
                });
            });
    });

    match action {
        Some(Action::Start) => {
            chat.voice.stop_playback();
            chat.voice.recorder.error = None;
            chat.voice.recorder.duration = Duration::ZERO;
            chat.voice.recorder.levels.fill(0);
            let waker = ui.waker();
            match sound::Task::start_recording(move || waker.wake()) {
                Ok(task) => {
                    chat.voice.rec_task = Some(task);
                    chat.voice.recorder.stage = RecordStage::Recording;
                }
                Err(error) => chat.voice.recorder.error = Some(error),
            }
        }
        Some(Action::Stop) => chat.voice.finish_recording(),
        Some(Action::Preview) => {
            if preview_active {
                chat.voice.stop_preview();
            } else if let Some(wav) = chat.voice.recorder.wav.clone() {
                chat.voice.recorder.error = None;
                start_preview_play(&mut chat.voice, PlayTarget::Preview, wav);
            }
        }
        Some(Action::Rerecord) => {
            chat.voice.stop_preview();
            chat.voice.recorder.wav = None;
            chat.voice.recorder.duration = Duration::ZERO;
            chat.voice.recorder.stage = RecordStage::Idle;
            chat.voice.recorder.error = None;
        }
        Some(Action::Send) => {
            if let Err(error) = send_recording(chat) {
                chat.voice.recorder.error = Some(error.into());
            }
        }
        Some(Action::Demo) => {
            chat.voice.recorder.error = None;
            chat.voice.recorder.duration = Duration::ZERO;
            chat.voice.recorder.levels.fill(0);
            let waker = ui.waker();
            match sound::Task::start_demo_recording(move || waker.wake()) {
                Ok(task) => {
                    chat.voice.rec_task = Some(task);
                    chat.voice.recorder.stage = RecordStage::Recording;
                }
                Err(error) => chat.voice.recorder.error = Some(error),
            }
        }
        Some(Action::Cancel) => chat.voice.close_recorder(),
        None => return,
    }
    ui.request_repaint();
}
