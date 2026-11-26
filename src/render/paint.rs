//! Paints a [`Scene`] into pixels with Rover's own code.
//!
//! The scene becomes an SVG document that `resvg` draws, using fonts installed
//! on this computer. Only the band of the page near the viewport is painted.

use super::scene::{Effect, Gradient, Item, Rect, Rgba, Scene, Shadow, Stop};
use base64::Engine;
use image::{DynamicImage, RgbaImage};
use resvg::usvg::{self, fontdb};
use std::collections::HashMap;
use std::fmt::Write;
use std::sync::{Arc, OnceLock};

/// Largest band bitmap edge in pixels.
const MAX_EDGE: u32 = 6000;

/// A painted slice of the page.
#[derive(Debug, Clone)]
pub struct Band {
    /// Top of the band in CSS pixels.
    pub top: f32,
    /// Height of the band in CSS pixels.
    pub height: f32,
    /// Device pixels per CSS pixel.
    pub scale: f32,
    /// The pixels.
    pub image: Arc<DynamicImage>,
}

/// What to paint.
pub struct BandRequest {
    /// The page.
    pub scene: Arc<Scene>,
    /// Decoded images by source.
    pub images: HashMap<String, Arc<DynamicImage>>,
    /// Top of the band in CSS pixels.
    pub top: f32,
    /// Height of the band in CSS pixels.
    pub height: f32,
    /// Device pixels per CSS pixel.
    pub scale: f32,
    /// System fonts plus the page's web fonts. `None` uses system fonts only.
    pub fonts: Option<Arc<fontdb::Database>>,
}

/// The fonts every page starts from.
pub fn system_fonts() -> Arc<fontdb::Database> {
    options().fontdb.clone()
}

fn options() -> &'static usvg::Options<'static> {
    static OPTIONS: OnceLock<usvg::Options<'static>> = OnceLock::new();
    OPTIONS.get_or_init(|| {
        let mut options = usvg::Options::default();
        let db = options.fontdb_mut();
        db.load_system_fonts();
        for (generic, names) in [
            (
                "sans",
                &[
                    "Helvetica Neue",
                    "Helvetica",
                    "Arial",
                    "Segoe UI",
                    "DejaVu Sans",
                    "Liberation Sans",
                    "Noto Sans",
                ][..],
            ),
            (
                "serif",
                &[
                    "Times New Roman",
                    "Times",
                    "Georgia",
                    "DejaVu Serif",
                    "Liberation Serif",
                    "Noto Serif",
                ][..],
            ),
            (
                "mono",
                &[
                    "Menlo",
                    "Monaco",
                    "Consolas",
                    "DejaVu Sans Mono",
                    "Liberation Mono",
                    "Noto Sans Mono",
                ][..],
            ),
        ] {
            let found = names.iter().find(|name| {
                db.faces()
                    .any(|face| face.families.iter().any(|(family, _)| family == *name))
            });
            if let Some(name) = found {
                match generic {
                    "sans" => {
                        db.set_sans_serif_family(*name);
                    }
                    "serif" => {
                        db.set_serif_family(*name);
                    }
                    _ => {
                        db.set_monospace_family(*name);
                    }
                }
            }
        }
        options.font_family = "Helvetica Neue".into();
        options
    })
}

/// Paint one band of the page.
pub fn paint_band(request: &BandRequest) -> Result<Band, String> {
    paint_region(request, 0.0, request.scene.width, &|_| true, true)
}

/// Paint one band, but only the page columns `left..left + width`.
fn paint_region(
    request: &BandRequest,
    left: f32,
    width: f32,
    keep: &dyn Fn(usize) -> bool,
    background: bool,
) -> Result<Band, String> {
    let scene = &request.scene;
    let top = request.top.max(0.0);
    let height = request.height.min((scene.height - top).max(1.0)).max(1.0);
    let mut scale = request.scale.clamp(0.25, 3.0);
    let max_scale = MAX_EDGE as f32 / width.max(height);
    if scale > max_scale {
        scale = max_scale;
    }
    let pixel_w = (width * scale).ceil().max(1.0) as u32;
    let pixel_h = (height * scale).ceil().max(1.0) as u32;
    let svg = build_svg(
        scene,
        &request.images,
        (left, width),
        top,
        height,
        keep,
        background,
    );
    let with_fonts;
    let chosen = match &request.fonts {
        Some(db) => {
            with_fonts = usvg::Options {
                fontdb: db.clone(),
                font_family: options().font_family.clone(),
                ..usvg::Options::default()
            };
            &with_fonts
        }
        None => options(),
    };
    let tree = usvg::Tree::from_str(&svg, chosen)
        .map_err(|err| format!("the page could not be painted: {err}"))?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(pixel_w, pixel_h)
        .ok_or_else(|| "the page is too large to paint".to_string())?;
    let transform =
        resvg::tiny_skia::Transform::from_scale(pixel_w as f32 / width, pixel_h as f32 / height);
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    let buffer = RgbaImage::from_raw(pixel_w, pixel_h, pixmap.take())
        .ok_or_else(|| "the painted page was incomplete".to_string())?;
    Ok(Band {
        top,
        height,
        scale,
        image: Arc::new(DynamicImage::ImageRgba8(buffer)),
    })
}

/// Repaint only the rows of `band` that cover `span` (CSS pixels on the page)
/// and keep the rest of its pixels.
/// The pixel rows of `band` that a repaint of the page span `span` replaces.
pub fn patch_rows(band: &Band, span: (f32, f32)) -> (u32, u32) {
    let rows = band.image.height();
    let per_css = rows as f32 / band.height.max(1.0);
    let first = (((span.0 - band.top) * per_css).floor() - 2.0).clamp(0.0, rows as f32) as u32;
    let last = (((span.1 - band.top) * per_css).ceil() + 2.0).clamp(0.0, rows as f32) as u32;
    (first, last)
}

pub fn patch_band(
    band: &Band,
    scene: &Arc<Scene>,
    images: HashMap<String, Arc<DynamicImage>>,
    span: (f32, f32),
    fonts: Option<Arc<fontdb::Database>>,
) -> Result<Band, String> {
    patch_band_cols(band, scene, images, span, None, fonts)
}

/// Like `patch_band`, and when `cols` is given (page x range) repaint only
/// those columns too, so a small player does not repaint what sits beside it.
pub fn patch_band_cols(
    band: &Band,
    scene: &Arc<Scene>,
    images: HashMap<String, Arc<DynamicImage>>,
    span: (f32, f32),
    cols: Option<(f32, f32)>,
    fonts: Option<Arc<fontdb::Database>>,
) -> Result<Band, String> {
    let (first, last) = patch_rows(band, span);
    let per_css = band.image.height() as f32 / band.height.max(1.0);
    if last <= first {
        return Ok(band.clone());
    }
    let wide = band.image.width();
    let (x0, x1) = match cols {
        Some((a, b)) if a.is_finite() && b.is_finite() => (
            ((a * band.scale).floor() - 2.0).clamp(0.0, wide as f32) as u32,
            ((b * band.scale).ceil() + 2.0).clamp(0.0, wide as f32) as u32,
        ),
        _ => (0, wide),
    };
    if x1 <= x0 {
        return Ok(band.clone());
    }
    let request = BandRequest {
        scene: scene.clone(),
        images,
        top: band.top + first as f32 / per_css,
        height: (last - first) as f32 / per_css,
        scale: band.scale,
        fonts,
    };
    let left = x0 as f32 / band.scale;
    let across = (x1 - x0) as f32 / band.scale;
    let (strip_top, strip_h) = (request.top, request.height);
    let live = live_frame(&request, (left, across), (strip_top, strip_h));
    let strip = match &live {
        None => paint_region(&request, left, across, &|_| true, true)?,
        Some(live) => {
            // The picture is drawn by hand between what lies under it and
            // what lies over it, which is far cheaper than having the
            // renderer decode, scale and clip it.
            let at = live.index;
            let mut canvas = paint_region(&request, left, across, &|i| i < at, true)?
                .image
                .to_rgba8();
            let k = band.scale;
            let (fx, fy, fw, fh) = live.place;
            blit_frame(
                &mut canvas,
                &live.frame,
                ((fx - left) * k, (fy - strip_top) * k, fw * k, fh * k),
                (
                    (live.rect.x - left) * k,
                    (live.rect.y - strip_top) * k,
                    live.rect.w * k,
                    live.rect.h * k,
                ),
                (
                    (live.visible.x - left) * k,
                    (live.visible.y - strip_top) * k,
                    live.visible.w * k,
                    live.visible.h * k,
                ),
                live.radius * k,
            );
            if scene.items[at + 1..]
                .iter()
                .any(|item| item.rect().touches_span(strip_top, strip_top + strip_h))
            {
                let over = paint_region(&request, left, across, &|i| i > at, false)?;
                image::imageops::overlay(&mut canvas, &over.image.to_rgba8(), 0, 0);
            }
            Band {
                top: strip_top,
                height: strip_h,
                scale: band.scale,
                image: Arc::new(DynamicImage::ImageRgba8(canvas)),
            }
        }
    };
    let strip_pixels = strip.image.to_rgba8();
    let mut pixels = band.image.to_rgba8();
    image::imageops::replace(&mut pixels, &strip_pixels, i64::from(x0), i64::from(first));
    Ok(Band {
        top: band.top,
        height: band.height,
        scale: band.scale,
        image: Arc::new(DynamicImage::ImageRgba8(pixels)),
    })
}

