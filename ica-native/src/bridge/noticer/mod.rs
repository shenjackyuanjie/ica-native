//! CPUI 进程内 Noticer：按账号令牌隔离的 HTTP 发送、提问与 SSE 服务。
//!
//! 服务与桌面程序共用 Bridge 的 Tokio runtime，由托盘常驻进程承载；不依赖窗口绘制。
//! 设计边界：
//! - 令牌即账号：每枚令牌绑定一个启用中的 `[[bridges]]` 配置项，房间名只在所属账号
//!   的配置表里查找，直发 room_id 也必须是该账号完整已加入房间目录中的成员；
//! - 每个账号有独立的有界发送队列与图片字节预算、独立幂等表与待答记录，单账号过载
//!   只拒绝该账号的新请求，不影响其他账号；
//! - 队列、幂等记录、提问状态与答案全部只在内存中，不落盘；进程退出即清空；
//! - 日志与响应绝不输出令牌；回复正文只保存在 answered 快照里供查询；
//! - 配置校验失败、端口绑定失败或任务异常只记录日志与状态，不影响聊天主功能。

pub mod ask;
mod lifecycle;
mod listener;
mod send;

#[cfg(test)]
mod tests;

use crate::bridge::gateway::{Gateway, SubmitError};
use crate::ica::NoticerSendPayload;
use ask::{AskCreateError, AskLookupError, AskSnapshot, AskStore, sse_stream};
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{Path, Request, State};
use axum::http::header::{
    AUTHORIZATION, CACHE_CONTROL, CONTENT_LENGTH, CONTENT_TYPE, WWW_AUTHENTICATE,
};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use futures_util::StreamExt;
use ica_config::noticer::{
    HARD_MAX_BODY_SIZE, HARD_MAX_IDEMPOTENCY_ENTRIES, HARD_MAX_IDEMPOTENCY_TTL_SECONDS,
    HARD_MAX_IMAGE_COUNT, HARD_MAX_IMAGE_SIZE, HARD_MAX_QUEUE_CAPACITY,
    HARD_MAX_QUEUED_IMAGE_BYTES, HARD_MAX_RETRY_ATTEMPTS, HARD_MAX_RETRY_DELAY_SECONDS,
    HARD_MAX_SEND_TIMEOUT_SECONDS, HARD_MAX_TOKEN_LENGTH, HARD_MAX_TOTAL_IMAGE_SIZE, NoticerConfig,
    NoticerRoom,
};
use lifecycle::{AccountConfig, ServiceView, set_status};
pub use lifecycle::{NoticerHandle, NoticerStats, NoticerStatus, start};
use listener::{RevocableListener, stopped};
use send::{
    IDEMPOTENCY_KEY_MAX_LENGTH, ParsedSend, SUPPORTED_IMAGE_TYPES, SendMode, Target, build_send,
    constant_time_eq, json_with_headers, next_request_id, send_fingerprint,
    validate_idempotency_key,
};
use serde_json::{Map, Value as JsonValue, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{Notify, mpsc, watch};
use tokio::task::JoinSet;

/// 对外声明的 API 版本，出现在 `/status` 与 `/config` 的 `server` 字段。
pub const API_VERSION: &str = "0.5.0";

/// `GET /` 返回的纯文本端点说明。
const ROOT_DOC: &str = r"Noticer 本地提醒与提问服务（ica-native CPUI 内建）

GET  /
GET  /health
GET  /ready
GET  /status
GET  /config
POST /v1/send
POST /v1/send/direct
POST /v1/ask
POST /v1/ask/direct
GET  /v1/asks/{id}
GET  /v1/asks/{id}/events
POST /v1/asks/{id}/cancel

每个账号使用 `[bridges.noticer] token` 作为 Bearer 令牌；令牌即账号，只能访问本账号
配置的房间与本账号目录内的 room_id。成功表示消息已提交给 Bridge，不代表 QQ 服务端最终送达。
";

/// 单个账号的运行时：令牌、可见房间、独立队列与幂等表。
struct AccountRuntime {
    account: usize,
    /// 去除首尾空白后的 Bearer 令牌；只用于常量时间比较，绝不写入日志/响应。
    token: String,
    rooms: BTreeMap<String, NoticerRoom>,
    allow_direct: bool,
    dispatcher: Arc<Dispatcher>,
    idempotency: Mutex<HashMap<String, IdempotencyEntry>>,
}

impl AccountRuntime {
    /// 判断给定 Bearer 令牌是否属于本账号。
    fn matches_token(&self, token: &str) -> bool {
        constant_time_eq(token.as_bytes(), self.token.as_bytes())
    }
}

/// 服务实例在 HTTP 处理器、账号 worker 之间共享的只读状态。
#[derive(Clone)]
pub struct ServiceState {
    config: Arc<NoticerConfig>,
    accounts: Arc<HashMap<usize, Arc<AccountRuntime>>>,
    gateway: Arc<Gateway>,
    asks: Arc<AskStore>,
    stopped: watch::Receiver<bool>,
}

impl ServiceState {
    fn enqueue(&self, runtime: &AccountRuntime, job: Arc<SendJob>) -> Result<(), &'static str> {
        let stopped = self.stopped.borrow();
        if *stopped {
            return Err("send queue is unavailable");
        }
        runtime.dispatcher.enqueue(job)
    }
}

/// 一条发送请求的最终结果：HTTP 状态码、稳定错误码与可读说明。
#[derive(Debug, Clone)]
struct JobOutcome {
    status: StatusCode,
    code: &'static str,
    detail: String,
}

impl JobOutcome {
    fn success() -> Self {
        Self {
            status: StatusCode::OK,
            code: "ok",
            detail: "ok".to_string(),
        }
    }

    fn failed(status: StatusCode, code: &'static str, detail: impl Into<String>) -> Self {
        Self {
            status,
            code,
            detail: detail.into(),
        }
    }
}

/// 发送任务在队列中的生命周期。
#[derive(Debug)]
enum JobPhase {
    /// 已入队，等待所属账号 worker 领取；排队阶段超时可取消且消息不会发出。
    Queued,
    /// worker 已领取并正在发送。
    Started,
    /// 已完成，携带最终结果。
    Completed(JobOutcome),
    /// 排队阶段超时被取消；尚未发送。
    Cancelled,
}

