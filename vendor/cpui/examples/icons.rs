//! Every built-in icon in a searchable grid; clicking one copies its name.

#[path = "common/icons.rs"]
mod icons;

use cpui::Options;

fn main() -> Result<(), cpui::Error> {
    let options = Options::new("CPUI Icons").size(880, 640).min_size(360, 320);
    cpui::run(options, icons::Icons::new())
}