/// Build a band from a picture the browser took of `region` (x, y, width,
/// height in page pixels). With `old`, the picture is a strip that replaces
/// that part of the old band; otherwise it is the whole band.
pub fn compose_capture(old: Option<&Band>, region: [f64; 4], image: &DynamicImage) -> Band {
    let [x, y, w, h] = region;
    let Some(old) = old else {
        return Band {
            top: y as f32,
            height: h as f32,
            scale: image.width() as f32 / (w as f32).max(1.0),
            image: Arc::new(DynamicImage::ImageRgba8(image.to_rgba8())),
        };
    };
    let per_css = old.image.height() as f32 / old.height.max(1.0);
    let mut pixels = old.image.to_rgba8();
    let strip = image.to_rgba8();
    image::imageops::replace(
        &mut pixels,
        &strip,
        (x as f32 * old.scale).round() as i64,
        ((y as f32 - old.top) * per_css).round() as i64,
    );
    Band {
        top: old.top,
        height: old.height,
        scale: old.scale,
        image: Arc::new(DynamicImage::ImageRgba8(pixels)),
    }
}

/// Name prefix of the pictures that stand for a playing video.
const LIVE_PREFIX: &str = "rover-video:";

/// A playing video picture that can be drawn straight onto a strip.
struct LiveFrame {
    index: usize,
    rect: Rect,
    /// The part of `rect` an ancestor lets show.
    visible: Rect,
    /// Corner radius of `rect` in CSS pixels.
    radius: f32,
    frame: Arc<DynamicImage>,
    /// Where the picture sits: x, y, width, height in CSS pixels.
    place: (f32, f32, f32, f32),
}

/// The first playing video picture in a strip that is a plain picture. Opacity,
/// filters, tints, tiling and effects need the full renderer.
fn live_frame(
    request: &BandRequest,
    (left, width): (f32, f32),
    (top, height): (f32, f32),
) -> Option<LiveFrame> {
    for (index, item) in request.scene.items.iter().enumerate() {
        let Item::Image {
            rect,
            src,
            fit,
            o,
            fl,
            pos,
            sz,
            rep,
            tint,
            fx,
            r,
            clip,
            ..
        } = item
        else {
            continue;
        };
        if !src.starts_with(LIVE_PREFIX) {
            continue;
        }
        let Some(frame) = request.images.get(src) else {
            continue;
        };
        let plain = *o >= 0.99
            && fl.is_empty()
            && tint.is_none()
            && fx.is_none()
            && matches!(rep.as_str(), "" | "no-repeat")
            && matches!(fit.as_str(), "fill" | "contain" | "cover" | "");
        let inside = rect.x >= left
            && rect.x + rect.w <= left + width
            && rect.y >= top
            && rect.y + rect.h <= top + height;
        let visible = match clip {
            Some(clip) => {
                let (x0, y0) = (rect.x.max(clip.x), rect.y.max(clip.y));
                let x1 = (rect.x + rect.w).min(clip.x + clip.w);
                let y1 = (rect.y + rect.h).min(clip.y + clip.h);
                Rect {
                    x: x0,
                    y: y0,
                    w: x1 - x0,
                    h: y1 - y0,
                }
            }
            None => *rect,
        };
        if plain && inside && rect.w >= 1.0 && rect.h >= 1.0 && visible.w > 0.0 && visible.h > 0.0 {
            let size = (frame.width() as f32, frame.height() as f32);
            return Some(LiveFrame {
                index,
                rect: *rect,
                visible,
                radius: *r,
                frame: frame.clone(),
                place: image_frame(*rect, size, fit, *pos, *sz),
            });
        }
    }
    None
}

/// Scale `frame` into `place` on `canvas` (x, y, width, height in pixels) and
/// cut it off at `visible`, the part of `bounds` (the picture's box in the
/// same pixels) that shows. Corners of the box are rounded by `radius`.
fn blit_frame(
    canvas: &mut RgbaImage,
    frame: &DynamicImage,
    place: (f32, f32, f32, f32),
    bounds: (f32, f32, f32, f32),
    visible: (f32, f32, f32, f32),
    radius: f32,
) {
    let dw = place.2.round().max(1.0) as u32;
    let dh = place.3.round().max(1.0) as u32;
    let scaled = image::imageops::resize(
        &frame.to_rgba8(),
        dw,
        dh,
        image::imageops::FilterType::Triangle,
    );
    let (px, py) = (place.0.round() as i64, place.1.round() as i64);
    let x0 = px.max(visible.0.round() as i64);
    let y0 = py.max(visible.1.round() as i64);
    let x1 = (px + i64::from(dw)).min((visible.0 + visible.2).round() as i64);
    let y1 = (py + i64::from(dh)).min((visible.1 + visible.3).round() as i64);
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let mut part = image::imageops::crop_imm(
        &scaled,
        (x0 - px) as u32,
        (y0 - py) as u32,
        (x1 - x0) as u32,
        (y1 - y0) as u32,
    )
    .to_image();
    round_corners(&mut part, (x0, y0), bounds, radius);
    image::imageops::overlay(canvas, &part, x0, y0);
}

/// Fade the pixels of `part` (whose corner sits at `origin` on the canvas)
/// that fall outside the rounded corners of `bounds`.
fn round_corners(
    part: &mut RgbaImage,
    origin: (i64, i64),
    bounds: (f32, f32, f32, f32),
    radius: f32,
) {
    let r = radius.min(bounds.2 / 2.0).min(bounds.3 / 2.0);
    if r < 0.5 {
        return;
    }
    let (left, top) = (bounds.0, bounds.1);
    let (right, bottom) = (bounds.0 + bounds.2, bounds.1 + bounds.3);
    for (x, y, pixel) in part.enumerate_pixels_mut() {
        let cx = (origin.0 + i64::from(x)) as f32 + 0.5;
        let cy = (origin.1 + i64::from(y)) as f32 + 0.5;
        let nx = cx.clamp(left + r, right - r);
        let ny = cy.clamp(top + r, bottom - r);
        let distance = ((cx - nx).powi(2) + (cy - ny).powi(2)).sqrt();
        if distance > r - 0.5 {
            let cover = (r + 0.5 - distance).clamp(0.0, 1.0);
            pixel[3] = (f32::from(pixel[3]) * cover).round() as u8;
        }
    }
}