/// 一个待发送任务，跨 HTTP 处理协程与账号 worker 共享。
struct SendJob {
    request_id: String,
    account: usize,
    target: Target,
    payload: Mutex<Option<NoticerSendPayload>>,
    image_bytes: usize,
    phase: Mutex<JobPhase>,
    notify: Notify,
    /// 提问式上报的任务携带 ask_id，用于自发回显绑定；普通发送为 None。
    ask_id: Option<String>,
}

impl SendJob {
    fn new(request_id: String, account: usize, parsed: ParsedSend, ask_id: Option<String>) -> Self {
        Self {
            request_id,
            account,
            target: parsed.target,
            payload: Mutex::new(Some(parsed.payload)),
            image_bytes: parsed.image_bytes,
            phase: Mutex::new(JobPhase::Queued),
            notify: Notify::new(),
            ask_id,
        }
    }
}

/// 队列运行时指标：当前占用图片字节数。
#[derive(Debug, Default)]
struct QueueMetrics {
    queued_image_bytes: usize,
    sent: usize,
    failed: usize,
    last_error: Option<&'static str>,
}

/// 单账号有界发送队列：同时限制任务个数与该账号的图片字节总量。
#[derive(Debug)]
struct Dispatcher {
    tx: mpsc::Sender<Arc<SendJob>>,
    capacity: usize,
    image_byte_capacity: usize,
    metrics: Mutex<QueueMetrics>,
}

impl Dispatcher {
    fn new(tx: mpsc::Sender<Arc<SendJob>>, capacity: usize, image_byte_capacity: usize) -> Self {
        Self {
            tx,
            capacity,
            image_byte_capacity,
            metrics: Mutex::new(QueueMetrics::default()),
        }
    }

    /// 尝试入队：先占图片字节预算，再尝试发送到通道；任一步失败都回滚计数。
    fn enqueue(&self, job: Arc<SendJob>) -> Result<(), &'static str> {
        let mut metrics = self
            .metrics
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if metrics.queued_image_bytes.saturating_add(job.image_bytes) > self.image_byte_capacity {
            return Err("send queue is full");
        }
        metrics.queued_image_bytes += job.image_bytes;
        if self.tx.try_send(job.clone()).is_err() {
            metrics.queued_image_bytes = metrics.queued_image_bytes.saturating_sub(job.image_bytes);
            return Err("send queue is full");
        }
        Ok(())
    }

    /// 任务出队（完成或取消）后归还图片字节预算。
    fn release(&self, image_bytes: usize) {
        let mut metrics = self
            .metrics
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        metrics.queued_image_bytes = metrics.queued_image_bytes.saturating_sub(image_bytes);
    }

    fn record(&self, error: Option<&'static str>) {
        let mut metrics = self
            .metrics
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(error) = error {
            metrics.failed = metrics.failed.saturating_add(1);
            metrics.last_error = Some(error);
        } else {
            metrics.sent = metrics.sent.saturating_add(1);
        }
    }

    fn stats(&self) -> NoticerStats {
        let metrics = self
            .metrics
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        NoticerStats {
            ready: !self.tx.is_closed(),
            queued: self.capacity.saturating_sub(self.tx.capacity()),
            sent: metrics.sent,
            failed: metrics.failed,
            last_error: metrics.last_error.map(str::to_owned),
            ..NoticerStats::default()
        }
    }

    /// 返回 `(队列是否可用, 当前深度, 待发送图片字节数)`。
    fn status(&self) -> (bool, usize, usize) {
        let image_bytes = self
            .metrics
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .queued_image_bytes;
        (
            !self.tx.is_closed(),
            self.capacity.saturating_sub(self.tx.capacity()),
            image_bytes,
        )
    }
}

/// 一条幂等记录：请求指纹 → 已创建的任务，附过期时间。
#[derive(Clone)]
struct IdempotencyEntry {
    fingerprint: [u8; 32],
    job: Arc<SendJob>,
    expires_at: Instant,
}

/// 所有端点统一的错误类型；错误体固定为
/// `{"status":"error","error":{"code","message"},"request_id"}`。
pub struct ApiError {
    status: StatusCode,
    code: &'static str,
    message: String,
    request_id: Option<String>,
    headers: HeaderMap,
}

impl ApiError {
    pub fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
            request_id: None,
            headers: HeaderMap::new(),
        }
    }

    /// 绑定请求标识，响应体原样回显便于对照日志。
    pub fn request(mut self, request_id: &str) -> Self {
        self.request_id = Some(request_id.to_string());
        self
    }

    /// 附加一个静态响应头（例如 `WWW-Authenticate: Bearer`、`Retry-After: 1`）。
    pub fn header(mut self, name: HeaderName, value: &'static str) -> Self {
        self.headers.insert(name, HeaderValue::from_static(value));
        self
    }

    /// 转成 JSON 错误响应。
    pub fn response(self) -> Response {
        let request_id = self.request_id.unwrap_or_else(next_request_id);
        let body = json!({
            "status": "error",
            "error": { "code": self.code, "message": self.message },
            "request_id": request_id,
        });
        json_with_headers(self.status, body, self.headers)
    }
}

/// 队列满/不可用时的 503 错误，附带 `Retry-After: 1`。
fn queue_error(detail: &str, request_id: &str) -> ApiError {
    ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "queue_unavailable", detail)
        .request(request_id)
        .header(HeaderName::from_static("retry-after"), "1")
}

/// 把任务结果映射成错误响应；成功结果由调用方构造成功体。
fn outcome_error(outcome: JobOutcome, request_id: &str) -> ApiError {
    ApiError::new(outcome.status, outcome.code, outcome.detail).request(request_id)
}

/// 统一构造 JSON 响应。
fn json_response(status: StatusCode, value: JsonValue) -> Response {
    (status, axum::Json(value)).into_response()
}

/// 从 Authorization 头中提取 Bearer 令牌；格式不合法返回 None。
fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split_once(' '))
        .filter(|(scheme, token)| scheme.eq_ignore_ascii_case("bearer") && !token.trim().is_empty())
        .map(|(_, token)| token.trim())
}

/// 按令牌定位账号；令牌即账号，找不到任何匹配统一返回 401 与 WWW-Authenticate。
fn authorize(
    state: &ServiceState,
    headers: &HeaderMap,
    request_id: &str,
) -> Result<Arc<AccountRuntime>, ApiError> {
    let supplied = (!*state.stopped.borrow())
        .then(|| bearer_token(headers))
        .flatten();
    if let Some(supplied) = supplied {
        // 逐个账号常量时间比较，不因匹配位置泄露时序。
        for runtime in state.accounts.values() {
            if runtime.matches_token(supplied) {
                return Ok(Arc::clone(runtime));
            }
        }
    }
    Err(ApiError::new(
        StatusCode::UNAUTHORIZED,
        "unauthorized",
        "valid Bearer token required",
    )
    .request(request_id)
    .header(WWW_AUTHENTICATE, "Bearer"))
}

