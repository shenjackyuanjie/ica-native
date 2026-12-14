//! Paragraphs of styled runs: measuring across runs, the pieces each line draws, mapping between
//! bytes and positions, and drawing.
//!
//! A paragraph's runs lie end to end in `Context::strings` and share one size, so every line has
//! the same height and advance. Lines are broken as plain text is (see [`crate::wrap`]). Each line
//! is then cut into pieces, one per run it crosses and direction it runs in, in visual order:
//! every piece is shaped on its own in its run's font.

use std::ops::Range;

use cpui_render::{Color, Direction, Font, FontSystem, Frame, Rect, Stroke, tab_stop};

use crate::element::Content;
use crate::paint::{Ink, rule};
use crate::wrap::Measure;

/// What a run is, which decides its look; links and tags take input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum RunKind {
    Text,
    /// Monospaced on a tinted background.
    Code,
    /// In the accent color.
    Link,
    /// On a pill kept on one line.
    Tag,
}

/// A run of one style.
#[derive(Debug, Clone)]
pub(crate) struct Run {
    /// Bytes in `Context::strings`.
    pub(crate) text: (u32, u32),
    pub(crate) kind: RunKind,
    /// Set by the application; `None` takes the paragraph's or the kind's.
    pub(crate) weight: Option<cpui_render::FontWeight>,
    pub(crate) italic: Option<bool>,
    pub(crate) mono: bool,
    pub(crate) color: Option<Color>,
    pub(crate) background: Option<Color>,
    pub(crate) underline: bool,
    pub(crate) line_through: bool,
    /// Set by the application; `None` takes the paragraph's.
    pub(crate) tabular_nums: Option<bool>,
    /// Of a link or tag: the pointer over it (0–1), held on it, and its focus ring (0–1).
    pub(crate) hover: f32,
    pub(crate) pressed: bool,
    pub(crate) ring: f32,
    /// Resolved when the paragraph is placed: what is drawn.
    pub(crate) look: Look,
}

/// How a run is drawn, resolved from its settings, the paragraph and the theme.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Look {
    pub(crate) font: Font,
    pub(crate) color: Color,
    pub(crate) background: Option<Color>,
    /// Room on each side of the text, inside the background.
    pub(crate) pad: f32,
    pub(crate) radius: f32,
    /// Strength of the underline, 0–1.
    pub(crate) underline: f32,
    pub(crate) line_through: bool,
}

impl Run {
    pub(crate) fn new(text: (u32, u32), kind: RunKind) -> Run {
        Run {
            text,
            kind,
            weight: None,
            italic: None,
            mono: false,
            color: None,
            background: None,
            underline: false,
            line_through: false,
            tabular_nums: None,
            hover: 0.0,
            pressed: false,
            ring: 0.0,
            look: Look {
                font: Font::ui(0.0),
                color: Color::hex(0),
                background: None,
                pad: 0.0,
                radius: 0.0,
                underline: 0.0,
                line_through: false,
            },
        }
    }
}

/// Room between a link's text and its focus ring.
pub(crate) const RING_GAP: f32 = 2.0;

/// A run's part of a line: shaped and drawn on its own.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Piece {
    /// Bytes in `Context::strings`.
    pub(crate) text: (u32, u32),
    /// Index in `Context::runs`.
    pub(crate) run: u32,
    /// Line within the paragraph.
    pub(crate) row: u32,
    /// Left edge of the text from the paragraph's content left, and its width.
    pub(crate) x: f32,
    pub(crate) w: f32,
    pub(crate) rtl: bool,
    /// Room drawn left and right of the text: a run's padding where it starts or ends here.
    pub(crate) pads: (f32, f32),
}

impl Piece {
    fn dir(&self) -> Direction {
        if self.rtl {
            Direction::Rtl
        } else {
            Direction::Ltr
        }
    }

    /// The text with its padding, from the content left.
    pub(crate) fn span(&self) -> (f32, f32) {
        (self.x - self.pads.0, self.x + self.w + self.pads.1)
    }

    fn range(&self) -> Range<usize> {
        self.text.0 as usize..self.text.1 as usize
    }

    /// For the piece of a tab, as wide as to its stop whatever its font says: where byte `at`
    /// of it is from its left.
    fn tab_x(&self, at: usize) -> f32 {
        if (at == 0) != self.rtl { 0.0 } else { self.w }
    }
}

/// Measures ranges of a paragraph by its runs, for [`crate::wrap`].
pub(crate) struct RunWidths<'r> {
    pub(crate) fonts: &'r FontSystem,
    /// The paragraph's runs, in order and end to end.
    pub(crate) runs: &'r [Run],
    /// Where the measured text starts in `Context::strings`.
    pub(crate) base: u32,
    /// The paragraph's own font, which sets the tab stops.
    pub(crate) font: Font,
}

