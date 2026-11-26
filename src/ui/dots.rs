//! Page drawing for terminals with colour but no graphics protocol.
//!
//! Each cell carries a 2x4 grid of samples. Cells with real detail (text,
//! edges) become Braille dots in two colours, which keeps small letters
//! distinct. Smooth cells (photos, gradients, flat fills) use an upper half
//! block so colour stays continuous.

use crate::render::scene::{Item, Scene};
use image::imageops::FilterType;
use image::{DynamicImage, Rgb, RgbImage};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier};

/// Samples across and down in one cell.
pub const SAMPLES: (u32, u32) = (2, 4);

/// Luminance spread below which a cell is drawn as a half block.
const FLAT: i32 = 20;

/// Luminance spread at or above which thin ink is drawn as Braille dots.
const SHARP: i32 = 170;

static INDEXED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Tell the grid builder whether the terminal shows only the 256-colour palette.
pub fn set_indexed(on: bool) {
    INDEXED.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// The palette colour nearest `c`, as the terminal will show it.
fn snap(c: [i32; 3]) -> [u8; 3] {
    let c = c.map(|v| v.clamp(0, 255) as u8);
    let i = i32::from(super::view::rgb_to_256(c[0], c[1], c[2]));
    if i >= 232 {
        let g = (8 + 10 * (i - 232)) as u8;
        [g; 3]
    } else {
        let i = i - 16;
        let level = |n: i32| if n == 0 { 0 } else { (55 + 40 * n) as u8 };
        [level(i / 36), level(i / 6 % 6), level(i % 6)]
    }
}

/// Share of a cell's palette error handed on; full strength turns grey
/// backgrounds into coloured speckle.
const DIFFUSION: f32 = 0.45;

/// How far a colour may sit from its palette entry and still be drawn flat.
const FLAT_TOLERANCE: i32 = 14;

/// One prepared cell.
#[derive(Clone, Copy, Debug)]
struct Glyph {
    symbol: char,
    fg: [u8; 3],
    bg: [u8; 3],
}

/// A page window already reduced to cells.
#[derive(Debug)]
pub struct Grid {
    width: u16,
    height: u16,
    cells: Vec<Glyph>,
}

impl Grid {
    /// Reduce `image` to a grid of `width` x `height` cells.
    pub fn build(image: &DynamicImage, width: u16, height: u16) -> Self {
        let cell = super::graphics::HALFBLOCK_CELL;
        let exact = image.width() == u32::from(width) * u32::from(cell.0)
            && image.height() == u32::from(height) * u32::from(cell.1);
        let (pixels, fine) = if exact {
            let (coarse, fine) = reduce_exact(image, width, height);
            std::thread::scope(|scope| {
                let coarse = scope.spawn(|| sharpen(&coarse));
                let fine = sharpen(&fine);
                (coarse.join().unwrap_or_default(), fine)
            })
        } else {
            Self::reduce_general(image, width, height)
        };
        Self::from_samples(&pixels, &fine, width, height)
    }

    /// The two sample grids of any image, by resizing it in linear light.
    fn reduce_general(image: &DynamicImage, width: u16, height: u16) -> (RgbImage, RgbImage) {
        let linear = to_linear(image);
        std::thread::scope(|scope| {
            let coarse = scope.spawn(|| {
                image::imageops::unsharpen(
                    &shrink(
                        &linear,
                        u32::from(width) * SAMPLES.0,
                        u32::from(height) * SAMPLES.1,
                    ),
                    1.0,
                    3,
                )
            });
            let fine = image::imageops::unsharpen(
                &shrink(
                    &linear,
                    u32::from(width) * FINE.0,
                    u32::from(height) * FINE.1,
                ),
                1.0,
                3,
            );
            (coarse.join().unwrap_or_default(), fine)
        })
    }

    fn from_samples(pixels: &RgbImage, fine: &RgbImage, width: u16, height: u16) -> Self {
        let (w, h) = (usize::from(width), usize::from(height));
        let indexed = INDEXED.load(std::sync::atomic::Ordering::Relaxed);
        // Cells do not depend on each other until dithering, so shape and
        // colour are chosen across all cores, a band of rows per thread.
        let mut shaped = vec![
            Glyph {
                symbol: ' ',
                fg: [0; 3],
                bg: [0; 3]
            };
            w * h
        ];
        let threads = std::thread::available_parallelism()
            .map_or(4, usize::from)
            .min(16);
        let rows_per = h.div_ceil(threads).max(1);
        std::thread::scope(|scope| {
            for (index, chunk) in shaped.chunks_mut(rows_per * w).enumerate() {
                scope.spawn(move || {
                    for (i, out) in chunk.iter_mut().enumerate() {
                        let (col, row) = (i % w, index * rows_per + i / w);
                        *out = glyph(pixels, fine, col as u32 * SAMPLES.0, row as u32 * SAMPLES.1);
                    }
                });
            }
        });
        let mut cells = Vec::with_capacity(w * h);
        // Colour error handed on to the cells right and below (Floyd-Steinberg),
        // so a smooth ramp dithers between palette colours instead of banding.
        let mut carry = vec![[0f32; 3]; w * (h + 1) + 2];
        for row in 0..h {
            for col in 0..w {
                let mut g = shaped[row * w + col];
                if indexed {
                    let braille = ('\u{2800}'..='\u{28ff}').contains(&g.symbol);
                    let i = row * w + col;
                    let bias = if braille { [0.0; 3] } else { carry[i] };
                    let weight = if g.symbol == '\u{2580}' {
                        0.5
                    } else {
                        shapes()
                            .iter()
                            .find(|s| s.0 == g.symbol)
                            .map_or(0.5, |s| s.1.count_ones() as f32 / 32.0)
                    };
                    let mut err = [0f32; 3];
                    for (colour, share) in [(&mut g.fg, weight), (&mut g.bg, 1.0 - weight)] {
                        // A colour already close to a palette entry stays flat;
                        // dithering it only draws a dotted pattern on page
                        // backgrounds and borders.
                        let plain = snap([0, 1, 2].map(|c| i32::from(colour[c])));
                        if [0, 1, 2].iter().all(|&c| {
                            (i32::from(colour[c]) - i32::from(plain[c])).abs() <= FLAT_TOLERANCE
                        }) {
                            *colour = plain;
                            continue;
                        }
                        let want: [f32; 3] = [0, 1, 2].map(|c| f32::from(colour[c]) + bias[c]);
                        let got = snap(want.map(|v| v.round() as i32));
                        for c in 0..3 {
                            err[c] += (want[c] - f32::from(got[c])) * share;
                        }
                        *colour = got;
                    }
                    if !braille {
                        let mut give = |at: usize, k: f32| {
                            for c in 0..3 {
                                carry[at][c] += err[c] * k * DIFFUSION;
                            }
                        };
                        if col + 1 < w {
                            give(i + 1, 7.0 / 16.0);
                        }
                        if row + 1 < h {
                            if col > 0 {
                                give(i + w - 1, 3.0 / 16.0);
                            }
                            give(i + w, 5.0 / 16.0);
                            if col + 1 < w {
                                give(i + w + 1, 1.0 / 16.0);
                            }
                        }
                    }
                }
                cells.push(g);
            }
        }
        Self {
            width,
            height,
            cells,
        }
    }

    /// Reduce a painted band to cells, `cols` wide. The band is padded with
    /// `bg` to a whole number of cell rows so every row lines up with the page.
    pub fn band(image: &DynamicImage, cols: u16, bg: [u8; 3]) -> Self {
        let cell_h = u32::from(super::graphics::HALFBLOCK_CELL.1);
        let rows = image.height().div_ceil(cell_h).max(1);
        if image.height() == rows * cell_h {
            return Self::build(image, cols, rows as u16);
        }
        let mut padded = image::RgbaImage::from_pixel(
            image.width(),
            rows * cell_h,
            image::Rgba([bg[0], bg[1], bg[2], 255]),
        );
        image::imageops::overlay(&mut padded, &image.to_rgba8(), 0, 0);
        Self::build(&DynamicImage::ImageRgba8(padded), cols, rows as u16)
    }

    /// This grid with the cell rows `from..to` rebuilt from `image`, the same
    /// band after a change confined to those rows. The rows next to them are
    /// redone too, since sharpening carries the change a little way out.
    /// Falls back to a full build when the shape no longer lines up.
    pub fn patch(&self, image: &DynamicImage, cols: u16, bg: [u8; 3], from: u16, to: u16) -> Self {
        let cell_h = u32::from(super::graphics::HALFBLOCK_CELL.1);
        let rows = image.height().div_ceil(cell_h).max(1);
        if self.width != cols || u32::from(self.height) != rows || from >= to || to > self.height {
            return Self::band(image, cols, bg);
        }
        let (from, to) = (from.saturating_sub(1), (to + 1).min(self.height));
        let lo = from.saturating_sub(1);
        let hi = (to + 1).min(self.height);
        let top = u32::from(lo) * cell_h;
        let bottom = (u32::from(hi) * cell_h).min(image.height());
        let strip = Self::band(
            &image.crop_imm(0, top, image.width(), bottom - top),
            cols,
            bg,
        );
        let mut cells = self.cells.clone();
        let w = usize::from(cols);
        for row in from..to {
            let src = usize::from(row - lo) * w;
            let dst = usize::from(row) * w;
            cells[dst..dst + w].copy_from_slice(&strip.cells[src..src + w]);
        }
        Self {
            width: self.width,
            height: self.height,
            cells,
        }
    }

    /// Cells across.
    pub fn width(&self) -> u16 {
        self.width
    }

    /// Cell rows.
    pub fn rows(&self) -> u16 {
        self.height
    }

    /// Whether the grid was built for an area of this size.
    pub fn fits(&self, area: Rect) -> bool {
        self.width == area.width && self.height == area.height
    }

    /// Write the cells into `buffer` at `area`.
    pub fn draw(&self, buffer: &mut Buffer, area: Rect) {
        self.draw_from(buffer, area, 0);
    }

    /// Write the cells from row `first` down into `buffer` at `area`.
    pub fn draw_from(&self, buffer: &mut Buffer, area: Rect, first: u16) {
        let rows = self.height.saturating_sub(first).min(area.height);
        for row in 0..rows {
            for col in 0..self.width.min(area.width) {
                let glyph = self.cells
                    [usize::from(row + first) * usize::from(self.width) + usize::from(col)];
                let mut utf8 = [0u8; 4];
                let cell = &mut buffer[(area.x + col, area.y + row)];
                cell.set_symbol(glyph.symbol.encode_utf8(&mut utf8));
                cell.set_fg(rgb(glyph.fg));
                cell.set_bg(rgb(glyph.bg));
            }
        }
    }
}

/// The image in linear light, so averaging an edge between dark and light keeps
/// its true brightness instead of turning muddy.
/// Both sample grids of a band that is exactly one cell (8x16 px) per cell:
/// the fine grid is a 2x2 average of the pixels and the coarse one a 2x2
/// average of that, all in linear light and across all cores.
fn reduce_exact(image: &DynamicImage, cols: u16, rows: u16) -> (RgbImage, RgbImage) {
    static DECODE: std::sync::OnceLock<[f32; 256]> = std::sync::OnceLock::new();
    static ENCODE: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    let decode = DECODE.get_or_init(|| {
        std::array::from_fn(|i| {
            let c = i as f32 / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        })
    });
    let encode = ENCODE.get_or_init(|| {
        (0..=4095u32)
            .map(|i| {
                let v = i as f32 / 4095.0;
                let c = if v <= 0.003_130_8 {
                    v * 12.92
                } else {
                    1.055 * v.powf(1.0 / 2.4) - 0.055
                };
                (c * 255.0 + 0.5).clamp(0.0, 255.0) as u8
            })
            .collect()
    });
    let rgba;
    let raw: &[u8] = match image.as_rgba8() {
        Some(img) => img.as_raw(),
        None => {
            rgba = image.to_rgba8();
            rgba.as_raw()
        }
    };
    let stride = image.width() as usize * 4;
    let (fw, fh) = (usize::from(cols) * 4, usize::from(rows) * 8);
    let mut fine_lin = vec![[0f32; 3]; fw * fh];
    let threads = std::thread::available_parallelism()
        .map_or(4, usize::from)
        .min(16);
    let band = fh.div_ceil(threads).max(1);
    std::thread::scope(|scope| {
        for (chunk_index, chunk) in fine_lin.chunks_mut(band * fw).enumerate() {
            scope.spawn(move || {
                for (i, out) in chunk.iter_mut().enumerate() {
                    let (fx, fy) = (i % fw, chunk_index * band + i / fw);
                    let top = fy * 2 * stride + fx * 2 * 4;
                    let mut sum = [0f32; 3];
                    for at in [top, top + 4, top + stride, top + stride + 4] {
                        for c in 0..3 {
                            sum[c] += decode[usize::from(raw[at + c])];
                        }
                    }
                    *out = sum.map(|v| v * 0.25);
                }
            });
        }
    });
    let pack = |lin: &[[f32; 3]], w: usize, h: usize| {
        let mut out = RgbImage::new(w as u32, h as u32);
        for (px, v) in out.pixels_mut().zip(lin) {
            px.0 = v.map(|c| encode[(c.clamp(0.0, 1.0) * 4095.0 + 0.5) as usize]);
        }
        out
    };
    let (cw, ch) = (fw / 2, fh / 2);
    let mut coarse_lin = vec![[0f32; 3]; cw * ch];
    for (i, out) in coarse_lin.iter_mut().enumerate() {
        let (cx, cy) = (i % cw, i / cw);
        let at = cy * 2 * fw + cx * 2;
        for c in 0..3 {
            out[c] = (fine_lin[at][c]
                + fine_lin[at + 1][c]
                + fine_lin[at + fw][c]
                + fine_lin[at + fw + 1][c])
                * 0.25;
        }
    }
    (pack(&coarse_lin, cw, ch), pack(&fine_lin, fw, fh))
}

/// Unsharp mask (radius 1, amount 1, ignoring differences under 3 levels),
/// done with a 5-tap blur on all cores. The result matches
/// `image::imageops::unsharpen(img, 1.0, 3)` closely and is several times
/// faster on large bands.
fn sharpen(img: &RgbImage) -> RgbImage {
    const TAPS: [i32; 5] = [14, 62, 104, 62, 14];
    let (w, h) = (img.width() as usize, img.height() as usize);
    if w < 5 || h < 5 {
        return img.clone();
    }
    let src = img.as_raw();
    let threads = std::thread::available_parallelism()
        .map_or(4, usize::from)
        .min(16);
    let rows_per = h.div_ceil(threads).max(1);
    let mut across = vec![0u8; src.len()];
    std::thread::scope(|scope| {
        for (index, chunk) in across.chunks_mut(rows_per * w * 3).enumerate() {
            scope.spawn(move || {
                for (r, line) in chunk.chunks_mut(w * 3).enumerate() {
                    let row = &src[(index * rows_per + r) * w * 3..][..w * 3];
                    for x in 0..w {
                        for c in 0..3 {
                            let mut sum = 0;
                            for (k, t) in TAPS.iter().enumerate() {
                                let at = (x + k).saturating_sub(2).min(w - 1);
                                sum += t * i32::from(row[at * 3 + c]);
                            }
                            line[x * 3 + c] = ((sum + 128) >> 8) as u8;
                        }
                    }
                }
            });
        }
    });
    let across = &across;
    let mut out = vec![0u8; src.len()];
    std::thread::scope(|scope| {
        for (index, chunk) in out.chunks_mut(rows_per * w * 3).enumerate() {
            scope.spawn(move || {
                for (r, line) in chunk.chunks_mut(w * 3).enumerate() {
                    let y = index * rows_per + r;
                    for x in 0..w * 3 {
                        let mut sum = 0;
                        for (k, t) in TAPS.iter().enumerate() {
                            let at = (y + k).saturating_sub(2).min(h - 1);
                            sum += t * i32::from(across[at * w * 3 + x]);
                        }
                        let blur = (sum + 128) >> 8;
                        let orig = i32::from(src[y * w * 3 + x]);
                        let diff = orig - blur;
                        line[x] = if diff.abs() > 3 {
                            (orig + diff).clamp(0, 255) as u8
                        } else {
                            orig as u8
                        };
                    }
                }
            });
        }
    });
    RgbImage::from_raw(w as u32, h as u32, out).unwrap_or_else(|| img.clone())
}

fn to_linear(image: &DynamicImage) -> image::Rgb32FImage {
    static TABLE: std::sync::OnceLock<[f32; 256]> = std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| {
        std::array::from_fn(|i| {
            let c = i as f32 / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        })
    });
    let rgb = image.to_rgb8();
    let mut out = image::Rgb32FImage::new(rgb.width(), rgb.height());
    for (to, from) in out.pixels_mut().zip(rgb.pixels()) {
        to.0 = from.0.map(|c| table[usize::from(c)]);
    }
    out
}

