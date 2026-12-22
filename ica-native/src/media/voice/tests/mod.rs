use std::sync::Arc;
use std::time::Duration;

use cpui_test::{Harness, Role, Setup};
use tokio::sync::mpsc;

use super::sound::decode;
use super::wav;
use super::*;
use crate::ica::IcaCommand;
use crate::model::Room;

fn tone(rate: u32, hz: f32, millis: usize) -> Vec<f32> {
    (0..rate as usize * millis / 1000)
        .map(|i| (std::f32::consts::TAU * hz * i as f32 / rate as f32).sin())
        .collect()
}

#[test]
fn bridge_record_uses_the_accounts_records_directory_not_an_arbitrary_relative_path() {
    let name = "0123456789abcdef0123456789abcdef.ogg";
    let url = source::voice_url(
        name,
        Some("https://example.invalid/account-a/?session=unused"),
    )
    .unwrap();
    assert_eq!(
        url.as_str(),
        format!("https://example.invalid/account-a/records/{name}")
    );
    assert!(source::voice_url(name, None).is_err());
    assert!(source::voice_url("../voice.ogg", Some("https://example.invalid/bridge")).is_err());
}

#[test]
fn silent_capture_does_not_produce_a_sendable_recording() {
    let (tx, mut_updates) = std::sync::mpsc::channel();
    let result = record::complete(&tx, &[0.0; 24_000], 24_000);
    assert!(result.is_err());
    assert!(
        mut_updates.try_recv().is_err(),
        "无声录音不能进入待发送状态"
    );
}

