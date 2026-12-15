//! 全群自动签到：按模式挑选当前账号的群，按随机间隔依次请求签到。
//!
//! 逐帧推进：`tick` 比对 `next_tick_at`，到点处理一个群并排定下一次，不另开线程。
//! 随机间隔用线性同余种子在 `[min, max]` 秒内取值，避免引入额外依赖。

pub mod view;

#[cfg(test)]
mod tests;

use crate::ica::IcaCommand;
use crate::model::Chat;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// 「活跃群」模式默认的活跃窗口：半天。
pub const HOT_DEFAULT_HOURS: u32 = 12;
/// 一键预设：7 天。
pub const HOT_WEEK_HOURS: u32 = 7 * 24;
/// 活跃窗口的可调上限：30 天，与原版一致。
pub const HOT_MAX_HOURS: u32 = 30 * 24;
/// 随机间隔的可调下限（秒）。
pub const MIN_DELAY_SECONDS: f64 = 0.1;
/// 随机间隔的可调上限（秒）。
pub const MAX_DELAY_SECONDS: f64 = 10.0;
/// 间隔滑块的步进（秒）。
pub const DELAY_STEP: f64 = 0.1;
/// 间隔非有限值时的兜底区间（秒），与默认值一致。
const FALLBACK_DELAY: (f64, f64) = (2.0, 3.0);
/// 运行中驱动倒计时与推进的重绘间隔。
pub const REPAINT: Duration = Duration::from_millis(250);

/// 选群模式。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AutoSignMode {
    /// 当前账号的所有群。
    #[default]
    All,
    /// 仅 `hot_hours` 窗口内活跃过的群，按最后活跃倒序。
    Hot,
}

impl AutoSignMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "所有群",
            Self::Hot => "活跃群",
        }
    }
}

/// 一次任务里的单个待签群快照：只用本地记录，不持有会话下标。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoSignRoom {
    /// 协议群号（负数）。
    pub room_id: i64,
    /// 群名，用于界面展示与结果文案。
    pub room_name: String,
    /// 最后活跃时间（毫秒时间戳），活跃模式据此过滤与排序。
    pub activity_ms: i64,
}

/// 全群自动签到的设置、队列与进度。
pub struct AutoSign {
    pub mode: AutoSignMode,
    pub hot_hours: u32,
    pub min_delay_seconds: f64,
    pub max_delay_seconds: f64,
    pub running: bool,
    /// 本次任务所属账号；切换账号或断开后不再继续。
    pub account: usize,
    pub rooms: Vec<AutoSignRoom>,
    next_index: usize,
    /// 界面还需要自动滚到的队列行；只在开始与队列推进时写入，由视图取走消费。
    follow_row: Option<usize>,
    pub signed: usize,
    pub failed: usize,
    started_at: Option<Instant>,
    finished_at: Option<Instant>,
    next_tick_at: Option<Instant>,
    pub current_room: Option<String>,
    /// 最近一条状态或结果文案。
    pub message: String,
    /// 应用唤醒器：窗口隐藏时也能靠它把定时任务叫醒，不必等重绘。
    pub waker: Option<cpui::Waker>,
    /// 抖动种子：每次排定下一次时推进。
    seed: u64,
    pub open: bool,
    pub opening: bool,
}

impl Default for AutoSign {
    fn default() -> Self {
        Self {
            mode: AutoSignMode::All,
            hot_hours: HOT_DEFAULT_HOURS,
            min_delay_seconds: FALLBACK_DELAY.0,
            max_delay_seconds: FALLBACK_DELAY.1,
            running: false,
            account: 0,
            rooms: Vec::new(),
            next_index: 0,
            follow_row: None,
            signed: 0,
            failed: 0,
            started_at: None,
            finished_at: None,
            next_tick_at: None,
            current_room: None,
            message: "尚未开始".into(),
            waker: None,
            seed: 0x9E37_79B9_7F4A_7C15,
            open: false,
            opening: false,
        }
    }
}

impl AutoSign {
    /// 用选好的群开启一次任务；队列为空时直接给出说明并保持未运行。
    pub fn begin(&mut self, account: usize, rooms: Vec<AutoSignRoom>) {
        self.account = account;
        self.rooms = rooms;
        self.next_index = 0;
        self.follow_row = None;
        self.signed = 0;
        self.failed = 0;
        self.current_room = None;
        self.finished_at = None;
        self.running = !self.rooms.is_empty();
        // 空队列不安排时间，否则 elapsed 会一直涨，界面上像还在跑。
        if self.running {
            self.started_at = Some(Instant::now());
            self.follow_row = Some(0);
            self.book(Duration::ZERO);
            self.message = format!("已创建 {} 个群的签到任务", self.rooms.len());
        } else {
            self.started_at = None;
            self.next_tick_at = None;
            self.message = "当前账号没有符合条件的群".into();
        }
    }

