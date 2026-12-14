//! The picture the examples show as an image.

use cpui::Bitmap;

/// A small landscape: a sky, a sun and two ranges of hills, drawn at twice the
/// size it is shown at so that it stays sharp on dense displays.
pub fn landscape() -> Bitmap {
    let (w, h) = (480u32, 320u32);
    let mix = |a: [f32; 3], b: [f32; 3], t: f32| [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t);
    // How much of a pixel `distance` pixels inside an edge is covered.
    let cover = |distance: f32| (distance + 0.5).clamp(0.0, 1.0);
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            // Both in units of the height, so that the sun is round.
            let (u, v) = (x as f32 / h as f32, y as f32 / h as f32);
            let mut color = mix([201.0, 214.0, 234.0], [247.0, 232.0, 216.0], v);
            let sun = 0.13 - ((u - 1.02).powi(2) + (v - 0.44).powi(2)).sqrt();
            color = mix(color, [244.0, 190.0, 138.0], cover(sun * h as f32));
            let far = 0.62 + 0.06 * (u * 5.0 + 1.0).sin() + 0.02 * (u * 11.0).sin();
            color = mix(color, [143.0, 163.0, 191.0], cover((v - far) * h as f32));
            let near = 0.80 + 0.07 * (u * 3.2 + 4.0).sin();
            color = mix(color, [68.0, 84.0, 106.0], cover((v - near) * h as f32));
            rgba.extend([color[0] as u8, color[1] as u8, color[2] as u8, 255]);
        }
    }
    Bitmap::from_rgba(w, h, rgba).expect("size matches the data")
}
