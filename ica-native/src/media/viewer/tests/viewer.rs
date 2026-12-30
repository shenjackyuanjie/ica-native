use cpui::{App, Ui, Window};
use cpui_test::{Harness, Role, Setup};
use std::time::Duration;

use crate::{
    chat::history,
    model::{Chat, Message, Picture, Room},
};

struct Preview(Chat);

impl App for Preview {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        ui.set_toast_position(cpui::ToastPosition::TopCenter);
        if let Some((window, _)) = self.0.viewer.latest() {
            let preferences = &self.0.preferences;
            self.0.viewer.draw(
                window,
                ui,
                &self.0.rooms,
                preferences.reading(),
                preferences.committed_reading().chat_image_limit_bytes(),
            );
            // 与真实窗口一致：查看器绘制完成后统一落地「在聊天中定位」。
            let view = self.0.viewer.get_mut(window).unwrap();
            if std::mem::take(&mut view.locate) {
                let (source, origin) = (view.source, view.opened.as_ref().unwrap().origin);
                super::original::locate(ui, &mut self.0, source, origin);
            }
        } else {
            history::show(ui, &mut self.0);
        }
    }
}

struct Closing(super::Viewer, Window);

impl App for Closing {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        let reading = crate::preferences::Reading::default();
        self.0
            .draw(self.1, ui, &[], reading, reading.chat_image_limit_bytes());
    }
}

const LAKE: &[u8] = include_bytes!("../../../app/demo/lake.png");
const SUMMIT: &[u8] = include_bytes!("../../../app/demo/summit.png");

struct Multi(Chat);

impl App for Multi {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        let window = ui.window();
        if window == Window::MAIN {
            ui.column().fill().children(|ui| {
                if ui.button("保存为单窗模式").clicked() {
                    crate::preferences::update(ui, &mut self.0, |settings| {
                        settings.reading.allow_multiple_image_windows = false;
                    });
                }
                // 与聊天窗一致，历史列表只铺满自己的视口，不覆盖上方的偏好按钮。
                ui.column()
                    .fill()
                    .children(|ui| history::show(ui, &mut self.0));
            });
        } else {
            self.0.viewer.observe_window(ui);
            super::show(ui, &mut self.0, window);
        }
    }
}

fn show_window(h: &mut Harness<Multi>, window: Window, open: &[Window]) {
    h.ctx.set_windows(window, open);
    h.settle();
}

#[test]
fn rotating_viewer_changes_pixels_but_saving_writes_the_original() {
    let mut data = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(80, 40, |x, _| {
        image::Rgb(if x < 40 { [255, 0, 0] } else { [0, 0, 255] })
    }))
    .write_to(&mut data, image::ImageFormat::Png)
    .unwrap();
    let bytes = data.into_inner();
    let mut chat = gallery().app.0;
    chat.room_mut().messages[0].images[0] = Picture::local(bytes.clone());
    let mut h = Harness::with(Setup::new().size(400, 460), Multi(chat));
    let window = h.click(Role::Image, "消息图片").open_windows[0].0;
    show_window(&mut h, window, &[Window::MAIN, window]);
    let colors = |h: &Harness<Multi>| {
        let rect = h.only(Role::Image).rect();
        assert!(rect.h > rect.w, "矩形旋转后交换显示宽高");
        let snap = h.snapshot();
        let x = (rect.x + rect.w / 2.0) as usize;
        [0.25, 0.75].map(|offset| {
            let y = (rect.y + rect.h * offset) as usize;
            snap.pixels[y * snap.width as usize + x] & 0xff_ff_ff
        })
    };
    h.click(Role::Button, "Rotate right 90°");
    h.settle();
    assert_eq!(colors(&h), [0xff_00_00, 0x00_00_ff]);
    h.click(Role::Button, "Rotate left 90°");
    h.settle();
    assert!(h.only(Role::Image).rect().w > h.only(Role::Image).rect().h);
    h.click(Role::Button, "Rotate left 90°");
    h.settle();
    assert_eq!(colors(&h), [0x00_00_ff, 0xff_00_00]);
    let (id, dialog) = h.click(Role::Button, "保存图片").file_dialog.unwrap();
    let name = dialog.file_name.unwrap();
    let time = name
        .strip_prefix("ica-image-")
        .unwrap()
        .strip_suffix(".png")
        .unwrap();
    assert!(chrono::NaiveDateTime::parse_from_str(time, "%Y%m%d-%H%M%S").is_ok());
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("自选图片.png");
    h.ctx.input.file_dialog = Some((id, vec![path.clone()]));
    h.settle();
    assert_eq!(std::fs::read(path).unwrap(), bytes);
}