impl Measure for RunWidths<'_> {
    fn width(&mut self, text: &str, range: Range<usize>) -> f32 {
        let (a, b) = (self.base + range.start as u32, self.base + range.end as u32);
        let first = self.runs.partition_point(|r| r.text.1 <= a);
        let digit = match text[range].contains('\t') {
            true => self.fonts.measure(self.font, "0"),
            false => 0.0,
        };
        let mut w = 0.0;
        for run in self.runs[first..].iter().take_while(|r| r.text.0 < b) {
            let (lo, hi) = (a.max(run.text.0), b.min(run.text.1));
            if lo >= hi {
                continue;
            }
            if lo == run.text.0 {
                w += run.look.pad;
            }
            let piece = (lo - self.base) as usize..(hi - self.base) as usize;
            for (i, between) in text[piece].split('\t').enumerate() {
                if i > 0 {
                    w = tab_stop(w, digit);
                }
                w += self.fonts.measure(run.look.font, between);
            }
            if hi == run.text.1 {
                w += run.look.pad;
            }
        }
        w
    }

    fn glued(&self, at: usize) -> bool {
        let at = self.base + at as u32;
        let i = self.runs.partition_point(|r| r.text.1 <= at);
        (self.runs.get(i)).is_some_and(|r| r.kind == RunKind::Tag && r.text.0 < at)
    }
}

/// Whether `text` has a character that runs right to left, or starts text that does.
fn has_rtl(text: &str) -> bool {
    use unicode_bidi::BidiClass::{AL, AN, R, RLE, RLI, RLO};
    // Every such character is outside ASCII and Latin-1.
    text.bytes().any(|b| b >= 0xD6)
        && text
            .chars()
            .any(|c| matches!(unicode_bidi::bidi_class(c), R | AL | AN | RLE | RLO | RLI))
}

/// Lays out one line of a paragraph and returns its width.
pub(crate) struct Line<'l> {
    pub(crate) fonts: &'l FontSystem,
    pub(crate) strings: &'l str,
    /// The paragraph's runs, in order and end to end.
    pub(crate) runs: &'l [Run],
    /// Index of the first of `runs` in `Context::runs`.
    pub(crate) first_run: u32,
    /// The paragraph's own font, which orders mixed directions.
    pub(crate) font: Font,
}

impl Line<'_> {
    /// Appends the pieces of the line `(a, b)` of `strings`, row `row` of a paragraph running in
    /// `dir`, to `pieces` in visual order, from x 0. `order` is scratch space. Returns the width.
    pub(crate) fn lay_out(
        &self,
        (a, b): (u32, u32),
        dir: Direction,
        row: u32,
        order: &mut Vec<(u32, u32, bool)>,
        pieces: &mut Vec<Piece>,
    ) -> f32 {
        let text = &self.strings[a as usize..b as usize];
        // A tab is placed on its own, at a width of the line's.
        let tab = |at: u32| self.strings.as_bytes()[at as usize] == b'\t';
        order.clear();
        if dir.is_rtl() || has_rtl(text) {
            // The renderer's reordering of the whole line, merged into runs of one direction.
            self.fonts.clusters(self.font, text, dir, |c| {
                let (lo, hi) = (a + c.range.start as u32, a + c.range.end as u32);
                match order.last_mut() {
                    Some(last) if last.2 != c.rtl || tab(lo) || tab(last.0) => {
                        order.push((lo, hi, c.rtl));
                    }
                    Some(last) if c.rtl && hi == last.0 => last.0 = lo,
                    Some(last) if !c.rtl && lo == last.1 => last.1 = hi,
                    _ => order.push((lo, hi, c.rtl)),
                }
            });
        } else {
            let mut from = a;
            for (at, _) in text.match_indices('\t') {
                let at = a + at as u32;
                if from < at {
                    order.push((from, at, false));
                }
                order.push((at, at + 1, false));
                from = at + 1;
            }
            if from < b {
                order.push((from, b, false));
            }
        }
        let digit = match text.contains('\t') {
            true => self.fonts.measure(self.font, "0"),
            false => 0.0,
        };
        let mut x = 0.0;
        for &(lo, hi, rtl) in order.iter() {
            let first = self.runs.partition_point(|r| r.text.1 <= lo);
            let last = self.runs.partition_point(|r| r.text.0 < hi);
            let mut place = |i: usize| {
                let run = &self.runs[i];
                let (from, to) = (lo.max(run.text.0), hi.min(run.text.1));
                if from >= to {
                    return;
                }
                let pad = run.look.pad;
                let (starts, ends) = (from == run.text.0, to == run.text.1);
                let (left, right) = if rtl { (ends, starts) } else { (starts, ends) };
                let pads = (if left { pad } else { 0.0 }, if right { pad } else { 0.0 });
                let s = &self.strings[from as usize..to as usize];
                let w = match tab(from) {
                    true => tab_stop(x + pads.0, digit) - (x + pads.0),
                    false => self.fonts.measure(run.look.font, s),
                };
                pieces.push(Piece {
                    text: (from, to),
                    run: self.first_run + i as u32,
                    row,
                    x: x + pads.0,
                    w,
                    rtl,
                    pads,
                });
                x += pads.0 + w + pads.1;
            };
            if rtl {
                (first..last).rev().for_each(&mut place);
            } else {
                (first..last).for_each(&mut place);
            }
        }
        x
    }
}

