use std::collections::HashMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use base64::Engine as _;
use rusty_style::ObjectFit;
use tiny_skia::{ColorU8, Pixmap};

const DATA_URL_PNG_PREFIX: &str = "data:image/png;base64,";
const MAX_CACHE_ENTRIES: usize = 256;

fn cache() -> &'static Mutex<HashMap<String, Option<Arc<Pixmap>>>> {
    static IMAGE_CACHE: OnceLock<Mutex<HashMap<String, Option<Arc<Pixmap>>>>> = OnceLock::new();
    IMAGE_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Load and decode a PNG image from a `data:image/png;base64,...` URL or filesystem path.
///
/// Decoded images are stored as premultiplied RGBA [`tiny_skia::Pixmap`]s in a bounded
/// process-wide cache (including negative cache entries for failed loads).
pub fn load_image(src: &str) -> Option<Arc<Pixmap>> {
    let key = src.trim();
    if key.is_empty() {
        return None;
    }

    if let Some(cached) = cache().lock().expect("image cache mutex poisoned").get(key) {
        return cached.clone();
    }

    let decoded = decode_image_source(key).map(Arc::new);

    let mut guard = cache().lock().expect("image cache mutex poisoned");
    if guard.len() >= MAX_CACHE_ENTRIES
        && !guard.contains_key(key)
        && let Some(evict_key) = guard.keys().next().cloned()
    {
        guard.remove(&evict_key);
    }
    guard.insert(key.to_string(), decoded.clone());
    decoded
}

fn decode_image_source(src: &str) -> Option<Pixmap> {
    let bytes = if let Some(b64) = src.strip_prefix(DATA_URL_PNG_PREFIX) {
        let cleaned: Vec<u8> = b64.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
        base64::engine::general_purpose::STANDARD
            .decode(cleaned)
            .ok()?
    } else if src.starts_with("data:") {
        return None;
    } else {
        read_image_bytes(src)?
    };

    decode_png_bytes(&bytes)
}

fn read_image_bytes(src: &str) -> Option<Vec<u8>> {
    let path = Path::new(src);
    if let Ok(bytes) = std::fs::read(path) {
        return Some(bytes);
    }

    if path.is_relative() {
        if let Ok(cwd) = std::env::current_dir()
            && let Ok(bytes) = std::fs::read(cwd.join(path))
        {
            return Some(bytes);
        }
        if let Ok(exe) = std::env::current_exe()
            && let Some(parent) = exe.parent()
        {
            let candidate: PathBuf = parent.join(path);
            if let Ok(bytes) = std::fs::read(candidate) {
                return Some(bytes);
            }
        }
    }

    None
}

fn decode_png_bytes(bytes: &[u8]) -> Option<Pixmap> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    if info.width == 0 || info.height == 0 {
        return None;
    }

    let mut pixmap = Pixmap::new(info.width, info.height)?;
    let src = &buf[..info.buffer_size()];
    let dst = pixmap.pixels_mut();
    let expected_pixels = (info.width as usize).checked_mul(info.height as usize)?;

    match info.color_type {
        png::ColorType::Rgba => {
            if src.len() < expected_pixels.checked_mul(4)? {
                return None;
            }
            for (px, &[r, g, b, a]) in dst.iter_mut().zip(src.as_chunks::<4>().0) {
                *px = ColorU8::from_rgba(r, g, b, a).premultiply();
            }
        }
        png::ColorType::Rgb => {
            if src.len() < expected_pixels.checked_mul(3)? {
                return None;
            }
            for (px, &[r, g, b]) in dst.iter_mut().zip(src.as_chunks::<3>().0) {
                *px = ColorU8::from_rgba(r, g, b, 255).premultiply();
            }
        }
        png::ColorType::GrayscaleAlpha => {
            if src.len() < expected_pixels.checked_mul(2)? {
                return None;
            }
            for (px, &[v, a]) in dst.iter_mut().zip(src.as_chunks::<2>().0) {
                *px = ColorU8::from_rgba(v, v, v, a).premultiply();
            }
        }
        png::ColorType::Grayscale => {
            if src.len() < expected_pixels {
                return None;
            }
            for (px, &v) in dst.iter_mut().zip(src.iter()) {
                *px = ColorU8::from_rgba(v, v, v, 255).premultiply();
            }
        }
        png::ColorType::Indexed => return None,
    }

    Some(pixmap)
}