fn authorize_send(
    state: &ServiceState,
    headers: &HeaderMap,
    request_id: &str,
    mode: SendMode,
) -> Result<Arc<AccountRuntime>, ApiError> {
    let runtime = authorize(state, headers, request_id)?;
    if mode == SendMode::Direct && !runtime.allow_direct {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "direct_disabled",
            "direct delivery is disabled for this account",
        )
        .request(request_id));
    }
    Ok(runtime)
}

/// 检查账号就绪与目标房间是否在完整目录中；不满足时返回对应的 503/404。
fn check_target(
    state: &ServiceState,
    runtime: &AccountRuntime,
    room_id: i64,
) -> Result<(), ApiError> {
    let ready = state
        .gateway
        .status(runtime.account)
        .is_some_and(|status| status.ready());
    if !ready {
        return Err(ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "client_not_ready",
            "bot client not ready yet",
        ));
    }
    if !state.gateway.contains_room(runtime.account, room_id) {
        return Err(ApiError::new(
            StatusCode::NOT_FOUND,
            "room_not_found",
            format!(
                "room {room_id} not found in current session (bot may not have joined this group)"
            ),
        ));
    }
    Ok(())
}

/// 读取并校验 JSON 请求体：Content-Type 必须是 application/json，大小受限，
/// 顶层必须是对象；错误码保持旧版严格端点约定。
async fn read_json_body(
    request: Request,
    max_bytes: usize,
    request_id: &str,
) -> Result<Map<String, JsonValue>, ApiError> {
    let content_type = request
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if content_type != "application/json" {
        return Err(ApiError::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "unsupported_media_type",
            "Content-Type must be application/json",
        )
        .request(request_id));
    }
    let content_length = request
        .headers()
        .get(CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<usize>().ok());
    if let Some(length) = content_length {
        if length == 0 {
            return Err(
                ApiError::new(StatusCode::BAD_REQUEST, "empty_body", "empty body")
                    .request(request_id),
            );
        }
        if length > max_bytes {
            return Err(payload_too_large(max_bytes, request_id));
        }
    }
    let Ok(body) = to_bytes(request.into_body(), max_bytes).await else {
        return Err(payload_too_large(max_bytes, request_id));
    };
    if body.is_empty() {
        return Err(
            ApiError::new(StatusCode::BAD_REQUEST, "empty_body", "empty body").request(request_id),
        );
    }
    if content_length.is_some_and(|length| body.len() != length) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "incomplete_body",
            "incomplete request body",
        )
        .request(request_id));
    }
    match serde_json::from_slice::<JsonValue>(&body) {
        Ok(JsonValue::Object(data)) => Ok(data),
        Ok(_) => Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "JSON body must be an object",
        )
        .request(request_id)),
        Err(error) => Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_json",
            format!("invalid JSON: {error}"),
        )
        .request(request_id)),
    }
}

fn payload_too_large(max_bytes: usize, request_id: &str) -> ApiError {
    ApiError::new(
        StatusCode::PAYLOAD_TOO_LARGE,
        "payload_too_large",
        format!("request body too large (max {max_bytes} bytes)"),
    )
    .request(request_id)
}

/// 生成某个发送目标的 HTTP 成功响应体。
fn success_body(
    mode: SendMode,
    request_id: &str,
    target: &Target,
    ask_id: Option<&str>,
) -> JsonValue {
    let mut body = match mode {
        SendMode::Named => json!({
            "status": "ok",
            "request_id": request_id,
            "room": target.label(),
        }),
        SendMode::Direct => json!({
            "status": "ok",
            "request_id": request_id,
            "room_id": target.room_id,
        }),
    };
    if let Some(ask_id) = ask_id {
        body["ask_id"] = json!(ask_id);
    }
    body
}

/// 解析提问特有字段：`responders` 可选 QQ 白名单，`timeout_seconds` 可选等待秒数。
fn parse_ask_options(
    object: &Map<String, JsonValue>,
) -> Result<(Option<HashSet<i64>>, Duration), ApiError> {
    let responders = match object.get("responders") {
        None | Some(JsonValue::Null) => None,
        Some(JsonValue::Array(values)) => {
            let mut allowed = HashSet::new();
            for value in values {
                let qq = value
                    .as_i64()
                    .or_else(|| {
                        value
                            .as_str()
                            .and_then(|text| text.trim().parse::<i64>().ok())
                    })
                    .filter(|qq| *qq > 0)
                    .ok_or_else(|| {
                        ApiError::new(
                            StatusCode::BAD_REQUEST,
                            "invalid_responders",
                            "`responders` must be an array of positive QQ numbers",
                        )
                    })?;
                allowed.insert(qq);
            }
            Some(allowed)
        }
        Some(_) => {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "invalid_responders",
                "`responders` must be an array of positive QQ numbers",
            ));
        }
    };
    let timeout_seconds = match object.get("timeout_seconds") {
        None | Some(JsonValue::Null) => ask::DEFAULT_ASK_TIMEOUT_SECONDS,
        Some(value) => value
            .as_f64()
            .filter(|seconds| {
                seconds.is_finite() && *seconds > 0.0 && *seconds <= ask::MAX_ASK_TIMEOUT_SECONDS
            })
            .ok_or_else(|| {
                ApiError::new(
                    StatusCode::BAD_REQUEST,
                    "invalid_timeout",
                    format!(
                        "`timeout_seconds` must be within (0, {}]",
                        ask::MAX_ASK_TIMEOUT_SECONDS
                    ),
                )
            })?,
    };
    Ok((responders, Duration::from_secs_f64(timeout_seconds)))
}

