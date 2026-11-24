//! Paints a [`Scene`] into pixels with Rover's own code.
//!
//! The scene becomes an SVG document that `resvg` draws, using fonts installed
//! on this computer. Only the band of the page near the viewport is painted.

use super::scene::{Gradient, Item, Rect, Rgba, Scene};
use base64::Engine;
use image::{DynamicImage, RgbaImage};
use resvg::usvg;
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
    let scene = &request.scene;
    let top = request.top.max(0.0);
    let height = request.height.min((scene.height - top).max(1.0)).max(1.0);
    let mut scale = request.scale.clamp(0.25, 3.0);
    let max_scale = MAX_EDGE as f32 / scene.width.max(height);
    if scale > max_scale {
        scale = max_scale;
    }
    let pixel_w = (scene.width * scale).ceil().max(1.0) as u32;
    let pixel_h = (height * scale).ceil().max(1.0) as u32;
    let svg = build_svg(scene, &request.images, top, height, scale);
    let tree = usvg::Tree::from_str(&svg, options())
        .map_err(|err| format!("the page could not be painted: {err}"))?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(pixel_w, pixel_h)
        .ok_or_else(|| "the page is too large to paint".to_string())?;
    let transform = resvg::tiny_skia::Transform::from_scale(
        pixel_w as f32 / scene.width,
        pixel_h as f32 / height,
    );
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