fn build_svg(
    scene: &Scene,
    images: &HashMap<String, Arc<DynamicImage>>,
    (left, width): (f32, f32),
    top: f32,
    height: f32,
    keep: &dyn Fn(usize) -> bool,
    background: bool,
) -> String {
    let bottom = top + height;
    let mut defs = String::new();
    let mut body = String::new();
    let mut clips: HashMap<[i32; 4], usize> = HashMap::new();
    let mut gradients = 0usize;
    let mut effects: HashMap<String, usize> = HashMap::new();
    let mut filters = 0usize;
    if background {
        let _ = write!(
            body,
            r#"<rect x="{left}" y="{top}" width="{width}" height="{height}" fill="{bg}"{op}/>"#,
            bg = hex(scene.bg),
            op = opacity_attr("fill-opacity", scene.bg[3]),
        );
    }
    for (index, item) in scene.items.iter().enumerate() {
        let rect = item.rect();
        if !keep(index)
            || !rect.touches_span(top, bottom)
            || rect.x >= left + width
            || rect.x + rect.w <= left
            || rect.w <= 0.0
            || rect.h <= 0.0
        {
            continue;
        }
        let clip = match item {
            Item::Box { clip, .. }
            | Item::Text { clip, .. }
            | Item::Image { clip, .. }
            | Item::Frame { clip, .. } => *clip,
        };
        let open = clip_open(clip, &mut clips, &mut defs, &mut body);
        let faded = match item {
            Item::Box { fx, .. } | Item::Text { fx, .. } | Item::Image { fx, .. } => {
                fx.as_ref().is_some_and(|fx| {
                    effect_open(fx, &mut effects, &mut gradients, &mut defs, &mut body)
                })
            }
            Item::Frame { .. } => false,
        };
        match item {
            Item::Frame { .. } => {}
            Item::Box {
                rect,
                bg,
                grad,
                r,
                bw,
                bc,
                sh,
                ins,
                fl,
                ..
            } => {
                let filtered = filter_open(fl, &mut defs, &mut body, &mut filters);
                paint_shadows(&mut body, &mut defs, &mut filters, *rect, *r, sh);
                paint_box(
                    &mut body,
                    &mut defs,
                    &mut gradients,
                    *rect,
                    *bg,
                    grad.as_ref(),
                    *r,
                    *bw,
                    *bc,
                );
                paint_inset(&mut body, &mut defs, &mut filters, *rect, *r, *bw, ins);
                if filtered {
                    body.push_str("</g>");
                }
            }
            Item::Text {
                rect,
                s,
                fs,
                fw,
                it,
                ff,
                c,
                deco,
                ls,
                sh,
                ..
            } => {
                paint_text(
                    &mut body,
                    &mut defs,
                    &mut filters,
                    &TextPaint {
                        rect: *rect,
                        text: s,
                        size: *fs,
                        weight: *fw,
                        italic: *it,
                        family: ff,
                        color: *c,
                        deco: *deco,
                        spacing: *ls,
                        shadows: sh,
                    },
                );
            }
            Item::Image {
                rect,
                src,
                fit,
                r,
                o,
                fl,
                pos,
                sz,
                rep,
                tint,
                ..
            } => {
                if let Some(image) = images.get(src) {
                    let filtered = filter_open(fl, &mut defs, &mut body, &mut filters);
                    paint_image(
                        &mut body,
                        &mut defs,
                        &mut filters,
                        &ImagePaint {
                            rect: *rect,
                            src,
                            image,
                            fit,
                            radius: *r,
                            opacity: *o,
                            pos: *pos,
                            size: *sz,
                            repeat: rep,
                            tint: *tint,
                        },
                    );
                    if filtered {
                        body.push_str("</g>");
                    }
                }
            }
        }
        if faded {
            body.push_str("</g>");
        }
        if open {
            body.push_str("</g>");
        }
    }
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="{width}" height="{height}" viewBox="{left} {top} {width} {height}"><defs>{defs}</defs>{body}</svg>"#,
    )
}

