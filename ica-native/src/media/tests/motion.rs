use super::*;
use cpui_test::Harness;
use image::{Delay, Frame, Rgba, RgbaImage, codecs::gif::GifEncoder};

fn gif(count: usize) -> Vec<u8> {
    let mut bytes = Vec::new();
    {
        let mut encoder = GifEncoder::new(&mut bytes);
        for i in 0..count {
            let pixels = RgbaImage::from_pixel(2, 2, Rgba([i as u8, 80, 120, 255]));
            let ms = if i == 0 { 0 } else { 100 };
            encoder
                .encode_frame(Frame::from_parts(
                    pixels,
                    0,
                    0,
                    Delay::from_numer_denom_ms(ms, 1),
                ))
                .unwrap();
        }
    }
    bytes
}

#[test]
fn gif_delays_are_bounded_and_playback_wraps_on_frame_boundaries() {
    let clip = Clip::decode(&gif(2)).unwrap();
    assert_eq!(clip.sample(Duration::ZERO).1, Duration::from_millis(40));
    assert_eq!(
        clip.sample(Duration::from_millis(40)).1,
        Duration::from_millis(100)
    );
    assert_eq!(
        clip.sample(Duration::from_millis(145)).1,
        Duration::from_millis(35)
    );
}

#[test]
fn excessive_frame_count_keeps_only_the_static_preview() {
    let bytes = gif(MAX_FRAMES + 1);
    assert!(Clip::decode(&bytes).is_none());
    assert!(crate::media::viewer::decode(&bytes).is_some());
}

#[test]
fn viewer_can_pause_and_resume_a_synthetic_gif() {
    use crate::{
        media::viewer::{Open, Origin, Source, Viewer},
        model::{Message, Picture},
    };
    use cpui_test::{Harness, Role};
    struct Preview {
        viewer: Viewer,
        message: Message,
        open: bool,
    }
    impl cpui::App for Preview {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            if !self.open {
                // 无窗口测试默认禁用动效，显式选择普通动效主题。
                ui.set_themes(
                    crate::chat::shell::theme(false),
                    crate::chat::shell::theme(true),
                );
                self.viewer.open(
                    ui,
                    Open {
                        source: Source::Chat,
                        origin: Origin {
                            account: 1,
                            room: 3,
                            message: 4,
                        },
                        message: &self.message,
                        slot: 0,
                    },
                    crate::media::viewer::room_pictures(std::slice::from_ref(&self.message)),
                    true,
                );
                self.open = true;
            } else {
                assert!(ui.theme().motion > 0.0, "未启用动效");
            }
            let reading = crate::preferences::Reading::default();
            let window = self.viewer.latest().unwrap().0;
            self.viewer
                .draw(window, ui, &[], reading, reading.chat_image_limit_bytes());
        }
    }
    let message = Message {
        id: 4,
        images: vec![Picture::local(gif(2))],
        ..Default::default()
    };
    let mut h = Harness::new(Preview {
        viewer: Viewer::default(),
        message,
        open: false,
    });
    let start = std::time::Instant::now();
    while h.find(Role::Button, "暂停动图").is_none() && start.elapsed() < Duration::from_secs(3)
    {
        h.frame();
    }
    h.click(Role::Button, "暂停动图");
    h.frame();
    h.click(Role::Button, "播放动图");
    h.frame();
    h.get(Role::Button, "暂停动图");
}

#[test]
fn bundled_face_decodes_as_animation_through_the_shared_motion_cache() {
    struct Face {
        bytes: Arc<[u8]>,
        frames: usize,
    }
    impl cpui::App for Face {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            // 无窗口测试默认禁用动效，显式选择普通动效主题。
            ui.set_themes(
                crate::chat::shell::theme(false),
                crate::chat::shell::theme(true),
            );
            if crate::media::motion::shared_frame(ui, &self.bytes).is_some() {
                self.frames += 1;
            }
        }
    }

    // 仓库自带的表情资源是动画 PNG：按多帧解码，沿用的仍是 GIF 那套帧数与像素上限。
    let animated = crate::chat::composer::faces::asset(114).expect("114 有表情资源");
    let clip = Clip::decode(&animated).expect("114 是动画 PNG");
    assert!(clip.frames.len() > 1);
    let (_, delay) = clip.sample(Duration::ZERO);
    assert!(delay > Duration::ZERO);
    // 358 的资源只有一帧：不进入动图缓存，由调用方回退静态大图。
    let still = crate::chat::composer::faces::asset(358).expect("358 有表情资源");
    assert!(Clip::decode(&still).is_none());
    let mut h = Harness::new(Face {
        bytes: animated,
        frames: 0,
    });
    let start = std::time::Instant::now();
    while h.app.frames == 0 && start.elapsed() < Duration::from_secs(3) {
        h.frame();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(h.app.frames > 0, "动画表情应在后台解码完成后出帧");
}