#[test]
fn opening_and_closing_independent_windows_preserves_the_other_viewers_page_and_zoom() {
    let mut chat = gallery().app.0;
    chat.room_mut().messages[0]
        .images
        .extend([Picture::local(SUMMIT), Picture::local(LAKE)]);
    let mut h = Harness::with(Setup::new().size(800, 760), Multi(chat));
    let first = h.click(Role::Image, "消息图片 1/3").open_windows[0].0;
    let two = [Window::MAIN, first];
    show_window(&mut h, first, &two);
    h.click(Role::Button, "下一张");
    h.click(Role::Button, "下一张");
    h.click(Role::Button, "放大");
    h.settle();
    h.get(Role::Label, "3 / 3");
    let zoomed = h.only(Role::Image).rect();

    show_window(&mut h, Window::MAIN, &two);
    let second = h.click(Role::Image, "消息图片 2/3").open_windows[0].0;
    assert_ne!(first, second);
    let three = [Window::MAIN, first, second];
    show_window(&mut h, second, &three);
    h.get(Role::Label, "2 / 3");
    let portrait = h.only(Role::Image).rect();
    assert!(portrait.h > portrait.w);

    show_window(&mut h, Window::MAIN, &three);
    let clicked = h.click(Role::Image, "消息图片 3/3");
    assert_eq!(
        clicked.open_windows[0].0, first,
        "重复点击当前图片唤起已有窗口"
    );
    show_window(&mut h, second, &three);
    assert!(h.key(cpui::Key::Escape).close_window);
    show_window(&mut h, first, &two);
    h.get(Role::Label, "3 / 3");
    assert_eq!(h.only(Role::Image).rect(), zoomed);
}

#[test]
fn committed_single_window_mode_reuses_the_latest_window_without_crossing_accounts() {
    let mut chat = gallery().app.0;
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("ica_native.toml");
    std::fs::write(&config, "[cpui.demo.reading]\nloop_images = false\n").unwrap();
    crate::preferences::bind_storage(&mut chat, Some(dir.path().to_path_buf()), false);
    chat.rooms.push(Room {
        account: 2,
        id: 5,
        messages: vec![Message {
            id: 1,
            images: vec![Picture::local(LAKE), Picture::local(SUMMIT)],
            ..Default::default()
        }],
        ..Default::default()
    });
    let mut h = Harness::with(Setup::new().size(800, 760), Multi(chat));
    let first = h.click(Role::Image, "消息图片").open_windows[0].0;
    h.app.0.select(1);
    h.settle();
    let second = h.click(Role::Image, "消息图片 1/2").open_windows[0].0;
    assert_ne!(
        first, second,
        "账号不同，即使会话、消息、槽和字节相同也不去重"
    );

    let three = [Window::MAIN, first, second];
    show_window(&mut h, Window::MAIN, &three);
    assert!(!h.click(Role::Button, "保存为单窗模式").close_window);
    let cfg: ica_config::IcaCfg =
        toml::from_str(&std::fs::read_to_string(config).unwrap()).unwrap();
    assert!(!cfg.cpui.demo.unwrap().reading.allow_multiple_image_windows);
    assert!(!h.app.0.viewer.get(first).unwrap().closing);
    assert!(!h.app.0.viewer.get(second).unwrap().closing);
    let switched = h.click(Role::Image, "消息图片 2/2");
    assert_eq!(switched.open_windows[0].0, second);
    show_window(&mut h, second, &three);
    let portrait = h.only(Role::Image).rect();
    assert!(portrait.h > portrait.w, "复用的窗口当帧显示新图");

    h.app.0.rooms[0].messages[0].hidden = true;
    sync(&mut h.app.0);
    show_window(&mut h, first, &three);
    assert!(
        h.shortcut(cpui::Shortcut::command('c'))
            .clipboard_image
            .is_none()
    );
    assert!(h.all(Role::Image).is_empty(), "撤回只清掉原账号的图片");
    show_window(&mut h, second, &[Window::MAIN, second]);
    assert_eq!(h.only(Role::Image).rect(), portrait);
}

fn gallery() -> Harness<Preview> {
    let mut chat = Chat::connecting();
    chat.rooms.push(Room {
        account: 1,
        id: 5,
        messages: vec![Message {
            id: 1,
            images: vec![Picture::local(LAKE)],
            ..Default::default()
        }],
        ..Default::default()
    });
    Harness::with(Setup::new().size(420, 320), Preview(chat))
}

