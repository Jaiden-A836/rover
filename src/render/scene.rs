//! Drawing instructions Rover reads from a page.

use super::fonts::FontRule;
use crate::interaction::InteractiveKind;
use serde::Deserialize;

/// RGBA color, 0 to 255 per channel.
pub type Rgba = [u8; 4];

/// A rectangle in page (CSS pixel) coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct Rect {
    /// Left edge.
    pub x: f32,
    /// Top edge.
    pub y: f32,
    /// Width.
    pub w: f32,
    /// Height.
    pub h: f32,
}

impl Rect {
    /// The overlap of two rectangles, possibly empty.
    pub fn intersect(self, other: Rect) -> Rect {
        let x1 = self.x.max(other.x);
        let y1 = self.y.max(other.y);
        let x2 = (self.x + self.w).min(other.x + other.w);
        let y2 = (self.y + self.h).min(other.y + other.h);
        Rect {
            x: x1,
            y: y1,
            w: (x2 - x1).max(0.0),
            h: (y2 - y1).max(0.0),
        }
    }

    /// Whether the point is inside.
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }

    /// Whether this rectangle overlaps the vertical span.
    pub fn touches_span(&self, top: f32, bottom: f32) -> bool {
        self.y < bottom && self.y + self.h > top
    }
}

/// One color stop of a gradient.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Stop {
    /// Position as a fraction of the gradient line (linear) or radius (radial).
    pub p: f32,
    /// Color.
    pub c: Rgba,
}

/// A CSS linear or radial gradient with any number of stops.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Gradient {
    /// `l` for linear, `r` for radial.
    #[serde(default)]
    pub k: String,
    /// CSS angle in degrees for a linear gradient. 180 runs top to bottom.
    #[serde(default)]
    pub angle: f32,
    /// Radial center and radii, in pixels from the tile's top left.
    #[serde(default)]
    pub cx: f32,
    /// Radial center, vertical.
    #[serde(default)]
    pub cy: f32,
    /// Radial horizontal radius.
    #[serde(default)]
    pub rx: f32,
    /// Radial vertical radius.
    #[serde(default)]
    pub ry: f32,
    /// Color stops in order.
    #[serde(default)]
    pub st: Vec<Stop>,
    /// `repeating-linear-gradient` or `repeating-radial-gradient`.
    #[serde(default)]
    pub rep: bool,
    /// Size of one tile in pixels when `background-size` is smaller than the
    /// box. Empty means the gradient fills the box.
    #[serde(default)]
    pub tile: Option<[f32; 4]>,
    /// The tile repeats across the box.
    #[serde(default)]
    pub trep: bool,
}