/// Resize a linear-light image and return it as 8-bit sRGB.
fn shrink(linear: &image::Rgb32FImage, width: u32, height: u32) -> RgbImage {
    let mut small = image::imageops::resize(linear, width, height, FilterType::Lanczos3);
    for p in small.pixels_mut() {
        for c in &mut p.0 {
            let v = c.clamp(0.0, 1.0);
            *c = if v <= 0.003_130_8 {
                v * 12.92
            } else {
                1.055 * v.powf(1.0 / 2.4) - 0.055
            };
        }
    }
    DynamicImage::ImageRgb32F(small).to_rgb8()
}

/// Add contrast and colour to a photo colour.
///
/// A terminal shows few colours and few samples, so a flat-looking photo turns
/// to mush. An S-curve on brightness and a lift in saturation keep a subject
/// apart from its background. White and black barely move.
fn enhance(colour: [u8; 3]) -> [u8; 3] {
    let y = (0.299 * f32::from(colour[0])
        + 0.587 * f32::from(colour[1])
        + 0.114 * f32::from(colour[2]))
        / 255.0;
    let curved = y + (y * y * (3.0 - 2.0 * y) - y) * 0.6;
    let shift = (curved - y) * 255.0;
    let y = y * 255.0;
    colour.map(|c| (y + (f32::from(c) - y) * 1.35 + shift).clamp(0.0, 255.0) as u8)
}