/// 提交普通发送任务并处理幂等键：同键同内容复用同一任务，不同内容返回 409。
fn submit_send_job(
    state: &ServiceState,
    runtime: &AccountRuntime,
    parsed: ParsedSend,
    request_id: &str,
    idempotency_key: Option<String>,
    path: &str,
) -> Result<Arc<SendJob>, ApiError> {
    let config = &state.config;
    let fingerprint = send_fingerprint(path, &parsed);
    if let Some(key) = idempotency_key {
        let now = Instant::now();
        let mut entries = runtime
            .idempotency
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        entries.retain(|_, entry| entry.expires_at > now);
        if let Some(entry) = entries.get_mut(&key) {
            if entry.fingerprint != fingerprint {
                return Err(ApiError::new(
                    StatusCode::CONFLICT,
                    "idempotency_conflict",
                    "idempotency key was already used for another request",
                )
                .request(request_id));
            }
            entry.expires_at = now + Duration::from_secs(config.idempotency_ttl_seconds);
            return Ok(Arc::clone(&entry.job));
        }
        while entries.len() >= config.idempotency_max_entries {
            let oldest = entries
                .iter()
                .min_by_key(|(_, entry)| entry.expires_at)
                .map(|(key, _)| key.clone());
            let Some(oldest) = oldest else {
                break;
            };
            entries.remove(&oldest);
        }
        let job = Arc::new(SendJob::new(
            request_id.to_string(),
            runtime.account,
            parsed,
            None,
        ));
        state
            .enqueue(runtime, Arc::clone(&job))
            .map_err(|detail| queue_error(detail, request_id))?;
        entries.insert(
            key,
            IdempotencyEntry {
                fingerprint,
                job: Arc::clone(&job),
                expires_at: now + Duration::from_secs(config.idempotency_ttl_seconds),
            },
        );
        return Ok(job);
    }
    let job = Arc::new(SendJob::new(
        request_id.to_string(),
        runtime.account,
        parsed,
        None,
    ));
    state
        .enqueue(runtime, Arc::clone(&job))
        .map_err(|detail| queue_error(detail, request_id))?;
    Ok(job)
}

/// 等待任务完成：轮询阶段状态 + `Notify` 唤醒，直到完成、取消或超时。
///
/// 超时发生在排队阶段会把任务标记为 `Cancelled`（消息不会发出）；
/// 发生在发送阶段则返回「结果未知」，由调用方决定是否重试（这里不重发）。
async fn wait_for_job(
    job: &Arc<SendJob>,
    dispatcher: &Dispatcher,
    timeout: Duration,
) -> JobOutcome {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let notified = job.notify.notified();
        {
            let phase = job
                .phase
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match &*phase {
                JobPhase::Completed(outcome) => return outcome.clone(),
                JobPhase::Cancelled => {
                    return JobOutcome::failed(
                        StatusCode::GATEWAY_TIMEOUT,
                        "queue_timeout",
                        "queue wait timeout; message was not sent",
                    );
                }
                JobPhase::Queued | JobPhase::Started => {}
            }
        }
        if tokio::time::timeout_at(deadline, notified).await.is_err() {
            let mut phase = job
                .phase
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            return match &*phase {
                JobPhase::Queued => {
                    dispatcher.record(Some("queue_timeout"));
                    *phase = JobPhase::Cancelled;
                    JobOutcome::failed(
                        StatusCode::GATEWAY_TIMEOUT,
                        "queue_timeout",
                        "queue wait timeout; message was not sent",
                    )
                }
                JobPhase::Started => JobOutcome::failed(
                    StatusCode::GATEWAY_TIMEOUT,
                    "outcome_unknown",
                    "send timeout; outcome unknown",
                ),
                JobPhase::Completed(outcome) => outcome.clone(),
                JobPhase::Cancelled => JobOutcome::failed(
                    StatusCode::GATEWAY_TIMEOUT,
                    "queue_timeout",
                    "queue wait timeout; message was not sent",
                ),
            };
        }
    }
}

/// 账号 worker：串行领取本账号队列任务并驱动发送，直到队列关闭。
async fn run_account_worker(
    mut rx: mpsc::Receiver<Arc<SendJob>>,
    state: ServiceState,
    runtime: Arc<AccountRuntime>,
) {
    while let Some(job) = rx.recv().await {
        let should_run = {
            let mut phase = job
                .phase
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match &*phase {
                JobPhase::Queued => {
                    *phase = JobPhase::Started;
                    true
                }
                // 已取消、已开始或已完成的任务都不再重复执行。
                _ => false,
            }
        };
        job.notify.notify_waiters();
        if !should_run {
            runtime.dispatcher.release(job.image_bytes);
            continue;
        }
        let payload = job
            .payload
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        let Some(payload) = payload else {
            let outcome = JobOutcome::failed(
                StatusCode::INTERNAL_SERVER_ERROR,
                "send_failed",
                "send payload is unavailable",
            );
            runtime.dispatcher.record(Some(outcome.code));
            *job.phase
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = JobPhase::Completed(outcome);
            job.notify.notify_waiters();
            runtime.dispatcher.release(job.image_bytes);
            continue;
        };
        // 每次实际发送只登记一条出站记录，供自发回显绑定提问消息 ID。
        state
            .asks
            .note_outbound(job.account, job.target.room_id, job.ask_id.clone());
        let outcome = dispatch_with_retry(&state, &job, payload).await;
        // 明确失败撤销未产生回显的记录；超时结果未知保留记录消费迟到回显。
        if outcome.status != StatusCode::OK && outcome.code != "outcome_unknown" {
            state
                .asks
                .forget_outbound(job.account, job.target.room_id, job.ask_id.as_deref());
        }
        runtime
            .dispatcher
            .record((outcome.status != StatusCode::OK).then_some(outcome.code));
        *job.phase
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = JobPhase::Completed(outcome);
        job.notify.notify_waiters();
        runtime.dispatcher.release(job.image_bytes);
    }
}