/// One thing to paint, in paint order.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "t")]
pub enum Item {
    /// A background and border box.
    #[serde(rename = "box")]
    Box {
        /// Bounds.
        #[serde(flatten)]
        rect: Rect,
        /// Background color.
        #[serde(default)]
        bg: Option<Rgba>,
        /// One background gradient layer.
        #[serde(default)]
        grad: Option<Gradient>,
        /// Corner radius.
        #[serde(default)]
        r: f32,
        /// Border widths: top, right, bottom, left.
        #[serde(default)]
        bw: [f32; 4],
        /// Border colors in the same order.
        #[serde(default)]
        bc: [Rgba; 4],
        /// Outer box shadows, painted below the box.
        #[serde(default)]
        sh: Vec<Shadow>,
        /// Inset box shadows, painted inside the border.
        #[serde(default)]
        ins: Vec<Shadow>,
        /// CSS filter functions applied to this box: name and amount.
        #[serde(default)]
        fl: Vec<(String, f32)>,
        /// Clip rectangle from an ancestor.
        #[serde(default)]
        clip: Option<Rect>,
        /// Mask and blend mode from an ancestor.
        #[serde(default)]
        fx: Option<Effect>,
    },
    /// A run of text on one line.
    #[serde(rename = "text")]
    Text {
        /// Bounds of the line box.
        #[serde(flatten)]
        rect: Rect,
        /// The text.
        s: String,
        /// Font size in pixels.
        fs: f32,
        /// Font weight.
        #[serde(default = "default_weight")]
        fw: u32,
        /// Italic.
        #[serde(default)]
        it: bool,
        /// CSS font-family list.
        #[serde(default)]
        ff: String,
        /// Text color.
        c: Rgba,
        /// Underline or strike-through: 1 underline, 2 line-through.
        #[serde(default)]
        deco: u8,
        /// Letter spacing in pixels.
        #[serde(default)]
        ls: f32,
        /// Text shadows.
        #[serde(default)]
        sh: Vec<Shadow>,
        /// Clip rectangle from an ancestor.
        #[serde(default)]
        clip: Option<Rect>,
        /// Mask and blend mode from an ancestor.
        #[serde(default)]
        fx: Option<Effect>,
    },
    /// A frame from another site. Rover replaces it with that frame's own
    /// items before the scene reaches the painter.
    #[serde(rename = "frame")]
    Frame {
        /// Bounds.
        #[serde(flatten)]
        rect: Rect,
        /// The frame's address.
        src: String,
        /// Clip rectangle from an ancestor.
        #[serde(default)]
        clip: Option<Rect>,
    },
    /// An image, canvas, or SVG.
    #[serde(rename = "img")]
    Image {
        /// Bounds.
        #[serde(flatten)]
        rect: Rect,
        /// Element id, used to ask the browser for pixels.
        #[serde(default)]
        id: String,
        /// Cache key: a URL, a data URL, or `rover-svg:` plus an id.
        src: String,
        /// `fill`, `contain`, `cover`, or `none`.
        #[serde(default)]
        fit: String,
        /// Corner radius.
        #[serde(default)]
        r: f32,
        /// Opacity from 0 to 1.
        #[serde(default = "one")]
        o: f32,
        /// Position of the image in its box: each axis is a value and whether
        /// it is a percentage (otherwise CSS pixels).
        #[serde(default)]
        pos: Option<[(f32, bool); 2]>,
        /// Explicit size: each axis is a value and a kind (0 auto, 1 px, 2 %).
        #[serde(default)]
        sz: Option<[(f32, u8); 2]>,
        /// `repeat`, `repeat-x`, `repeat-y`, or `no-repeat`.
        #[serde(default)]
        rep: String,
        /// Paint the image's alpha in this color. This is how a CSS mask works.
        #[serde(default)]
        tint: Option<Rgba>,
        /// CSS filter functions applied to this image: name and amount.
        #[serde(default)]
        fl: Vec<(String, f32)>,
        /// Clip rectangle from an ancestor.
        #[serde(default)]
        clip: Option<Rect>,
        /// Mask and blend mode from an ancestor.
        #[serde(default)]
        fx: Option<Effect>,
    },
}

/// A gradient mask and blend mode that apply to an element and what it holds.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Effect {
    /// Area the mask covers.
    #[serde(flatten)]
    pub rect: Rect,
    /// `mask-image` gradient. Only its alpha matters.
    #[serde(default)]
    pub mask: Option<Gradient>,
    /// `mix-blend-mode` keyword, or empty for normal.
    #[serde(default)]
    pub blend: String,
}

/// One outer `box-shadow` layer.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Shadow {
    /// Horizontal offset.
    #[serde(default)]
    pub dx: f32,
    /// Vertical offset.
    #[serde(default)]
    pub dy: f32,
    /// Blur radius.
    #[serde(default)]
    pub b: f32,
    /// Spread distance.
    #[serde(default)]
    pub s: f32,
    /// Color.
    pub c: Rgba,
}

fn default_weight() -> u32 {
    400
}

fn one() -> f32 {
    1.0
}

impl Item {
    /// Move the item by `(dx, dy)` and clip it to `window`.
    pub fn shift(&mut self, dx: f32, dy: f32, window: Rect) {
        if let Item::Box { fx, .. } | Item::Text { fx, .. } | Item::Image { fx, .. } = self {
            if let Some(fx) = fx {
                fx.rect.x += dx;
                fx.rect.y += dy;
            }
        }
        let (rect, clip) = match self {
            Item::Box { rect, clip, .. }
            | Item::Text { rect, clip, .. }
            | Item::Image { rect, clip, .. }
            | Item::Frame { rect, clip, .. } => (rect, clip),
        };
        rect.x += dx;
        rect.y += dy;
        let moved = clip.map(|c| Rect {
            x: c.x + dx,
            y: c.y + dy,
            ..c
        });
        *clip = Some(match moved {
            Some(c) => c.intersect(window),
            None => window,
        });
        if let Item::Image { id, .. } = self {
            // The element lives in another document; only its address is useful.
            id.clear();
        }
    }

