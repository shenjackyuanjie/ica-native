use cpui::{App, Ui};
use cpui_test::{Harness, Role};

use crate::{media::viewer::stage_image_file_in, model::Picture};

struct Source {
    picture: Picture,
    dir: tempfile::TempDir,
    clicks: usize,
}

impl App for Source {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        let ((), target) = super::tile(ui, 120.0, 80.0, |ui| {
            ui.text("合成图片");
        });
        super::drag_tile(ui, &target, &self.picture, |bytes| {
            stage_image_file_in(bytes, self.dir.path())
        });
        self.clicks += usize::from(target.clicked());
    }
}

#[test]
fn dragging_a_chat_preview_exports_its_encoded_file_without_clicking() {
    let preview: &[u8] = include_bytes!("../../../app/demo/lake.png");
    let mut h = Harness::new(Source {
        picture: Picture {
            preview: Some(preview.into()),
            ..Default::default()
        },
        dir: tempfile::tempdir().unwrap(),
        clicks: 0,
    });
    let rect = h.get(Role::Label, "合成图片").rect();
    let at = (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
    h.press_at(at);
    assert!(h.release_at(at).drag_out.is_none());
    assert_eq!(h.app.clicks, 1);
    assert_eq!(std::fs::read_dir(h.app.dir.path()).unwrap().count(), 0);

    h.press_at(at);
    let moved = (at.0 + 22.0, at.1);
    let drag = h.move_to(moved).drag_out.expect("图片应产生原生拖出载荷");
    let [file] = drag.as_files() else {
        panic!("只应拖出当前单张图片");
    };
    assert!(drag.as_text().is_none());
    assert_eq!(file.extension().and_then(|ext| ext.to_str()), Some("png"));
    assert_eq!(std::fs::read(file).unwrap(), preview);
    h.release_at(moved);
    assert_eq!(h.app.clicks, 1, "拖出不应额外触发看图点击");
}
