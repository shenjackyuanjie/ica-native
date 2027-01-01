//! 默认连接已有配置；显式离线只读本机偏好，不连接 Bridge，手选配置仍需确认。

mod legacy;

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    sync::OnceLock,
};

use cpui::{Bitmap, FileDialog, FileDialogOutcome, IconName, Shortcut, Ui};

use crate::bridge::config;
use crate::{
    App, app::lock::Lock, model::Chat, preferences, preferences::config_editor::ConfigEditor,
};

const PICKER: &str = "bridge-config";

pub enum Startup {
    Welcome,
    Selected(PathBuf),
    Pending(PathBuf),
    Failed(PathBuf, &'static str),
    Legacy(Box<legacy::Migration>),
    Migrated(PathBuf, PathBuf),
    /// 只读历史库打不开：保留可读原因，允许改选配置文件或进入离线体验。
    Offline(String),
}

/// OpenHarmony 文件选择器返回的是文档 URI，而不是桌面端那种普通文件路径。
///
/// 先去掉 URI scheme 并解码，再补上系统文件管理器使用的公共目录映射。不同系统版本
/// 对同一份用户文件可能返回 `storage/users/currentuser` 或 `storage/media/100/local/files`
/// 形式，因此读取阶段会按顺序尝试这两种路径；Windows/Linux 仍只使用原始路径。
fn config_path_candidates(path: PathBuf) -> Vec<PathBuf> {
    #[cfg(target_env = "ohos")]
    {
        let raw = path.to_string_lossy();
        let Some(uri) = raw.strip_prefix("file://") else {
            return vec![path];
        };
        let decoded = urlencoding::decode(uri)
            .map(|value| value.into_owned())
            .unwrap_or_else(|_| uri.to_owned());
        let relative = decoded
            .strip_prefix("docs/storage/Users/currentUser/")
            .or_else(|| decoded.strip_prefix("/docs/storage/Users/currentUser/"));
        let Some(relative) = relative else {
            return vec![PathBuf::from(decoded)];
        };
        return vec![
            PathBuf::from(format!("/storage/users/currentuser/{relative}")),
            PathBuf::from(format!("/storage/media/100/local/files/{relative}")),
        ];
    }
    #[cfg(not(target_env = "ohos"))]
    {
        vec![path]
    }
}

/// 读取配置时按平台 URI 规则尝试候选路径。
fn read_config_source(path: &Path) -> Option<(PathBuf, String)> {
    config_path_candidates(path.to_path_buf())
        .into_iter()
        .find_map(|candidate| {
            std::fs::read_to_string(&candidate)
                .ok()
                .map(|source| (candidate, source))
        })
}

/// 默认启动与手选文件共用同一次读取；旧格式在写盘或连接前停在确认页。
pub fn read_config(path: PathBuf) -> Result<config::Loaded, Startup> {
    let original_path = path;
    let Some((path, source)) = read_config_source(&original_path) else {
        return Err(Startup::Failed(original_path, "无法读取 Bridge 配置"));
    };
    match ica_config::legacy::convert(&source) {
        Ok(Some(cfg)) => match legacy::Migration::new(path.clone(), source, &cfg) {
            Ok(migration) => Err(Startup::Legacy(Box::new(migration))),
            Err(error) => Err(Startup::Failed(path, error)),
        },
        Ok(None) => {
            config::from_source(&path, source).map_err(|error| Startup::Failed(path, error))
        }
        Err(error) => Err(Startup::Failed(path, error)),
    }
}

pub fn launch(args: &[OsString]) -> anyhow::Result<App> {
    // 数据根一次性导入必须先于任何模块读取状态，尤其是随后立即执行的 Lock::load。
    // 迁移与启动/偏好共用这次选定的路径，不能分别搜到不同配置。
    let prepare = |path: PathBuf| {
        if !cfg!(test) {
            ica_config::migration::migrate_default(Some(&path));
        }
        path
    };
    let explicit_config = matches!(
        args,
        [mode, path] if (mode == "--bridge" || mode == "--config") && !path.is_empty()
    );
    let start = match args {
        [] => Startup::Pending(prepare(ica_config::default_config_path())),
        [mode] if mode == "--offline" || mode == "offline" || mode == "--demo" => {
            return Ok(demo(prepare(ica_config::default_config_path())));
        }
        [mode, target]
            if (mode == "--offline" || mode == "--read-only" || mode == "offline")
                && !target.is_empty() =>
        {
            return Ok(read_only(
                target.to_string_lossy().as_ref(),
                prepare(ica_config::default_config_path()),
            ));
        }
        [mode, path] if (mode == "--bridge" || mode == "--config") && !path.is_empty() => {
            Startup::Pending(prepare(path.into()))
        }
        _ => anyhow::bail!(
            "用法：ica-native [--offline [账号或数据库] | --read-only <账号或数据库> | --config <路径> | --bridge <路径>]"
        ),
    };
    tracing::info!(
        mode = "connect",
        config_origin = if explicit_config {
            "command_line"
        } else {
            "resolved_default"
        },
        "启动模式已选择"
    );
    Ok(App {
        chat: Chat::connecting(),
        config_editor: ConfigEditor::default(),
        connect: Some(start),
        feed: Default::default(),
        socket: Default::default(),
        account: Default::default(),
        lock: Lock::load(),
        #[cfg(target_env = "ohos")]
        ohos_bridge_config: None,
    })
}

/// 离线只读历史库：成功时没有任何连接；打不开时停在启动页显示具体原因，不创建空库顶替。
fn read_only(target: &str, config: PathBuf) -> App {
    tracing::info!(
        mode = "read_only",
        config_origin = "resolved_default",
        "启动模式已选择"
    );
    let mut app = App::default();
    match crate::app::storage::open_offline(target) {
        Ok(chat) => {
            app.chat = chat;
            preferences::load(&mut app.chat, config);
            app.lock = Lock::load();
            app
        }
        Err(reason) => {
            tracing::warn!(
                mode = "read_only",
                stage = "open_history",
                category = "unavailable",
                "本地只读历史库打开失败，保留启动页提示"
            );
            app.chat = Chat::connecting();
            app.connect = Some(Startup::Offline(reason));
            app.lock = Lock::load();
            app
        }
    }
}

fn demo(config: PathBuf) -> App {
    tracing::info!(
        mode = "offline_demo",
        config_origin = "resolved_default",
        "启动模式已选择"
    );
    let mut app = App::default();
    if let Err(error) = app.chat.groups.load_local(0, "demo") {
        tracing::warn!(
            mode = "offline_demo",
            stage = "load_groups",
            category = "load_failed",
            "离线分组加载失败，保留默认分组"
        );
        app.chat.status = error;
    }
    preferences::load(&mut app.chat, config);
    // 离线体验同样服从本机锁定口令，不因数据是演示而绕过。
    app.lock = Lock::load();
    app
}

pub fn icon() -> Option<Bitmap> {
    static ICON: OnceLock<Option<Bitmap>> = OnceLock::new();
    ICON.get_or_init(|| {
        let icon = image_bitmap(include_bytes!("../../assets/png/icon_512x512.png"));
        if icon.is_none() {
            tracing::warn!("内嵌应用图标无法解码，使用系统默认图标");
        }
        icon
    })
    .clone()
}

fn image_bitmap(bytes: &[u8]) -> Option<Bitmap> {
    let pixels = image::load_from_memory(bytes).ok()?.into_rgba8();
    Bitmap::from_rgba(pixels.width(), pixels.height(), pixels.into_raw())
}

fn header(ui: &mut Ui<'_>) {
    ui.row().w_fill().items_center().gap(10).children(|ui| {
        if let Some(logo) = ui.local("launch-logo", icon) {
            ui.image(&logo).size(42, 42).alt("Icalingua");
        }
        ui.text("Icalingua").text_size(22).font_semibold();
        ui.spacer();
        ui.text(concat!("ica-native  ", env!("CARGO_PKG_VERSION")))
            .muted()
            .text_sm();
    });
}

fn connection(ui: &mut Ui<'_>, state: &mut Startup, editor: &mut ConfigEditor) -> bool {
    let (path, error) = match &*state {
        Startup::Welcome => {
            ui.text("选择已有的 TOML 配置，连接其中启用的账号。确认前可编辑当前选中的文件。")
                .muted();
            return ui
                .button("选择配置文件")
                .icon(IconName::Folder)
                .primary()
                .large()
                .w_fill()
                .clicked();
        }
        Startup::Pending(_) => {
            ui.spinner();
            return false;
        }
        Startup::Selected(path) | Startup::Migrated(path, _) => (path, None),
        Startup::Failed(path, reason) => (path, Some(*reason)),
        Startup::Legacy(migration) => (&migration.path, None),
        Startup::Offline(reason) => {
            let danger = ui.theme().danger;
            ui.text(format!("无法打开本地历史库：{reason}"))
                .text_color(danger)
                .text_sm()
                .selectable();
            ui.text("可用 --offline 进入离线演示，或选择 Bridge 配置继续连接。")
                .text_sm()
                .muted();
            return ui
                .button("选择配置文件")
                .icon(IconName::Folder)
                .primary()
                .large()
                .w_fill()
                .clicked();
        }
    };
    let choose = ui.row().w_fill().gap(8).items_center().children(|ui| {
        ui.icon(IconName::File).size(18);
        ui.column().w_fill().children(|ui| {
            ui.text(path.file_name().unwrap_or_default().to_string_lossy())
                .truncate();
            if ui
                .button("编辑配置")
                .small()
                .ghost()
                .icon(IconName::Edit)
                .tooltip("只编辑当前选中的 TOML，保存前会校验配置格式、Bridge 私钥与端点")
                .clicked()
            {
                editor.open(path.clone());
            }
        });
        ui.button("重新选择").small().outline().clicked()
    });
    if let Startup::Legacy(_) = state {
        legacy::entry(ui);
        return choose;
    }
    if let Startup::Migrated(_, backup) = &*state {
        ui.text("配置迁移完成，旧文件已备份。").text_sm();
        ui.text(backup.display().to_string())
            .text_sm()
            .muted()
            .truncate();
    }
    let (label, glyph) = if let Some(reason) = error {
        let color = ui.theme().danger;
        ui.text(reason).text_color(color).text_sm();
        ("重试连接", IconName::Refresh)
    } else {
        ui.text("将连接所有已启用的 Bridge。发送的消息会实际送出。")
            .text_sm()
            .muted();
        ("确认连接", IconName::ArrowRight)
    };
    if ui
        .button(label)
        .icon(glyph)
        .large()
        .w_fill()
        .primary()
        .clicked()
    {
        *state = Startup::Pending(path.clone());
        ui.request_repaint();
        ui.waker().wake();
    }
    choose
}

/// 仅在没有任何可用账号、真实会话或草稿时允许放弃连接。
pub fn waiting(ui: &mut Ui<'_>, app: &mut App) -> bool {
    let chat = &app.chat;
    if chat.bridge.is_none()
        || chat.rooms.iter().any(|r| r.account != 0)
        || !chat.accounts().is_empty()
    {
        return false;
    }
    let mut manage = false;
    let back = ui.column().fill().center().gap(16).px(24).children(|ui| {
        ui.icon(IconName::MessageCircle).size(36);
        ui.text(&chat.status).font_medium();
        manage = ui.button("Noticer 设置").outline().clicked();
        ui.button("停止连接并返回")
            .icon(IconName::ArrowLeft)
            .outline()
            .clicked()
    });
    if manage {
        crate::preferences::open_noticer(ui, &mut app.chat, None);
    }
    crate::preferences::show(ui, &mut app.chat);
    if back {
        app.chat = Chat::connecting();
        app.connect = Some(Startup::Welcome);
        ui.request_repaint();
        ui.waker().wake();
    }
    true
}

pub fn show(ui: &mut Ui<'_>, app: &mut App) {
    let Some(state) = &mut app.connect else {
        return;
    };
    match ui.file_dialog_outcome(PICKER) {
        Some(FileDialogOutcome::Chosen(paths)) => {
            if let Some(path) = paths.first() {
                let result = read_config(path.clone());
                if let Err(Startup::Failed(_, reason)) = &result {
                    tracing::warn!(
                        mode = "connect",
                        stage = "config_load",
                        source = "file_picker",
                        category = *reason,
                        "启动配置读取或校验失败"
                    );
                }
                *state = match result {
                    Ok(_) => Startup::Selected(path.clone()),
                    Err(issue) => issue,
                };
            }
        }
        Some(FileDialogOutcome::Unavailable) => {
            ui.toast("无法打开文件选择器，可使用 --bridge 指定配置文件")
                .warning();
        }
        _ => {}
    }
    let (w, h) = ui.window_size();
    // 启动卡片直接在客户区内居中，窄窗不溢出。
    let wide = w >= 770.0 && h >= 510.0;
    let width = (w - 32.0).min(412.0);
    let theme = ui.theme();
    let mut choose = ui.shortcut_pressed(Shortcut::command('o'));
    let mut offline = false;
    let height = (h - 24.0).min(442.0);
    ui.column()
        .fill()
        .bg(theme.background)
        .center()
        .children(|ui| {
            ui.row()
                .size(width + if wide { 312.0 } else { 0.0 }, height)
                .rounded(18)
                .bg_surface()
                .shadow_md()
                .overflow_hidden()
                .children(|ui| {
                    if wide
                        && let Some(art) = ui.local("launch-scene", || {
                            image_bitmap(include_bytes!("demo/summit.png"))
                        })
                    {
                        ui.image(&art).size(312, 442).alt("雪山与湖泊");
                    }
                    ui.column()
                        .w(width)
                        .h(height)
                        .px(if wide { 36 } else { 24 })
                        .py(26)
                        .gap(14)
                        .children(|ui| {
                            header(ui);
                            ui.spacer();
                            ui.text("连接 Bridge").font_semibold().text_size(24);
                            choose |= connection(ui, state, &mut app.config_editor);
                            ui.spacer();
                            ui.row().w_fill().h(1).bg(theme.border);
                            ui.row().items_center().w_fill().children(|ui| {
                                ui.text("还没有配置？").muted().text_sm();
                                ui.spacer();
                                offline = ui
                                    .button("离线体验")
                                    .icon(IconName::Play)
                                    .ghost()
                                    .tooltip("使用示例会话，不会连接服务器")
                                    .clicked();
                            });
                        });
                });
        });
    if choose {
        ui.show_file_dialog(
            PICKER,
            FileDialog::open_file()
                .title("选择 Bridge 配置文件")
                .filter("TOML 配置", &["toml"]),
        );
    } else if offline {
        *app = demo(ica_config::default_config_path());
        ui.request_repaint();
        ui.waker().wake();
    } else if let Startup::Legacy(migration) = state
        && let Some(backup) = migration.show(ui)
    {
        *state = Startup::Migrated(migration.path.clone(), backup);
        ui.request_repaint();
    }
    app.config_editor.show(ui);
}