    /// Bounds of the item.
    pub fn rect(&self) -> Rect {
        match self {
            Item::Box { rect, .. }
            | Item::Text { rect, .. }
            | Item::Image { rect, .. }
            | Item::Frame { rect, .. } => *rect,
        }
    }
}

/// Something the user can click or type into.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Hit {
    /// Bounds.
    #[serde(flatten)]
    pub rect: Rect,
    /// Element id from Rover's marker attribute.
    pub id: String,
    /// Link target, when this is a link.
    #[serde(default)]
    pub href: Option<String>,
    /// What activating it does.
    pub k: InteractiveKind,
    /// Short label for the status line.
    #[serde(default)]
    pub label: String,
}

/// Everything needed to paint a page.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Scene {
    /// Layout width in CSS pixels.
    pub width: f32,
    /// Full document height in CSS pixels.
    pub height: f32,
    /// Canvas color.
    #[serde(default = "white")]
    pub bg: Rgba,
    /// Paint list in order.
    pub items: Vec<Item>,
    /// Clickable regions in document order.
    #[serde(default)]
    pub hits: Vec<Hit>,
    /// Page change counter when this scene was read.
    #[serde(default)]
    pub rev: u64,
    /// Part of a long page the items cover, top and bottom in CSS pixels.
    #[serde(default)]
    pub win: Option<(f32, f32)>,
    /// `@font-face` rules the page script could read.
    #[serde(default)]
    pub fonts: Vec<FontRule>,
    /// Style sheets the page script could not read.
    #[serde(default)]
    pub sheets: Vec<String>,
}

/// Extra pixels around a changed item for shadows and blur.
const SPAN_PAD: f32 = 48.0;

fn white() -> Rgba {
    [255, 255, 255, 255]
}

impl Scene {
    /// Parse the JSON text returned by [`super::script::scene_script`].
    pub fn parse(text: &str) -> Result<Self, crate::error::RoverError> {
        let scene: Scene = serde_json::from_str(text).map_err(|err| {
            crate::error::RoverError::Protocol(format!("the page layout was not readable: {err}"))
        })?;
        if !scene.width.is_finite() || scene.width < 1.0 || !scene.height.is_finite() {
            return Err(crate::error::RoverError::Protocol(
                "the page layout had no size".into(),
            ));
        }
        Ok(scene)
    }

    /// The vertical span of page pixels that differ from `old`, or `None` when
    /// the whole page must be repainted (its size or background changed).
    ///
    /// Items that match at the start and the end are skipped; the span covers
    /// the items in between, padded for shadows and blur.
    pub fn changed_span(&self, old: &Scene) -> Option<Option<(f32, f32)>> {
        if self.width != old.width || self.height != old.height || self.bg != old.bg {
            return None;
        }
        let (a, b) = (&old.items, &self.items);
        let prefix = a.iter().zip(b).take_while(|(x, y)| x == y).count();
        if prefix == a.len() && prefix == b.len() {
            return Some(None);
        }
        let suffix = a[prefix..]
            .iter()
            .rev()
            .zip(b[prefix..].iter().rev())
            .take_while(|(x, y)| x == y)
            .count();
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        for item in a[prefix..a.len() - suffix]
            .iter()
            .chain(&b[prefix..b.len() - suffix])
        {
            let rect = item.rect();
            lo = lo.min(rect.y);
            hi = hi.max(rect.y + rect.h);
        }
        Some(Some((lo - SPAN_PAD, hi + SPAN_PAD)))
    }

    /// Positions of frames from other sites, with their sizes in CSS pixels.
    pub fn frames(&self) -> Vec<(usize, String, u32, u32)> {
        self.items
            .iter()
            .enumerate()
            .filter_map(|(index, item)| match item {
                Item::Frame { rect, src, .. } => Some((
                    index,
                    src.clone(),
                    rect.w.round() as u32,
                    rect.h.round() as u32,
                )),
                _ => None,
            })
            .collect()
    }