/// 带重试的发送：先预检目标状态，再经网关提交给当前代际句柄并等待回执。
///
/// 重试只覆盖明确失败（句柄关闭/提交通道失败与 Bridge 返回错误）；
/// 房间缺失、账号未就绪、回执通道断开与超时都属于终态，不再重试；
/// 超时视为结果未知，返回 504 避免重复发送造成刷屏。
async fn dispatch_with_retry(
    state: &ServiceState,
    job: &SendJob,
    payload: NoticerSendPayload,
) -> JobOutcome {
    let config = &state.config;
    for attempt in 1..=config.retry_attempts {
        let Some(status) = state.gateway.status(job.account) else {
            return JobOutcome::failed(
                StatusCode::SERVICE_UNAVAILABLE,
                "client_not_ready",
                "bot client not ready yet",
            );
        };
        if !status.ready() {
            return JobOutcome::failed(
                StatusCode::SERVICE_UNAVAILABLE,
                "client_not_ready",
                "bot client not ready yet",
            );
        }
        if !state.gateway.contains_room(job.account, job.target.room_id) {
            return JobOutcome::failed(
                StatusCode::NOT_FOUND,
                "room_not_found",
                format!(
                    "room {} not found in current session (bot may not have joined this group)",
                    job.target.room_id
                ),
            );
        }
        let payload = payload.clone();
        let submitted = {
            // 撤销与提交共用这把短锁；已交给 Bridge 的发送无法撤回，旧任务不能再次提交。
            let stopped = state.stopped.borrow();
            if *stopped {
                return JobOutcome::failed(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "service_stopped",
                    "service stopped",
                );
            }
            state.gateway.submit(job.account, payload)
        };
        let result_rx = match submitted {
            Ok(rx) => rx,
            Err(SubmitError::NotReady) => {
                return JobOutcome::failed(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "client_not_ready",
                    "bot client not ready yet",
                );
            }
            Err(SubmitError::Closed) => {
                if attempt < config.retry_attempts {
                    tokio::time::sleep(Duration::from_secs_f64(config.retry_delay_seconds)).await;
                    continue;
                }
                return JobOutcome::failed(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "send_failed",
                    "send command channel is closed",
                );
            }
        };
        match tokio::time::timeout(
            Duration::from_secs_f64(config.send_timeout_seconds),
            result_rx,
        )
        .await
        {
            Ok(Ok(Ok(()))) => return JobOutcome::success(),
            Ok(Ok(Err(error))) => {
                if attempt < config.retry_attempts {
                    tracing::warn!(
                        bridge_account = job.account,
                        attempt,
                        "Noticer 发送失败，准备重试"
                    );
                    tokio::time::sleep(Duration::from_secs_f64(config.retry_delay_seconds)).await;
                    continue;
                }
                return JobOutcome::failed(StatusCode::INTERNAL_SERVER_ERROR, "send_failed", error);
            }
            Ok(Err(_)) => {
                return JobOutcome::failed(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "send_failed",
                    "send result channel is closed",
                );
            }
            Err(_) => {
                return JobOutcome::failed(
                    StatusCode::GATEWAY_TIMEOUT,
                    "outcome_unknown",
                    "send timeout; outcome unknown",
                );
            }
        }
    }
    JobOutcome::failed(
        StatusCode::INTERNAL_SERVER_ERROR,
        "send_failed",
        "send failed",
    )
}

/// 构建 HTTP 路由表（测试直接组装，生产由 run_service 绑定端口后服务）。
fn router(state: ServiceState) -> Router {
    Router::new()
        .route("/", get(root))
        .route("/health", get(health))
        .route("/ready", get(ready))
        .route("/status", get(status))
        .route("/config", get(effective_config))
        .route("/v1/send", post(send_named))
        .route("/v1/send/direct", post(send_direct))
        .route("/v1/ask", post(ask_named))
        .route("/v1/ask/direct", post(ask_direct))
        .route("/v1/asks/{id}", get(ask_status))
        .route("/v1/asks/{id}/events", get(ask_events))
        .route("/v1/asks/{id}/cancel", post(ask_cancel))
        .fallback(not_found)
        .method_not_allowed_fallback(method_not_allowed)
        .layer(middleware::from_fn_with_state(
            state.stopped.clone(),
            cancel_request,
        ))
        .with_state(state)
}

async fn cancel_request(
    State(signal): State<watch::Receiver<bool>>,
    request: Request,
    next: Next,
) -> Response {
    tokio::select! {
        biased;
        () = stopped(signal) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
        response = next.run(request) => response,
    }
}

/// 后台入站循环：接收网关旁路的 addMessage 并驱动提问匹配。
async fn run_inbound_loop(
    mut rx: mpsc::UnboundedReceiver<crate::bridge::gateway::InboundMessage>,
    state: ServiceState,
) {
    while let Some(inbound) = rx.recv().await {
        let uin = state.gateway.uin(inbound.account);
        state.asks.receive(&inbound, uin);
    }
}

/// 后台到期扫描：定期把到 TTL 的待答记录转为 expired 并唤醒 SSE。
async fn run_expiry_sweep(state: ServiceState) {
    loop {
        tokio::time::sleep(Duration::from_millis(100)).await;
        state.asks.expire_due();
        // 断线、重连换代或账号注销会让账号不再就绪，待答提问随之清理。
        state
            .asks
            .cancel_unready(|account| state.gateway.ready(account));
    }
}

/// 组装并运行一次服务实例：账号队列、worker、入站与到期任务、HTTP server 同生命周期。
async fn run_service(
    config: NoticerConfig,
    account_configs: AccountConfig,
    gateway: Arc<Gateway>,
    view: Arc<ServiceView>,
    stop: watch::Sender<bool>,
) {
    let stopped_rx = stop.subscribe();
    let listener = tokio::select! {
        biased;
        () = stopped(stopped_rx.clone()) => return,
        listener = tokio::net::TcpListener::bind((config.host.as_str(), config.port)) => listener,
    };
    let listener = match listener {
        Ok(listener) => listener,
        Err(error) => {
            tracing::error!(port = config.port, error_kind = ?error.kind(), "Noticer HTTP 服务启动失败");
            set_status(
                &view.status,
                NoticerStatus::Failed(
                    match error.kind() {
                        std::io::ErrorKind::AddrInUse => {
                            "无法监听：端口已占用，请更换端口或释放后重启服务"
                        }
                        std::io::ErrorKind::PermissionDenied => "无法监听：没有使用该端口的权限",
                        _ => "Noticer 无法监听配置端口，请检查地址和端口",
                    }
                    .into(),
                ),
            );
            return;
        }
    };
    let actual_port = listener
        .local_addr()
        .map_or(config.port, |address| address.port());
    let host = config.host.clone();
    let mut accounts = HashMap::new();
    let mut receivers = Vec::new();
    for (account, config_entry) in account_configs {
        let (tx, rx) = mpsc::channel(config.queue_capacity);
        let dispatcher = Arc::new(Dispatcher::new(
            tx,
            config.queue_capacity,
            config.max_queued_image_bytes,
        ));
        accounts.insert(
            account,
            Arc::new(AccountRuntime {
                account,
                token: config_entry.token,
                rooms: config_entry.rooms,
                allow_direct: config_entry.allow_direct,
                dispatcher,
                idempotency: Mutex::new(HashMap::new()),
            }),
        );
        receivers.push((account, rx));
    }
    let state = ServiceState {
        config: Arc::new(config),
        accounts: Arc::new(accounts),
        gateway,
        asks: Arc::default(),
        stopped: stopped_rx.clone(),
    };
    let mut workers = JoinSet::new();
    // 监听成功后才接入入站旁路；旧代的任务结束后才允许下一代接入。
    let inbound_rx = state.gateway.attach_inbound();
    for (account, rx) in receivers {
        workers.spawn(run_account_worker(
            rx,
            state.clone(),
            Arc::clone(&state.accounts[&account]),
        ));
    }
    workers.spawn(run_inbound_loop(inbound_rx, state.clone()));
    workers.spawn(run_expiry_sweep(state.clone()));
    let _ = view.state.set(state.clone());
    set_status(
        &view.status,
        NoticerStatus::Running {
            host,
            port: actual_port,
        },
    );
    tracing::info!(port = actual_port, "Noticer HTTP 服务已启动");

    let serve = async {
        let result = axum::serve(
            RevocableListener(listener, stopped_rx.clone()),
            router(state),
        )
        .with_graceful_shutdown(stopped(stopped_rx.clone()))
        .await;
        if let Err(error) = result {
            tracing::error!(error_kind = ?error.kind(), "Noticer HTTP 服务异常停止");
            set_status(
                &view.status,
                NoticerStatus::Failed("Noticer HTTP 服务异常停止".into()),
            );
            stop.send_replace(true);
        }
    };
    let supervise_workers = async {
        tokio::select! {
            biased;
            () = stopped(stopped_rx.clone()) => {}
            _ = workers.join_next() => {
                tracing::error!("Noticer 后台任务异常停止");
                set_status(&view.status, NoticerStatus::Failed("Noticer 后台任务异常停止".into()));
                stop.send_replace(true);
            }
        }
        workers.shutdown().await;
    };
    tokio::join!(serve, supervise_workers);
}