    /// 排定下一次并挂一个延时唤醒：窗口隐藏时重绘会停，靠唤醒器把帧要回来。
    fn book(&mut self, delay: Duration) {
        self.next_tick_at = Some(Instant::now() + delay);
        let Some(waker) = self.waker.clone() else {
            return;
        };
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        handle.spawn(async move {
            tokio::time::sleep(delay).await;
            waker.wake();
        });
    }

    /// 正常跑完队列后收尾。
    pub fn finish(&mut self, now: Instant) {
        self.running = false;
        self.finished_at = Some(now);
        self.next_tick_at = None;
        self.current_room = None;
        self.follow_row = None;
        self.message = format!(
            "完成：已请求签到 {} 个群，失败 {} 个",
            self.signed, self.failed
        );
    }

    /// 中途停止：用户手动停或连接断开，说明原因并汇总进度。
    pub fn stop(&mut self, reason: &str) {
        if !self.running {
            return;
        }
        self.running = false;
        self.finished_at = Some(Instant::now());
        self.next_tick_at = None;
        self.current_room = None;
        self.follow_row = None;
        self.message = format!(
            "已停止（{reason}）：已请求签到 {} / {} 个群",
            self.signed,
            self.rooms.len()
        );
    }

    /// 清空任务回到未开始状态；保留窗口开关与设置，重置不会顺手关掉窗口。
    pub fn clear(&mut self) {
        *self = Self {
            mode: self.mode,
            hot_hours: self.hot_hours,
            min_delay_seconds: self.min_delay_seconds,
            max_delay_seconds: self.max_delay_seconds,
            open: self.open,
            opening: self.opening,
            waker: self.waker.clone(),
            seed: self.seed,
            ..Self::default()
        };
    }

    /// 0.0–1.0 的完成度；无房间时为 0.0。
    pub fn progress(&self) -> f32 {
        if self.rooms.is_empty() {
            return 0.0;
        }
        (self.signed + self.failed) as f32 / self.rooms.len() as f32
    }

    pub fn total(&self) -> usize {
        self.rooms.len()
    }

    /// 已处理群数（成功 + 失败）。
    pub fn done(&self) -> usize {
        self.signed + self.failed
    }

    /// 已耗时；未开始返回 `None`，结束时用结束时刻。
    pub fn elapsed(&self) -> Option<Duration> {
        let started_at = self.started_at?;
        Some(self.finished_at.unwrap_or_else(Instant::now) - started_at)
    }

    /// 距离下一次处理的剩余时间；未排定下一次时返回 `None`。
    pub fn next_wait(&self) -> Option<Duration> {
        let next_tick_at = self.next_tick_at?;
        Some(next_tick_at.saturating_duration_since(Instant::now()))
    }

    /// 下一个待处理的群在队列里的位置，用于界面标记。
    pub fn next_index(&self) -> usize {
        self.next_index
    }

    /// 取出待跟进的队列行：开始时是首个待签群，之后只在推进到下一个群时更新；
    /// 取走后保持为空，让用户手动查看别处时不会被每帧拉回。
    pub fn take_follow_row(&mut self) -> Option<usize> {
        self.follow_row.take()
    }

    /// 设置随机间隔范围并收回到可调区间：越界值截到端点、非有限值退回默认区间，
    /// 上下限颠倒时按升序保存。运行中修改不会停止任务或改动已排定的倒计时，
    /// 之后每次排期都按新范围采样。
    pub fn set_delay_range(&mut self, low: f64, high: f64) {
        if !low.is_finite() || !high.is_finite() {
            (self.min_delay_seconds, self.max_delay_seconds) = FALLBACK_DELAY;
            return;
        }
        let steps = 1.0 / DELAY_STEP;
        let snap = |value: f64| {
            (value.clamp(MIN_DELAY_SECONDS, MAX_DELAY_SECONDS) * steps).round() / steps
        };
        let (low, high) = (snap(low), snap(high));
        let (low, high) = if low <= high {
            (low, high)
        } else {
            (high, low)
        };
        self.min_delay_seconds = low;
        self.max_delay_seconds = high;
    }

    /// 把滑块写入的两个端点规范化：对齐 0.1 秒步进并保持下限不大于上限。
    pub fn normalize_delay_range(&mut self) {
        self.set_delay_range(self.min_delay_seconds, self.max_delay_seconds);
    }

    /// 把一次发送结果写回队列并排定下一次；队列用尽即收尾。
    fn record(&mut self, room: AutoSignRoom, sent: bool, now: Instant) {
        self.current_room = Some(room.room_name.clone());
        self.next_index += 1;
        if sent {
            self.signed += 1;
            self.message = format!("已请求签到：{}（{}）", room.room_name, room.room_id);
        } else {
            self.failed += 1;
            self.message = format!("签到命令发送失败：{}（{}）", room.room_name, room.room_id);
        }
        if self.next_index >= self.rooms.len() {
            self.finish(now);
            return;
        }
        self.follow_row = Some(self.next_index);
        self.seed = self.seed.wrapping_add(1);
        let delay = sample_delay(
            self.min_delay_seconds,
            self.max_delay_seconds,
            self.seed ^ nanos_now(),
        );
        self.book(Duration::from_secs_f64(delay));
    }
}