/// Compute the destination rectangle `(dst_x, dst_y, dst_w, dst_h)` for an image of size
/// `(img_w, img_h)` rendered into `(box_x, box_y, box_w, box_h)` using CSS `object-fit`.
pub fn compute_object_fit_rects(
    img_w: f32,
    img_h: f32,
    box_x: f32,
    box_y: f32,
    box_w: f32,
    box_h: f32,
    fit: ObjectFit,
) -> (f32, f32, f32, f32) {
    if img_w <= 0.0 || img_h <= 0.0 || box_w <= 0.0 || box_h <= 0.0 {
        return (box_x, box_y, 0.0, 0.0);
    }

    match fit {
        ObjectFit::Fill => (box_x, box_y, box_w, box_h),
        ObjectFit::Contain => {
            let scale = (box_w / img_w).min(box_h / img_h);
            let dw = img_w * scale;
            let dh = img_h * scale;
            (
                box_x + (box_w - dw) * 0.5,
                box_y + (box_h - dh) * 0.5,
                dw,
                dh,
            )
        }
        ObjectFit::Cover => {
            let scale = (box_w / img_w).max(box_h / img_h);
            let dw = img_w * scale;
            let dh = img_h * scale;
            (
                box_x + (box_w - dw) * 0.5,
                box_y + (box_h - dh) * 0.5,
                dw,
                dh,
            )
        }
        ObjectFit::None => (
            box_x + (box_w - img_w) * 0.5,
            box_y + (box_h - img_h) * 0.5,
            img_w,
            img_h,
        ),
        ObjectFit::ScaleDown => {
            let scale = (box_w / img_w).min(box_h / img_h).min(1.0);
            let dw = img_w * scale;
            let dh = img_h * scale;
            (
                box_x + (box_w - dw) * 0.5,
                box_y + (box_h - dh) * 0.5,
                dw,
                dh,
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_png(w: u32, h: u32, color_type: png::ColorType, data: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut bytes, w, h);
            encoder.set_color(color_type);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().expect("png header");
            writer.write_image_data(data).expect("png data");
        }
        bytes
    }

    fn data_url(bytes: &[u8]) -> String {
        format!(
            "{DATA_URL_PNG_PREFIX}{}",
            base64::engine::general_purpose::STANDARD.encode(bytes)
        )
    }

    fn assert_rect_close(actual: (f32, f32, f32, f32), expected: (f32, f32, f32, f32)) {
        assert!(
            (actual.0 - expected.0).abs() < 1e-3,
            "{actual:?} != {expected:?}"
        );
        assert!(
            (actual.1 - expected.1).abs() < 1e-3,
            "{actual:?} != {expected:?}"
        );
        assert!(
            (actual.2 - expected.2).abs() < 1e-3,
            "{actual:?} != {expected:?}"
        );
        assert!(
            (actual.3 - expected.3).abs() < 1e-3,
            "{actual:?} != {expected:?}"
        );
    }

    #[test]
    fn load_image_decodes_rgba_data_url_with_premultiplication() {
        let pixels = [
            255, 0, 0, 255, // opaque red
            200, 100, 0, 128, // ~50% alpha orange -> premultiplied
        ];
        let png_bytes = encode_png(2, 1, png::ColorType::Rgba, &pixels);
        let url = data_url(&png_bytes);

        let pixmap = load_image(&url).expect("should decode RGBA PNG data URL");
        assert_eq!(pixmap.width(), 2);
        assert_eq!(pixmap.height(), 1);

        let p0 = pixmap.pixel(0, 0).unwrap();
        assert_eq!(
            (p0.red(), p0.green(), p0.blue(), p0.alpha()),
            (255, 0, 0, 255)
        );

        let expected_p1 = ColorU8::from_rgba(200, 100, 0, 128).premultiply();
        let p1 = pixmap.pixel(1, 0).unwrap();
        assert_eq!(
            (p1.red(), p1.green(), p1.blue(), p1.alpha()),
            (
                expected_p1.red(),
                expected_p1.green(),
                expected_p1.blue(),
                expected_p1.alpha()
            )
        );
        // Subsequent call hits the cache and returns the same allocation.
        let cached = load_image(&url).expect("cached lookup");
        assert!(Arc::ptr_eq(&pixmap, &cached));
    }

    #[test]
    fn load_image_decodes_rgb_grayscale_indexed_and_file_paths() {
        let rgb = encode_png(1, 1, png::ColorType::Rgb, &[12, 34, 56]);
        let rgb_pm = load_image(&data_url(&rgb)).expect("rgb decode");
        let p = rgb_pm.pixel(0, 0).unwrap();
        assert_eq!((p.red(), p.green(), p.blue(), p.alpha()), (12, 34, 56, 255));

        let gray = encode_png(1, 1, png::ColorType::Grayscale, &[90]);
        let gray_pm = load_image(&data_url(&gray)).expect("grayscale decode");
        let gp = gray_pm.pixel(0, 0).unwrap();
        assert_eq!(
            (gp.red(), gp.green(), gp.blue(), gp.alpha()),
            (90, 90, 90, 255)
        );

        let ga = encode_png(1, 1, png::ColorType::GrayscaleAlpha, &[200, 128]);
        let ga_pm = load_image(&data_url(&ga)).expect("grayscale alpha decode");
        let gap = ga_pm.pixel(0, 0).unwrap();
        let exp_ga = ColorU8::from_rgba(200, 200, 200, 128).premultiply();
        assert_eq!(gap.red(), exp_ga.red());
        assert_eq!(gap.alpha(), exp_ga.alpha());

        // Indexed PNG with palette
        let mut indexed_bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut indexed_bytes, 1, 1);
            encoder.set_color(png::ColorType::Indexed);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.set_palette(vec![20, 40, 60, 255, 0, 128]);
            let mut writer = encoder.write_header().expect("indexed header");
            writer.write_image_data(&[1]).expect("indexed data");
        }
        let idx_pm = load_image(&data_url(&indexed_bytes)).expect("indexed decode");
        let ip = idx_pm.pixel(0, 0).unwrap();
        assert_eq!(
            (ip.red(), ip.green(), ip.blue(), ip.alpha()),
            (255, 0, 128, 255)
        );

        // File path decode
        let path =
            std::env::temp_dir().join(format!("rusty_image_cache_test_{}.png", std::process::id()));
        std::fs::write(&path, &rgb).expect("write temp png");
        let file_pm = load_image(&path.to_string_lossy()).expect("file decode");
        let _ = std::fs::remove_file(&path);
        assert_eq!((file_pm.width(), file_pm.height()), (1, 1));

        assert!(load_image("data:image/png;base64,not-valid-base64!!!").is_none());
        assert!(load_image("data:image/jpeg;base64,AAAA").is_none());
        assert!(load_image("/nonexistent/rusty_missing_image_12345.png").is_none());
    }

    #[test]
    fn compute_object_fit_rects_covers_all_modes() {
        // 200x100 image inside 100x100 box at (10, 20)
        assert_rect_close(
            compute_object_fit_rects(200.0, 100.0, 10.0, 20.0, 100.0, 100.0, ObjectFit::Fill),
            (10.0, 20.0, 100.0, 100.0),
        );
        assert_rect_close(
            compute_object_fit_rects(200.0, 100.0, 10.0, 20.0, 100.0, 100.0, ObjectFit::Contain),
            (10.0, 45.0, 100.0, 50.0),
        );
        assert_rect_close(
            compute_object_fit_rects(200.0, 100.0, 10.0, 20.0, 100.0, 100.0, ObjectFit::Cover),
            (-40.0, 20.0, 200.0, 100.0),
        );
        assert_rect_close(
            compute_object_fit_rects(200.0, 100.0, 10.0, 20.0, 100.0, 100.0, ObjectFit::None),
            (-40.0, 20.0, 200.0, 100.0),
        );
        // ScaleDown shrinks larger images (matches Contain)
        assert_rect_close(
            compute_object_fit_rects(200.0, 100.0, 10.0, 20.0, 100.0, 100.0, ObjectFit::ScaleDown),
            (10.0, 45.0, 100.0, 50.0),
        );
        // ScaleDown does not upscale smaller images (matches None)
        assert_rect_close(
            compute_object_fit_rects(40.0, 20.0, 10.0, 20.0, 100.0, 100.0, ObjectFit::ScaleDown),
            (40.0, 60.0, 40.0, 20.0),
        );
        // Zero dimensions guard
        assert_rect_close(
            compute_object_fit_rects(0.0, 10.0, 5.0, 6.0, 100.0, 100.0, ObjectFit::Contain),
            (5.0, 6.0, 0.0, 0.0),
        );
    }
}