/// Open a group that applies CSS filter functions. Returns whether it opened.
fn filter_open(
    functions: &[(String, f32)],
    defs: &mut String,
    body: &mut String,
    counter: &mut usize,
) -> bool {
    let mut primitives = String::new();
    for (name, amount) in functions {
        let a = *amount;
        match name.as_str() {
            "blur" if a > 0.0 => {
                let _ = write!(primitives, r#"<feGaussianBlur stdDeviation="{a}"/>"#);
            }
            "grayscale" => {
                let s = 1.0 - a.clamp(0.0, 1.0);
                let _ = write!(
                    primitives,
                    r#"<feColorMatrix type="saturate" values="{s}"/>"#
                );
            }
            "saturate" => {
                let _ = write!(
                    primitives,
                    r#"<feColorMatrix type="saturate" values="{}"/>"#,
                    a.max(0.0)
                );
            }
            "brightness" => {
                let _ = write!(
                    primitives,
                    r#"<feComponentTransfer><feFuncR type="linear" slope="{a}"/><feFuncG type="linear" slope="{a}"/><feFuncB type="linear" slope="{a}"/></feComponentTransfer>"#
                );
            }
            "contrast" => {
                let i = 0.5 - a / 2.0;
                let _ = write!(
                    primitives,
                    r#"<feComponentTransfer><feFuncR type="linear" slope="{a}" intercept="{i}"/><feFuncG type="linear" slope="{a}" intercept="{i}"/><feFuncB type="linear" slope="{a}" intercept="{i}"/></feComponentTransfer>"#
                );
            }
            "invert" => {
                let lo = a.clamp(0.0, 1.0);
                let hi = 1.0 - lo;
                let _ = write!(
                    primitives,
                    r#"<feComponentTransfer><feFuncR type="table" tableValues="{lo} {hi}"/><feFuncG type="table" tableValues="{lo} {hi}"/><feFuncB type="table" tableValues="{lo} {hi}"/></feComponentTransfer>"#
                );
            }
            _ => {}
        }
    }
    if primitives.is_empty() {
        return false;
    }
    let id = *counter;
    *counter += 1;
    let _ = write!(
        defs,
        r#"<filter id="f{id}" x="-20%" y="-20%" width="140%" height="140%" color-interpolation-filters="sRGB">{primitives}</filter>"#
    );
    let _ = write!(body, r#"<g filter="url(#f{id})">"#);
    true
}

/// Paint outer box shadows as blurred, offset copies of the box.
fn paint_shadows(
    body: &mut String,
    defs: &mut String,
    counter: &mut usize,
    rect: Rect,
    radius: f32,
    shadows: &[crate::render::scene::Shadow],
) {
    // The first listed shadow is on top, so paint in reverse.
    for shadow in shadows.iter().rev().take(4) {
        if shadow.c[3] == 0 {
            continue;
        }
        let spread = shadow.s;
        let (x, y) = (rect.x + shadow.dx - spread, rect.y + shadow.dy - spread);
        let (w, h) = (rect.w + spread * 2.0, rect.h + spread * 2.0);
        if w <= 0.0 || h <= 0.0 {
            continue;
        }
        let rx = (radius + spread).clamp(0.0, w.min(h) / 2.0);
        let blur = (shadow.b / 2.0).clamp(0.0, 80.0);
        let filter = if blur > 0.3 {
            let id = *counter;
            *counter += 1;
            let pad = blur * 3.0;
            let _ = write!(
                defs,
                r#"<filter id="f{id}" filterUnits="userSpaceOnUse" x="{}" y="{}" width="{}" height="{}"><feGaussianBlur stdDeviation="{blur}"/></filter>"#,
                x - pad,
                y - pad,
                w + pad * 2.0,
                h + pad * 2.0
            );
            format!(r#" filter="url(#f{id})""#)
        } else {
            String::new()
        };
        let _ = write!(
            body,
            r#"<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="{rx}" fill="{}"{}{filter}/>"#,
            hex(shadow.c),
            opacity_attr("fill-opacity", shadow.c[3]),
        );
    }
}

fn clip_open(
    clip: Option<Rect>,
    clips: &mut HashMap<[i32; 4], usize>,
    defs: &mut String,
    body: &mut String,
) -> bool {
    let Some(clip) = clip else {
        return false;
    };
    let key = [
        clip.x.round() as i32,
        clip.y.round() as i32,
        clip.w.round() as i32,
        clip.h.round() as i32,
    ];
    let next = clips.len();
    let id = *clips.entry(key).or_insert_with(|| {
        let _ = write!(
            defs,
            r#"<clipPath id="c{next}"><rect x="{}" y="{}" width="{}" height="{}"/></clipPath>"#,
            clip.x, clip.y, clip.w, clip.h
        );
        next
    });
    let _ = write!(body, r#"<g clip-path="url(#c{id})">"#);
    true
}

/// Open a group that applies a gradient mask and blend mode. Returns whether
/// it opened.
fn effect_open(
    fx: &Effect,
    known: &mut HashMap<String, usize>,
    gradients: &mut usize,
    defs: &mut String,
    body: &mut String,
) -> bool {
    let blend = match fx.blend.as_str() {
        "multiply" | "screen" | "overlay" | "darken" | "lighten" | "color-dodge" | "color-burn"
        | "hard-light" | "soft-light" | "difference" | "exclusion" | "hue" | "saturation"
        | "color" | "luminosity" => fx.blend.as_str(),
        _ => "",
    };
    if blend.is_empty() && fx.mask.is_none() {
        return false;
    }
    let mut mask = String::new();
    if let Some(grad) = &fx.mask {
        let key = format!(
            "{:?}|{:?}",
            (fx.rect.x, fx.rect.y, fx.rect.w, fx.rect.h),
            grad
        );
        let next = known.len();
        let id = *known.entry(key).or_insert_with(|| {
            let mut inner = String::new();
            paint_gradient(&mut inner, defs, gradients, fx.rect, grad, 0.0);
            let _ = write!(
                defs,
                r#"<mask id="m{next}" mask-type="alpha" maskUnits="userSpaceOnUse" x="{}" y="{}" width="{}" height="{}">{inner}</mask>"#,
                fx.rect.x, fx.rect.y, fx.rect.w, fx.rect.h
            );
            next
        });
        let _ = write!(mask, r#" mask="url(#m{id})""#);
    }
    let style = if blend.is_empty() {
        String::new()
    } else {
        format!(r#" style="mix-blend-mode:{blend}""#)
    };
    let _ = write!(body, "<g{mask}{style}>");
    true
}

/// The SVG paint server for one gradient laid out in a tile of `w` by `h`.
/// Coordinates are relative to the tile's top left.
fn gradient_def(id: &str, grad: &Gradient, w: f32, h: f32, units: &str) -> String {
    let stops: &[Stop] = &grad.st;
    let first = stops.first().map_or(0.0, |s| s.p);
    let last = stops.last().map_or(1.0, |s| s.p);
    let span = (last - first).max(1e-4);
    // A repeating gradient is one period of its stops, repeated by the paint
    // server. A plain one keeps its stops where they are and pads the ends.
    let (lo, hi) = if grad.rep { (first, last) } else { (0.0, 1.0) };
    let range = (hi - lo).max(1e-4);
    let mut offsets = String::new();
    let mut previous = 0.0f32;
    for stop in stops {
        let offset = ((stop.p - lo) / range).clamp(0.0, 1.0).max(previous);
        previous = offset;
        let _ = write!(
            offsets,
            r#"<stop offset="{offset:.4}" stop-color="{}"{}/>"#,
            hex(stop.c),
            opacity_attr("stop-opacity", stop.c[3]),
        );
    }
    let spread = if grad.rep { "repeat" } else { "pad" };
    if grad.k == "r" {
        let rx = grad.rx.max(0.01);
        let ry = grad.ry.max(0.01);
        let grow = if grad.rep { span } else { 1.0 };
        format!(
            r#"<radialGradient id="{id}" gradientUnits="{units}" cx="0" cy="0" r="1" spreadMethod="{spread}" gradientTransform="translate({:.3} {:.3}) scale({:.3} {:.3})">{offsets}</radialGradient>"#,
            grad.cx,
            grad.cy,
            rx * grow,
            ry * grow,
        )
    } else {
        let angle = grad.angle.to_radians();
        let (dx, dy) = (angle.sin(), -angle.cos());
        let length = (w * angle.sin()).abs() + (h * angle.cos()).abs();
        let (cx, cy) = (w / 2.0, h / 2.0);
        let (from, to) = (lo - 0.5, hi - 0.5);
        format!(
            r#"<linearGradient id="{id}" gradientUnits="{units}" x1="{:.3}" y1="{:.3}" x2="{:.3}" y2="{:.3}" spreadMethod="{spread}">{offsets}</linearGradient>"#,
            cx + dx * length * from,
            cy + dy * length * from,
            cx + dx * length * to,
            cy + dy * length * to,
        )
    }
}

/// Paint one gradient layer over `rect`.
fn paint_gradient(
    body: &mut String,
    defs: &mut String,
    gradients: &mut usize,
    rect: Rect,
    grad: &Gradient,
    radius: f32,
) {
    if grad.st.is_empty() {
        return;
    }
    let id = *gradients;
    *gradients += 1;
    let name = format!("g{id}");
    match grad.tile {
        Some([tx, ty, tw, th]) if tw > 0.0 && th > 0.0 => {
            if grad.trep {
                // The pattern repeats the tile across the whole box.
                let _ = write!(
                    defs,
                    r#"<pattern id="p{id}" patternUnits="userSpaceOnUse" x="{}" y="{}" width="{tw}" height="{th}">{}<rect width="{tw}" height="{th}" fill="url(#{name})"/></pattern>"#,
                    rect.x + tx,
                    rect.y + ty,
                    gradient_def(&name, grad, tw, th, "userSpaceOnUse"),
                );
                let _ = write!(
                    body,
                    r#"<rect x="{}" y="{}" width="{}" height="{}" rx="{radius}" fill="url(#p{id})"/>"#,
                    rect.x, rect.y, rect.w, rect.h
                );
            } else {
                // One tile, drawn at its place inside the box.
                let tile = Rect {
                    x: rect.x + tx,
                    y: rect.y + ty,
                    w: tw,
                    h: th,
                };
                let shown = tile.intersect(rect);
                if shown.w <= 0.0 || shown.h <= 0.0 {
                    return;
                }
                let _ = write!(
                    body,
                    r#"<g transform="translate({} {})"><defs>{}</defs><rect x="{}" y="{}" width="{}" height="{}" fill="url(#{name})"/></g>"#,
                    tile.x,
                    tile.y,
                    gradient_def(&name, grad, tw, th, "userSpaceOnUse"),
                    shown.x - tile.x,
                    shown.y - tile.y,
                    shown.w,
                    shown.h,
                );
            }
        }
        _ => {
            // Coordinates are relative to the box: draw inside a translated group.
            let _ = write!(
                body,
                r#"<g transform="translate({} {})"><defs>{}</defs><rect width="{}" height="{}" rx="{radius}" fill="url(#{name})"/></g>"#,
                rect.x,
                rect.y,
                gradient_def(&name, grad, rect.w, rect.h, "userSpaceOnUse"),
                rect.w,
                rect.h,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_box(
    body: &mut String,
    defs: &mut String,
    gradients: &mut usize,
    rect: Rect,
    bg: Option<Rgba>,
    grad: Option<&Gradient>,
    radius: f32,
    bw: [f32; 4],
    bc: [Rgba; 4],
) {
    let radius = radius.min(rect.w / 2.0).min(rect.h / 2.0).max(0.0);
    if let Some(grad) = grad {
        paint_gradient(body, defs, gradients, rect, grad, radius);
    } else if let Some(bg) = bg {
        let _ = write!(
            body,
            r#"<rect x="{}" y="{}" width="{}" height="{}" rx="{radius}" fill="{}"{}/>"#,
            rect.x,
            rect.y,
            rect.w,
            rect.h,
            hex(bg),
            opacity_attr("fill-opacity", bg[3]),
        );
    }
    let total: f32 = bw.iter().sum();
    if total <= 0.0 {
        return;
    }
    let uniform = bw.iter().all(|w| (*w - bw[0]).abs() < 0.01) && bc.iter().all(|c| *c == bc[0]);
    if uniform {
        let w = bw[0];
        let _ = write!(
            body,
            r#"<rect x="{}" y="{}" width="{}" height="{}" rx="{}" fill="none" stroke="{}" stroke-width="{w}"{}/>"#,
            rect.x + w / 2.0,
            rect.y + w / 2.0,
            (rect.w - w).max(0.0),
            (rect.h - w).max(0.0),
            (radius - w / 2.0).max(0.0),
            hex(bc[0]),
            opacity_attr("stroke-opacity", bc[0][3]),
        );
        return;
    }
    let sides = [
        (rect.x, rect.y, rect.w, bw[0]),
        (rect.x + rect.w - bw[1], rect.y, bw[1], rect.h),
        (rect.x, rect.y + rect.h - bw[2], rect.w, bw[2]),
        (rect.x, rect.y, bw[3], rect.h),
    ];
    for (index, (x, y, w, h)) in sides.into_iter().enumerate() {
        if w > 0.0 && h > 0.0 && bc[index][3] > 0 {
            let _ = write!(
                body,
                r#"<rect x="{x}" y="{y}" width="{w}" height="{h}" fill="{}"{}/>"#,
                hex(bc[index]),
                opacity_attr("fill-opacity", bc[index][3]),
            );
        }
    }
}

struct TextPaint<'a> {
    rect: Rect,
    text: &'a str,
    size: f32,
    weight: u32,
    italic: bool,
    family: &'a str,
    color: Rgba,
    deco: u8,
    spacing: f32,
    shadows: &'a [Shadow],
}

/// A blur filter over a region, returned as an attribute for the element.
fn blur_attr(
    defs: &mut String,
    counter: &mut usize,
    region: (f32, f32, f32, f32),
    deviation: f32,
) -> String {
    if deviation <= 0.3 {
        return String::new();
    }
    let id = *counter;
    *counter += 1;
    let pad = deviation * 3.0;
    let _ = write!(
        defs,
        r#"<filter id="f{id}" filterUnits="userSpaceOnUse" x="{}" y="{}" width="{}" height="{}"><feGaussianBlur stdDeviation="{deviation}"/></filter>"#,
        region.0 - pad,
        region.1 - pad,
        region.2 + pad * 2.0,
        region.3 + pad * 2.0
    );
    format!(r#" filter="url(#f{id})""#)
}

fn paint_text(body: &mut String, defs: &mut String, counter: &mut usize, t: &TextPaint) {
    let size = t.size.clamp(1.0, 400.0);
    let rect = t.rect;
    let baseline = rect.y + rect.h / 2.0 + size * 0.32;
    let decoration = match t.deco {
        1 => r#" text-decoration="underline""#,
        2 => r#" text-decoration="line-through""#,
        _ => "",
    };
    let style = format!(
        r#" font-size="{size}" font-weight="{}" font-family="{}"{}"#,
        t.weight.clamp(100, 900),
        family_attr(t.family),
        if t.italic {
            r#" font-style="italic""#
        } else {
            ""
        },
    );
    // The browser measured this run. Fitting the painted text to that width
    // keeps lines and links where the layout put them even when the font here
    // is not the page's font.
    let length = if rect.w >= 1.0 && t.text.chars().count() > 1 {
        format!(r#" textLength="{}" lengthAdjust="spacing""#, rect.w)
    } else if t.spacing.abs() > 0.01 {
        format!(r#" letter-spacing="{}""#, t.spacing)
    } else {
        String::new()
    };
    let text = escape(t.text);
    for shadow in t.shadows.iter().rev().take(3) {
        if shadow.c[3] == 0 {
            continue;
        }
        let (x, y) = (rect.x + shadow.dx, baseline + shadow.dy);
        let filter = blur_attr(
            defs,
            counter,
            (x, y - size, rect.w, size * 1.4),
            shadow.b / 2.0,
        );
        let _ = write!(
            body,
            r#"<text x="{x}" y="{y}"{style}{length} fill="{}"{}{filter} xml:space="preserve">{text}</text>"#,
            hex(shadow.c),
            opacity_attr("fill-opacity", shadow.c[3]),
        );
    }
    let _ = write!(
        body,
        r#"<text x="{}" y="{baseline}"{style}{length}{decoration} fill="{}"{} xml:space="preserve">{text}</text>"#,
        rect.x,
        hex(t.color),
        opacity_attr("fill-opacity", t.color[3]),
    );
}

struct ImagePaint<'a> {
    rect: Rect,
    src: &'a str,
    image: &'a Arc<DynamicImage>,
    fit: &'a str,
    radius: f32,
    opacity: f32,
    pos: Option<[(f32, bool); 2]>,
    size: Option<[(f32, u8); 2]>,
    repeat: &'a str,
    tint: Option<Rgba>,
}

/// Where an image sits inside its box, in CSS pixels: x, y, width, height.
fn image_frame(
    rect: Rect,
    (iw, ih): (f32, f32),
    fit: &str,
    pos: Option<[(f32, bool); 2]>,
    size: Option<[(f32, u8); 2]>,
) -> (f32, f32, f32, f32) {
    let (w, h) = match fit {
        "cover" => {
            let k = (rect.w / iw).max(rect.h / ih);
            (iw * k, ih * k)
        }
        "contain" => {
            let k = (rect.w / iw).min(rect.h / ih);
            (iw * k, ih * k)
        }
        "size" => {
            let axis = |value: (f32, u8), span: f32| match value.1 {
                1 => Some(value.0),
                2 => Some(span * value.0 / 100.0),
                _ => None,
            };
            let [a, b] = size.unwrap_or([(0.0, 0), (0.0, 0)]);
            match (axis(a, rect.w), axis(b, rect.h)) {
                (Some(w), Some(h)) => (w, h),
                (Some(w), None) => (w, w * ih / iw),
                (None, Some(h)) => (h * iw / ih, h),
                (None, None) => (iw, ih),
            }
        }
        "none" => (iw, ih),
        _ => (rect.w, rect.h),
    };
    let [px, py] = pos.unwrap_or([(50.0, true), (50.0, true)]);
    let offset = |(value, percent): (f32, bool), free: f32| {
        if percent { free * value / 100.0 } else { value }
    };
    (
        rect.x + offset(px, rect.w - w),
        rect.y + offset(py, rect.h - h),
        w,
        h,
    )
}

type EncodedCache = std::sync::Mutex<(
    Vec<String>,
    HashMap<String, (Arc<DynamicImage>, Arc<String>)>,
)>;

/// A PNG data URL for a bitmap. Encoding is the slow part of painting images,
/// so the result is kept for as long as the bitmap stays in use.
fn data_url(src: &str, image: &Arc<DynamicImage>) -> Option<Arc<String>> {
    static CACHE: OnceLock<EncodedCache> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Ok(guard) = cache.lock() {
        if let Some((held, url)) = guard.1.get(src) {
            if Arc::ptr_eq(held, image) {
                return Some(url.clone());
            }
        }
    }
    let mut png = Vec::new();
    let encoder = image::codecs::png::PngEncoder::new_with_quality(
        &mut png,
        image::codecs::png::CompressionType::Fast,
        image::codecs::png::FilterType::Adaptive,
    );
    image.write_with_encoder(encoder).ok()?;
    let url = Arc::new(format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(png)
    ));
    if let Ok(mut guard) = cache.lock() {
        let (order, map) = &mut *guard;
        if map
            .insert(src.to_string(), (image.clone(), url.clone()))
            .is_none()
        {
            order.push(src.to_string());
        }
        while order.len() > 48 {
            let old = order.remove(0);
            map.remove(&old);
        }
    }
    Some(url)
}

fn paint_image(body: &mut String, defs: &mut String, counter: &mut usize, p: &ImagePaint) {
    let rect = p.rect;
    let (iw, ih) = (
        p.image.width().max(1) as f32,
        p.image.height().max(1) as f32,
    );
    let (x, y, w, h) = image_frame(rect, (iw, ih), p.fit, p.pos, p.size);
    if w < 0.5 || h < 0.5 {
        return;
    }
    let Some(url) = data_url(p.src, p.image) else {
        return;
    };
    let id = *counter;
    *counter += 1;
    let radius = p.radius.min(rect.w / 2.0).min(rect.h / 2.0).max(0.0);
    // A clip makes the renderer paint the picture on a layer of its own and
    // mask it. Skip that when the picture already sits inside its box.
    let inside = x >= rect.x - 0.01
        && y >= rect.y - 0.01
        && x + w <= rect.x + rect.w + 0.01
        && y + h <= rect.y + rect.h + 0.01;
    let clipped = radius > 0.0 || !inside;
    if clipped {
        let _ = write!(
            defs,
            r#"<clipPath id="i{id}"><rect x="{}" y="{}" width="{}" height="{}" rx="{radius}"/></clipPath>"#,
            rect.x, rect.y, rect.w, rect.h
        );
    }
    let mut open = String::new();
    if let Some(color) = p.tint {
        let _ = write!(
            defs,
            r#"<filter id="t{id}" color-interpolation-filters="sRGB"><feFlood flood-color="{}" flood-opacity="{}" result="c"/><feComposite in="c" in2="SourceAlpha" operator="in"/></filter>"#,
            hex(color),
            f32::from(color[3]) / 255.0
        );
        let _ = write!(open, r#"<g filter="url(#t{id})">"#);
    }
    if clipped {
        let _ = write!(body, r#"<g clip-path="url(#i{id})">{open}"#);
    } else {
        let _ = write!(body, "<g>{open}");
    }
    let image = format!(
        r#"<image width="{w}" height="{h}" opacity="{}" preserveAspectRatio="none" xlink:href="{url}"/>"#,
        p.opacity
    );
    let tiled = matches!(p.repeat, "repeat" | "repeat-x" | "repeat-y");
    if tiled {
        let _ = write!(
            defs,
            r#"<pattern id="p{id}" patternUnits="userSpaceOnUse" x="{x}" y="{y}" width="{w}" height="{h}">{image}</pattern>"#
        );
        let (rx, ry, rw, rh) = match p.repeat {
            "repeat-x" => (rect.x, y, rect.w, h),
            "repeat-y" => (x, rect.y, w, rect.h),
            _ => (rect.x, rect.y, rect.w, rect.h),
        };
        let _ = write!(
            body,
            r#"<rect x="{rx}" y="{ry}" width="{rw}" height="{rh}" fill="url(#p{id})"/>"#
        );
    } else {
        let _ = write!(body, r#"<g transform="translate({x} {y})">{image}</g>"#);
    }
    if p.tint.is_some() {
        body.push_str("</g>");
    }
    body.push_str("</g>");
}

fn rounded_rect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> String {
    let r = r.clamp(0.0, w.min(h) / 2.0);
    format!(
        "M{} {y}H{}A{r} {r} 0 0 1 {} {}V{}A{r} {r} 0 0 1 {} {}H{}A{r} {r} 0 0 1 {x} {}V{}A{r} {r} 0 0 1 {} {y}Z",
        x + r,
        x + w - r,
        x + w,
        y + r,
        y + h - r,
        x + w - r,
        y + h,
        x + r,
        y + h - r,
        y + r,
        x + r,
    )
}

/// Paint inset box shadows inside the padding box.
fn paint_inset(
    body: &mut String,
    defs: &mut String,
    counter: &mut usize,
    rect: Rect,
    radius: f32,
    bw: [f32; 4],
    shadows: &[Shadow],
) {
    if shadows.is_empty() {
        return;
    }
    let (x, y) = (rect.x + bw[3], rect.y + bw[0]);
    let (w, h) = (rect.w - bw[1] - bw[3], rect.h - bw[0] - bw[2]);
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let inner_radius = (radius - bw[0].max(bw[3])).max(0.0);
    let id = *counter;
    *counter += 1;
    let _ = write!(
        defs,
        r#"<clipPath id="n{id}"><path d="{}"/></clipPath>"#,
        rounded_rect_path(x, y, w, h, inner_radius)
    );
    let _ = write!(body, r#"<g clip-path="url(#n{id})">"#);
    for shadow in shadows.iter().rev().take(3) {
        if shadow.c[3] == 0 {
            continue;
        }
        let blur = (shadow.b / 2.0).clamp(0.0, 80.0);
        let (hx, hy) = (x + shadow.dx + shadow.s, y + shadow.dy + shadow.s);
        let (hw, hh) = ((w - shadow.s * 2.0).max(0.0), (h - shadow.s * 2.0).max(0.0));
        let reach = blur * 3.0 + shadow.dx.abs().max(shadow.dy.abs()) + shadow.s.abs() + 8.0;
        let outer = format!(
            "M{} {}h{}v{}h{}Z",
            x - reach,
            y - reach,
            w + reach * 2.0,
            h + reach * 2.0,
            -(w + reach * 2.0)
        );
        let filter = blur_attr(
            defs,
            counter,
            (x - reach, y - reach, w + reach * 2.0, h + reach * 2.0),
            blur,
        );
        let _ = write!(
            body,
            r#"<path fill-rule="evenodd" d="{outer}{}" fill="{}"{}{filter}/>"#,
            rounded_rect_path(hx, hy, hw, hh, (inner_radius - shadow.s).max(0.0)),
            hex(shadow.c),
            opacity_attr("fill-opacity", shadow.c[3]),
        );
    }
    body.push_str("</g>");
}

fn hex(color: Rgba) -> String {
    format!("#{:02x}{:02x}{:02x}", color[0], color[1], color[2])
}

fn opacity_attr(name: &str, alpha: u8) -> String {
    if alpha == 255 {
        String::new()
    } else {
        format!(r#" {name}="{:.3}""#, f32::from(alpha) / 255.0)
    }
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c if (c as u32) < 0x20 && c != '\n' => {}
            c => out.push(c),
        }
    }
    out
}

fn family_attr(family: &str) -> String {
    let mut names: Vec<String> = Vec::new();
    for raw in family.split(',') {
        let name = raw.trim().trim_matches(|ch| ch == '"' || ch == '\'').trim();
        let mapped = match name.to_ascii_lowercase().as_str() {
            "" => continue,
            // CSS keywords for the platform's own fonts, which the painter
            // reaches through its generic sans-serif.
            "system-ui" | "ui-sans-serif" | "-apple-system" | "blinkmacsystemfont"
            | "ui-rounded" => "sans-serif".to_string(),
            "ui-serif" => "serif".to_string(),
            "ui-monospace" => "monospace".to_string(),
            _ => name
                .chars()
                .filter(|ch| ch.is_alphanumeric() || matches!(ch, ' ' | '-' | '_' | '.'))
                .collect::<String>()
                .trim()
                .to_string(),
        };
        if !mapped.is_empty() && !names.contains(&mapped) {
            names.push(mapped);
        }
    }
    // A list with no generic family ends in sans-serif, like a browser's own
    // default for text, instead of the painter's own default.
    let generic = |n: &String| {
        matches!(
            n.to_ascii_lowercase().as_str(),
            "serif" | "sans-serif" | "monospace" | "cursive" | "fantasy"
        )
    };
    if !names.iter().any(generic) {
        names.push("sans-serif".into());
    }
    names.join(", ")
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn paints_boxes_and_text_into_pixels() {
        let scene = Scene::parse(
            r#"{"width":120,"height":60,"bg":[255,255,255,255],"items":[
              {"t":"box","x":10,"y":10,"w":40,"h":20,"bg":[255,0,0,255]},
              {"t":"text","x":60,"y":10,"w":50,"h":20,"s":"Hello","fs":16,"c":[0,0,0,255]}]}"#,
        )
        .unwrap();
        let band = paint_band(&BandRequest {
            scene: Arc::new(scene),
            images: HashMap::new(),
            top: 0.0,
            height: 60.0,
            scale: 1.0,
            fonts: None,
        })
        .unwrap();
        let rgba = band.image.to_rgba8();
        assert_eq!(rgba.get_pixel(20, 20).0, [255, 0, 0, 255]);
        assert_eq!(rgba.get_pixel(2, 2).0, [255, 255, 255, 255]);
    }

    fn paint(json: &str, _w: f32, h: f32) -> image::RgbaImage {
        let scene = Scene::parse(json).unwrap();
        paint_band(&BandRequest {
            scene: Arc::new(scene),
            images: HashMap::new(),
            top: 0.0,
            height: h,
            scale: 1.0,
            fonts: None,
        })
        .unwrap()
        .image
        .to_rgba8()
    }

    #[test]
    fn box_shadow_darkens_the_area_around_the_box() {
        let plain = paint(
            r#"{"width":100,"height":100,"bg":[255,255,255,255],"items":[
              {"t":"box","x":30,"y":30,"w":40,"h":40,"bg":[255,255,255,255]}]}"#,
            100.0,
            100.0,
        );
        let shadowed = paint(
            r#"{"width":100,"height":100,"bg":[255,255,255,255],"items":[
              {"t":"box","x":30,"y":30,"w":40,"h":40,"bg":[255,255,255,255],
               "sh":[{"dx":0,"dy":6,"b":12,"s":0,"c":[0,0,0,200]}]}]}"#,
            100.0,
            100.0,
        );
        // Just below the box the shadow is visible; the box itself is unchanged.
        assert!(shadowed.get_pixel(50, 74).0[0] < plain.get_pixel(50, 74).0[0] - 20);
        assert_eq!(shadowed.get_pixel(50, 50).0, [255, 255, 255, 255]);
        assert_eq!(shadowed.get_pixel(2, 2).0, [255, 255, 255, 255]);
    }

    #[test]
    fn css_filters_change_image_and_box_colors() {
        let gray = paint(
            r#"{"width":60,"height":60,"bg":[255,255,255,255],"items":[
              {"t":"box","x":10,"y":10,"w":40,"h":40,"bg":[255,0,0,255],"fl":[["grayscale",1.0]]}]}"#,
            60.0,
            60.0,
        );
        let p = gray.get_pixel(30, 30).0;
        assert!((i32::from(p[0]) - i32::from(p[1])).abs() < 8, "{p:?}");
        let inverted = paint(
            r#"{"width":60,"height":60,"bg":[255,255,255,255],"items":[
              {"t":"box","x":10,"y":10,"w":40,"h":40,"bg":[255,0,0,255],"fl":[["invert",1.0]]}]}"#,
            60.0,
            60.0,
        );
        let p = inverted.get_pixel(30, 30).0;
        assert!(p[0] < 40 && p[1] > 200, "{p:?}");
    }

    fn dark_extent(image: &image::RgbaImage) -> Option<(u32, u32)> {
        let mut found: Option<(u32, u32)> = None;
        for (x, _, pixel) in image.enumerate_pixels() {
            if pixel.0[0] < 128 {
                found = Some(found.map_or((x, x), |(lo, hi)| (lo.min(x), hi.max(x))));
            }
        }
        found
    }

    #[test]
    fn text_is_fitted_to_the_width_the_browser_measured() {
        let image = paint(
            r#"{"width":400,"height":40,"bg":[255,255,255,255],"items":[
              {"t":"text","x":10,"y":5,"w":300,"h":30,"s":"Hello","fs":20,"c":[0,0,0,255]}]}"#,
            400.0,
            40.0,
        );
        let (lo, hi) = dark_extent(&image).unwrap();
        assert!((8..=20).contains(&lo), "starts at the run origin: {lo}");
        assert!((290..=312).contains(&hi), "ends at the run width: {hi}");
    }

    #[test]
    fn text_shadow_paints_offset_pixels() {
        let image = paint(
            r#"{"width":200,"height":60,"bg":[255,255,255,255],"items":[
              {"t":"text","x":10,"y":10,"w":100,"h":30,"s":"MMMM","fs":24,"fw":700,"c":[255,255,255,255],
               "sh":[{"dx":6,"dy":4,"b":0,"c":[0,0,0,255]}]}]}"#,
            200.0,
            60.0,
        );
        assert!(
            dark_extent(&image).is_some(),
            "shadow text is visible behind white text"
        );
    }

    #[test]
    fn inset_shadow_darkens_inside_edges_only() {
        let image = paint(
            r#"{"width":120,"height":120,"bg":[255,255,255,255],"items":[
              {"t":"box","x":20,"y":20,"w":80,"h":80,"bg":[255,255,255,255],
               "ins":[{"dx":0,"dy":0,"b":16,"s":0,"c":[0,0,0,255]}]}]}"#,
            120.0,
            120.0,
        );
        let edge = image.get_pixel(22, 60).0[0];
        let middle = image.get_pixel(60, 60).0[0];
        assert!(edge < 200, "edge inside the box is shaded: {edge}");
        assert!(middle > 235, "middle stays light: {middle}");
        assert_eq!(image.get_pixel(5, 60).0[0], 255, "nothing outside the box");
    }

    #[test]
    fn image_frame_follows_position_size_and_fit() {
        let rect = Rect {
            x: 10.0,
            y: 20.0,
            w: 100.0,
            h: 50.0,
        };
        let centred = image_frame(rect, (20.0, 20.0), "none", None, None);
        assert_eq!(centred, (50.0, 35.0, 20.0, 20.0));
        let sprite = image_frame(
            rect,
            (200.0, 20.0),
            "none",
            Some([(-30.0, false), (0.0, false)]),
            None,
        );
        assert_eq!((sprite.0, sprite.1), (-20.0, 20.0));
        let cover = image_frame(
            rect,
            (100.0, 100.0),
            "cover",
            Some([(0.0, true), (0.0, true)]),
            None,
        );
        assert_eq!(
            (cover.0, cover.1, cover.2, cover.3),
            (10.0, 20.0, 100.0, 100.0)
        );
        let sized = image_frame(
            rect,
            (40.0, 20.0),
            "size",
            None,
            Some([(50.0, 2), (0.0, 0)]),
        );
        assert_eq!((sized.2, sized.3), (50.0, 25.0));
    }

    fn solid(width: u32, height: u32, color: [u8; 4]) -> Arc<DynamicImage> {
        Arc::new(DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            width,
            height,
            image::Rgba(color),
        )))
    }

    fn paint_with_image(json: &str, src: &str, bitmap: Arc<DynamicImage>) -> image::RgbaImage {
        let scene = Scene::parse(json).unwrap();
        let mut images = HashMap::new();
        images.insert(src.to_string(), bitmap);
        paint_band(&BandRequest {
            scene: Arc::new(scene),
            images,
            top: 0.0,
            height: 100.0,
            scale: 1.0,
            fonts: None,
        })
        .unwrap()
        .image
        .to_rgba8()
    }

    #[test]
    fn repeated_background_tiles_fill_the_box() {
        let image = paint_with_image(
            r#"{"width":100,"height":100,"bg":[255,255,255,255],"items":[
              {"t":"img","x":0,"y":0,"w":100,"h":100,"src":"a","fit":"none","rep":"repeat","pos":[[0,false],[0,false]]}]}"#,
            "a",
            solid(10, 10, [0, 0, 255, 255]),
        );
        assert_eq!(image.get_pixel(85, 85).0, [0, 0, 255, 255]);
        let single = paint_with_image(
            r#"{"width":100,"height":100,"bg":[255,255,255,255],"items":[
              {"t":"img","x":0,"y":0,"w":100,"h":100,"src":"a","fit":"none","rep":"no-repeat","pos":[[0,false],[0,false]]}]}"#,
            "a",
            solid(10, 10, [0, 0, 255, 255]),
        );
        assert_eq!(single.get_pixel(85, 85).0, [255, 255, 255, 255]);
    }

    #[test]
    fn a_mask_image_is_painted_in_the_tint_color() {
        let image = paint_with_image(
            r#"{"width":100,"height":100,"bg":[255,255,255,255],"items":[
              {"t":"img","x":20,"y":20,"w":40,"h":40,"src":"m","fit":"fill","tint":[200,0,0,255]}]}"#,
            "m",
            solid(8, 8, [0, 0, 0, 255]),
        );
        let p = image.get_pixel(40, 40).0;
        assert!(p[0] > 180 && p[1] < 40 && p[2] < 40, "{p:?}");
    }

    #[test]
    fn patching_only_some_columns_matches_a_full_repaint() {
        let before = r#"{"width":200,"height":400,"bg":[255,255,255,255],"items":[
          {"t":"box","x":150,"y":300,"w":40,"h":40,"bg":[10,20,30,255]},
          {"t":"box","x":20,"y":300,"w":100,"h":40,"bg":[200,0,0,255]}]}"#;
        let after = before.replace("[200,0,0,255]", "[0,160,0,255]");
        let old = Arc::new(Scene::parse(before).unwrap());
        let new = Arc::new(Scene::parse(&after).unwrap());
        let request = |scene: &Arc<Scene>| BandRequest {
            scene: scene.clone(),
            images: HashMap::new(),
            top: 0.0,
            height: 400.0,
            scale: 1.5,
            fonts: None,
        };
        let band = paint_band(&request(&old)).unwrap();
        let patched = patch_band_cols(
            &band,
            &new,
            HashMap::new(),
            (300.0, 340.0),
            Some((20.0, 120.0)),
            None,
        )
        .unwrap();
        let full = paint_band(&request(&new)).unwrap();
        assert_eq!(
            patched.image.to_rgba8().as_raw(),
            full.image.to_rgba8().as_raw()
        );
    }

    #[test]
    fn a_playing_video_is_drawn_straight_onto_the_patch() {
        let json = r#"{"width":200,"height":200,"bg":[255,255,255,255],"items":[
          {"t":"img","x":40,"y":60,"w":100,"h":60,"src":"rover-video:v","fit":"fill"}]}"#;
        let scene = Arc::new(Scene::parse(json).unwrap());
        let frame = |c: [u8; 4]| {
            let mut images = HashMap::new();
            images.insert("rover-video:v".to_string(), solid(16, 16, c));
            BandRequest {
                scene: scene.clone(),
                images,
                top: 0.0,
                height: 200.0,
                scale: 2.0,
                fonts: None,
            }
        };
        let band = paint_band(&frame([255, 0, 0, 255])).unwrap();
        let patched = patch_band_cols(
            &band,
            &scene,
            frame([0, 0, 255, 255]).images,
            (60.0, 120.0),
            Some((40.0, 140.0)),
            None,
        )
        .unwrap();
        let pixels = patched.image.to_rgba8();
        let inside = pixels.get_pixel(180, 180).0;
        assert!(inside[2] > 240 && inside[0] < 15, "{inside:?}");
        assert_eq!(pixels.get_pixel(10, 10).0, [255, 255, 255, 255]);
        assert_eq!(pixels.get_pixel(290, 180).0, [255, 255, 255, 255]);
    }

    #[test]
    fn a_playing_video_keeps_its_rounded_corners_and_ancestor_clip() {
        let json = r#"{"width":200,"height":200,"bg":[255,255,255,255],"items":[
          {"t":"img","x":40,"y":60,"w":100,"h":60,"r":20,"src":"rover-video:v","fit":"fill"},
          {"t":"img","x":40,"y":130,"w":100,"h":40,"src":"rover-video:v","fit":"fill",
           "clip":{"x":40,"y":130,"w":50,"h":40}}]}"#;
        let scene = Arc::new(Scene::parse(json).unwrap());
        let mut images = HashMap::new();
        images.insert("rover-video:v".to_string(), solid(16, 16, [0, 0, 255, 255]));
        let request = BandRequest {
            scene: scene.clone(),
            images: images.clone(),
            top: 0.0,
            height: 200.0,
            scale: 2.0,
            fonts: None,
        };
        let band = paint_band(&request).unwrap();
        let patched = patch_band_cols(
            &band,
            &scene,
            images,
            (60.0, 170.0),
            Some((40.0, 140.0)),
            None,
        )
        .unwrap();
        let pixels = patched.image.to_rgba8();
        // Corner of the rounded box shows the page, the middle shows the video.
        assert_eq!(pixels.get_pixel(82, 122).0, [255, 255, 255, 255]);
        let middle = pixels.get_pixel(180, 180).0;
        assert!(middle[2] > 240 && middle[0] < 15, "{middle:?}");
        // The clipped picture stops at its ancestor's edge.
        let kept = pixels.get_pixel(120, 300).0;
        assert!(kept[2] > 240 && kept[0] < 15, "{kept:?}");
        assert_eq!(pixels.get_pixel(240, 300).0, [255, 255, 255, 255]);
    }

    #[test]
    fn patching_a_span_matches_a_full_repaint() {
        let before = r#"{"width":200,"height":400,"bg":[255,255,255,255],"items":[
          {"t":"box","x":0,"y":0,"w":200,"h":100,"bg":[10,20,30,255]},
          {"t":"box","x":20,"y":300,"w":100,"h":40,"bg":[200,0,0,255]}]}"#;
        let after = before.replace("[200,0,0,255]", "[0,160,0,255]");
        let old = Arc::new(Scene::parse(before).unwrap());
        let new = Arc::new(Scene::parse(&after).unwrap());
        let span = new.changed_span(&old).unwrap().expect("a span");
        assert!(span.0 > 200.0 && span.1 < 400.0, "{span:?}");
        let request = |scene: &Arc<Scene>| BandRequest {
            scene: scene.clone(),
            images: HashMap::new(),
            top: 0.0,
            height: 400.0,
            scale: 1.5,
            fonts: None,
        };
        let band = paint_band(&request(&old)).unwrap();
        let patched = patch_band(&band, &new, HashMap::new(), span, None).unwrap();
        let full = paint_band(&request(&new)).unwrap();
        assert_eq!(
            patched.image.to_rgba8().as_raw(),
            full.image.to_rgba8().as_raw()
        );
        assert_ne!(
            patched.image.to_rgba8().as_raw(),
            band.image.to_rgba8().as_raw()
        );
    }

    #[test]
    fn a_resized_page_needs_a_full_repaint() {
        let a = Scene::parse(r#"{"width":200,"height":400,"items":[]}"#).unwrap();
        let b = Scene::parse(r#"{"width":200,"height":500,"items":[]}"#).unwrap();
        assert!(b.changed_span(&a).is_none());
        assert_eq!(a.changed_span(&a), Some(None));
    }

    fn px(img: &image::RgbaImage, x: u32, y: u32) -> [u8; 4] {
        img.get_pixel(x, y).0
    }

    #[test]
    fn a_gradient_with_three_stops_passes_through_the_middle_color() {
        let img = paint(
            r#"{"width":100,"height":30,"bg":[255,255,255,255],"items":[
              {"t":"box","x":0,"y":0,"w":100,"h":30,"grad":{"k":"l","angle":90,"st":[
                {"p":0,"c":[255,0,0,255]},{"p":0.5,"c":[0,255,0,255]},{"p":1,"c":[0,0,255,255]}]}}]}"#,
            100.0,
            30.0,
        );
        let mid = px(&img, 50, 15);
        assert!(mid[1] > 230 && mid[0] < 40 && mid[2] < 40, "{mid:?}");
        assert!(px(&img, 2, 15)[0] > 220);
        assert!(px(&img, 97, 15)[2] > 220);
    }

    #[test]
    fn a_hard_stop_makes_a_sharp_edge() {
        let img = paint(
            r#"{"width":100,"height":20,"bg":[255,255,255,255],"items":[
              {"t":"box","x":0,"y":0,"w":100,"h":20,"grad":{"k":"l","angle":90,"st":[
                {"p":0,"c":[255,0,0,255]},{"p":0.5,"c":[255,0,0,255]},
                {"p":0.5,"c":[0,0,255,255]},{"p":1,"c":[0,0,255,255]}]}}]}"#,
            100.0,
            20.0,
        );
        assert_eq!(px(&img, 45, 10)[..3], [255, 0, 0]);
        assert_eq!(px(&img, 55, 10)[..3], [0, 0, 255]);
    }

    #[test]
    fn a_radial_gradient_is_bright_at_the_center_and_dark_at_the_edge() {
        let img = paint(
            r#"{"width":80,"height":80,"bg":[255,255,255,255],"items":[
              {"t":"box","x":0,"y":0,"w":80,"h":80,"grad":{"k":"r","cx":40,"cy":40,"rx":40,"ry":40,"st":[
                {"p":0,"c":[255,255,255,255]},{"p":1,"c":[0,0,0,255]}]}}]}"#,
            80.0,
            80.0,
        );
        assert!(px(&img, 40, 40)[0] > 235);
        assert!(px(&img, 4, 40)[0] < 40);
    }

    #[test]
    fn a_repeating_gradient_repeats_its_stripes() {
        let img = paint(
            r#"{"width":80,"height":10,"bg":[255,255,255,255],"items":[
              {"t":"box","x":0,"y":0,"w":80,"h":10,"grad":{"k":"l","angle":90,"rep":true,"st":[
                {"p":0,"c":[255,0,0,255]},{"p":0.125,"c":[255,0,0,255]},
                {"p":0.125,"c":[0,0,255,255]},{"p":0.25,"c":[0,0,255,255]}]}}]}"#,
            80.0,
            10.0,
        );
        // Period is 20px: red then blue, over and over.
        assert_eq!(px(&img, 5, 5)[..3], [255, 0, 0]);
        assert_eq!(px(&img, 15, 5)[..3], [0, 0, 255]);
        assert_eq!(px(&img, 45, 5)[..3], [255, 0, 0]);
        assert_eq!(px(&img, 55, 5)[..3], [0, 0, 255]);
    }

    #[test]
    fn a_small_repeating_tile_fills_the_box() {
        let img = paint(
            r#"{"width":40,"height":20,"bg":[255,255,255,255],"items":[
              {"t":"box","x":0,"y":0,"w":40,"h":20,"grad":{"k":"l","angle":90,"tile":[0,0,20,20],"trep":true,"st":[
                {"p":0,"c":[0,0,0,255]},{"p":1,"c":[255,255,255,255]}]}}]}"#,
            40.0,
            20.0,
        );
        // The tile restarts dark at x = 20.
        assert!(px(&img, 2, 10)[0] < 40);
        assert!(px(&img, 18, 10)[0] > 215);
        assert!(px(&img, 22, 10)[0] < 40);
    }

    #[test]
    fn a_gradient_mask_fades_what_it_covers() {
        let img = paint(
            r#"{"width":100,"height":20,"bg":[255,255,255,255],"items":[
              {"t":"box","x":0,"y":0,"w":100,"h":20,"bg":[0,0,0,255],
               "fx":{"x":0,"y":0,"w":100,"h":20,"mask":{"k":"l","angle":90,"st":[
                {"p":0,"c":[0,0,0,255]},{"p":1,"c":[0,0,0,0]}]}}}]}"#,
            100.0,
            20.0,
        );
        assert!(px(&img, 3, 10)[0] < 40, "opaque end stays black");
        assert!(px(&img, 96, 10)[0] > 215, "clear end shows the page");
    }

    #[test]
    fn multiply_blending_darkens_what_is_below() {
        let img = paint(
            r#"{"width":40,"height":20,"bg":[255,255,255,255],"items":[
              {"t":"box","x":0,"y":0,"w":40,"h":20,"bg":[200,100,50,255]},
              {"t":"box","x":0,"y":0,"w":20,"h":20,"bg":[100,100,100,255],
               "fx":{"x":0,"y":0,"w":20,"h":20,"blend":"multiply"}}]}"#,
            40.0,
            20.0,
        );
        let blended = px(&img, 10, 10);
        // 200 * 100 / 255 is about 78.
        assert!((i32::from(blended[0]) - 78).abs() < 4, "{blended:?}");
        assert_eq!(px(&img, 30, 10)[..3], [200, 100, 50]);
    }
}