/// 打开设置/进度窗口；不连 Bridge、不主动发命令。
pub fn open(chat: &mut Chat) {
    chat.auto_sign.open = true;
    chat.auto_sign.opening = true;
}

/// 按当前模式挑选当前账号的群；活跃模式按最后活跃倒序，让更活跃的群先签。
pub fn select(
    chat: &Chat,
    account: usize,
    mode: AutoSignMode,
    hot_hours: u32,
    now_ms: i64,
) -> Vec<AutoSignRoom> {
    let cutoff = now_ms - i64::from(hot_hours.max(1)) * 60 * 60 * 1_000;
    let mut rooms: Vec<AutoSignRoom> = chat
        .rooms
        .iter()
        .filter(|room| room.account == account && room.group)
        .filter(|room| mode == AutoSignMode::All || room.activity_ms >= cutoff)
        .map(|room| AutoSignRoom {
            room_id: room.remote_id,
            room_name: room.name.clone(),
            activity_ms: room.activity_ms,
        })
        .collect();
    if mode == AutoSignMode::Hot {
        rooms.sort_by_key(|room| std::cmp::Reverse(room.activity_ms));
    }
    rooms
}

/// 开始一次签到任务。离线演示与未确认身份的账号直接拒绝并留下状态文案。
pub fn start(chat: &mut Chat) -> Result<(), &'static str> {
    if !chat.is_live() {
        let reason = if chat.is_read_only() {
            "只读历史库不能签到"
        } else {
            "离线演示不连接 Bridge，无法开始签到"
        };
        chat.auto_sign.message = reason.into();
        return Err(reason);
    }
    let Some(account) = chat.rooms.get(chat.selected).map(|room| room.account) else {
        chat.auto_sign.message = "当前没有可签到的会话".into();
        return Err("当前没有可签到的会话");
    };
    if chat.account_uid(account).is_none() {
        chat.auto_sign.message = "该账号当前未连接，无法开始签到".into();
        return Err("该账号当前未连接，无法开始签到");
    }
    let state = &chat.auto_sign;
    let rooms = select(chat, account, state.mode, state.hot_hours, now_millis());
    chat.auto_sign.begin(account, rooms);
    Ok(())
}

/// 每帧调用：到点处理一个群，发送失败只记数并继续下一个。
pub fn tick(chat: &mut Chat) {
    if !chat.auto_sign.running {
        return;
    }
    if chat.bridge.is_none() || chat.account_uid(chat.auto_sign.account).is_none() {
        chat.auto_sign.stop("连接已断开");
        return;
    }
    let now = Instant::now();
    if chat.auto_sign.next_tick_at.is_some_and(|next| now < next) {
        return;
    }
    let Some(room) = chat.auto_sign.rooms.get(chat.auto_sign.next_index).cloned() else {
        chat.auto_sign.finish(now);
        return;
    };
    let account = chat.auto_sign.account;
    let index = chat
        .rooms
        .iter()
        .position(|candidate| candidate.account == account && candidate.remote_id == room.room_id);
    let sent = index.is_some_and(|index| {
        chat.dispatch(index, |room_id| IcaCommand::SendGroupSign { room_id })
            .is_ok()
    });
    chat.auto_sign.record(room, sent, now);
}

/// 「立即签下一个」：跳过倒计时，马上处理队首。
pub fn sign_next(chat: &mut Chat) {
    if !chat.auto_sign.running {
        return;
    }
    chat.auto_sign.next_tick_at = Some(Instant::now());
    tick(chat);
}

/// 账号断开或切换时停止任务，避免把旧队列发到新账号的连接上。
pub fn reset(chat: &mut Chat, account: usize) {
    if chat.auto_sign.running && chat.auto_sign.account == account {
        chat.auto_sign.stop("连接已断开");
    }
}

/// 线性同余推进种子：不引依赖，保证相邻两次取值不重复。
pub fn next_seed(seed: u64) -> u64 {
    seed.wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407)
}

/// 把种子映射到 `[min, max]` 秒。区间反向按升序处理，非有限值退回默认区间。
pub fn sample_delay(min: f64, max: f64, seed: u64) -> f64 {
    let (low, high) = if min <= max { (min, max) } else { (max, min) };
    let (low, high) = if low.is_finite() && high.is_finite() {
        (low.max(MIN_DELAY_SECONDS), high.max(MIN_DELAY_SECONDS))
    } else {
        FALLBACK_DELAY
    };
    if high <= low {
        return low;
    }
    // 取高位：LCG 低位的周期短，高位分布更均匀。
    let mixed = next_seed(seed ^ 0x2545_F491_4F6C_DD1D);
    let unit = f64::from((mixed >> 32) as u32) / f64::from(u32::MAX);
    (low + unit * (high - low)).clamp(low, high)
}

fn nanos_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| u64::from(elapsed.subsec_nanos()))
}

fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        })
}