/// Write the page's text runs into `buffer` as terminal characters.
///
/// Pixels cannot carry small letters in a terminal, but a cell can hold a real
/// character in the terminal's own font. The page is laid out so one cell is
/// about one letter, and each run is placed at the cell under its first letter.
pub fn overlay_text(buffer: &mut Buffer, area: Rect, scene: &Scene, view_y: f32, vw: f32, vh: f32) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let cw = vw / f32::from(area.width);
    let ch = vh / f32::from(area.height);
    let visible = |rect: &crate::render::scene::Rect| rect.touches_span(view_y, view_y + vh);
    let items: Vec<&Item> = scene
        .items
        .iter()
        .filter(|item| visible(&item.rect()))
        .collect();
    // Only opaque boxes and pictures can hide a run, so a run checks those
    // that cross its own row instead of every item after it. Each row keeps
    // them in paint order.
    let mut covers: Vec<Vec<(usize, &Item)>> = vec![Vec::new(); usize::from(area.height)];
    let last_row = f32::from(area.height) - 1.0;
    for (at, item) in items.iter().enumerate() {
        let rect = match item {
            Item::Box {
                rect, bg: Some(bg), ..
            } if bg[3] >= 240 => rect,
            Item::Image { rect, .. } => rect,
            _ => continue,
        };
        let from = ((rect.y - view_y) / ch).floor().clamp(0.0, last_row) as usize;
        let to = ((rect.y + rect.h - view_y) / ch)
            .floor()
            .clamp(0.0, last_row) as usize;
        for row in &mut covers[from..=to.max(from)] {
            row.push((at, *item));
        }
    }
    // (row, first column, run), in reading order so a run never lands on the
    // letters of the run before it.
    let mut runs: Vec<(u16, u16, &Item)> = Vec::new();
    for (index, item) in items.iter().enumerate() {
        let Item::Text { rect, c, clip, .. } = item else {
            continue;
        };
        if c[3] < 40 {
            continue;
        }
        let (cx, cy) = (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
        if clip.is_some_and(|clip| !clip.contains(cx, cy)) {
            continue;
        }
        let row = ((cy - view_y) / ch).floor();
        if row < 0.0 || row >= f32::from(area.height) {
            continue;
        }
        // Something painted later and opaque over the run hides it.
        let on_row = &covers[row as usize];
        let later = on_row.partition_point(|(at, _)| *at <= index);
        let hidden = on_row[later..].iter().any(|(_, cover)| match cover {
            Item::Box {
                rect,
                bg: Some(bg),
                clip,
                ..
            } => {
                bg[3] >= 240
                    && rect.contains(cx, cy)
                    && clip.is_none_or(|clip| clip.contains(cx, cy))
            }
            Item::Image { rect, .. } => rect.contains(cx, cy),
            _ => false,
        });
        if hidden {
            continue;
        }
        runs.push((row as u16, (rect.x / cw).round().max(0.0) as u16, item));
    }
    runs.sort_by_key(|(row, first, _)| (*row, *first));
    let mut free = vec![0u16; usize::from(area.height)];
    // Per row: where the last run ended on the page, and how much narrower
    // than the page it was drawn. A gap after it shrinks by the same ratio, so
    // a link keeps its place in the sentence instead of drifting far away.
    let mut last: Vec<Option<(f32, f32)>> = vec![None; usize::from(area.height)];
    for (row, natural, item) in runs {
        let Item::Text {
            s,
            c,
            fw,
            deco,
            rect,
            ..
        } = item
        else {
            continue;
        };
        let first = match last[usize::from(row)] {
            Some((right, ratio)) if rect.x - right <= rect.h * 0.6 => {
                let gap = ((rect.x - right) / cw * ratio).round().max(1.0) as u16;
                (free[usize::from(row)] + gap).min(natural.max(free[usize::from(row)]))
            }
            _ => natural.max(free[usize::from(row)]),
        };
        let mut modifier = Modifier::empty();
        if *fw >= 600 {
            modifier |= Modifier::BOLD;
        }
        if *deco == 1 {
            modifier |= Modifier::UNDERLINED;
        }
        let mut col = first;
        for letter in s.chars() {
            if col >= area.width {
                break;
            }
            if !letter.is_whitespace() && !letter.is_control() {
                let cell = &mut buffer[(area.x + col, area.y + row)];
                let behind = paper(cell.symbol(), cell.fg, cell.bg);
                let mut utf8 = [0u8; 4];
                cell.set_symbol(letter.encode_utf8(&mut utf8));
                cell.set_fg(Color::Rgb(c[0], c[1], c[2]));
                cell.set_bg(behind);
                cell.modifier = modifier;
            }
            col += 1;
        }
        free[usize::from(row)] = col;
        let wide = (rect.w / cw).max(1.0);
        last[usize::from(row)] = Some((rect.x + rect.w, ((col - first) as f32 / wide).min(1.0)));
    }
}