/// `GET /`：返回纯文本端点说明（无需鉴权）。
async fn root() -> Response {
    Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, "text/plain; charset=utf-8")
        .body(Body::from(ROOT_DOC))
        .expect("构造 Noticer 文档响应失败")
}

/// `GET /health`：存活探测，始终 200，附带是否有任一账号就绪（不含令牌信息）。
async fn health(State(state): State<ServiceState>) -> Response {
    let client_ready = state
        .accounts
        .values()
        .any(|runtime| state.gateway.ready(runtime.account));
    json_response(
        StatusCode::OK,
        json!({
            "status": "running",
            "client_ready": client_ready,
        }),
    )
}

/// `GET /ready`：就绪探测，需同时满足「有账号就绪」且「账号队列未关闭」。
async fn ready(State(state): State<ServiceState>) -> Response {
    let client_ready = state
        .accounts
        .values()
        .any(|runtime| state.gateway.ready(runtime.account));
    let queue_ready = !state.accounts.is_empty()
        && state
            .accounts
            .values()
            .all(|runtime| runtime.dispatcher.status().0);
    let ready = client_ready && queue_ready;
    json_response(
        if ready {
            StatusCode::OK
        } else {
            StatusCode::SERVICE_UNAVAILABLE
        },
        json!({
            "status": if ready { "ready" } else { "not_ready" },
            "client_ready": client_ready,
            "queue_ready": queue_ready,
        }),
    )
}

/// 单个房间在 `/status`、`/config` 中的展示结构（不含令牌或跨账号信息）。
fn room_status(room: &NoticerRoom, in_directory: Option<bool>) -> JsonValue {
    let mut value = json!({
        "room_id": room.room_id,
        "description": room.description,
        "configured": true,
    });
    if let Some(in_directory) = in_directory {
        value["in_directory"] = json!(in_directory);
    }
    value
}

/// 用户可配置的限额序列化（与硬上限分开展示）。
fn configured_limits_json(config: &NoticerConfig) -> JsonValue {
    json!({
        "max_body_size_bytes": config.max_body_size_bytes,
        "max_image_size_bytes": config.max_image_size_bytes,
        "max_image_count": config.max_image_count,
        "max_total_image_size_bytes": config.max_total_image_size_bytes,
        "max_queued_image_bytes": config.max_queued_image_bytes,
        "idempotency_ttl_seconds": config.idempotency_ttl_seconds,
        "idempotency_max_entries": config.idempotency_max_entries,
    })
}

/// 编译期硬上限序列化，供调用方了解服务天花板。
fn hard_limits_json() -> JsonValue {
    json!({
        "max_body_size_bytes": HARD_MAX_BODY_SIZE,
        "max_image_size_bytes": HARD_MAX_IMAGE_SIZE,
        "max_image_count": HARD_MAX_IMAGE_COUNT,
        "max_total_image_size_bytes": HARD_MAX_TOTAL_IMAGE_SIZE,
        "max_queued_image_bytes": HARD_MAX_QUEUED_IMAGE_BYTES,
        "max_queue_capacity": HARD_MAX_QUEUE_CAPACITY,
        "max_send_timeout_seconds": HARD_MAX_SEND_TIMEOUT_SECONDS,
        "max_retry_attempts": HARD_MAX_RETRY_ATTEMPTS,
        "max_retry_delay_seconds": HARD_MAX_RETRY_DELAY_SECONDS,
        "max_idempotency_ttl_seconds": HARD_MAX_IDEMPOTENCY_TTL_SECONDS,
        "max_idempotency_entries": HARD_MAX_IDEMPOTENCY_ENTRIES,
        "max_token_length": HARD_MAX_TOKEN_LENGTH,
    })
}

/// `GET /status`：需 Bearer，只展示令牌所属账号自己的状态、房间、队列与限额。
async fn status(State(state): State<ServiceState>, request: Request) -> Response {
    let request_id = next_request_id();
    let runtime = match authorize(&state, request.headers(), &request_id) {
        Ok(runtime) => runtime,
        Err(error) => return error.response(),
    };
    let account = runtime.account;
    let gateway_status = state.gateway.status(account);
    let rooms = runtime
        .rooms
        .iter()
        .map(|(name, room)| {
            (
                name.clone(),
                room_status(
                    room,
                    Some(state.gateway.contains_room(account, room.room_id)),
                ),
            )
        })
        .collect::<Map<String, JsonValue>>();
    let (queue_ready, queue_depth, image_bytes) = runtime.dispatcher.status();
    let ready = gateway_status.as_ref().is_some_and(|status| status.ready());
    json_response(
        StatusCode::OK,
        json!({
            "server": format!("noticer/{API_VERSION}"),
            "status": "running",
            "account": {
                "uin": gateway_status.as_ref().and_then(|s| s.uin),
                "authenticated": gateway_status.as_ref().is_some_and(|s| s.authenticated),
                "online": gateway_status.as_ref().is_some_and(|s| s.online),
                "identity_confirmed": gateway_status.as_ref().is_some_and(|s| s.identity_confirmed),
                "rooms_ready": gateway_status.as_ref().is_some_and(|s| s.rooms_ready),
                "room_count": gateway_status.as_ref().map_or(0, |s| s.room_count),
                "ready": ready,
            },
            "rooms": rooms,
            "queue": {
                "ready": queue_ready,
                "depth": queue_depth,
                "capacity": state.config.queue_capacity,
                "image_bytes": image_bytes,
                "image_byte_capacity": state.config.max_queued_image_bytes,
            },
            "limits": configured_limits_json(&state.config),
            "config_endpoint": "/config",
        }),
    )
}