#[test]
fn demo_voice_card_shows_decoded_time_instead_of_a_cache_filename() {
    struct History(Chat);
    impl cpui::App for History {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            self.0.voice.poll_tasks();
            crate::chat::history::show(ui, &mut self.0);
        }
    }
    let mut chat = Chat::connecting();
    chat.rooms.push(Room {
        id: 1,
        messages: vec![Message {
            id: 1,
            downloads: vec![MessageFile {
                name: Some("内部缓存名称.wav".into()),
                file_type: "audio/wav".into(),
                ..Default::default()
            }],
            ..Default::default()
        }],
        ..Default::default()
    });
    let mut h = Harness::with(Setup::new().size(760, 520), History(chat));
    assert!(h.find(Role::Label, "内部缓存名称.wav").is_none());
    h.click(Role::Button, "播放语音");
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    loop {
        h.frame();
        if h.find(Role::Label, "0:00 / 0:01").is_some()
            || h.find(Role::Label, "0:01 / 0:01").is_some()
        {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "播放器应显示实测的一秒时长"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn rms(samples: &[f32]) -> f32 {
    (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
}

fn pcm(encoded: &[u8]) -> Vec<i16> {
    encoded[44..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|bytes| i16::from_le_bytes(*bytes))
        .collect()
}

#[test]
fn wav_encode_and_resample_preserve_audio_and_reject_invalid_inputs() {
    // 录音边界：过短或采样率不支持时拒绝，不产出损坏的 WAV。
    assert!(wav::encode(&[0.0; 100], 24_000).is_err());
    assert!(wav::encode(&[0.0; 24_000], 1000).is_err());

    // 48 kHz 录音里的 18 kHz 高于 24 kHz 输出的奈奎斯特（12 kHz）：线性插值会把它折成 6 kHz 的
    // 可听哨音（RMS 约 0.7），抗混叠低通必须把它压到几乎听不见。
    let rejected = crate::ica::wav::resample(&tone(48_000, 18_000.0, 100), 48_000);
    assert_eq!(rejected.len(), 2_400);
    // 两端各有约半个滤波核宽度的边界过渡，稳态阻带看中间段。
    let edge = 32;
    let steady = rms(&rejected[edge..rejected.len() - edge]);
    assert!(steady < 0.001, "高频残留 {steady} 过大");
    assert!(
        rms(&rejected) < 0.004,
        "含边界的整体残留 {} 过大",
        rms(&rejected)
    );
    // 通带里的 1 kHz 原样保留（正弦 RMS = 1/√2），振幅偏差不超过 1%；直流增益为 1。
    let passed = crate::ica::wav::resample(&tone(48_000, 1_000.0, 100), 48_000);
    assert!((rms(&passed) - std::f32::consts::FRAC_1_SQRT_2).abs() < 0.01);
    let flat = crate::ica::wav::resample(&vec![0.5; 4_800], 48_000);
    assert!(flat.iter().all(|s| (s - 0.5).abs() < 1e-4));

    // 44.1 kHz 与 16 kHz 麦克风：长度按四舍五入到 24 kHz，通带音调不被削掉。
    for rate in [44_100, 16_000] {
        let output = crate::ica::wav::resample(&tone(rate, 1_000.0, 100), rate);
        assert_eq!(output.len(), 2_400);
        assert!((rms(&output) - std::f32::consts::FRAC_1_SQRT_2).abs() < 0.01);
    }
    // 已经是 24 kHz 时不重采样，WAV 样本只做 16 位量化，编码结果可被真实音频解码器读回。
    let direct: Vec<f32> = (0..24_000)
        .map(|i| ((i as f32) * 0.05).sin() * 0.3)
        .collect();
    let encoded = wav::encode(&direct, 24_000).unwrap();
    assert_eq!(&encoded[0..4], b"RIFF");
    assert_eq!(&encoded[8..12], b"WAVE");
    let samples = pcm(&encoded);
    assert_eq!(samples.len(), 24_000);
    assert_eq!(encoded.len(), 44 + 24_000 * 2);
    for (sample, value) in samples.iter().zip(&direct) {
        let expected = (value * if *value < 0.0 { 32768.0 } else { 32767.0 }) as i16;
        assert_eq!(*sample, expected);
    }
    let decoded = decode(Arc::from(encoded)).unwrap();
    assert!(rodio::Source::total_duration(&decoded).is_some());
    // 48 kHz 录满 0.2 秒也能编码出对应长度的 24 kHz PCM。
    let encoded = wav::encode(&vec![0.0; 9_600], 48_000).unwrap();
    assert_eq!(pcm(&encoded).len(), 4_800);
}

fn poll_bridge(chat: &mut Chat) {
    let bridge = chat.bridge.as_mut().unwrap();
    bridge.poll(
        &mut chat.rooms,
        &mut chat.selected,
        &mut chat.status,
        &mut chat.groups,
    );
}

/// 只注册内存会话；给指定账号注入在线与一条群会话，不建立网络连接。
fn online_chat(accounts: &[usize]) -> (Chat, Vec<mpsc::UnboundedReceiver<IcaCommand>>) {
    let (bridge, commands) = crate::bridge::Bridge::simulated(2);
    for &account in accounts {
        let remote = -7 - account as i64;
        for (name, payload) in [
            (
                "onlineData",
                serde_json::json!([{"uin": 1000 + account as i64, "online": true}]),
            ),
            (
                "setAllRooms",
                serde_json::json!([[{
                    "roomId": remote, "roomName": "示例群", "index": 0, "unreadCount": 0,
                    "priority": 1, "utime": 1, "lastMessage": {}
                }]]),
            ),
        ] {
            bridge.inject(crate::ica::BridgeEvent::from_protocol(
                account.to_string(),
                name,
                payload,
            ));
        }
    }
    let mut chat = Chat::new(Some(bridge));
    for _ in 0..300 {
        poll_bridge(&mut chat);
        let all_there = accounts.iter().all(|&account| {
            chat.rooms
                .iter()
                .any(|room| room.account == account && room.remote_id == -7 - account as i64)
        });
        if all_there {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    (chat, commands)
}

fn drain(commands: &mut [mpsc::UnboundedReceiver<IcaCommand>]) {
    for receiver in commands {
        while receiver.try_recv().is_ok() {}
    }
}

fn ready_wav() -> Arc<[u8]> {
    Arc::from(wav::encode(&vec![0.1; 4_800], 24_000).unwrap())
}

#[test]
fn manual_stop_keeps_encoded_twelve_second_recording_for_preview() {
    let (tx, events) = std::sync::mpsc::channel();
    let (stop, mut stop_requested) = tokio::sync::oneshot::channel();
    let mut voice = Voice::default();
    voice.recorder.stage = RecordStage::Recording;
    voice.rec_task = Some(sound::Task {
        events,
        stop: Some(stop),
    });

    // 音量反馈来自最近采样；一段声音之后的静音应回到基线，而不是一直沿用峰值。
    let signal = record::input_level(&tone(24_000, 440.0, 50));
    let silence = record::input_level(&[0.0; 1_200]);
    tx.send(sound::Update::Recording(Duration::from_millis(50), signal))
        .unwrap();
    tx.send(sound::Update::Recording(
        Duration::from_millis(100),
        silence,
    ))
    .unwrap();
    voice.poll_tasks();
    assert!(voice.recorder.levels[METER_BARS - 2] > 0);
    assert_eq!(voice.recorder.levels[METER_BARS - 1], 0);

    voice.finish_recording();
    assert!(stop_requested.try_recv().is_ok());
    voice.poll_tasks();
    assert_eq!(voice.recorder.stage, RecordStage::Stopping);
    assert!(voice.recorder.wav.is_none());

    // 合成采样走真实的重采样/编码和试听解码，不触碰音频设备。
    tx.send(sound::Update::Encoding).unwrap();
    record::complete(&tx, &tone(48_000, 440.0, 12_000), 48_000).unwrap();
    drop(tx);
    voice.poll_tasks();
    assert_eq!(voice.recorder.stage, RecordStage::Ready);
    assert!(voice.rec_task.is_none());
    assert_eq!(voice.recorder.duration, Duration::from_secs(12));
    let audio = decode(voice.recorder.wav.clone().unwrap()).unwrap();
    assert_eq!(
        rodio::Source::total_duration(&audio),
        Some(Duration::from_secs(12))
    );
    assert!(voice.recorder.request_id.is_none());
}

fn bind_recording(chat: &mut Chat, room_index: usize, audio: Arc<[u8]>) {
    let room = &chat.rooms[room_index];
    chat.voice.recorder.account = room.account;
    chat.voice.recorder.room_id = room.id;
    chat.voice.recorder.wav = Some(audio);
    chat.voice.recorder.duration = Duration::from_millis(200);
    chat.voice.recorder.stage = RecordStage::Ready;
    chat.voice.recorder.open = true;
}

#[test]
fn inline_voice_keeps_chat_visible_and_does_not_follow_the_selected_room() {
    struct Conversation(Chat);
    impl cpui::App for Conversation {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            crate::app::windows::body(ui, &mut self.0);
        }
    }
    let mut chat = Chat::connecting();
    chat.rooms = vec![
        Room {
            id: 1,
            messages: vec![Message {
                id: 1,
                text: "仍可阅读的聊天消息".into(),
                ..Default::default()
            }],
            ..Default::default()
        },
        Room {
            id: 2,
            ..Default::default()
        },
    ];
    bind_recording(&mut chat, 0, ready_wav());
    let mut h = Harness::with(Setup::new().size(440, 480), Conversation(chat));
    h.settle();
    assert!(h.find(Role::Label, "仍可阅读的聊天消息").is_some());
    assert!(h.find(Role::Button, "试听").is_some());
    h.app.0.select(1);
    h.settle();
    assert!(h.find(Role::Button, "发送语音").is_none());
    h.app.0.select(0);
    h.settle();
    h.click(Role::Button, "取消");
    h.settle();
    assert!(h.find(Role::Button, "发送语音").is_none());
    assert_eq!(h.app.0.rooms[0].messages.len(), 1);
    assert!(h.app.0.rooms[1].messages.is_empty());
}

#[test]
fn voice_sending_stays_with_the_recordings_origin_account_and_room() {
    // 两个账号都在线：当前窗口停在账号 1 的会话，录音却属于账号 2 的会话。
    let (mut chat, mut commands) = online_chat(&[1, 2]);
    let origin = chat
        .rooms
        .iter()
        .position(|room| room.account == 2)
        .expect("账号 2 的会话");
    let other = chat
        .rooms
        .iter()
        .position(|room| room.account == 1)
        .expect("账号 1 的会话");
    chat.selected = other;
    let audio = ready_wav();
    bind_recording(&mut chat, origin, audio.clone());
    assert_eq!(recorded_room(&chat), Ok(origin));
    // 另一个窗口想打开录音面板，也不能把已有录音重绑过去。
    assert!(open_recorder(&mut chat, other).is_err());
    assert_eq!(
        (chat.voice.recorder.account, chat.voice.recorder.room_id),
        (2, chat.rooms[origin].id)
    );
    // 会话建立时的拉取命令先清掉，只看发送语音这一步派发到了哪个账号。
    drain(&mut commands);
    send_recording(&mut chat).unwrap();
    assert!(
        commands[0].try_recv().is_err(),
        "账号 1 不应收到别的账号的语音"
    );
    let IcaCommand::SendVoiceMessage {
        request_id,
        room_id,
        audio_data,
    } = commands[1].try_recv().expect("账号 2 应收到语音命令")
    else {
        panic!("必须是语音命令");
    };
    assert_eq!(room_id, chat.rooms[origin].remote_id);
    assert_eq!(audio_data, audio);
    let recorder = &chat.voice.recorder;
    assert_eq!(recorder.stage, RecordStage::Sending);
    assert_eq!(recorder.request_id, Some(request_id));
    // 已在发送中就绪后重复点击不会再发一条。
    assert!(send_recording(&mut chat).is_err());
    assert!(commands[1].try_recv().is_err());

    // 只有账号 1 在线；账号 2 的缓存会话里还留着录音。
    let (mut chat, mut commands) = online_chat(&[1]);
    let online = chat
        .rooms
        .iter()
        .position(|room| room.account == 1)
        .unwrap();
    chat.rooms.push(Room {
        account: 2,
        id: 4_242,
        remote_id: -9,
        ..Default::default()
    });
    let origin = chat.rooms.len() - 1;
    chat.selected = online;
    let audio = ready_wav();
    bind_recording(&mut chat, origin, audio.clone());
    assert!(open_recorder(&mut chat, online).is_err());
    assert_eq!(
        (chat.voice.recorder.account, chat.voice.recorder.room_id),
        (2, 4_242)
    );
    // 发送只认录音原属的账号：账号 2 未确认登录就直接失败，不回退到在线的账号 1。
    drain(&mut commands);
    assert!(send_recording(&mut chat).is_err());
    assert!(commands[0].try_recv().is_err(), "不得借用其它在线账号发送");
    assert!(commands[1].try_recv().is_err());
    let recorder = &chat.voice.recorder;
    assert_eq!(recorder.stage, RecordStage::Ready);
    assert!(recorder.wav.is_some() && recorder.request_id.is_none());
}

#[test]
fn closing_discards_unsent_recordings_and_sending_keeps_its_room_until_the_result() {
    let mut chat = Chat::connecting();
    chat.rooms = vec![
        Room {
            id: 1,
            ..Default::default()
        },
        Room {
            id: 2,
            ..Default::default()
        },
        Room {
            id: 3,
            account: 1,
            ..Default::default()
        },
    ];
    open_recorder(&mut chat, 0).unwrap();
    let audio = ready_wav();
    bind_recording(&mut chat, 0, audio);
    // 录音非空时不能从别的会话重开而改绑；同一会话可以继续打开。
    assert!(open_recorder(&mut chat, 1).is_err());
    assert!(open_recorder(&mut chat, 2).is_err());
    assert_eq!(chat.voice.recorder.room_id, 1);
    assert!(chat.voice.recorder.wav.is_some());
    open_recorder(&mut chat, 0).unwrap();
    // 定位只看录音来源，不看当前选中项。
    chat.selected = 1;
    assert_eq!(recorded_room(&chat), Ok(0));
    // 关闭即作废尚未发送的录音，之后别的会话才能重新打开。
    chat.voice.close_recorder();
    assert!(!chat.voice.recorder.holds());
    open_recorder(&mut chat, 1).unwrap();
    assert_eq!(
        (chat.voice.recorder.account, chat.voice.recorder.room_id),
        (0, 2)
    );
    // 演示模式按录音原属会话落一条本地语音，不写进当前选中的会话。
    bind_recording(&mut chat, 1, ready_wav());
    chat.selected = 0;
    send_recording(&mut chat).unwrap();
    assert!(chat.rooms[0].messages.is_empty());
    assert_eq!(chat.rooms[1].messages.len(), 1);
    assert!(chat.rooms[1].messages[0].text.starts_with("[语音 "));
    assert!(!chat.voice.recorder.holds());
    // 发送中面板被关闭：录音仍属于原会话，等回执回来才释放。
    open_recorder(&mut chat, 1).unwrap();
    let room = chat.rooms[1].id;
    chat.voice.recorder.request_id = Some(77);
    chat.voice.recorder.stage = RecordStage::Sending;
    chat.voice.recorder.wav = Some(ready_wav());
    chat.voice.close_recorder();
    assert!(!chat.voice.recorder.open && chat.voice.recorder.holds());
    assert_eq!(chat.voice.recorder.room_id, room);
    assert!(open_recorder(&mut chat, 0).is_err());
    let accepted = BridgeEvent::from_protocol(
        "0",
        "voiceSendResult",
        serde_json::json!([{"requestId": 77, "accepted": true, "message": "语音已发送"}]),
    );
    on_event(&mut chat, 10_001, &accepted);
    assert!(!chat.voice.recorder.holds());
    open_recorder(&mut chat, 0).unwrap();
    assert_eq!(chat.voice.recorder.room_id, 1);
}