/// Returns the top of the first line in the content box `inner`: a single line sits in its
/// middle, as plain text does.
pub(crate) fn first_top(inner: Rect, lines: usize, line: f32) -> f32 {
    match lines {
        0 | 1 => inner.y + (inner.h - line) / 2.0,
        _ => inner.y,
    }
}

/// A laid-out paragraph, for mapping between bytes and window positions.
pub(crate) struct Laid<'c> {
    pub(crate) strings: &'c str,
    /// The paragraph's runs, the first of which is `first_run` in `Context::runs`.
    pub(crate) runs: &'c [Run],
    pub(crate) first_run: u32,
    pub(crate) pieces: &'c [Piece],
    pub(crate) lines: &'c [(u32, u32)],
    /// Start of the paragraph in `strings`.
    pub(crate) start: usize,
    /// Content top left, in window coordinates.
    pub(crate) left: f32,
    pub(crate) top: f32,
    pub(crate) line: f32,
    pub(crate) advance: f32,
}

impl Laid<'_> {
    fn row_pieces(&self, row: usize) -> &[Piece] {
        let row = row as u32;
        let from = self.pieces.partition_point(|p| p.row < row);
        let to = self.pieces.partition_point(|p| p.row <= row);
        &self.pieces[from..to]
    }

    fn font(&self, piece: &Piece) -> Font {
        self.runs[(piece.run - self.first_run) as usize].look.font
    }

    /// Returns the nearest byte position, from the paragraph's start, to the window point.
    pub(crate) fn offset(&self, fonts: &FontSystem, (x, y): (f32, f32)) -> usize {
        let last = self.lines.len().saturating_sub(1);
        // Above the top is the first line.
        let row = (((y - self.top) / self.advance).floor().max(0.0) as usize).min(last);
        let Some(&(a, _)) = self.lines.get(row) else {
            return 0;
        };
        let pieces = self.row_pieces(row);
        let x = x - self.left;
        // The piece under x, else the nearest one.
        let Some(piece) = pieces.iter().find(|p| x < p.span().1).or(pieces.last()) else {
            return a as usize - self.start;
        };
        let s = &self.strings[piece.range()];
        let at = match s {
            "\t" => usize::from((x - piece.x > piece.w / 2.0) != piece.rtl),
            _ => fonts.index_at(self.font(piece), s, piece.dir(), x - piece.x),
        };
        piece.text.0 as usize + at - self.start
    }

    /// Returns the window x, line top and bottom of byte `pos` from the paragraph's start. At a
    /// line break, `end` picks the earlier line.
    pub(crate) fn point(&self, fonts: &FontSystem, pos: usize, end: bool) -> (f32, f32, f32) {
        let at = (self.start + pos) as u32;
        let row = (self.lines.iter())
            .position(|&(_, b)| if end { at <= b } else { at < b })
            .unwrap_or(self.lines.len().saturating_sub(1));
        let y = self.top + row as f32 * self.advance;
        let pieces = self.row_pieces(row);
        let inside = |p: &&Piece| p.text.0 < at && at <= p.text.1;
        let starting = |p: &&Piece| p.text.0 == at;
        let x = match pieces.iter().find(inside).or_else(|| pieces.iter().find(starting)) {
            Some(p) => {
                let s = &self.strings[p.range()];
                let index = (at - p.text.0) as usize;
                p.x + match s {
                    "\t" => p.tab_x(index),
                    _ => fonts.caret_x(self.font(p), s, p.dir(), index),
                }
            }
            None => pieces.first().map_or(0.0, |p| p.span().0),
        };
        (self.left + x, y, y + self.line)
    }
}

