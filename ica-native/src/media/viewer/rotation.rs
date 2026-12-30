//! 仅旋转看图窗的显示像素，不重新解码、也不更改原图。

use cpui::Bitmap;
use image::{ImageBuffer, Rgba, imageops};

#[derive(Default)]
pub struct Rotation {
    turns: u8,
    // 只缓存当前显示的一帧，保留源克隆来防止像素地址被复用。
    frame: Option<(Bitmap, Bitmap)>,
}

impl Rotation {
    pub fn display_size(&self, (w, h): (u32, u32)) -> (u32, u32) {
        if self.turns.is_multiple_of(2) {
            (w, h)
        } else {
            (h, w)
        }
    }

    pub fn turn(&mut self, clockwise: bool) {
        self.turns = (self.turns + if clockwise { 1 } else { 3 }) % 4;
        self.frame = None;
    }

    pub fn display<'a>(&'a mut self, source: &'a Bitmap) -> &'a Bitmap {
        if self.turns == 0 {
            return source;
        }
        if self.frame.as_ref().is_some_and(|(previous, _)| {
            previous.size() == source.size() && std::ptr::eq(previous.rgba(), source.rgba())
        }) {
            return &self.frame.as_ref().unwrap().1;
        }
        self.frame = None;
        let (width, height) = source.size();
        let Some(pixels) = ImageBuffer::<Rgba<u8>, _>::from_raw(width, height, source.rgba())
        else {
            return source;
        };
        let turned = match self.turns {
            1 => imageops::rotate90(&pixels),
            2 => imageops::rotate180(&pixels),
            3 => imageops::rotate270(&pixels),
            _ => unreachable!(),
        };
        let Some(bitmap) = Bitmap::from_rgba(turned.width(), turned.height(), turned.into_raw())
        else {
            return source;
        };
        &self.frame.insert((source.clone(), bitmap)).1
    }
}