#[test]
fn opening_a_thumbnail_fits_the_window_and_copies_the_original_or_remote_link() {
    let mut h = gallery();
    let opened = h.click(Role::Image, "消息图片");
    let window = h.app.0.viewer.latest().unwrap().0;
    assert!(
        opened
            .open_windows
            .iter()
            .any(|(opened, _)| *opened == window)
    );
    h.settle();
    // 内嵌图片没有源地址：拒绝复制链接，不伪造链接。
    assert!(h.click(Role::Button, "复制图片链接").clipboard.is_none());
    let before = h.only(Role::Image).rect();
    let (w, h0) = image::load_from_memory(LAKE)
        .map(|img| (img.width(), img.height()))
        .unwrap();
    assert!(before.x >= 0.0 && before.y >= 0.0 && before.x + before.w <= 420.0);
    assert!((before.w / before.h - w as f32 / h0 as f32).abs() < 0.02);
    h.click(Role::Button, "放大");
    h.settle();
    let enlarged = h.only(Role::Image).rect();
    assert!(enlarged.h > before.h);
    let copied = h.click(Role::Button, "复制图片");
    assert_eq!(copied.clipboard_image.unwrap().size(), (w, h0));
    h.click(Role::Button, "适应窗口");
    h.settle();
    assert_eq!(h.only(Role::Image).rect(), before);
    // 远程图片则复制原始源链接。
    let url = "https://gchat.qpic.cn/download?fileid=demo";
    h.app.0.room_mut().messages[0].images[0].remote = crate::media::Remote::parse(url);
    h.frame();
    assert_eq!(
        h.click(Role::Button, "复制图片链接").clipboard.as_deref(),
        Some(url)
    );
}

#[test]
fn manual_zoom_can_leave_fit_in_both_directions_and_original_size_stays_explicit() {
    let mut h = gallery();
    h.click(Role::Image, "消息图片");
    h.settle();
    let fit = h.only(Role::Image).rect();
    assert!(
        (fit.w - 420.0).abs() < 0.5 && (fit.h - 252.0).abs() < 0.5,
        "{fit:?}"
    );

    // 从自动适配向下滚：可以缩到 min(fit, 20%)=20%，不再被下限锁在 fit。
    h.scroll_at((210.0, 132.0), 0.0, 400.0);
    h.settle();
    let smaller = h.only(Role::Image).rect();
    assert!(
        (smaller.w - 160.0).abs() < 0.5,
        "缩到原图像素 20%: {smaller:?}"
    );
    assert!((smaller.h - 96.0).abs() < 0.5, "保持宽高比: {smaller:?}");
    assert!(
        smaller.x >= 0.0 && smaller.x + smaller.w <= 420.0,
        "小图居中可见: {smaller:?}"
    );

    // 显式回适应后仍可继续放大到新的 20 倍上限，而不是旧的 8 倍。
    h.click(Role::Button, "适应窗口");
    h.settle();
    assert_eq!(h.only(Role::Image).rect(), fit);
    h.scroll_at((210.0, 132.0), 0.0, -2000.0);
    h.settle();
    let largest = h.only(Role::Image).rect();
    assert!(
        (largest.w - 16000.0).abs() < 0.5,
        "800×480 原图放到 20 倍: {largest:?}"
    );

    // 点百分比按钮是显式 100%，不是自动适配；改变窗口后仍保持原图像素大小。
    let percent = h
        .all(Role::Button)
        .into_iter()
        .filter_map(|button| button.name().map(str::to_owned))
        .find(|name| name.ends_with('%'))
        .expect("工具条百分比按钮");
    h.click(Role::Button, &percent);
    h.settle();
    let original = h.only(Role::Image).rect();
    assert!((original.w - 800.0).abs() < 0.5, "显式 100%: {original:?}");
    h.resize(640, 480);
    h.settle();
    let after_resize = h.only(Role::Image).rect();
    assert!(
        (after_resize.w - 800.0).abs() < 0.5,
        "显式倍率不随窗口重判为适配: {after_resize:?}"
    );

    // 显式倍率下双击回自动适应；再次双击从自动进入细节倍率，而不是停在 fit。
    h.double_click(Role::Image, "消息图片");
    h.settle();
    let refit = h.only(Role::Image).rect();
    assert!(
        (refit.w - 640.0).abs() < 0.5,
        "640×424 可用区的适配: {refit:?}"
    );
    // 与上一组双击隔开，避免合成输入把四次按下连成多击手势。
    h.advance(Duration::from_millis(800));
    h.double_click(Role::Image, "消息图片");
    h.settle();
    let detail = h.only(Role::Image).rect();
    assert!(
        (detail.w - 1280.0).abs() < 0.5,
        "自动适配状态双击应显式放大到 2×fit: {detail:?}"
    );
}

