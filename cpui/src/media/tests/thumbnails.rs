use super::*;
use std::io::Cursor;

#[test]
fn large_photos_evict_cold_pixels_before_entry_limit_and_release_on_recall() {
    let mut png = Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(480, 480)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let mut cache = Thumbnails::default();
    let last = MAX_BYTES / (480 * 480 * 4);
    let sources: Vec<Arc<[u8]>> = (0..=last)
        .map(|_| Arc::from(png.get_ref().as_slice()))
        .collect();
    for source in &sources {
        cache.get(source).unwrap();
        cache.get(&sources[0]).unwrap();
    }
    let present = |i: usize| {
        cache
            .entries
            .iter()
            .any(|(key, _)| key.ptr_eq(&Arc::downgrade(&sources[i])))
    };
    assert!(present(0) && !present(1) && present(last));
    let pixels: usize = cache
        .entries
        .iter()
        .map(|(_, img)| {
            let (w, h) = img.as_ref().unwrap().size();
            (w * h) as usize
        })
        .sum();
    assert!(pixels * 4 <= MAX_BYTES);
    drop(sources);
    cache.prune();
    assert!(cache.entries.is_empty());
}
