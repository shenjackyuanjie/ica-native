//! 语音录制、试听重录、发送与消息语音解码播放（C14, D17）。

mod record;
mod sound;
mod wav;

#[cfg(test)]
#[path = "voice/tests/mod.rs"]
mod tests;

use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
use std::time::Duration;

use cpui::{AppControl, IconName, Shortcut, Ui};

use crate::ica::{BridgeEvent, IcaCommand, types::files::MessageFile};
use crate::model::{Chat, Message};
use crate::windows;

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

    pub fn stop_playback(&mut self) {
        if let Some(mut t) = self.task.take()
            && let Some(stop) = t.stop.take()
        {
            let _ = stop.send(());
        }
        self.playback = None;
    }
}

pub fn open_recorder(chat: &mut Chat, index: usize) {
    let Some(room) = chat.rooms.get(index) else {
        return;
    };
    chat.voice.recorder.account = room.account;
    chat.voice.recorder.room_id = room.id;
    chat.voice.recorder.open = true;
    chat.voice.recorder.opening = true;
    chat.voice.recorder.error = None;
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
        if chat.bridge.is_none() {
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
    if ui.shortcut_pressed(Shortcut::command('r').shift()) {
        open_recorder(chat, index);
    }
    if std::mem::take(&mut chat.voice.recorder.opening) {
        ui.open_dialog(DIALOG);
    }
    if !chat.voice.recorder.open {
        if ui.is_dialog_open(DIALOG) {
            ui.close_dialog(DIALOG);
        }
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
                            if chat.bridge.is_none()
                                && ui.button("生成演示语音").outline().clicked()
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
            if let Some(wav) = chat.voice.recorder.wav.clone() {
                if chat.bridge.is_some() {
                    let req_id = NEXT_REQ.fetch_add(1, Ordering::Relaxed);
                    let remote_room = chat.rooms[index].remote_id;
                    let uid = chat.account_uid(chat.rooms[index].account);
                    if chat.send_command(
                        uid,
                        IcaCommand::SendVoiceMessage {
                            request_id: req_id,
                            room_id: remote_room,
                            audio_data: wav,
                        },
                    ) {
                        chat.voice.recorder.request_id = Some(req_id);
                        chat.voice.recorder.stage = RecordStage::Sending;
                    } else {
                        chat.voice.recorder.error = Some("发送语音失败，请检查 Bridge 连接".into());
                    }
                } else {
                    let secs = chat.voice.recorder.duration.as_secs().max(1);
                    let msg = Message {
                        text: format!("[语音 {secs}s]"),
                        downloads: vec![MessageFile {
                            file_type: "audio/wav".into(),
                            url: String::new(),
                            size: Some(wav.len() as i64),
                            name: Some(format!("voice-{secs}s.wav")),
                            fid: None,
                        }],
                        ..Default::default()
                    };
                    chat.send_at(index, msg);
                    chat.voice.recorder.wav = None;
                    chat.voice.recorder.stage = RecordStage::Idle;
                    chat.voice.recorder.open = false;
                }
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
            chat.voice.stop_playback();
            chat.voice.stop_record_task();
            chat.voice.recorder.open = false;
            chat.voice.recorder.stage = RecordStage::Idle;
        }
        _ => {}
    }

    if !chat.voice.recorder.open || !ui.is_dialog_open(DIALOG) {
        chat.voice.stop_record_task();
        chat.voice.recorder.open = false;
        ui.close_dialog(DIALOG);
    }
}
