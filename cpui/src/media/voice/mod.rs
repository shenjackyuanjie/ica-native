//! 语音录制、试听重录、发送与消息语音解码播放（C14, D17）。

mod record;
mod sound;
mod wav;

#[cfg(test)]
mod tests;

use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
use std::time::Duration;

use cpui::{AppControl, IconName, Shortcut, Ui};

use crate::app::windows;
use crate::ica::{BridgeEvent, IcaCommand, types::files::MessageFile};
use crate::model::{Chat, Message};

const DIALOG: &str = "ica-voice-recorder";
static NEXT_REQ: AtomicU64 = AtomicU64::new(1);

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
    Message(usize, i64, u64),
}

pub struct Playback {
    pub target: PlayTarget,
    pub stage: PlayStage,
    pub duration: Duration,
    pub error: Option<String>,
    player: Option<Arc<rodio::Player>>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RecordStage {
    Idle,
    Recording,
    Ready,
    Sending,
}

pub struct Recorder {
    pub open: bool,
    pub opening: bool,
    pub account: usize,
    pub room_id: i64,
    pub stage: RecordStage,
    pub duration: Duration,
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
            opening: false,
            account: 0,
            room_id: 0,
            stage: RecordStage::Idle,
            duration: Duration::ZERO,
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
    task: Option<sound::Task>,
    rec_task: Option<sound::Task>,
}

impl Default for Voice {
    fn default() -> Self {
        Self {
            volume: 100,
            recorder: Recorder::default(),
            playback: None,
            task: None,
            rec_task: None,
        }
    }
}

impl Voice {
    pub fn update(&mut self, _app: &mut AppControl<'_>) {
        self.poll_tasks();
    }