#[cfg(test)]
mod capture_tests {
    use super::*;
    use image::{Rgb, RgbImage};

    fn solid(w: u32, h: u32, colour: [u8; 3]) -> DynamicImage {
        DynamicImage::ImageRgb8(RgbImage::from_pixel(w, h, Rgb(colour)))
    }

    #[test]
    fn a_whole_capture_becomes_a_band_at_its_place() {
        let band = compose_capture(
            None,
            [0.0, 400.0, 100.0, 300.0],
            &solid(200, 600, [9, 9, 9]),
        );
        assert_eq!(band.top, 400.0);
        assert_eq!(band.height, 300.0);
        assert!((band.scale - 2.0).abs() < 1e-6);
        assert_eq!(band.image.width(), 200);
        assert!(matches!(&*band.image, DynamicImage::ImageRgba8(_)));
    }

    #[test]
    fn a_strip_replaces_only_its_own_rows_and_columns() {
        let old = compose_capture(
            None,
            [0.0, 100.0, 100.0, 100.0],
            &solid(100, 100, [0, 0, 0]),
        );
        // A 20 x 10 piece at x 30, page y 150 (row 50 of the band).
        let strip = solid(20, 10, [255, 0, 0]);
        let band = compose_capture(Some(&old), [30.0, 150.0, 20.0, 10.0], &strip);
        let pixels = band.image.to_rgba8();
        assert_eq!(pixels.get_pixel(30, 50).0, [255, 0, 0, 255]);
        assert_eq!(pixels.get_pixel(49, 59).0, [255, 0, 0, 255]);
        assert_eq!(pixels.get_pixel(29, 50).0, [0, 0, 0, 255]);
        assert_eq!(pixels.get_pixel(50, 50).0, [0, 0, 0, 255]);
        assert_eq!(pixels.get_pixel(30, 49).0, [0, 0, 0, 255]);
        assert_eq!(pixels.get_pixel(30, 60).0, [0, 0, 0, 255]);
        assert_eq!((band.top, band.height, band.scale), (100.0, 100.0, 1.0));
    }

    #[test]
    fn strips_follow_the_band_scale() {
        let old = compose_capture(None, [0.0, 0.0, 100.0, 100.0], &solid(200, 200, [0, 0, 0]));
        let strip = solid(40, 20, [0, 255, 0]);
        let band = compose_capture(Some(&old), [10.0, 20.0, 20.0, 10.0], &strip);
        let pixels = band.image.to_rgba8();
        assert_eq!(pixels.get_pixel(20, 40).0, [0, 255, 0, 255]);
        assert_eq!(pixels.get_pixel(19, 40).0, [0, 0, 0, 255]);
    }
}
