//! 服务限额保持配置中的原始单位，打开高级页不会把已有字节值舍入到整 MiB。
use cpui::{Num, Ui};
use ica_config::noticer::{
    HARD_MAX_BODY_SIZE, HARD_MAX_IDEMPOTENCY_ENTRIES, HARD_MAX_IDEMPOTENCY_TTL_SECONDS,
    HARD_MAX_IMAGE_COUNT, HARD_MAX_IMAGE_SIZE, HARD_MAX_QUEUE_CAPACITY,
    HARD_MAX_QUEUED_IMAGE_BYTES, HARD_MAX_RETRY_ATTEMPTS, HARD_MAX_RETRY_DELAY_SECONDS,
    HARD_MAX_SEND_TIMEOUT_SECONDS, HARD_MAX_TOTAL_IMAGE_SIZE, NoticerConfig,
};

fn number<N: Num>(ui: &mut Ui<'_>, label: &str, value: &mut N, range: std::ops::RangeInclusive<N>) {
    ui.row().w_fill().gap(6).items_center().children(|ui| {
        ui.text(label).w_fill();
        ui.number_input(value, range).w(148).aria_label(label);
    });
}

fn bytes(ui: &mut Ui<'_>, label: &str, value: &mut usize, max: usize) {
    number(ui, label, value, 1..=max);
    ui.text(format_args!(
        "{:.2} MiB · 最大 {} MiB",
        *value as f64 / 1_048_576.0,
        max >> 20
    ))
    .text_sm()
    .muted();
}

pub fn show(ui: &mut Ui<'_>, cfg: &mut NoticerConfig) {
    ui.text("投递与重试").font_semibold();
    number(
        ui,
        "每账号队列容量",
        &mut cfg.queue_capacity,
        1..=HARD_MAX_QUEUE_CAPACITY,
    );
    number(
        ui,
        "发送超时（秒）",
        &mut cfg.send_timeout_seconds,
        1.0..=HARD_MAX_SEND_TIMEOUT_SECONDS,
    );
    number(
        ui,
        "最大尝试次数",
        &mut cfg.retry_attempts,
        1..=HARD_MAX_RETRY_ATTEMPTS,
    );
    number(
        ui,
        "重试间隔（秒）",
        &mut cfg.retry_delay_seconds,
        0.0..=HARD_MAX_RETRY_DELAY_SECONDS,
    );
    ui.text("次数含首次提交。只重试明确失败的请求，超时不重发。")
        .w_fill()
        .text_sm()
        .muted();
    ui.text("图片与请求体").font_semibold();
    number(
        ui,
        "每次最多图片数",
        &mut cfg.max_image_count,
        1..=HARD_MAX_IMAGE_COUNT,
    );
    bytes(
        ui,
        "请求体上限（字节）",
        &mut cfg.max_body_size_bytes,
        HARD_MAX_BODY_SIZE,
    );
    bytes(
        ui,
        "单图上限（字节）",
        &mut cfg.max_image_size_bytes,
        HARD_MAX_IMAGE_SIZE,
    );
    bytes(
        ui,
        "多图合计（字节）",
        &mut cfg.max_total_image_size_bytes,
        HARD_MAX_TOTAL_IMAGE_SIZE,
    );
    bytes(
        ui,
        "队列图片（字节）",
        &mut cfg.max_queued_image_bytes,
        HARD_MAX_QUEUED_IMAGE_BYTES,
    );
    ui.text("单图 ≤ 多图合计 ≤ 队列图片。这里的限额不影响聊天输入框。")
        .w_fill()
        .text_sm()
        .muted();
    ui.text("重复请求保护").font_semibold();
    number(
        ui,
        "记录保留时间（秒）",
        &mut cfg.idempotency_ttl_seconds,
        1..=HARD_MAX_IDEMPOTENCY_TTL_SECONDS,
    );
    number(
        ui,
        "最多保留记录数",
        &mut cfg.idempotency_max_entries,
        1..=HARD_MAX_IDEMPOTENCY_ENTRIES,
    );
    if ui.button("恢复默认限额").outline().clicked() {
        *cfg = NoticerConfig {
            enabled: cfg.enabled,
            host: cfg.host.clone(),
            port: cfg.port,
            ..Default::default()
        };
    }
}
