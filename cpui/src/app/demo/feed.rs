//! 离线演示的消息定时投喂，让演示数据按真实节奏进入会话。

#[cfg(test)]
#[path = "tests/feed.rs"]
mod tests;

use crate::app::demo::{WALK, incoming, stories};
use crate::model::{Chat, Picture};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TrySendError};
use std::thread;
use std::time::Duration;

#[derive(Default)]
pub struct Feed {
    clock: Option<Clock>,
    loaded: bool,
    turn: usize,
}

struct Clock {
    ticks: Receiver<()>,
    // 关闭推送或销毁窗口时，发送端随之释放，立即唤醒并结束等待线程。
    _stop: Sender<()>,
}

impl Clock {
    fn start(interval: Duration, wake: impl Fn() + Send + 'static) -> Self {
        let (stop, cancel) = mpsc::channel();
        let (tick, ticks) = mpsc::sync_channel(1);
        thread::spawn(move || {
            while cancel.recv_timeout(interval) == Err(RecvTimeoutError::Timeout) {
                // 最小化或渲染阻塞时只保留一个待处理事件，不积压来信。
                match tick.try_send(()) {
                    Ok(()) => wake(),
                    Err(TrySendError::Full(())) => {}
                    Err(TrySendError::Disconnected(())) => break,
                }
            }
        });
        Self { ticks, _stop: stop }
    }
}

impl Feed {
    pub fn poll(&mut self, chat: &mut Chat, wake: impl Fn() + Send + Sync + 'static) {
        if chat.bridge.is_some() || (self.loaded && !chat.auto_push) {
            self.clock = None;
            return;
        }
        let clock = self
            .clock
            .get_or_insert_with(|| Clock::start(Duration::from_secs(3), wake));
        if clock.ticks.try_recv().is_err() {
            return;
        }
        if self.loaded {
            self.push(chat);
        } else {
            self.loaded = true;
            if let Some(message) = chat.rooms.iter_mut().find(|r| r.id == WALK).and_then(|r| {
                r.messages
                    .iter_mut()
                    .find(|m| m.remote_id == stories::COVER_ID)
            }) {
                message.images.push(Picture::local(stories::LAKE));
            }
            if !chat.auto_push {
                self.clock = None;
            }
        }
    }

    // 交替投递给当前与其他会话，既能观察跟随/锚定，也能观察侧栏未读。
    fn push(&mut self, chat: &mut Chat) {
        let count = chat.rooms.len();
        if count < 2 || self.turn % 2 == 1 {
            chat.simulate();
        } else {
            let offset = 1 + self.turn / 2 % (count - 1);
            let index = (chat.selected + offset) % count;
            let room = &mut chat.rooms[index];
            room.messages.push(incoming(room));
            room.activity_ms = room.messages.last().map_or(0, |m| m.timestamp_ms);
            room.unread += 1;
            crate::preferences::incoming(chat, index);
        }
        self.turn += 1;
    }
}