fn build_svg(
    scene: &Scene,
    images: &HashMap<String, Arc<DynamicImage>>,
    top: f32,
    height: f32,
    scale: f32,
) -> String {
    let bottom = top + height;
    let mut defs = String::new();
    let mut body = String::new();
    let mut clips: HashMap<[i32; 4], usize> = HashMap::new();
    let mut gradients = 0usize;
    let mut filters = 0usize;
    let _ = write!(
        body,
        r#"<rect x="0" y="{top}" width="{w}" height="{height}" fill="{bg}"{op}/>"#,
        w = scene.width,
        bg = hex(scene.bg),
        op = opacity_attr("fill-opacity", scene.bg[3]),
    );
    for item in &scene.items {
        let rect = item.rect();
        if !rect.touches_span(top, bottom) || rect.w <= 0.0 || rect.h <= 0.0 {
            continue;
        }
        let clip = match item {
            Item::Box { clip, .. } | Item::Text { clip, .. } | Item::Image { clip, .. } => *clip,
        };
        let open = clip_open(clip, &mut clips, &mut defs, &mut body);
        match item {
            Item::Box {
                rect,
                bg,
                grad,
                r,
                bw,
                bc,
                sh,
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
                ..
            } => paint_text(&mut body, *rect, s, *fs, *fw, *it, ff, *c, *deco, *ls),
            Item::Image {
                rect,
                src,
                fit,
                r,
                o,
                fl,
                ..
            } => {
                if let Some(image) = images.get(src) {
                    let filtered = filter_open(fl, &mut defs, &mut body, &mut filters);
                    paint_image(
                        &mut body, &mut defs, &mut clips, *rect, image, fit, *r, *o, scale,
                    );
                    if filtered {
                        body.push_str("</g>");
                    }
                }
            }
        }
        if open {
            body.push_str("</g>");
        }
    }
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="{w}" height="{height}" viewBox="0 {top} {w} {height}"><defs>{defs}</defs>{body}</svg>"#,
        w = scene.width,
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
        let id = *gradients;
        *gradients += 1;
        let angle = grad.angle.to_radians();
        let (dx, dy) = (angle.sin(), -angle.cos());
        let _ = write!(
            defs,
            r#"<linearGradient id="g{id}" x1="{:.3}" y1="{:.3}" x2="{:.3}" y2="{:.3}"><stop offset="0" stop-color="{}"{}/><stop offset="1" stop-color="{}"{}/></linearGradient>"#,
            0.5 - dx / 2.0,
            0.5 - dy / 2.0,
            0.5 + dx / 2.0,
            0.5 + dy / 2.0,
            hex(grad.from),
            opacity_attr("stop-opacity", grad.from[3]),
            hex(grad.to),
            opacity_attr("stop-opacity", grad.to[3]),
        );
        let _ = write!(
            body,
            r#"<rect x="{}" y="{}" width="{}" height="{}" rx="{radius}" fill="url(#g{id})"/>"#,
            rect.x, rect.y, rect.w, rect.h
        );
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

#[allow(clippy::too_many_arguments)]
fn paint_text(
    body: &mut String,
    rect: Rect,
    text: &str,
    size: f32,
    weight: u32,
    italic: bool,
    family: &str,
    color: Rgba,
    deco: u8,
    spacing: f32,
) {
    let size = size.clamp(1.0, 400.0);
    let baseline = rect.y + rect.h / 2.0 + size * 0.32;
    let decoration = match deco {
        1 => r#" text-decoration="underline""#,
        2 => r#" text-decoration="line-through""#,
        _ => "",
    };
    let _ = write!(
        body,
        r#"<text x="{}" y="{baseline}" font-size="{size}" font-weight="{}" font-family="{}"{}{decoration} fill="{}"{}{} xml:space="preserve">{}</text>"#,
        rect.x,
        weight.clamp(100, 900),
        family_attr(family),
        if italic {
            r#" font-style="italic""#
        } else {
            ""
        },
        hex(color),
        opacity_attr("fill-opacity", color[3]),
        if spacing.abs() > 0.01 {
            format!(r#" letter-spacing="{spacing}""#)
        } else {
            String::new()
        },
        escape(text),
    );
}

#[allow(clippy::too_many_arguments)]
fn paint_image(
    body: &mut String,
    defs: &mut String,
    clips: &mut HashMap<[i32; 4], usize>,
    rect: Rect,
    image: &DynamicImage,
    fit: &str,
    radius: f32,
    opacity: f32,
    scale: f32,
) {
    let target_w = (rect.w * scale).ceil().clamp(1.0, 2400.0) as u32;
    let target_h = (rect.h * scale).ceil().clamp(1.0, 2400.0) as u32;
    let (iw, ih) = (image.width().max(1), image.height().max(1));
    let (draw_w, draw_h) = match fit {
        "cover" => {
            let k = (target_w as f32 / iw as f32).max(target_h as f32 / ih as f32);
            (iw as f32 * k, ih as f32 * k)
        }
        "contain" => {
            let k = (target_w as f32 / iw as f32).min(target_h as f32 / ih as f32);
            (iw as f32 * k, ih as f32 * k)
        }
        "none" => (iw as f32 * scale, ih as f32 * scale),
        _ => (target_w as f32, target_h as f32),
    };
    let draw_w = draw_w.round().clamp(1.0, 4000.0) as u32;
    let draw_h = draw_h.round().clamp(1.0, 4000.0) as u32;
    let resized = if (draw_w, draw_h) == (iw, ih) {
        image.clone()
    } else {
        image.resize_exact(draw_w, draw_h, image::imageops::FilterType::Triangle)
    };
    let mut png = Vec::new();
    if resized
        .write_with_encoder(image::codecs::png::PngEncoder::new(&mut png))
        .is_err()
    {
        return;
    }
    let data = base64::engine::general_purpose::STANDARD.encode(png);
    let w = draw_w as f32 / scale;
    let h = draw_h as f32 / scale;
    let x = rect.x + (rect.w - w) / 2.0;
    let y = rect.y + (rect.h - h) / 2.0;
    let key = [
        rect.x.round() as i32,
        rect.y.round() as i32,
        rect.w.round() as i32,
        rect.h.round() as i32,
    ];
    let next = clips.len() + 100_000;
    let id = *clips.entry(key).or_insert_with(|| {
        let _ = write!(
            defs,
            r#"<clipPath id="c{next}"><rect x="{}" y="{}" width="{}" height="{}" rx="{}"/></clipPath>"#,
            rect.x,
            rect.y,
            rect.w,
            rect.h,
            radius.min(rect.w / 2.0).min(rect.h / 2.0).max(0.0)
        );
        next
    });
    let _ = write!(
        body,
        r#"<g clip-path="url(#c{id})"><image x="{x}" y="{y}" width="{w}" height="{h}" opacity="{opacity}" preserveAspectRatio="none" xlink:href="data:image/png;base64,{data}"/></g>"#
    );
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
    let cleaned: String = family
        .chars()
        .filter(|ch| ch.is_alphanumeric() || matches!(ch, ' ' | ',' | '-' | '_' | '.'))
        .collect();
    let cleaned = cleaned.trim();
    if cleaned.is_empty() {
        "sans-serif".into()
    } else {
        cleaned.to_string()
    }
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
}
