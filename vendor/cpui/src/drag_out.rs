//! Dragging text or files out of the window to another program.

use std::path::PathBuf;

/// What a drag out of the window carries to the program it is dropped on: text, files or both.
///
/// Give it to [`Ui::drag_out`](crate::Ui::drag_out).
///
/// # Examples
///
/// ```
/// use cpui::DragOut;
///
/// let text = DragOut::text("https://example.com");
/// let files = DragOut::files(["/tmp/a.txt", "/tmp/b.txt"]);
/// assert_eq!(text.label(), "https://example.com");
/// assert_eq!(files.label(), "2 files");
/// ```
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DragOut {
    pub(crate) text: Option<String>,
    pub(crate) files: Vec<PathBuf>,
}

impl DragOut {
    /// A drag of text, such as a selection or a link.
    pub fn text(text: impl Into<String>) -> DragOut {
        DragOut {
            text: Some(text.into()),
            files: Vec::new(),
        }
    }

    /// A drag of files, by their paths.
    pub fn files<P: Into<PathBuf>>(paths: impl IntoIterator<Item = P>) -> DragOut {
        DragOut {
            text: None,
            files: paths.into_iter().map(Into::into).collect(),
        }
    }

    /// The text dragged.
    pub fn as_text(&self) -> Option<&str> {
        self.text.as_deref()
    }

    /// The files dragged.
    pub fn as_files(&self) -> &[PathBuf] {
        &self.files
    }

    /// Whether the drag carries nothing, which no program could take.
    pub fn is_empty(&self) -> bool {
        self.files.is_empty() && self.text.as_deref().is_none_or(str::is_empty)
    }

    /// A line that says what is dragged, shown beside the pointer: the name of the file, how many
    /// files, or the first line of the text.
    pub fn label(&self) -> String {
        match (self.files.as_slice(), &self.text) {
            ([file], _) => file.file_name().map_or_else(
                || file.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            ),
            ([], Some(text)) => text
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .unwrap_or_default()
                .to_owned(),
            (files, _) => format!("{} files", files.len()),
        }
    }
}

/// How a drag out of the window ended, from [`Ui::drag_out`](crate::Ui::drag_out).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum DragEnd {
    /// A program took a copy of what was dragged.
    Dropped,
    /// It was released where nothing takes it, or cancelled.
    Cancelled,
}

/// A small picture shown beside the pointer while a drag out of the window is on, drawn by the
/// window's own renderer so that it looks as the app does.
#[cfg(any(windows, target_os = "macos"))]
pub(crate) struct DragImage {
    /// Physical pixels.
    pub(crate) width: u32,
    pub(crate) height: u32,
    /// The scale of the window it was drawn for.
    #[cfg_attr(
        windows,
        allow(dead_code, reason = "Windows takes the size in physical pixels")
    )]
    pub(crate) scale: f32,
    /// Row by row, premultiplied by alpha, as `0xAARRGGBB`.
    pub(crate) pixels: Vec<u32>,
}

/// The widest the picture is, in logical pixels.
#[cfg(any(windows, target_os = "macos"))]
const IMAGE_MAX_WIDTH: f32 = 260.0;

#[cfg(target_os = "macos")]
impl DragImage {
    /// The size in logical pixels of the window it was drawn for.
    pub(crate) fn logical_size(&self) -> (f64, f64) {
        let scale = f64::from(self.scale);
        (
            f64::from(self.width) / scale,
            f64::from(self.height) / scale,
        )
    }
}

/// What draws the picture: a panel, as a popover is, holding the label.
#[cfg(any(windows, target_os = "macos"))]
struct Chip {
    label: String,
    rect: crate::Rect,
}

#[cfg(any(windows, target_os = "macos"))]
impl crate::App for Chip {
    fn ui(&mut self, ui: &mut crate::Ui<'_>) {
        let theme = ui.theme();
        let style = crate::Style::row()
            .px(theme.spacing * 1.5)
            .py(theme.spacing)
            .max_w(IMAGE_MAX_WIDTH)
            .bg(theme.surface)
            .border(1, theme.border)
            .rounded(theme.radius_lg);
        let ((), chip) = ui.container(style).children_with_response(|ui| {
            ui.text(&self.label).truncate();
        });
        self.rect = chip.rect();
    }
}

/// Draws `label` as a picture to show beside the pointer, with the app's theme and fonts, at the
/// window's `scale` and the app's `zoom`. `None` if nothing could be drawn: the drag goes on without it.
#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn drag_image(
    label: &str,
    theme: crate::Theme,
    fonts: &crate::FontSet,
    scale: f32,
    zoom: f32,
) -> Option<DragImage> {
    use crate::{Context, Offscreen};
    let drawn_at = scale * zoom;
    let mut target = Offscreen::with_fonts(IMAGE_MAX_WIDTH + 8.0, 64.0, drawn_at, fonts)
        .ok()?
        .transparent(true);
    let mut ctx = Context::new(theme);
    let mut chip = Chip {
        label: label.to_owned(),
        rect: crate::Rect::default(),
    };
    // The first frame places the panel, the second draws it where it is.
    ctx.frame(&mut target, &mut chip);
    ctx.frame(&mut target, &mut chip);
    let snapshot = target.snapshot();
    let width = ((chip.rect.right() * drawn_at).ceil() as u32).min(snapshot.width);
    let height = ((chip.rect.bottom() * drawn_at).ceil() as u32).min(snapshot.height);
    if width == 0 || height == 0 {
        return None;
    }
    let mut pixels = Vec::with_capacity((width * height) as usize);
    for y in 0..height {
        let row = (y * snapshot.width) as usize;
        pixels.extend_from_slice(&snapshot.pixels[row..row + width as usize]);
    }
    Some(DragImage {
        width,
        height,
        scale,
        pixels,
    })
}

#[cfg(all(test, any(windows, target_os = "macos")))]
mod tests {
    use super::*;
    use crate::{FontSet, Theme};

    #[test]
    fn the_picture_is_a_panel_that_fits_its_label_up_to_a_limit() {
        let draw = |label: &str| drag_image(label, Theme::light(), &FontSet::default(), 2.0, 1.0);
        let (short, long) = (
            draw("a.txt").expect("drawn"),
            draw(&"w".repeat(200)).expect("drawn"),
        );
        assert!(short.width < long.width, "a longer label is wider");
        assert!(
            long.width as f32 <= IMAGE_MAX_WIDTH * 2.0,
            "up to the limit"
        );
        assert_eq!(short.pixels.len(), (short.width * short.height) as usize);
        // Rounded corners are clear and the panel is opaque inside.
        assert_eq!(short.pixels[0] >> 24, 0);
        let middle = short.pixels[(short.height / 2 * short.width) as usize + 2];
        assert_eq!(middle >> 24, 0xff);
    }
}