/// `GET /config`：需 Bearer，只返回该账号可见的生效配置与限额，不含任何令牌。
async fn effective_config(State(state): State<ServiceState>, request: Request) -> Response {
    let request_id = next_request_id();
    let runtime = match authorize(&state, request.headers(), &request_id) {
        Ok(runtime) => runtime,
        Err(error) => return error.response(),
    };
    let rooms = runtime
        .rooms
        .iter()
        .map(|(name, room)| (name.clone(), room_status(room, None)))
        .collect::<Map<String, JsonValue>>();
    json_response(
        StatusCode::OK,
        json!({
            "server": format!("noticer/{API_VERSION}"),
            "listen": {
                "host": state.config.host,
                "port": state.config.port,
            },
            "security": {
                "auth_enabled": true,
                "tokens_exposed": false,
                "allow_direct": runtime.allow_direct,
            },
            "delivery": {
                "queue_capacity": state.config.queue_capacity,
                "send_timeout_seconds": state.config.send_timeout_seconds,
                "retry_attempts": state.config.retry_attempts,
                "retry_delay_seconds": state.config.retry_delay_seconds,
            },
            "limits": configured_limits_json(&state.config),
            "hard_limits": hard_limits_json(),
            "supported_image_types": SUPPORTED_IMAGE_TYPES,
            "idempotency_key": {
                "max_length": IDEMPOTENCY_KEY_MAX_LENGTH,
                "printable_ascii_without_spaces": true,
            },
            "asks": {
                "default_timeout_seconds": ask::DEFAULT_ASK_TIMEOUT_SECONDS,
                "max_timeout_seconds": ask::MAX_ASK_TIMEOUT_SECONDS,
                "max_per_account": ask::MAX_ASKS_PER_ACCOUNT,
                "max_global": ask::MAX_ASKS_GLOBAL,
            },
            "rooms": rooms,
            "endpoints": [
                {"method": "GET", "path": "/"},
                {"method": "GET", "path": "/health"},
                {"method": "GET", "path": "/ready"},
                {"method": "GET", "path": "/status"},
                {"method": "GET", "path": "/config"},
                {"method": "POST", "path": "/v1/send"},
                {"method": "POST", "path": "/v1/send/direct"},
                {"method": "POST", "path": "/v1/ask"},
                {"method": "POST", "path": "/v1/ask/direct"},
                {"method": "GET", "path": "/v1/asks/{id}"},
                {"method": "GET", "path": "/v1/asks/{id}/events"},
                {"method": "POST", "path": "/v1/asks/{id}/cancel"},
            ],
        }),
    )
}

/// `POST /v1/send`：按该令牌账号的配置房间名路由。
async fn send_named(State(state): State<ServiceState>, request: Request) -> Response {
    send_handler(state, request, SendMode::Named).await
}

/// `POST /v1/send/direct`：直接指定该令牌账号目录内的 room_id。
async fn send_direct(State(state): State<ServiceState>, request: Request) -> Response {
    send_handler(state, request, SendMode::Direct).await
}

/// 发送端点的统一流程：鉴权 → 校验请求体 → 解析/预检目标 → 入队/幂等 → 等待回执。
async fn send_handler(state: ServiceState, request: Request, mode: SendMode) -> Response {
    let started_at = Instant::now();
    let request_id = next_request_id();
    let path = request.uri().path().to_string();
    let runtime = match authorize_send(&state, request.headers(), &request_id, mode) {
        Ok(runtime) => runtime,
        Err(error) => return error.response(),
    };
    let idempotency_key = match validate_idempotency_key(request.headers()) {
        Ok(key) => key,
        Err(message) => {
            return ApiError::new(StatusCode::BAD_REQUEST, "invalid_idempotency_key", message)
                .request(&request_id)
                .response();
        }
    };
    let data = match read_json_body(request, state.config.max_body_size_bytes, &request_id).await {
        Ok(data) => JsonValue::Object(data),
        Err(error) => return error.response(),
    };
    let parsed = match build_send(&state.config, &runtime.rooms, &data, mode, false) {
        Ok(parsed) => parsed,
        Err(error) => return error.request(&request_id).response(),
    };
    if let Err(error) = check_target(&state, &runtime, parsed.target.room_id) {
        return error.request(&request_id).response();
    }
    let job = match submit_send_job(
        &state,
        &runtime,
        parsed,
        &request_id,
        idempotency_key,
        &path,
    ) {
        Ok(job) => job,
        Err(error) => return error.response(),
    };
    let effective_request_id = job.request_id.clone();
    let outcome = wait_for_job(
        &job,
        &runtime.dispatcher,
        Duration::from_secs_f64(state.config.send_timeout_seconds),
    )
    .await;
    tracing::info!(
        request_id = %effective_request_id,
        path = %path,
        account = runtime.account,
        status = outcome.status.as_u16(),
        elapsed_ms = started_at.elapsed().as_millis(),
        "Noticer 发送请求完成"
    );
    if outcome.status == StatusCode::OK {
        return json_response(
            StatusCode::OK,
            success_body(mode, &effective_request_id, &job.target, None),
        );
    }
    outcome_error(outcome, &effective_request_id).response()
}

/// `POST /v1/ask`：按房间名发起提问式上报。
async fn ask_named(State(state): State<ServiceState>, request: Request) -> Response {
    ask_handler(state, request, SendMode::Named).await
}

/// `POST /v1/ask/direct`：按该账号目录内 room_id 发起提问式上报。
async fn ask_direct(State(state): State<ServiceState>, request: Request) -> Response {
    ask_handler(state, request, SendMode::Direct).await
}