#[test]
fn fitted_small_image_pans_off_canvas_and_fit_or_paging_recenters_it() {
    fn picture(rgb: [u8; 3]) -> Picture {
        let image = image::RgbImage::from_pixel(60, 40, image::Rgb(rgb));
        let mut png = std::io::Cursor::new(Vec::new());
        image.write_to(&mut png, image::ImageFormat::Png).unwrap();
        Picture::local(png.into_inner())
    }

    let mut h = gallery();
    h.app.0.room_mut().messages[0].images = vec![picture([255, 0, 0]), picture([0, 255, 0])];
    h.frame();
    h.click(Role::Image, "消息图片 1/2");
    h.settle();
    let centered = h.only(Role::Image).rect();
    let pixel = |h: &Harness<Preview>, x: usize, y: usize| {
        let frame = h.snapshot();
        frame.pixels[y * frame.width as usize + x] & 0x00ff_ffff
    };
    let red = 0xff0000;
    assert_eq!(pixel(&h, 210, 132), red, "小图初始居中");

    let hover = h.move_to((210.0, 132.0));
    let press = h.press_at((210.0, 132.0));
    h.move_to((310.0, 92.0));
    h.release();
    h.settle();
    assert_eq!(pixel(&h, 310, 92), red, "自动适应时也应把小图拖离中心");
    assert_ne!(pixel(&h, 210, 132), red);
    assert_eq!(hover.cursor, cpui::CursorIcon::Grab);
    assert_eq!(press.cursor, cpui::CursorIcon::Grabbing);

    // 从空白处继续拖，几何上整张图会落到工具条一带，但不允许画到工具条。
    h.drag_at((180.0, 30.0), (180.0, 232.0));
    h.settle();
    assert!(
        !h.snapshot().pixels.iter().any(|p| p & 0x00ff_ffff == red),
        "图片已全部拖出画布，工具条也不应出现图片像素"
    );
    h.click(Role::Button, "适应窗口");
    h.settle();
    assert_eq!(h.only(Role::Image).rect(), centered);
    assert_eq!(pixel(&h, 210, 132), red, "找回仍在自动适应状态的图片");

    h.drag_at((210.0, 132.0), (310.0, 92.0));
    h.scroll_at((310.0, 92.0), 0.0, -100.0);
    h.settle();
    let enlarged = h.only(Role::Image).rect();
    assert!(enlarged.w > centered.w);
    assert!((enlarged.x + enlarged.w * 0.5 - 310.0).abs() < 0.5);
    assert!((enlarged.y + enlarged.h * 0.5 - 92.0).abs() < 0.5);
    h.click(Role::Button, "下一张");
    h.settle();
    assert_eq!(h.only(Role::Image).rect(), centered, "切图重置倍率和偏移");
    assert_eq!(pixel(&h, 210, 132), 0x00ff00);

    h.drag_at((210.0, 132.0), (120.0, 190.0));
    h.settle();
    assert_eq!(pixel(&h, 120, 190), 0x00ff00);
    h.key(cpui::Key::Left);
    h.settle();
    assert_eq!(h.only(Role::Image).rect(), centered, "切回不恢复旧偏移");
    assert_eq!(pixel(&h, 210, 132), red);
}

#[test]
fn opening_viewer_uses_fixed_chrome_and_restores_geometry_on_the_main_monitor() {
    let mut h = gallery();
    h.app
        .0
        .viewer
        .restore_window(Some(ica_config::cpui::ViewerWindow {
            width: 1080.0,
            height: 700.0,
            maximized: true,
        }));
    // 即便触发点来自其它窗口，也采用主窗最近一次绘制所在显示器的工作区。
    h.app
        .0
        .viewer
        .remember_main_work_area(Some(cpui::Rect::new(100.0, 50.0, 1600.0, 1000.0)));
    let opened = h.click(Role::Image, "消息图片");
    let window = h.app.0.viewer.latest().unwrap().0;
    let (_, options) = opened
        .open_windows
        .iter()
        .find(|(opened, _)| *opened == window)
        .expect("点击图片应打开独立查看器");
    assert_eq!(options.title, "图片查看");
    let main_icon = crate::options_with(Default::default())
        .icon
        .expect("主窗口应有应用图标");
    assert_eq!(options.icon.as_ref(), Some(&main_icon));
    assert_eq!(options.size, (1080.0, 700.0));
    assert_eq!(options.position, Some((360.0, 200.0)));
    assert_eq!(options.min_size, Some((400.0, 250.0)));
    assert!(options.maximized);
}

