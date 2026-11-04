//! Image decoding for page content.
//!
//! This module does not know which terminal graphics protocol will draw the
//! pixels. It turns JPEG, PNG, GIF, WebP, and SVG bytes into a bitmap and
//! remembers a small cache of those bitmaps.

use image::DynamicImage;
use image::imageops::FilterType;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

/// Largest encoded image Rover will decode.
pub const MAX_BYTES: usize = 3_000_000;
/// Longest edge after decoding an inline image, in pixels.
const MAX_EDGE: u32 = 640;
/// Longest edge for a browser viewport capture.
const VIEWPORT_EDGE: u32 = 1920;
/// Cached bitmaps. Each one is already limited to [`MAX_EDGE`].
const CACHE_CAP: usize = 16;

/// What Rover knows about one image URL.
#[derive(Clone)]
pub enum ImageSlot {
    /// A fetch is in progress.
    Pending,
    /// Pixels are ready to draw.
    Ready(Arc<DynamicImage>),
    /// The image could not be retrieved or decoded.
    Failed(String),
}

/// Recent page images, keyed by the source used in the extracted document.
#[derive(Default)]
pub struct ImageCache {
    order: VecDeque<String>,
    slots: HashMap<String, ImageSlot>,
}

impl ImageCache {
    /// Current slot, if this source has been requested.
    pub fn get(&self, src: &str) -> Option<&ImageSlot> {
        self.slots.get(src)
    }

    /// Remember that a fetch has started.
    pub fn insert_pending(&mut self, src: &str) {
        if self.slots.contains_key(src) {
            return;
        }
        self.insert(src, ImageSlot::Pending);
    }

    /// Store decoded pixels.
    pub fn insert_ready(&mut self, src: &str, image: Arc<DynamicImage>) {
        self.insert(src, ImageSlot::Ready(image));
    }

    /// Record a failure that should not be retried on every redraw.
    pub fn insert_failed(&mut self, src: &str, message: String) {
        self.insert(src, ImageSlot::Failed(message));
    }

    /// Drop a slot so a later page event can try again.
    pub fn remove(&mut self, src: &str) {
        if self.slots.remove(src).is_some() {
            self.order.retain(|item| item != src);
        }
    }

    fn insert(&mut self, src: &str, slot: ImageSlot) {
        if self.slots.contains_key(src) {
            self.slots.insert(src.to_string(), slot);
            return;
        }
        while self.order.len() >= CACHE_CAP {
            if let Some(old) = self.order.pop_front() {
                self.slots.remove(&old);
            }
        }
        self.order.push_back(src.to_string());
        self.slots.insert(src.to_string(), slot);
    }
}

/// One captured browser viewport.
#[derive(Clone, Debug)]
pub struct PageFrame {
    /// Rendered page.
    pub image: Arc<DynamicImage>,
    /// CSS viewport width. Clicks use this, not the bitmap width.
    pub css_width: u32,
    /// CSS viewport height.
    pub css_height: u32,
    /// Changes whenever a new capture replaces the picture.
    pub generation: u64,
}

/// Decode a browser or network payload into a bounded bitmap.
pub fn decode(bytes: &[u8]) -> Result<DynamicImage, String> {
    decode_edge(bytes, MAX_EDGE)
}

/// Decode a viewport screenshot without shrinking it to an inline-image size.
pub fn decode_viewport(bytes: &[u8]) -> Result<DynamicImage, String> {
    decode_edge(bytes, VIEWPORT_EDGE)
}

fn decode_edge(bytes: &[u8], max_edge: u32) -> Result<DynamicImage, String> {
    if bytes.is_empty() {
        return Err("the image was empty".into());
    }
    if bytes.len() > MAX_BYTES.saturating_mul(4) {
        return Err("the image is too large".into());
    }
    if looks_like_svg(bytes) {
        return raster_svg(bytes);
    }
    let image = image::load_from_memory(bytes)
        .map_err(|err| format!("the image could not be decoded: {err}"))?;
    Ok(limit_edge(image, max_edge))
}

/// Raw bytes of a `data:` URL, when `src` is one.
pub fn data_url_bytes(src: &str) -> Option<Vec<u8>> {
    let rest = src.strip_prefix("data:")?;
    let (meta, data) = rest.split_once(',')?;
    let bytes = if meta.contains(";base64") {
        base64::Engine::decode(&base64::engine::general_purpose::STANDARD, data).ok()?
    } else {
        urlencoding::decode(data).ok()?.into_owned().into_bytes()
    };
    if bytes.is_empty() || bytes.len() > MAX_BYTES {
        None
    } else {
        Some(bytes)
    }
}

/// Decode a `data:` URL when the page inlined the image.
pub fn decode_data_url(src: &str) -> Result<DynamicImage, String> {
    let bytes = data_url_bytes(src).ok_or_else(|| "the data URL could not be read".to_string())?;
    decode(&bytes)
}

/// Terminal cells for an image, preserving aspect ratio.
///
/// A terminal cell is about twice as tall as it is wide, so the row count is
/// half of the pixel ratio.
pub fn fit_cells(px_w: u32, px_h: u32, max_cols: usize) -> (u16, u16) {
    let max_cols = max_cols.clamp(4, 72) as u16;
    if px_w == 0 || px_h == 0 {
        return ((max_cols / 2).clamp(8, max_cols), 6);
    }
    let cols = (px_w / 8).clamp(4, u32::from(max_cols)) as u16;
    let rows = (u32::from(cols) * px_h / px_w / 2).clamp(2, 16) as u16;
    (cols, rows)
}

