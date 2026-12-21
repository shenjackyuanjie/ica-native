//! 只对视口里的 Bridge 语音缓存文件后台量时长；一次只探一条，失败不在每帧重试。

use std::{collections::VecDeque, sync::mpsc::TryRecvError, time::Duration};

use super::{PlayTarget, sound, source};

const MAX_ENTRIES: usize = 128;

#[derive(Default)]
pub struct Metadata {
    entries: VecDeque<(PlayTarget, String, Option<Duration>)>,
    probe: Option<(PlayTarget, String, sound::Task)>,
}

impl Metadata {
    pub fn poll(&mut self) {
        let Some((_, _, task)) = self.probe.as_ref() else {
            return;
        };
        let duration = match task.events.try_recv() {
            Ok(sound::Update::Metadata(duration)) => Some(duration),
            Err(TryRecvError::Empty) => return,
            _ => None,
        };
        let (target, name, _) = self.probe.take().unwrap();
        self.remember(target, name, duration);
    }

    pub fn remember(&mut self, target: PlayTarget, name: String, duration: Option<Duration>) {
        self.entries.retain(|(key, _, _)| *key != target);
        if self.entries.len() == MAX_ENTRIES {
            self.entries.pop_front();
        }
        self.entries.push_back((target, name, duration));
    }

    pub fn reset(&mut self, account: usize) {
        let belongs =
            |target: &PlayTarget| matches!(target, PlayTarget::Message(acc, ..) if *acc == account);
        self.entries.retain(|(target, _, _)| !belongs(target));
        if self
            .probe
            .as_ref()
            .is_some_and(|(target, _, _)| belongs(target))
        {
            self.probe = None;
        }
    }

    pub fn suspend_for_playback(&mut self, target: &PlayTarget) {
        if self.probe.as_ref().is_some_and(|(key, _, _)| key == target) {
            self.probe = None;
        }
    }

    pub fn duration(
        &mut self,
        target: PlayTarget,
        name: &str,
        bridge: Option<&str>,
        wake: impl FnOnce() + Send + 'static,
    ) -> Option<Duration> {
        if let Some((_, _, duration)) = self
            .entries
            .iter()
            .find(|(key, value, _)| *key == target && value == name)
        {
            return *duration;
        }
        if self.probe.is_none()
            && bridge.is_some()
            && source::is_record_name(name)
            && let Ok(url) = source::voice_url(name, bridge)
        {
            match sound::Task::probe(url, wake) {
                Ok(task) => self.probe = Some((target, name.to_owned(), task)),
                Err(_) => self.remember(target, name.to_owned(), None),
            }
        }
        None
    }
}