#[test]
fn gallery_paging_follows_clicked_slots_skips_missing_or_sticker_images_and_prunes_hidden() {
    // 点击哪个槽位就从哪里打开；缺失的槽位不参与翻页，当前图片被移除时关闭查看器。
    {
        let mut h = gallery();
        let msg = &mut h.app.0.room_mut().messages[0];
        msg.text = "Lake and mountain".into();
        msg.images.push(Picture::default());
        msg.images.push(Picture::local(
            &include_bytes!("../../../app/demo/summit.png")[..],
        ));
        h.frame();
        h.secondary_click(Role::Image, "消息图片 3/3");
        let copied = h.click(Role::MenuItem, "复制图片");
        let (width, height) = copied.clipboard_image.unwrap().size();
        assert!(height > width);
        h.click(Role::Image, "消息图片 3/3");
        h.settle();
        let portrait = h.only(Role::Image).rect();
        assert!(portrait.h > portrait.w);
        h.click(Role::Button, "上一张");
        h.settle();
        let landscape = h.only(Role::Image).rect();
        assert!(landscape.w > landscape.h);
        h.key(cpui::Key::Right);
        h.settle();
        assert_eq!(h.only(Role::Image).rect(), portrait);
        assert!(h.get(Role::Button, "下一张").node.is_disabled());
        h.key(cpui::Key::Right);
        h.get(Role::Label, "2 / 2");

        h.app.0.preferences.reading.loop_images = true;
        h.frame();
        h.click(Role::Button, "下一张");
        h.settle();
        h.get(Role::Label, "1 / 2");
        h.key(cpui::Key::Left);
        h.settle();
        h.get(Role::Label, "2 / 2");

        let chat = &mut h.app.0;
        chat.room_mut().messages[0].images.pop();
        sync(chat);
        assert!(chat.viewer.latest().is_none());
    }

    // 同一张图重复出现也按消息和槽位分别成页；表情不进普通图片翻页，横滑只翻一页。
    {
        let mut h = gallery();
        let mut sticker = Picture::local(LAKE);
        sticker.sticker = true;
        let room = h.app.0.room_mut();
        room.messages.push(Message {
            id: 2,
            images: vec![sticker],
            ..Message::default()
        });
        room.messages.push(Message {
            id: 3,
            images: vec![Picture::local(LAKE)],
            ..Message::default()
        });
        h.resize(640, 1040);
        h.settle();
        let first = h.all(Role::Image)[0].rect();
        h.click_at((first.x + first.w / 2.0, first.y + first.h / 2.0));
        h.settle();
        h.get(Role::Label, "1 / 2");
        h.scroll_at((200.0, 300.0), 80.0, 0.0);
        h.scroll_at((200.0, 300.0), 55.0, 0.0);
        h.settle();
        assert_eq!(
            h.app
                .0
                .viewer
                .latest()
                .unwrap()
                .1
                .opened
                .as_ref()
                .unwrap()
                .origin
                .message,
            3
        );
        h.advance(Duration::from_millis(250));
        h.scroll_at((200.0, 300.0), 80.0, 0.0);
        h.get(Role::Label, "2 / 2");
        // 隐藏的消息被移出已完成页面，但当前查看的图片仍在时不关闭查看器，只是无法再翻页。
        h.app.0.room_mut().messages[0].hidden = true;
        sync(&mut h.app.0);
        h.frame();
        assert!(h.find(Role::Button, "上一张").is_none());
        assert!(h.app.0.viewer.latest().is_some());
    }
}

fn sync(chat: &mut Chat) {
    cpui::doctest::update(|app| {
        chat.viewer.sync(app, |source| {
            source.uses_chat().then_some(chat.rooms.as_slice())
        });
    });
    chat.thumbnails.prune();
}