/// 提问端点流程：与发送共用解析/鉴权/目标校验，另解析 responders 与 timeout，
/// 先占用同账号同房间唯一的待答槽位，再提交消息并等待发送回执。
async fn ask_handler(state: ServiceState, request: Request, mode: SendMode) -> Response {
    let started_at = Instant::now();
    let request_id = next_request_id();
    let path = request.uri().path().to_string();
    let runtime = match authorize_send(&state, request.headers(), &request_id, mode) {
        Ok(runtime) => runtime,
        Err(error) => return error.response(),
    };
    let data = match read_json_body(request, state.config.max_body_size_bytes, &request_id).await {
        Ok(data) => JsonValue::Object(data),
        Err(error) => return error.response(),
    };
    let (responders, timeout) = match parse_ask_options(data.as_object().expect("JSON 对象")) {
        Ok(options) => options,
        Err(error) => return error.request(&request_id).response(),
    };
    let parsed = match build_send(&state.config, &runtime.rooms, &data, mode, true) {
        Ok(parsed) => parsed,
        Err(error) => return error.request(&request_id).response(),
    };
    if let Err(error) = check_target(&state, &runtime, parsed.target.room_id) {
        return error.request(&request_id).response();
    }
    let account = runtime.account;
    let room_id = parsed.target.room_id;
    let (ask_id, _receiver) = match state.asks.create(account, room_id, responders, timeout) {
        Ok(created) => created,
        Err(AskCreateError::Conflict) => {
            return ApiError::new(
                StatusCode::CONFLICT,
                "ask_pending",
                "an ask is already pending for this account and room",
            )
            .request(&request_id)
            .response();
        }
        Err(AskCreateError::Full) => {
            return ApiError::new(
                StatusCode::TOO_MANY_REQUESTS,
                "too_many_asks",
                "pending ask capacity is full",
            )
            .request(&request_id)
            .response();
        }
    };
    let job = Arc::new(SendJob::new(
        request_id.clone(),
        account,
        parsed,
        Some(ask_id.clone()),
    ));
    if let Err(detail) = state.enqueue(&runtime, Arc::clone(&job)) {
        state.asks.discard_pending(&ask_id);
        return queue_error(detail, &request_id).response();
    }
    let effective_request_id = job.request_id.clone();
    let outcome = wait_for_job(
        &job,
        &runtime.dispatcher,
        Duration::from_secs_f64(state.config.send_timeout_seconds),
    )
    .await;
    tracing::info!(
        request_id = %effective_request_id,
        path = %path,
        account,
        status = outcome.status.as_u16(),
        elapsed_ms = started_at.elapsed().as_millis(),
        "Noticer 提问请求完成"
    );
    if outcome.status == StatusCode::OK {
        return json_response(
            StatusCode::OK,
            success_body(mode, &effective_request_id, &job.target, Some(&ask_id)),
        );
    }
    // 发送未成功（含超时结果未知）：移除仍未定案的提问，避免占用房间槽位。
    state.asks.discard_pending(&ask_id);
    outcome_error(outcome, &effective_request_id).response()
}

/// 把提问查询错误映射为统一的 404 错误体；其他账号的提问同样按不存在处理。
fn ask_lookup_error(error: AskLookupError, request_id: &str) -> ApiError {
    match error {
        AskLookupError::NotFound => {
            ApiError::new(StatusCode::NOT_FOUND, "ask_not_found", "ask not found")
                .request(request_id)
        }
    }
}

/// `GET /v1/asks/{id}`：需该提问所属账号令牌，返回即时完整状态快照。
async fn ask_status(
    State(state): State<ServiceState>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    let request_id = next_request_id();
    let runtime = match authorize(&state, request.headers(), &request_id) {
        Ok(runtime) => runtime,
        Err(error) => return error.response(),
    };
    match state.asks.snapshot(runtime.account, &id) {
        Ok(snapshot) => json_response(StatusCode::OK, ask_snapshot_json(&snapshot)),
        Err(error) => ask_lookup_error(error, &request_id).response(),
    }
}

/// 提问快照序列化为 JSON 值。
fn ask_snapshot_json(snapshot: &AskSnapshot) -> JsonValue {
    serde_json::to_value(snapshot).unwrap_or_else(|_| json!({}))
}

/// `GET /v1/asks/{id}/events`：按提问订阅 SSE；先推当前完整快照，变化推完整快照，
/// 终态后关闭；已终态时重连立即收到终态快照再关闭。不做 Last-Event-ID 补发。
async fn ask_events(
    State(state): State<ServiceState>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    let request_id = next_request_id();
    let runtime = match authorize(&state, request.headers(), &request_id) {
        Ok(runtime) => runtime,
        Err(error) => return error.response(),
    };
    let (_current, receiver) = match state.asks.subscribe(runtime.account, &id) {
        Ok(subscription) => subscription,
        Err(error) => return ask_lookup_error(error, &request_id).response(),
    };
    match Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, "text/event-stream")
        .header(CACHE_CONTROL, "no-cache")
        .body(Body::from_stream(
            sse_stream(receiver).take_until(stopped(state.stopped.clone())),
        )) {
        Ok(response) => response,
        Err(_) => ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "sse_failed",
            "failed to build event stream",
        )
        .request(&request_id)
        .response(),
    }
}

/// `POST /v1/asks/{id}/cancel`：取消该账号名下的未决提问并唤醒所有 SSE。
async fn ask_cancel(
    State(state): State<ServiceState>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    let request_id = next_request_id();
    let runtime = match authorize(&state, request.headers(), &request_id) {
        Ok(runtime) => runtime,
        Err(error) => return error.response(),
    };
    match state.asks.cancel(runtime.account, &id) {
        Ok(snapshot) => {
            let mut body = ask_snapshot_json(&snapshot);
            body["status"] = json!("ok");
            body["request_id"] = json!(request_id);
            json_response(StatusCode::OK, body)
        }
        Err(error) => ask_lookup_error(error, &request_id).response(),
    }
}

/// 未匹配路由的 fallback：返回 404 并带上请求路径，便于排查拼写。
async fn not_found(request: Request) -> Response {
    let request_id = next_request_id();
    ApiError::new(
        StatusCode::NOT_FOUND,
        "not_found",
        format!("not found: {}", request.uri().path()),
    )
    .request(&request_id)
    .response()
}

/// 方法不允许（如对 `/health` 发 POST）的 fallback。
async fn method_not_allowed(method: Method) -> Response {
    let _ = method;
    let request_id = next_request_id();
    ApiError::new(
        StatusCode::METHOD_NOT_ALLOWED,
        "method_not_allowed",
        "method not allowed",
    )
    .request(&request_id)
    .response()
}