fn limit_edge(image: DynamicImage, max_edge: u32) -> DynamicImage {
    let (width, height) = (image.width(), image.height());
    let edge = width.max(height);
    if edge <= max_edge || edge == 0 {
        return image;
    }
    let width = (u64::from(width) * u64::from(max_edge) / u64::from(edge)) as u32;
    let height = (u64::from(height) * u64::from(max_edge) / u64::from(edge)) as u32;
    image.resize(width.max(1), height.max(1), FilterType::Triangle)
}

fn looks_like_svg(bytes: &[u8]) -> bool {
    let head = bytes.iter().take(256).copied().collect::<Vec<_>>();
    let text = String::from_utf8_lossy(&head).to_ascii_lowercase();
    text.contains("<svg")
}

fn raster_svg(bytes: &[u8]) -> Result<DynamicImage, String> {
    let tree = resvg::usvg::Tree::from_data(bytes, &resvg::usvg::Options::default())
        .map_err(|err| format!("the SVG could not be read: {err}"))?;
    let size = tree.size();
    if size.width() <= 0.0 || size.height() <= 0.0 {
        return Err("the SVG has no size".into());
    }
    let (width, height) = fit_pixels(size.width(), size.height());
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height)
        .ok_or_else(|| "the SVG is too large to rasterize".to_string())?;
    let transform = resvg::tiny_skia::Transform::from_scale(
        width as f32 / size.width(),
        height as f32 / size.height(),
    );
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    let buffer = image::RgbaImage::from_raw(width, height, pixmap.take())
        .ok_or_else(|| "the SVG pixels were incomplete".to_string())?;
    Ok(DynamicImage::ImageRgba8(buffer))
}

fn fit_pixels(width: f32, height: f32) -> (u32, u32) {
    let edge = width.max(height).max(1.0);
    let scale = if edge > MAX_EDGE as f32 {
        MAX_EDGE as f32 / edge
    } else {
        1.0
    };
    (
        (width * scale).round().clamp(1.0, MAX_EDGE as f32) as u32,
        (height * scale).round().clamp(1.0, MAX_EDGE as f32) as u32,
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgba};

    fn png(width: u32, height: u32, pixel: Rgba<u8>) -> Vec<u8> {
        let image: ImageBuffer<Rgba<u8>, Vec<u8>> = ImageBuffer::from_pixel(width, height, pixel);
        let mut bytes = Vec::new();
        image
            .write_with_encoder(image::codecs::png::PngEncoder::new(&mut bytes))
            .unwrap();
        bytes
    }

    #[test]
    fn decodes_png_and_limits_large_images() {
        let image = decode(&png(2000, 1000, Rgba([10, 20, 30, 255]))).unwrap();
        assert!(image.width() <= MAX_EDGE);
        assert!(image.height() <= MAX_EDGE);
        let viewport = decode_viewport(&png(80, 40, Rgba([255, 0, 0, 255]))).unwrap();
        assert_eq!((viewport.width(), viewport.height()), (80, 40));
        assert!(image.width() > image.height());
    }

    #[test]
    fn decodes_transparent_gif_and_jpeg() {
        let rgba = ImageBuffer::from_pixel(4, 4, Rgba([1, 2, 3, 0]));
        let mut gif = Vec::new();
        image::codecs::gif::GifEncoder::new(&mut gif)
            .encode(rgba.as_raw(), 4, 4, image::ExtendedColorType::Rgba8)
            .unwrap();
        let decoded = decode(&gif).unwrap();
        assert_eq!(decoded.width(), 4);

        let mut jpeg = Vec::new();
        image::RgbImage::from_pixel(8, 6, image::Rgb([40, 50, 60]))
            .write_with_encoder(image::codecs::jpeg::JpegEncoder::new(&mut jpeg))
            .unwrap();
        assert_eq!(decode(&jpeg).unwrap().height(), 6);
    }

    #[test]
    fn decodes_webp() {
        let bytes = base64::Engine::decode(
            &base64::engine::general_purpose::STANDARD,
            "UklGRiQAAABXRUJQVlA4IBgAAAAwAQCdASoBAAEAAwA0JaQAA3AA/vuUAAA=",
        )
        .unwrap();
        let image = decode(&bytes).unwrap();
        assert_eq!(image.width(), 1);
        assert_eq!(image.height(), 1);
    }

    #[test]
    fn decodes_svg_and_rejects_garbage() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><rect width="20" height="10" fill="black"/></svg>"#;
        let image = decode(svg).unwrap();
        assert_eq!((image.width(), image.height()), (20, 10));
        assert!(decode(b"this is not an image").is_err());
        assert!(decode(&[]).is_err());
    }

    #[test]
    fn fit_cells_keeps_a_wide_image_short() {
        let (cols, rows) = fit_cells(800, 200, 60);
        assert!(cols > rows);
        assert!(rows >= 2);
    }

    #[test]
    fn cache_drops_the_oldest_image() {
        let mut cache = ImageCache::default();
        for index in 0..CACHE_CAP + 2 {
            cache.insert_failed(&format!("https://example.com/{index}"), "missing".into());
        }
        assert!(cache.get("https://example.com/0").is_none());
        assert!(
            cache
                .get(&format!("https://example.com/{}", CACHE_CAP + 1))
                .is_some()
        );
    }
}