/// The parts of a paragraph [`paint`] draws.
pub(crate) struct Paint<'c> {
    pub(crate) theme: &'c Ink,
    pub(crate) strings: &'c str,
    pub(crate) runs: &'c [Run],
    pub(crate) pieces: &'c [Piece],
}

/// Draws a paragraph of runs whose content box is `inner`.
pub(crate) fn paint(
    frame: &mut Frame<'_>,
    p: &Paint<'_>,
    content: &Content,
    inner: Rect,
    clip: Rect,
) {
    let Content::Rich {
        text,
        font,
        color,
        lines,
        selection,
        metrics: lb,
        ellipsis,
        ..
    } = content
    else {
        return;
    };
    let m = frame.metrics(*font);
    let selected = (text.start + selection.start, text.start + selection.end);
    let top = first_top(inner, lines.len(), lb.line);
    let row_top = |row: u32| top + row as f32 * lb.advance;
    let baseline =
        |frame: &Frame<'_>, row: u32| crate::paint::baseline_of(frame, row_top(row), &m, lb.line);
    // Backgrounds and rings of runs cover the glyphs, not the room around them.
    let box_of = |piece: &Piece| {
        let (x0, x1) = piece.span();
        let top = row_top(piece.row) + lb.glyph_top();
        Rect::new(inner.x + x0, top, x1 - x0, lb.glyphs)
    };
    for piece in p.pieces {
        let look = &p.runs[piece.run as usize].look;
        if let Some(bg) = look.background {
            let rect = box_of(piece);
            let r = look.radius.min(rect.h / 2.0);
            // A run broken across lines is square where it breaks.
            let (left, right) = (piece.pads.0 > 0.0, piece.pads.1 > 0.0);
            let (l, rr) = (if left { r } else { 0.0 }, if right { r } else { 0.0 });
            frame.rect_clipped(rect, [l, rr, rr, l], bg, clip);
        }
        let lo = selected.0.max(piece.text.0);
        let hi = selected.1.min(piece.text.1);
        if lo < hi {
            let s = &p.strings[piece.range()];
            let range = (lo - piece.text.0) as usize..(hi - piece.text.0) as usize;
            let (bands, n) = match s {
                "\t" => ([(0.0, piece.w); crate::paint::SPANS], 1),
                _ => crate::paint::spans(frame, look.font, s, piece.dir(), range),
            };
            for &(x1, x2) in &bands[..n] {
                let band = Rect::new(inner.x + piece.x + x1, row_top(piece.row), x2 - x1, lb.line);
                frame.rect_clipped(band, 0.0, p.theme.selection, clip);
            }
        }
    }
    for piece in p.pieces {
        let look = &p.runs[piece.run as usize].look;
        let s = &p.strings[piece.range()];
        let y = baseline(frame, piece.row);
        let x = inner.x + piece.x;
        frame.text_line(look.font, (x, y), s, piece.dir(), look.color, clip);
        let rm = frame.metrics(look.font);
        let thickness = (look.font.size / 14.0).max(1.0);
        let scale = frame.scale();
        if look.underline > 0.0 {
            let under = Rect::new(x, y + (rm.descent * 0.4).max(1.0), piece.w, thickness);
            frame.rect_clipped(
                rule(under, scale),
                0.0,
                look.color.alpha(look.color.a * look.underline),
                clip,
            );
        }
        if look.line_through {
            let mid = y - rm.x_height / 2.0 - thickness / 2.0;
            let through = rule(Rect::new(x, mid, piece.w, thickness), scale);
            frame.rect_clipped(through, 0.0, look.color, clip);
        }
    }
    for piece in p.pieces {
        let run = &p.runs[piece.run as usize];
        if run.ring > 0.0 {
            // A link has no padding of its own: leave a little room beside its text.
            let gap = if run.look.pad > 0.0 { 0.0 } else { RING_GAP };
            let rect = box_of(piece).inset(-gap, 0.0);
            let w = crate::style::FOCUS_RING;
            let ring = p.theme.ring.alpha(p.theme.ring.a * run.ring);
            let radius = run.look.radius.min(rect.h / 2.0) + w / 2.0;
            let path = Stroke::rounded_rect(rect.inset(-w / 2.0, -w / 2.0), radius);
            frame.stroke(&path, w, ring, clip);
        }
    }
    if let Some(x) = *ellipsis {
        let y = baseline(frame, lines.len().saturating_sub(1) as u32);
        frame.text(*font, (inner.x + x, y), crate::wrap::ELLIPSIS, *color, clip);
    }
}

#[cfg(test)]
mod tests;