/// The background colour of a drawn cell: the paper under Braille dots, or
/// the mean of a half block's two colours.
fn paper(symbol: &str, fg: Color, bg: Color) -> Color {
    let braille = symbol
        .chars()
        .next()
        .is_some_and(|c| ('\u{2800}'..='\u{28ff}').contains(&c));
    match (fg, bg) {
        _ if braille => bg,
        (Color::Rgb(a, b, c), Color::Rgb(d, e, f)) => Color::Rgb(
            ((u16::from(a) + u16::from(d)) / 2) as u8,
            ((u16::from(b) + u16::from(e)) / 2) as u8,
            ((u16::from(c) + u16::from(f)) / 2) as u8,
        ),
        _ => bg,
    }
}

fn rgb(c: [u8; 3]) -> Color {
    Color::Rgb(c[0], c[1], c[2])
}

fn luma(p: &Rgb<u8>) -> i32 {
    (299 * i32::from(p[0]) + 587 * i32::from(p[1]) + 114 * i32::from(p[2])) / 1000
}

fn average(pixels: &[&Rgb<u8>]) -> [u8; 3] {
    let n = pixels.len().max(1) as u32;
    let mut sum = [0u32; 3];
    for p in pixels {
        for (s, v) in sum.iter_mut().zip(p.0) {
            *s += u32::from(v);
        }
    }
    [(sum[0] / n) as u8, (sum[1] / n) as u8, (sum[2] / n) as u8]
}