#[test]
fn limited_chat_thumbnail_offers_one_explicit_force_load_then_the_archived_original() {
    struct Limited {
        preview: Preview,
    }
    impl App for Limited {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            let Preview(chat) = &mut self.preview;
            crate::preferences::sync(ui, chat);
            if let Some((window, _)) = chat.viewer.latest() {
                super::original::show(ui, chat, window);
            } else {
                self.preview.ui(ui);
            }
        }
    }
    use crate::media::{ChatImageLimit, Remote};

    // 模拟账号和会话只存在于内存；测试构建不会访问图片服务。
    let (bridge, _commands) = crate::bridge::Bridge::simulated(1);
    for (name, payload) in [
        (
            "onlineData",
            serde_json::json!([{"uin": 1, "online": true}]),
        ),
        (
            "setAllRooms",
            serde_json::json!([[{
                "roomId": -7, "roomName": "示例群", "index": 0, "unreadCount": 0,
                "priority": 1, "utime": 1, "lastMessage": {}
            }]]),
        ),
    ] {
        bridge.inject(crate::ica::BridgeEvent::from_protocol("1", name, payload));
    }
    let mut chat = Chat::new(Some(bridge));
    for _ in 0..200 {
        chat.bridge.as_mut().unwrap().poll(
            &mut chat.rooms,
            &mut chat.selected,
            &mut chat.status,
            &mut chat.groups,
        );
        if let Some(index) = chat.rooms.iter().position(|room| room.remote_id == -7) {
            chat.selected = index;
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(chat.room().remote_id, -7);
    chat.preferences.config_lang = Some("zh-CN".into());
    chat.preferences.reading.chat_image_limit_mib = 8;
    chat.room_mut().messages = vec![Message {
        id: 1,
        images: vec![Picture {
            preview: Some(LAKE.into()),
            remote: Remote::parse("https://gchat.qpic.cn/download?fileid=demo"),
            image_limit: Some(ChatImageLimit::Configured(8 << 20)),
            original_size: Some(48 << 20),
            ..Default::default()
        }],
        ..Default::default()
    }];
    let mut h = Harness::with(
        Setup::new().size(420, 430),
        Limited {
            preview: Preview(chat),
        },
    );
    h.click(Role::Image, "消息图片");
    h.settle();
    h.get(Role::Label, "图片超过下载上限，可在偏好设置 → 存储中调整。");
    assert!(!h.app.preview.0.room().messages[0].images[0].loading);

    h.click(Role::Button, "强制显示");
    let chat = &mut h.app.preview.0;
    let window = chat.viewer.latest().unwrap().0;
    let pic = &mut chat.room_mut().messages[0].images[0];
    assert!(pic.loading, "普通限额仍生效，只有显式强制请求能发起加载");
    // 模拟既有加载器发布归档成功：保留聊天缩略图，只更新同一代图片的原图状态。
    pic.loading = false;
    pic.image_limit = Some(ChatImageLimit::ArchivedOriginal);
    sync(chat);
    h.settle();
    assert_eq!(h.app.preview.0.viewer.latest().unwrap().0, window);
    assert!(h.find(Role::Button, "强制显示").is_none());
    h.get(Role::Button, "查看原图");
    h.get(Role::Button, "用系统查看器打开原图");
}

#[test]
fn cached_large_jpeg_opens_at_full_resolution_without_replacing_the_chat_preview() {
    struct Cached {
        inner: Preview,
        source: Option<std::path::PathBuf>,
    }
    impl App for Cached {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            if let Some((window, _)) = self.inner.0.viewer.latest() {
                let view = self.inner.0.viewer.get_mut(window).unwrap();
                if std::mem::take(&mut view.request_original)
                    && let Some(path) = self.source.take()
                {
                    view.archived.load(ui, path);
                }
            }
            self.inner.ui(ui);
        }
    }

    let folder = tempfile::tempdir().unwrap();
    let source = folder.path().join("synthetic-original.jpg");
    let (width, height) = (3616, 5425);
    image::GrayImage::from_pixel(width, height, image::Luma([190]))
        .save(&source)
        .unwrap();
    let jpeg = std::fs::read(&source).unwrap();
    let ordinary = super::decode_checked(&jpeg).expect("同尺寸 JPEG 应直接通过普通预览");
    assert_eq!((ordinary.width(), ordinary.height()), (width, height));
    drop(ordinary);

    let mut inner = gallery().app;
    let pic = &mut inner.0.room_mut().messages[0].images[0];
    pic.preview = pic.bytes.take();
    let thumbnail = pic.preview.clone().unwrap();
    pic.remote = crate::media::Remote::parse("https://gchat.qpic.cn/download?fileid=demo");
    pic.image_limit = Some(crate::media::ChatImageLimit::LocalPreview);
    let mut h = Harness::with(
        Setup::new().size(900, 680),
        Cached {
            inner,
            source: Some(source),
        },
    );
    h.click(Role::Image, "消息图片");
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while h.find(Role::Label, "原图").is_none() && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
        h.frame();
    }
    h.get(Role::Label, "原图");
    h.get(Role::Label, "3616 × 5425");
    h.get(Role::Button, "用系统查看器打开原图");
    let picture = &h.app.inner.0.room().messages[0].images[0];
    assert!(picture.bytes.is_none(), "独立看图的原图不能塞进聊天缓存");
    assert!(std::sync::Arc::ptr_eq(
        picture.preview.as_ref().unwrap(),
        &thumbnail
    ));
}

