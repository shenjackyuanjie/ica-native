//! Widget gallery in one window.

#[path = "common/gallery.rs"]
mod gallery;

use cpui::{Locale, Options};

fn main() -> Result<(), cpui::Error> {
    let options = Options::new("CPUI Gallery")
        .size(1040, 720)
        .min_size(360, 320)
        .locale(Locale::zh_cn());
    cpui::run(options, gallery::Gallery::new())
}