/// Braille dot bit for the sample at (`col`, `row`) of a cell.
const DOT: [[u32; 2]; 4] = [[0x01, 0x08], [0x02, 0x10], [0x04, 0x20], [0x40, 0x80]];

/// Quadrant block for each mask (bit 1 upper left, 2 upper right, 4 lower
/// left, 8 lower right).
const QUADRANT: [char; 16] = [
    ' ', '▘', '▝', '▀', '▖', '▌', '▞', '▛', '▗', '▚', '▐', '▜', '▄', '▙', '▟', '█',
];

/// Samples across and down in one cell for photo shapes.
const FINE: (u32, u32) = (4, 8);

/// Block shapes a photo cell may take: quadrants, bottom bars of 1/8 to 7/8
/// and left bars of 1/4 and 3/4. Each is a bit mask over the 4x8 samples
/// (bit `row * 4 + col`); the other colour fills the rest.
fn shapes() -> &'static [(char, u32)] {
    static TABLE: std::sync::OnceLock<Vec<(char, u32)>> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let mask = |on: &dyn Fn(u32, u32) -> bool| {
            let mut m = 0u32;
            for row in 0..FINE.1 {
                for col in 0..FINE.0 {
                    if on(row, col) {
                        m |= 1 << (row * FINE.0 + col);
                    }
                }
            }
            m
        };
        let mut table = Vec::new();
        for q in [3usize, 5, 1, 2, 4, 8, 6, 9, 7, 11, 13, 14, 10, 12] {
            let m = mask(&|row, col| {
                let bit = match (row / 4, col / 2) {
                    (0, 0) => 1,
                    (0, _) => 2,
                    (_, 0) => 4,
                    _ => 8,
                };
                q & bit != 0
            });
            table.push((QUADRANT[q], m));
        }
        for (c, k) in [
            '\u{2581}', '\u{2582}', '\u{2583}', '\u{2585}', '\u{2586}', '\u{2587}',
        ]
        .into_iter()
        .zip([1u32, 2, 3, 5, 6, 7])
        {
            table.push((c, mask(&|row, _| row >= 8 - k)));
        }
        table.push(('\u{258e}', mask(&|_, col| col < 1)));
        table.push(('\u{258a}', mask(&|_, col| col < 3)));
        table
    })
}

