use super::*;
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
    assert!(crate::viewer::decode(&bytes).is_some());
}

#[test]
fn viewer_can_pause_and_resume_a_synthetic_gif() {
    use crate::{
        model::{Message, Picture},
        viewer::{Origin, Viewer},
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
                ui.set_themes(crate::shell::theme(false), crate::shell::theme(true));
                self.viewer.open(
                    ui,
                    Origin {
                        account: 1,
                        room: 3,
                        message: 4,
                    },
                    &self.message,
                    0,
                    crate::viewer::room_pictures(std::slice::from_ref(&self.message)),
                );
                self.open = true;
            } else {
                assert!(ui.theme().motion > 0.0, "未启用动效");
            }
            self.viewer.show(ui, &[], Default::default());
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