    pub fn poll_tasks(&mut self) {
        if let Some(task) = &self.rec_task {
            let mut finished = false;
            while let Ok(ev) = task.events.try_recv() {
                match ev {
                    sound::Update::Recording(dur) => {
                        self.recorder.duration = dur;
                    }
                    sound::Update::Ready(bytes) => {
                        self.recorder.wav = Some(bytes);
                        self.recorder.stage = RecordStage::Ready;
                        self.recorder.error = None;
                        finished = true;
                    }
                    sound::Update::Failed(err) => {
                        self.recorder.error = Some(err);
                        self.recorder.stage = RecordStage::Idle;
                        finished = true;
                    }
                    _ => {}
                }
            }
            if finished {
                self.rec_task = None;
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
        if self.recorder.account == account {
            self.stop_record_task();
            self.recorder = Recorder::default();
        }
        if self
            .playback
            .as_ref()
            .is_some_and(|p| matches!(p.target, PlayTarget::Message(acc, _, _) if acc == account))
        {
            self.stop_playback();
        }
    }

    fn stop_record_task(&mut self) {
        if let Some(mut t) = self.rec_task.take()
            && let Some(stop) = t.stop.take()
        {
            let _ = stop.send(());
        }
    }

    /// 关闭录音面板。没送出的录音随之作废，不再留给别的会话；发送中的请求仍绑定原账号，
    /// 等 `voiceSendResult` 回来收尾。
    pub fn close_recorder(&mut self) {
        self.stop_playback();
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
    recorder.opening = true;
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
    if chat.voice.recorder.stage == RecordStage::Sending {
        return Err("语音正在发送中");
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
    Ok(())
}

pub fn toggle_message_voice(
    ui: &mut Ui<'_>,
    chat: &mut Chat,
    index: usize,
    msg_id: u64,
    url: &str,
) {
    let Some(room) = chat.rooms.get(index) else {
        return;
    };
    let target = PlayTarget::Message(room.account, room.id, msg_id);
    if let Some(pb) = &mut chat.voice.playback
        && pb.target == target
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
    if url.trim().is_empty() {
        if chat.is_demo() {
            // 演示模式生成一段合成提示音试听
            if let Ok(demo_wav) = wav::encode(&vec![0.05; 12_000], 24_000) {
                start_preview_play(&mut chat.voice, target, Arc::from(demo_wav));
            }
        } else {
            ui.toast("语音地址未就绪，请尝试在消息菜单点击“重新获取”")
                .warning();
        }
        return;
    }
    let Ok(parsed) = reqwest::Url::parse(url) else {
        ui.toast("语音地址格式无效").warning();
        return;
    };
    match sound::Task::start(Some(sound::SourceData::Url(parsed)), chat.voice.volume) {
        Ok(task) => {
            chat.voice.task = Some(task);
            chat.voice.playback = Some(Playback {
                target,
                stage: PlayStage::Loading,
                duration: Duration::ZERO,
                error: None,
                player: None,
            });
        }
        Err(err) => {
            ui.toast(err).warning();
        }
    }
}

fn start_preview_play(voice: &mut Voice, target: PlayTarget, bytes: Arc<[u8]>) {
    voice.stop_playback();
    match sound::Task::start(Some(sound::SourceData::Preview(bytes)), voice.volume) {
        Ok(task) => {
            voice.task = Some(task);
            voice.playback = Some(Playback {
                target,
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

pub fn show(ui: &mut Ui<'_>, chat: &mut Chat) {
    chat.voice.poll_tasks();
    let Some(index) = windows::index(chat, ui.window()) else {
        return;
    };
    if ui.shortcut_pressed(Shortcut::command('r').shift())
        && let Err(error) = open_recorder(chat, index)
    {
        ui.toast(error).warning();
    }
    // 原会话关闭后录音作废，不能留给别的窗口或别的账号。
    if chat.voice.recorder.open && recorded_room(chat).is_err() {
        chat.voice.close_recorder();
    }
    // 录音面板只在录音所属的会话窗口里打开和操作；其它窗口不驱动这份录音。
    let recorded_here = recorded_room(chat) == Ok(index);
    if recorded_here && std::mem::take(&mut chat.voice.recorder.opening) {
        ui.open_dialog(DIALOG);
    }
    if !chat.voice.recorder.open {
        if ui.is_dialog_open(DIALOG) {
            ui.close_dialog(DIALOG);
        }
        return;
    }
    // 别的窗口不绘制也不关闭这份录音的面板：切走只隐藏，回到原会话时再接着显示。
    if !recorded_here {
        return;
    }

    let stage = chat.voice.recorder.stage;
    if stage == RecordStage::Recording
        || chat
            .voice
            .playback
            .as_ref()
            .is_some_and(|p| matches!(p.stage, PlayStage::Loading | PlayStage::Playing))
    {
        ui.request_repaint_after(Duration::from_millis(80));
    }

    let mut action: Option<u8> = None;
    let duration_secs = chat.voice.recorder.duration.as_secs_f32();
    let error = chat.voice.recorder.error.clone();
    let preview_playing = chat
        .voice
        .playback
        .as_ref()
        .is_some_and(|p| p.target == PlayTarget::Preview && p.stage == PlayStage::Playing);

    ui.dialog(DIALOG)
        .title("语音消息录制与试听")
        .children(|ui| {
            ui.column().w(360).gap(12).children(|ui| {
                match stage {
                    RecordStage::Idle => {
                        ui.text("点击下方按钮开始录制语音（最长 60 秒）").muted();
                    }
                    RecordStage::Recording => {
                        ui.row().gap(8).items_center().children(|ui| {
                            ui.spinner();
                            ui.text(format!("正在录音… {duration_secs:.1} 秒"))
                                .font_semibold();
                        });
                    }
                    RecordStage::Ready => {
                        ui.text(format!("已录制 {duration_secs:.1} 秒，可试听或重录"))
                            .font_medium();
                    }
                    RecordStage::Sending => {
                        ui.row().gap(8).items_center().children(|ui| {
                            ui.spinner();
                            ui.text("正在发送语音消息…");
                        });
                    }
                }
                if let Some(err) = &error {
                    let danger = ui.theme().danger;
                    ui.text(err).text_sm().text_color(danger);
                }
                ui.row().w_fill().gap(8).items_center().children(|ui| {
                    match stage {
                        RecordStage::Idle => {
                            if ui
                                .button("开始录音")
                                .primary()
                                .icon(IconName::Mic)
                                .clicked()
                            {
                                action = Some(1);
                            }
                            if chat.is_demo() && ui.button("生成演示语音").outline().clicked()
                            {
                                action = Some(6);
                            }
                        }
                        RecordStage::Recording => {
                            if ui
                                .button("停止录音")
                                .primary()
                                .icon(IconName::Stop)
                                .clicked()
                            {
                                action = Some(2);
                            }
                        }
                        RecordStage::Ready => {
                            if ui
                                .button(if preview_playing {
                                    "停止试听"
                                } else {
                                    "试听"
                                })
                                .outline()
                                .icon(if preview_playing {
                                    IconName::Stop
                                } else {
                                    IconName::Play
                                })
                                .clicked()
                            {
                                action = Some(3);
                            }
                            if ui.button("重录").ghost().clicked() {
                                action = Some(4);
                            }
                            if ui
                                .button("发送语音")
                                .primary()
                                .icon(IconName::Send)
                                .clicked()
                            {
                                action = Some(5);
                            }
                        }
                        RecordStage::Sending => {}
                    }
                    ui.spacer();
                    if ui.button("关闭").ghost().clicked() {
                        action = Some(9);
                    }
                });
            });
        });

    match action {
        Some(1) => {
            chat.voice.stop_playback();
            chat.voice.stop_record_task();
            chat.voice.recorder.error = None;
            chat.voice.recorder.duration = Duration::ZERO;
            chat.voice.recorder.wav = None;
            match sound::Task::start(None, chat.voice.volume) {
                Ok(task) => {
                    chat.voice.rec_task = Some(task);
                    chat.voice.recorder.stage = RecordStage::Recording;
                }
                Err(err) => {
                    chat.voice.recorder.error = Some(err);
                }
            }
        }
        Some(2) => {
            chat.voice.stop_record_task();
        }
        Some(3) => {
            if preview_playing {
                chat.voice.stop_playback();
            } else if let Some(wav) = chat.voice.recorder.wav.clone() {
                start_preview_play(&mut chat.voice, PlayTarget::Preview, wav);
            }
        }
        Some(4) => {
            chat.voice.stop_playback();
            chat.voice.stop_record_task();
            chat.voice.recorder.wav = None;
            chat.voice.recorder.duration = Duration::ZERO;
            chat.voice.recorder.stage = RecordStage::Idle;
            chat.voice.recorder.error = None;
        }
        Some(5) => {
            if let Err(error) = send_recording(chat) {
                chat.voice.recorder.error = Some(error.to_owned());
            }
        }
        Some(6) => {
            if let Ok(bytes) = wav::encode(&vec![0.1; 24_000], 24_000) {
                chat.voice.recorder.wav = Some(Arc::from(bytes));
                chat.voice.recorder.duration = Duration::from_secs(1);
                chat.voice.recorder.stage = RecordStage::Ready;
                chat.voice.recorder.error = None;
            }
        }
        Some(9) => {
            chat.voice.close_recorder();
            ui.close_dialog(DIALOG);
        }
        _ => {}
    }

    if !ui.is_dialog_open(DIALOG) {
        chat.voice.close_recorder();
        ui.close_dialog(DIALOG);
    }
}