#[test]
fn preview_waits_for_its_original_before_enabling_copy_and_save() {
    let mut h = gallery();
    let pic = &mut h.app.0.room_mut().messages[0].images[0];
    pic.preview = pic.bytes.take();
    pic.remote = crate::media::Remote::parse("https://gchat.qpic.cn/download?fileid=demo");
    h.frame();
    h.click(Role::Image, "消息图片");
    h.settle();
    let window = h.app.0.viewer.latest().unwrap().0;
    assert!(std::mem::take(
        &mut h.app.0.viewer.get_mut(window).unwrap().request_original
    ));
    assert!(
        h.shortcut(cpui::Shortcut::command('c'))
            .clipboard_image
            .is_none()
    );
    assert!(h.find(Role::Button, "保存图片").is_none());
    h.app.0.room_mut().messages[0].images[0].error = Some("网络中断");
    sync(&mut h.app.0);
    h.frame();
    h.click(Role::Button, "重试原图");
    assert!(h.app.0.viewer.get(window).unwrap().request_original);
    let pic = &mut h.app.0.room_mut().messages[0].images[0];
    pic.preview = None;
    pic.error = None;
    pic.bytes = Some((&include_bytes!("../../../app/demo/summit.png")[..]).into());
    sync(&mut h.app.0);
    h.settle();
    let (w, h) = h
        .click(Role::Button, "复制图片")
        .clipboard_image
        .unwrap()
        .size();
    assert!(w < h, "复制的应是升级后的竖图，而不是横向预览");
}

#[test]
fn replacing_hiding_or_switching_account_invalidates_the_open_viewer_and_thumbnail() {
    let mut h = gallery();
    let original = h.only(Role::Image).rect();
    h.click(Role::Image, "消息图片");
    let chat = &mut h.app.0;
    chat.room_mut().messages[0].images = vec![Picture::local(
        &include_bytes!("../../../app/demo/summit.png")[..],
    )];
    sync(chat);
    assert!(chat.viewer.latest().is_none());
    h.frame();
    let updated = h.only(Role::Image).rect();
    assert!(updated.w < original.w);

    // 照片未变化时已打开的窗口保持；隐藏消息则立即失效并释放缩略图。
    h.click(Role::Image, "消息图片");
    let chat = &mut h.app.0;
    assert!(chat.viewer.latest().is_some());
    sync(chat);
    assert!(chat.viewer.latest().is_some());
    chat.room_mut().messages[0].system = true;
    sync(chat);
    assert!(chat.viewer.latest().is_none());
    h.frame();
    assert!(h.all(Role::Image).is_empty());

    // 同一张本地照片即使内容和本地键都相同，换到另一个账号也不能让旧查看器继续存活。
    h.app.0.room_mut().messages[0].system = false;
    h.frame();
    h.click(Role::Image, "消息图片");
    let chat = &mut h.app.0;
    let old_window = chat.viewer.latest().unwrap().0;
    assert!(chat.viewer.latest().is_some());
    chat.room_mut().account = 2;
    sync(chat);
    assert!(chat.viewer.latest().is_none());
    // 关闭请求尚未生效、积压的快捷键仍送达原图窗时，也不能复制旧图。
    let mut closing = Harness::new(Closing(std::mem::take(&mut chat.viewer), old_window));
    let copied = closing.shortcut(cpui::Shortcut::command('c'));
    assert!(copied.clipboard_image.is_none());
    assert!(closing.all(Role::Image).is_empty());
}

#[test]
fn locating_from_the_viewer_returns_to_the_message_room_and_rejects_stale_origins() {
    let mut h = gallery();
    // 另一个会话排在前面，跳转必须按账号与会话键找回图片所属会话。
    h.app.0.rooms.insert(
        0,
        Room {
            account: 1,
            id: 9,
            ..Default::default()
        },
    );
    h.app.0.select(1);
    h.frame();
    h.click(Role::Image, "消息图片");
    h.settle();
    let origin = h
        .app
        .0
        .viewer
        .latest()
        .unwrap()
        .1
        .opened
        .as_ref()
        .unwrap()
        .origin;
    assert_eq!(super::locate_target(&h.app.0.rooms, origin), Some((1, 1)));
    h.app.0.select(0);
    h.frame();
    h.click(Role::Button, "在聊天中定位");
    assert_eq!(h.app.0.selected, 1);
    // 消息被隐藏或会话已关闭时不再定位，也不改动当前会话。
    h.app.0.room_mut().messages[0].hidden = true;
    assert!(super::locate_target(&h.app.0.rooms, origin).is_none());
    h.app.0.rooms.clear();
    assert!(super::locate_target(&h.app.0.rooms, origin).is_none());
}