/// The block shape and two colours that best match a photo cell.
fn photo(fine: &RgbImage, x: u32, y: u32) -> Glyph {
    let mut samples = [[0i64; 3]; 32];
    for row in 0..FINE.1 {
        for col in 0..FINE.0 {
            let p = fine.get_pixel(x + col, y + row);
            samples[(row * FINE.0 + col) as usize] =
                [i64::from(p[0]), i64::from(p[1]), i64::from(p[2])];
        }
    }
    let total: [i64; 3] = (0..3)
        .map(|i| samples.iter().map(|s| s[i]).sum())
        .collect::<Vec<_>>()
        .try_into()
        .unwrap_or([0; 3]);
    let energy: i64 = samples.iter().flatten().map(|v| v * v).sum();
    let mut best = (i64::MAX, ' ', [0u8; 3], [0u8; 3]);
    for &(symbol, mask) in shapes() {
        let (mut on, mut n) = ([0i64; 3], 0i64);
        for (i, s) in samples.iter().enumerate() {
            if mask >> i & 1 == 1 {
                n += 1;
                for c in 0..3 {
                    on[c] += s[c];
                }
            }
        }
        let m = 32 - n;
        if n == 0 || m == 0 {
            continue;
        }
        let off = [total[0] - on[0], total[1] - on[1], total[2] - on[2]];
        // Squared error of two flat colours: energy minus what each side's
        // mean explains.
        let explained: i64 = (0..3)
            .map(|c| on[c] * on[c] / n + off[c] * off[c] / m)
            .sum();
        let error = energy - explained;
        if error < best.0 {
            let mean = |sum: [i64; 3], k: i64| [0, 1, 2].map(|c| (sum[c] / k) as u8);
            best = (error, symbol, mean(on, n), mean(off, m));
        }
    }
    Glyph {
        symbol: best.1,
        fg: enhance(best.2),
        bg: enhance(best.3),
    }
}