    /// Replace frame items by the items of the scenes loaded for them.
    ///
    /// The frame's items move to the frame's place on this page, are clipped to
    /// it, and keep their order. Their clickable regions are not carried over,
    /// because they belong to another document. Frames without a loaded scene
    /// are dropped.
    pub fn embed_frames(&mut self, mut loaded: std::collections::HashMap<usize, Scene>) {
        let mut items = Vec::with_capacity(self.items.len());
        for (index, item) in std::mem::take(&mut self.items).into_iter().enumerate() {
            let Item::Frame { rect, clip, .. } = item else {
                items.push(item);
                continue;
            };
            let Some(inner) = loaded.remove(&index) else {
                continue;
            };
            let window = match clip {
                Some(clip) => clip.intersect(rect),
                None => rect,
            };
            items.push(Item::Box {
                rect,
                bg: Some(inner.bg),
                grad: None,
                r: 0.0,
                bw: [0.0; 4],
                bc: [[0; 4]; 4],
                sh: Vec::new(),
                ins: Vec::new(),
                fl: Vec::new(),
                clip: Some(window),
                fx: None,
            });
            for mut inner_item in inner
                .items
                .into_iter()
                .filter(|item| !matches!(item, Item::Frame { .. }))
            {
                inner_item.shift(rect.x, rect.y, window);
                items.push(inner_item);
            }
        }
        self.items = items;
    }

    /// The topmost clickable region at a page point.
    pub fn hit_at(&self, x: f32, y: f32) -> Option<usize> {
        self.hits
            .iter()
            .enumerate()
            .rev()
            .find(|(_, hit)| hit.rect.contains(x, y))
            .map(|(index, _)| index)
    }

    /// A copy without text runs, for drawing where terminal characters carry the text.
    pub fn without_text(&self) -> Scene {
        Scene {
            items: self
                .items
                .iter()
                .filter(|item| !matches!(item, Item::Text { .. }))
                .cloned()
                .collect(),
            ..self.clone()
        }
    }

    /// The hit at a point, or else the closest one within `slack` pixels.
    ///
    /// A terminal cell is far larger than a line of small text, so a click a
    /// cell away from a link still means the link.
    pub fn hit_near(&self, x: f32, y: f32, slack: f32) -> Option<usize> {
        if let Some(index) = self.hit_at(x, y) {
            return Some(index);
        }
        self.hits
            .iter()
            .enumerate()
            .filter_map(|(index, hit)| {
                let rect = &hit.rect;
                let dx = (rect.x - x).max(x - (rect.x + rect.w)).max(0.0);
                let dy = (rect.y - y).max(y - (rect.y + rect.h)).max(0.0);
                let distance = dx.hypot(dy);
                (distance <= slack).then_some((index, distance))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0)))
            .map(|(index, _)| index)
    }

    /// Image sources the scene needs, with the element id to read each from.
    pub fn image_sources(&self) -> Vec<(String, String)> {
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for item in &self.items {
            if let Item::Image { id, src, .. } = item {
                if !src.is_empty() && seen.insert(src.clone()) {
                    out.push((id.clone(), src.clone()));
                }
            }
        }
        out
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_scene_and_finds_hits() {
        let scene = Scene::parse(
            r#"{"width":100,"height":50,"items":[
                {"t":"box","x":0,"y":0,"w":100,"h":50,"bg":[1,2,3,255]},
                {"t":"text","x":4,"y":4,"w":30,"h":12,"s":"Hi","fs":12,"c":[0,0,0,255]}],
              "hits":[{"x":4,"y":4,"w":30,"h":12,"id":"r1","href":"https://a.test/","k":"link"}]}"#,
        )
        .unwrap();
        assert_eq!(scene.items.len(), 2);
        assert_eq!(scene.hit_at(5.0, 5.0), Some(0));
        assert_eq!(scene.hit_at(90.0, 40.0), None);
        // A click just outside a small link still reaches it, a far one does not.
        assert_eq!(scene.hit_near(5.0, 20.0, 8.0), Some(0));
        assert_eq!(scene.hit_near(90.0, 40.0, 8.0), None);
    }
}