/// 系统查看器只认真实原图：远程图只有预览时先走原图加载，绝不把预览直接交出去。
#[test]
fn system_viewer_requests_the_original_instead_of_opening_the_preview() {
    let (bridge, _commands) = crate::bridge::Bridge::simulated(1);
    let mut chat = Chat::new(Some(bridge));
    chat.preferences.reading.system_image_viewer = true;
    // 先让模拟 Bridge 确认身份并下发一个会话：原图加载器只服务已就绪账号的会话。
    {
        let bridge = chat.bridge.as_ref().unwrap();
        bridge.inject(crate::ica::BridgeEvent::from_protocol(
            "1".to_owned(),
            "onlineData",
            serde_json::json!([{"uin": 1, "online": true}]),
        ));
        bridge.inject(crate::ica::BridgeEvent::from_protocol(
            "1".to_owned(),
            "setAllRooms",
            serde_json::json!([[{
                "roomId": -7,
                "roomName": "演示",
                "index": 0,
                "unreadCount": 0,
                "priority": 3,
                "utime": 1,
                "lastMessage": {}
            }]]),
        ));
    }
    let bridge = chat.bridge.as_mut().unwrap();
    bridge.poll(
        &mut chat.rooms,
        &mut chat.selected,
        &mut chat.status,
        &mut chat.groups,
    );
    assert_eq!(chat.rooms.len(), 1, "模拟 Bridge 已下发演示会话");
    chat.selected = 0;
    chat.rooms[0].messages = vec![Message {
        id: 1,
        images: vec![Picture {
            preview: Some(std::sync::Arc::from(LAKE)),
            remote: crate::media::Remote::parse("https://gchat.qpic.cn/download?fileid=1"),
            ..Default::default()
        }],
        ..Default::default()
    }];
    let mut h = Harness::with(Setup::new().size(420, 320), Preview(chat));
    h.frame();
    let clicked = h.click(Role::Image, "消息图片");
    assert!(
        clicked.open_windows.is_empty() && h.app.0.viewer.latest().is_none(),
        "系统查看器模式不弹内置大图窗口"
    );
    let chat = &h.app.0;
    let labels: Vec<String> = h
        .all(Role::Label)
        .into_iter()
        .filter_map(|label| label.name().map(str::to_owned))
        .collect();
    assert!(
        chat.viewer.system_open.is_some(),
        "登记待打开的原图来源键 labels={labels:?} rooms={} status={}",
        chat.rooms.len(),
        chat.status
    );
    let pic = &chat.rooms[0].messages[0].images[0];
    assert!(pic.loading, "按来源键走现有原图加载");
    assert!(
        pic.bytes.is_none() && pic.preview.is_some(),
        "原图尚未到位时手里只有预览，没有被当作原图打开"
    );
}

#[test]
fn system_viewer_stages_content_addressed_copies_and_repairs_damaged_ones_atomically() {
    // 同一内容复用同一副本，不同内容按哈希分开，且不改动已有副本。
    let temp = tempfile::tempdir().unwrap();
    let stage = |bytes: &[u8]| super::stage_image_file_in(bytes, temp.path());
    let city = include_bytes!("../../../app/demo/city.png");
    let first = stage(city).expect("能写出临时副本");
    let second = stage(city).expect("同一内容复用同一副本");
    assert_eq!(first, second);
    assert_eq!(first.extension().and_then(|e| e.to_str()), Some("png"));
    assert_eq!(std::fs::read(&first).unwrap(), city.as_slice());
    let other = image::RgbaImage::from_pixel(2, 2, image::Rgba([1, 2, 3, 255]));
    let mut encoded = std::io::Cursor::new(Vec::new());
    other
        .write_to(&mut encoded, image::ImageFormat::Png)
        .unwrap();
    let third = stage(encoded.get_ref()).expect("第二张也能写出");
    assert_ne!(first, third);
    assert_eq!(std::fs::read(&first).unwrap(), city.as_slice());

    // 模拟上次写到一半的残缺副本：同路径只剩前半截。
    let bytes = &include_bytes!("../../../app/demo/summit.png")[..];
    let path = stage(bytes).expect("先写出完好副本");
    std::fs::write(&path, &bytes[..bytes.len() / 2]).unwrap();
    let again = stage(bytes).expect("能修复残缺副本");
    assert_eq!(again, path);
    assert_eq!(
        std::fs::read(&path).unwrap(),
        bytes,
        "正式副本恢复为完整原图"
    );
    let dir = path.parent().unwrap();
    let digest = path.file_stem().unwrap().to_string_lossy().to_string();
    let prefix = format!(".{digest}.");
    let leftovers = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(std::result::Result::ok)
        .filter(|entry| {
            let name = entry.file_name().to_string_lossy().to_string();
            // 只看本测试图片哈希对应的临时文件，扩展名按不区分大小写比较。
            name.starts_with(&prefix)
                && entry
                    .path()
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("tmp"))
        })
        .count();
    assert_eq!(leftovers, 0, "成功落位后不留临时文件");
}
