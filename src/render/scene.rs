//! Drawing instructions Rover reads from a page.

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
    /// Whether the point is inside.
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }

    /// Whether this rectangle overlaps the vertical span.
    pub fn touches_span(&self, top: f32, bottom: f32) -> bool {
        self.y < bottom && self.y + self.h > top
    }
}

/// A linear gradient between two colors.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Gradient {
    /// CSS angle in degrees. 180 runs top to bottom.
    pub angle: f32,
    /// Start color.
    pub from: Rgba,
    /// End color.
    pub to: Rgba,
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
        /// Background gradient.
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
        /// CSS filter functions applied to this box: name and amount.
        #[serde(default)]
        fl: Vec<(String, f32)>,
        /// Clip rectangle from an ancestor.
        #[serde(default)]
        clip: Option<Rect>,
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
        /// CSS filter functions applied to this image: name and amount.
        #[serde(default)]
        fl: Vec<(String, f32)>,
        /// Clip rectangle from an ancestor.
        #[serde(default)]
        clip: Option<Rect>,
    },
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
    /// Bounds of the item.
    pub fn rect(&self) -> Rect {
        match self {
            Item::Box { rect, .. } | Item::Text { rect, .. } | Item::Image { rect, .. } => *rect,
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
}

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

    /// The topmost clickable region at a page point.
    pub fn hit_at(&self, x: f32, y: f32) -> Option<usize> {
        self.hits
            .iter()
            .enumerate()
            .rev()
            .find(|(_, hit)| hit.rect.contains(x, y))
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
    }
}
