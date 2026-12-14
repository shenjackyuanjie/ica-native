//! Widget catalog, one widget per row.

#[path = "common/catalog.rs"]
mod catalog;

use cpui::{Locale, Options};

fn main() -> Result<(), cpui::Error> {
    let options = Options::new("CPUI Catalog")
        .size(900, 760)
        .min_size(480, 320)
        .locale(Locale::zh_cn());
    cpui::run(options, catalog::Catalog::new())
}
