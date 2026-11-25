//! Timing of the half-block reduction. Run with
//! `cargo test --test perf -- --ignored --nocapture`.
use image::{DynamicImage, Rgba, RgbaImage};
use rover::ui::dots::Grid;
use std::time::Instant;

fn page(cols: u32, rows: u32) -> DynamicImage {
    let (w, h) = (cols * 8, rows * 16);
    let mut img = RgbaImage::from_pixel(w, h, Rgba([250, 250, 250, 255]));
    for y in 0..h {
        for x in 0..w {
            // Photo-like block in the middle, text-like stripes elsewhere.
            let px = if (w / 3..w / 2).contains(&x) && (h / 4..h / 2).contains(&y) {
                Rgba([
                    (x * 7 % 255) as u8,
                    (y * 3 % 255) as u8,
                    ((x + y) % 255) as u8,
                    255,
                ])
            } else if y % 20 < 3 && x % 50 < 40 {
                Rgba([20, 20, 20, 255])
            } else {
                continue;
            };
            img.put_pixel(x, y, px);
        }
    }
    DynamicImage::ImageRgba8(img)
}

#[test]
#[ignore]
fn band_reduction_time() {
    for (cols, rows) in [(100u32, 90u32), (200, 165), (362, 285)] {
        let image = page(cols, rows);
        let start = Instant::now();
        let grid = Grid::band(&image, cols as u16, [250, 250, 250]);
        println!(
            "{cols}x{rows} cells ({}x{} px): {:?} ({} rows)",
            image.width(),
            image.height(),
            start.elapsed(),
            grid.rows()
        );
    }
}