fn glyph(pixels: &RgbImage, fine: &RgbImage, x: u32, y: u32) -> Glyph {
    let mut cell: Vec<(&Rgb<u8>, usize, usize)> = Vec::with_capacity(8);
    for row in 0..4usize {
        for col in 0..2usize {
            cell.push((pixels.get_pixel(x + col as u32, y + row as u32), row, col));
        }
    }
    let lumas: Vec<i32> = cell.iter().map(|(p, _, _)| luma(p)).collect();
    let (low, high) = (
        lumas.iter().copied().min().unwrap_or(0),
        lumas.iter().copied().max().unwrap_or(0),
    );
    if high - low < FLAT {
        let top: Vec<&Rgb<u8>> = cell.iter().filter(|c| c.1 < 2).map(|c| c.0).collect();
        let bottom: Vec<&Rgb<u8>> = cell.iter().filter(|c| c.1 >= 2).map(|c| c.0).collect();
        return Glyph {
            symbol: '\u{2580}',
            fg: average(&top),
            bg: average(&bottom),
        };
    }
    let threshold = (low + high) / 2;
    let dark = lumas.iter().filter(|l| **l <= threshold).count();
    // The smaller side is the "ink"; equal sides take the darker one.
    let ink_is_dark = dark <= cell.len() - dark;
    let ink_count = dark.min(cell.len() - dark);
    // Photos and soft edges keep their colour in quadrants; Braille is for
    // sharp, thin ink such as icons and rules.
    if high - low < SHARP || ink_count > 2 {
        return photo(fine, x * 2, y * 2);
    }
    let mut mask = 0u32;
    let (mut ink, mut paper) = (Vec::new(), Vec::new());
    for ((p, row, col), l) in cell.iter().zip(&lumas) {
        if (*l <= threshold) == ink_is_dark {
            mask |= DOT[*row][*col];
            ink.push(*p);
        } else {
            paper.push(*p);
        }
    }
    Glyph {
        symbol: char::from_u32(0x2800 + mask).unwrap_or(' '),
        fg: average(&ink),
        bg: average(&paper),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    fn text_scene(texts: usize, boxes: usize) -> Scene {
        let mut items = Vec::new();
        for i in 0..texts {
            let y = (i % 60) as f32 * 16.0;
            items.push(format!(
                r#"{{"t":"text","x":{},"y":{y},"w":60,"h":16,"s":"word{i}","fs":14,"c":[0,0,0,255]}}"#,
                (i / 60 % 10) as f32 * 80.0
            ));
        }
        for i in 0..boxes {
            let y = (i % 60) as f32 * 16.0;
            items.push(format!(
                r#"{{"t":"box","x":{},"y":{y},"w":4,"h":16,"bg":[255,255,255,255]}}"#,
                900 + i % 40
            ));
        }
        let json = format!(
            r#"{{"width":1000,"height":1000,"items":[{}]}}"#,
            items.join(",")
        );
        serde_json::from_str(&json).expect("scene json")
    }

    #[test]
    fn a_later_opaque_box_hides_text_and_an_earlier_one_does_not() {
        let mut scene = text_scene(0, 0);
        scene.items = serde_json::from_str(
            r#"[{"t":"box","x":0,"y":0,"w":200,"h":16,"bg":[255,255,255,255]},
                {"t":"text","x":0,"y":0,"w":60,"h":16,"s":"seen","fs":14,"c":[0,0,0,255]},
                {"t":"text","x":0,"y":16,"w":60,"h":16,"s":"gone","fs":14,"c":[0,0,0,255]},
                {"t":"box","x":0,"y":16,"w":200,"h":16,"bg":[255,255,255,255]}]"#,
        )
        .expect("items");
        let area = Rect::new(0, 0, 40, 4);
        let mut buffer = Buffer::empty(area);
        overlay_text(&mut buffer, area, &scene, 0.0, 1000.0, 64.0);
        let row = |y: u16| -> String {
            (0..40)
                .map(|x| buffer[(x, y)].symbol().to_string())
                .collect()
        };
        assert!(row(0).contains("seen"), "{}", row(0));
        assert!(!row(1).contains("gone"), "{}", row(1));
    }

    #[test]
    fn text_overlay_stays_fast_on_a_big_page() {
        let scene = text_scene(3000, 3000);
        let area = Rect::new(0, 0, 140, 60);
        let mut buffer = Buffer::empty(area);
        let started = std::time::Instant::now();
        for _ in 0..5 {
            overlay_text(&mut buffer, area, &scene, 0.0, 1000.0, 960.0);
        }
        let each = started.elapsed() / 5;
        assert!(each < std::time::Duration::from_millis(20), "{each:?}");
    }

    #[test]
    fn an_exact_band_keeps_flat_colour_and_edges() {
        // 2 cells wide, 1 tall at 8x16 px: left half dark, right half light.
        let mut img = image::RgbaImage::from_pixel(16, 16, image::Rgba([240, 240, 240, 255]));
        for y in 0..16 {
            for x in 0..8 {
                img.put_pixel(x, y, image::Rgba([20, 20, 20, 255]));
            }
        }
        let grid = Grid::band(&DynamicImage::ImageRgba8(img), 2, [255, 255, 255]);
        assert_eq!((grid.width(), grid.rows()), (2, 1));
        let dark = grid.cells[0];
        let light = grid.cells[1];
        assert!(dark.fg[0] < 40 && dark.bg[0] < 40, "{dark:?}");
        assert!(light.fg[0] > 220 && light.bg[0] > 220, "{light:?}");
    }

    #[test]
    fn a_band_is_padded_to_whole_cell_rows() {
        let image = DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            16,
            40,
            image::Rgba([10, 20, 30, 255]),
        ));
        let grid = Grid::band(&image, 2, [255, 255, 255]);
        assert_eq!((grid.width(), grid.rows()), (2, 3));
    }

    use super::*;
    use image::Rgba;

    #[test]
    fn a_patched_grid_matches_a_full_build() {
        set_indexed(false);
        let mut img = image::RgbaImage::from_fn(32, 96, |x, y| {
            Rgba([
                (x * 7 % 256) as u8,
                (y * 5 % 256) as u8,
                ((x ^ y) * 3 % 256) as u8,
                255,
            ])
        });
        let before = Grid::band(&DynamicImage::ImageRgba8(img.clone()), 4, [255; 3]);
        for y in 32..64 {
            for x in 0..32 {
                img.put_pixel(x, y, Rgba([200, (x * 8) as u8, 30, 255]));
            }
        }
        let img = DynamicImage::ImageRgba8(img);
        let full = Grid::band(&img, 4, [255; 3]);
        let patched = before.patch(&img, 4, [255; 3], 2, 4);
        let key = |g: &Grid| {
            g.cells
                .iter()
                .map(|c| (c.symbol, c.fg, c.bg))
                .collect::<Vec<_>>()
        };
        assert_eq!(key(&patched), key(&full));
    }

    #[test]
    fn flat_colour_is_a_solid_cell() {
        let image = DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            16,
            16,
            Rgba([200, 30, 30, 255]),
        ));
        let grid = Grid::build(&image, 4, 2);
        assert!(
            grid.cells
                .iter()
                .all(|g| g.symbol == '\u{2580}' && g.fg == [200, 30, 30] && g.bg == [200, 30, 30])
        );
    }

    #[test]
    fn a_thin_dark_line_becomes_dots_on_a_light_cell() {
        let mut image = image::RgbaImage::from_pixel(2, 4, Rgba([250, 250, 250, 255]));
        image.put_pixel(0, 1, Rgba([0, 0, 0, 255]));
        image.put_pixel(1, 1, Rgba([0, 0, 0, 255]));
        let grid = Grid::build(&DynamicImage::ImageRgba8(image), 1, 1);
        let g = grid.cells[0];
        // Dots 2 and 5: the second sample row.
        assert_eq!(g.symbol, char::from_u32(0x2800 + 0x02 + 0x10).unwrap());
        assert!(g.fg[0] < 40 && g.bg[0] > 230);
    }
}
