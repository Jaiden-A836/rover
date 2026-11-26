//! Shared page-extraction script.
//!
//! Both browser adapters run this script in the page so Rover does not carry
//! its own HTML or JavaScript engine. The script returns JSON text.

use crate::content::{Block, PageContent};
use crate::error::RoverError;
use crate::security::{MAX_TEXT_LEN, MAX_URL_LEN, sanitize_terminal_text};

/// JavaScript that serializes a readable view of the current document.
pub fn extraction_script() -> &'static str {
    r#"(function() {
  try {
    var MAX_BLOCKS = 1200;
    var MAX_TEXT = 500;
    var skip = { SCRIPT:1, STYLE:1, NOSCRIPT:1, CANVAS:1, TEMPLATE:1, HEAD:1 };
    var blocks = [];
    function clip(value) {
      var text = String(value || "").replace(/\s+/g, " ").trim();
      if (text.length > MAX_TEXT) text = text.slice(0, MAX_TEXT);
      return text;
    }
    // innerText is empty for content inside collapsed menus, so fall back
    // to the raw text.
    function textOf(el) {
      return clip(el.innerText) || clip(el.textContent);
    }
    function ensureId(el) {
      var id = el.getAttribute("data-rover-id");
      if (!id) {
        id = "r" + Math.random().toString(36).slice(2, 10);
        el.setAttribute("data-rover-id", id);
      }
      return id;
    }
    function push(block) {
      if (blocks.length < MAX_BLOCKS) blocks.push(block);
    }
    function linkOf(anchor) {
      var href = anchor.href || "";
      if (!href) return;
      push({ type: "link", text: textOf(anchor) || href, href: href, id: ensureId(anchor) });
    }
    function pushImage(el, caption) {
      if (!el || el.tagName !== "IMG") return;
      var w = el.naturalWidth || 0;
      var h = el.naturalHeight || 0;
      if (w && h && w <= 2 && h <= 2) return;
      var src = el.currentSrc || el.src || "";
      if (!src) return;
      var id = ensureId(el);
      if (src.length > 2000) src = "rover-image:" + id;
      push({ type: "image", alt: clip(el.alt || ""), src: src, id: id, width: w, height: h, caption: caption || "" });
    }
    function walk(el) {
      if (!el || el.nodeType !== 1 || blocks.length >= MAX_BLOCKS) return;
      var tag = el.tagName;
      if (skip[tag] || el.hidden) return;
      if (el.getAttribute && el.getAttribute("aria-hidden") === "true") return;
      if (tag === "FIGURE") {
        var figureImage = el.querySelector("img");
        var captionEl = el.querySelector("figcaption");
        if (figureImage) pushImage(figureImage, captionEl ? clip(captionEl.innerText) : "");
        return;
      }
      if (tag === "SVG") {
        var box = el.getBoundingClientRect();
        var svgId = ensureId(el);
        var svgW = Math.round(box.width) || 0;
        var svgH = Math.round(box.height) || 0;
        if (svgW > 2 && svgH > 2) {
          push({ type: "image", alt: clip(el.getAttribute("aria-label") || ""), src: "rover-svg:" + svgId, id: svgId, width: svgW, height: svgH, caption: "" });
        }
        return;
      }
      if (/^H[1-6]$/.test(tag)) {
        el.querySelectorAll("img").forEach(function(img) { pushImage(img, ""); });
        push({ type: "heading", level: Number(tag.substring(1)), text: clip(el.innerText) });
        el.querySelectorAll("a[href]").forEach(linkOf);
        return;
      }
      if (tag === "P" || tag === "BLOCKQUOTE") {
        el.querySelectorAll("img").forEach(function(img) { pushImage(img, ""); });
        var paragraph = clip(el.innerText);
        if (paragraph) push({ type: "paragraph", text: paragraph });
        el.querySelectorAll("a[href]").forEach(linkOf);
        el.querySelectorAll("input,textarea,select,button").forEach(walk);
        return;
      }
      if (tag === "PRE") {
        push({ type: "code", text: String(el.innerText || "").slice(0, 2000) });
        return;
      }
      if (tag === "A" && el.href) {
        el.querySelectorAll("img").forEach(function(img) { pushImage(img, ""); });
        linkOf(el);
        return;
      }
      if (tag === "IMG") {
        pushImage(el, "");
        return;
      }
      if (tag === "UL" || tag === "OL") {
        var items = [];
        var children = el.children || [];
        for (var i = 0; i < children.length && items.length < 40; i++) {
          if (children[i].tagName === "LI") items.push(textOf(children[i]));
        }
        push({ type: "list", ordered: tag === "OL", items: items });
        el.querySelectorAll("a[href]").forEach(linkOf);
        return;
      }
      if (tag === "TABLE") {
        var rows = [];
        var trs = el.querySelectorAll("tr");
        for (var r = 0; r < trs.length && rows.length < 20; r++) {
          var cells = [];
          var cols = trs[r].querySelectorAll("th,td");
          for (var c = 0; c < cols.length && cells.length < 6; c++) cells.push(clip(cols[c].innerText));
          rows.push(cells);
        }
        push({ type: "table", rows: rows });
        return;
      }
      if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") {
        var typ = String(el.getAttribute("type") || (tag === "INPUT" ? "text" : tag)).toLowerCase();
        var name = el.getAttribute("aria-label") || el.getAttribute("name") || el.getAttribute("placeholder") || el.id || typ;
        if (typ === "hidden") return;
        if (typ === "password") {
          push({ type: "field", id: ensureId(el), name: clip(name), field: "password", value: "" });
          return;
        }
        if (typ === "submit" || typ === "button" || typ === "image") {
          push({ type: "button", id: ensureId(el), text: clip(el.value || name) });
          return;
        }
        if (typ === "file") {
          push({ type: "field", id: ensureId(el), name: clip(name), field: "file", value: "" });
          return;
        }
        var value = (typ === "checkbox" || typ === "radio") ? (el.checked ? "checked" : "unchecked") : clip(el.value || "");
        push({ type: "field", id: ensureId(el), name: clip(name), field: typ, value: value });
        return;
      }
      if (tag === "BUTTON") {
        push({ type: "button", id: ensureId(el), text: clip(el.innerText) || "button" });
        return;
      }
      var kids = el.children || [];
      for (var k = 0; k < kids.length; k++) walk(kids[k]);
    }
    if (document.body) walk(document.body);
    return JSON.stringify({ title: document.title || "", url: location.href, ready: document.readyState, blocks: blocks });
  } catch (e) {
    return JSON.stringify({ title: document.title || "", url: (location && location.href) || "", ready: document.readyState || "", blocks: [], error: String(e) });
  }
})()"#
}

#[derive(serde::Deserialize)]
struct RawPage {
    title: Option<String>,
    url: Option<String>,
    blocks: Vec<Block>,
    error: Option<String>,
}

/// Parse the JSON text returned by [`extraction_script`].
pub fn parse_extraction(json_text: &str) -> Result<PageContent, RoverError> {
    let raw: RawPage = serde_json::from_str(json_text)
        .map_err(|err| RoverError::Protocol(format!("page content was not readable: {err}")))?;
    let mut content = PageContent {
        title: limit(&sanitize_terminal_text(
            raw.title.unwrap_or_default().as_str(),
        )),
        url: sanitize_terminal_text(raw.url.unwrap_or_default().as_str()),
        blocks: Vec::with_capacity(raw.blocks.len()),
        error: raw.error.map(|err| limit(&sanitize_terminal_text(&err))),
    };
    if content.url.chars().count() > MAX_URL_LEN {
        content.url.truncate(MAX_URL_LEN);
    }
    for block in raw.blocks {
        content.blocks.push(sanitize_block(block));
    }
    Ok(content)
}

fn sanitize_block(block: Block) -> Block {
    match block {
        Block::Heading { level, text } => Block::Heading {
            level: level.clamp(1, 6),
            text: limit(&sanitize_terminal_text(&text)),
        },
        Block::Paragraph { text } => Block::Paragraph {
            text: limit(&sanitize_terminal_text(&text)),
        },
        Block::Link { text, href, id } => Block::Link {
            text: limit(&sanitize_terminal_text(&text)),
            href: sanitize_terminal_text(&href),
            id: safe_id(&id),
        },
        Block::List { ordered, items } => Block::List {
            ordered,
            items: items
                .into_iter()
                .take(40)
                .map(|item| limit(&sanitize_terminal_text(&item)))
                .collect(),
        },
        Block::Table { rows } => Block::Table {
            rows: rows
                .into_iter()
                .take(20)
                .map(|row| {
                    row.into_iter()
                        .take(6)
                        .map(|cell| limit(&sanitize_terminal_text(&cell)))
                        .collect()
                })
                .collect(),
        },
        Block::Image {
            alt,
            src,
            id,
            width,
            height,
            caption,
        } => Block::Image {
            alt: limit(&sanitize_terminal_text(&alt)),
            src: sanitize_terminal_text(&src),
            id: if id.is_empty() {
                String::new()
            } else {
                safe_id(&id)
            },
            width: width.min(20_000),
            height: height.min(20_000),
            caption: limit(&sanitize_terminal_text(&caption)),
        },
        Block::Code { text } => Block::Code {
            text: sanitize_terminal_text(&text).chars().take(2_000).collect(),
        },
        Block::Field {
            id,
            name,
            field,
            value,
        } => {
            let field = sanitize_terminal_text(&field).to_ascii_lowercase();
            Block::Field {
                id: safe_id(&id),
                name: limit(&sanitize_terminal_text(&name)),
                field: field.clone(),
                value: if field == "password" {
                    String::new()
                } else {
                    limit(&sanitize_terminal_text(&value))
                },
            }
        }
        Block::Button { id, text } => Block::Button {
            id: safe_id(&id),
            text: limit(&sanitize_terminal_text(&text)),
        },
    }
}

fn limit(text: &str) -> String {
    text.chars().take(MAX_TEXT_LEN).collect()
}

/// Bytes the page returned for one image element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImagePayload {
    /// Encoded image bytes, or SVG text.
    Bytes(Vec<u8>),
    /// The element exists but has not finished loading.
    Pending,
    /// The canvas was tainted. `src` is the URL the browser displayed.
    Tainted { src: String },
    /// The page could not produce pixels.
    Error(String),
}

/// Turns an inline `<svg>` into a stand-alone SVG document: it gets the size it
/// is drawn at, its computed paint, and copies of the symbols and gradients it
/// refers to elsewhere in the page.
const SVG_JS: &str = r###"function roverSvg(el) {
  var clone = el.cloneNode(true), box = el.getBoundingClientRect();
  var w = box.width || parseFloat(el.getAttribute("width")) || 0, h = box.height || parseFloat(el.getAttribute("height")) || 0;
  if (!(w > 0 && h > 0)) return null;
  clone.setAttribute("xmlns", "http://www.w3.org/2000/svg");
  clone.setAttribute("xmlns:xlink", "http://www.w3.org/1999/xlink");
  if (!clone.getAttribute("viewBox")) {
    var aw = parseFloat(el.getAttribute("width")), ah = parseFloat(el.getAttribute("height"));
    clone.setAttribute("viewBox", "0 0 " + (aw > 0 ? aw : w) + " " + (ah > 0 ? ah : h));
  }
  clone.setAttribute("width", w); clone.setAttribute("height", h);
  clone.style.color = getComputedStyle(el).color;
  var paint = ["fill", "stroke", "stroke-width", "fill-opacity", "stroke-opacity", "opacity", "stroke-linecap", "stroke-linejoin", "fill-rule"];
  var drawn = /^(path|circle|rect|ellipse|line|polyline|polygon|text|tspan|g|use)$/;
  var from = el.querySelectorAll("*"), to = clone.querySelectorAll("*");
  if (from.length <= 500) {
    for (var i = 0; i < from.length; i++) {
      var tag = from[i].tagName.toLowerCase();
      if (!drawn.test(tag)) continue;
      var cs = getComputedStyle(from[i]);
      if (cs.display === "none") { to[i].setAttribute("display", "none"); continue; }
      for (var k = 0; k < paint.length; k++) {
        var v = cs.getPropertyValue(paint[k]);
        if (!v) continue;
        to[i].setAttribute(paint[k], v.replace(/url\(["']?[^#)]*#/, "url(#").replace(/["']\)/, ")"));
      }
    }
  }
  var defs = null, added = {};
  function need(root) {
    var found = [], text = new XMLSerializer().serializeToString(root), re = /(?:href="#|url\(#)([^"')]+)/g, m;
    while ((m = re.exec(text)) !== null) found.push(m[1]);
    return found;
  }
  for (var round = 0; round < 3; round++) {
    var ids = need(clone), more = false;
    for (var j = 0; j < ids.length; j++) {
      var id = ids[j];
      if (added[id]) continue;
      added[id] = true;
      var inside = false;
      try { inside = !!clone.querySelector('[id="' + id.replace(/"/g, "") + '"]'); } catch (e) {}
      if (inside) continue;
      var ref = el.ownerDocument.getElementById(id);
      if (!ref) continue;
      if (!defs) { defs = el.ownerDocument.createElementNS("http://www.w3.org/2000/svg", "defs"); clone.insertBefore(defs, clone.firstChild); }
      defs.appendChild(ref.cloneNode(true));
      more = true;
    }
    if (!more) break;
  }
  return new XMLSerializer().serializeToString(clone);
}"###;

/// Script that rasterizes one image element already marked by extraction.
pub fn image_script(id: &str) -> String {
    let id = safe_id(id);
    let svg = SVG_JS;
    format!(
        r#"(function() {{
  var el = document.querySelector('[data-rover-id="{id}"]');
  if (!el) {{
    var frames = document.querySelectorAll("iframe");
    for (var f = 0; f < frames.length && !el; f++) {{
      try {{ el = frames[f].contentDocument.querySelector('[data-rover-id="{id}"]'); }} catch (e) {{}}
    }}
  }}
  if (!el) return JSON.stringify({{ kind: "error", message: "missing" }});
  if (el.tagName.toLowerCase() === "svg") {{
    {svg}
    var xml = roverSvg(el);
    if (!xml) return JSON.stringify({{ kind: "error", message: "svg has no size" }});
    if (xml.length > 400000) return JSON.stringify({{ kind: "error", message: "svg is too large" }});
    return JSON.stringify({{ kind: "svg", data: xml }});
  }}
  var bgUrl = el.getAttribute("data-rover-bg");
  if (bgUrl && (el.tagName !== "IMG" || !el.naturalWidth)) return JSON.stringify({{ kind: "tainted", src: bgUrl }});
  var img = el.tagName === "IMG" ? el : null;
  if (!img) return JSON.stringify({{ kind: "error", message: "not an image" }});
  if (!img.complete || !img.naturalWidth) return JSON.stringify({{ kind: "pending" }});
  var shown = img.getBoundingClientRect();
  var max = Math.min(1800, Math.max(640, Math.ceil(Math.max(shown.width, shown.height) * 2)));
  var scale = Math.min(1, max / Math.max(img.naturalWidth, img.naturalHeight));
  var w = Math.max(1, Math.round(img.naturalWidth * scale));
  var h = Math.max(1, Math.round(img.naturalHeight * scale));
  var canvas = document.createElement("canvas");
  canvas.width = w;
  canvas.height = h;
  try {{
    canvas.getContext("2d").drawImage(img, 0, 0, w, h);
    var url = canvas.toDataURL("image/png");
    var comma = url.indexOf(",");
    return JSON.stringify({{ kind: "png", data: comma >= 0 ? url.slice(comma + 1) : "" }});
  }} catch (e) {{
    return JSON.stringify({{ kind: "tainted", src: img.currentSrc || img.src || "" }});
  }}
}})()"#
    )
}

/// Script that loads a picture by address with the page's own decoder and
/// returns it as PNG. It reads formats Rover cannot decode itself, such as
/// AVIF, and works for any host that allows cross-origin reads. The result
/// arrives as a promise, so it needs an awaiting evaluation.
pub fn decode_script(url: &str) -> String {
    let url = serde_json::to_string(url).unwrap_or_else(|_| "\"\"".into());
    format!(
        r#"new Promise(function(done) {{
  var fail = function(message) {{ done(JSON.stringify({{ kind: "error", message: message }})); }};
  var img = new Image();
  img.crossOrigin = "anonymous";
  img.onload = function() {{
    try {{
      var max = 1800;
      var scale = Math.min(1, max / Math.max(img.naturalWidth, img.naturalHeight, 1));
      var canvas = document.createElement("canvas");
      canvas.width = Math.max(1, Math.round(img.naturalWidth * scale));
      canvas.height = Math.max(1, Math.round(img.naturalHeight * scale));
      canvas.getContext("2d").drawImage(img, 0, 0, canvas.width, canvas.height);
      var data = canvas.toDataURL("image/png");
      done(JSON.stringify({{ kind: "png", data: data.slice(data.indexOf(",") + 1) }}));
    }} catch (e) {{ fail(String(e)); }}
  }};
  img.onerror = function() {{ fail("the page could not read this picture"); }};
  setTimeout(function() {{ fail("the picture took too long"); }}, 12000);
  img.src = {url};
}})"#
    )
}

/// Parse the JSON text returned by [`image_script`].
pub fn parse_image_payload(json_text: &str) -> Result<ImagePayload, RoverError> {
    let value: serde_json::Value = serde_json::from_str(json_text)
        .map_err(|err| RoverError::Protocol(format!("image data was not readable: {err}")))?;
    let kind = value
        .get("kind")
        .and_then(|item| item.as_str())
        .unwrap_or("");
    match kind {
        "pending" => Ok(ImagePayload::Pending),
        "tainted" => Ok(ImagePayload::Tainted {
            src: value
                .get("src")
                .and_then(|item| item.as_str())
                .unwrap_or("")
                .to_string(),
        }),
        "png" => {
            let data = value
                .get("data")
                .and_then(|item| item.as_str())
                .unwrap_or("");
            let bytes = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, data)
                .map_err(|_| RoverError::Protocol("image pixels were not valid base64".into()))?;
            if bytes.len() > crate::media::MAX_BYTES {
                return Err(RoverError::Protocol("the image is too large".into()));
            }
            Ok(ImagePayload::Bytes(bytes))
        }
        "svg" => {
            let data = value
                .get("data")
                .and_then(|item| item.as_str())
                .unwrap_or("")
                .to_string();
            if data.len() > crate::media::MAX_BYTES {
                return Err(RoverError::Protocol("the svg is too large".into()));
            }
            Ok(ImagePayload::Bytes(data.into_bytes()))
        }
        _ => Ok(ImagePayload::Error(
            value
                .get("message")
                .and_then(|item| item.as_str())
                .unwrap_or("the image could not be read")
                .to_string(),
        )),
    }
}

fn safe_id(id: &str) -> String {
    let cleaned: String = id
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || *ch == '_' || *ch == '-')
        .take(64)
        .collect();
    if cleaned.is_empty() {
        "invalid".into()
    } else {
        cleaned
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn parses_blocks_and_drops_password_values() {
        let json = r#"{
            "title": "Hi\u001b[31m",
            "url": "https://example.com",
            "blocks": [
                {"type":"heading","level":1,"text":"Hello"},
                {"type":"link","text":"Docs","href":"https://example.com/docs","id":"r1"},
                {"type":"field","id":"pw","name":"password","field":"password","value":"secret"}
            ]
        }"#;
        let page = parse_extraction(json).unwrap();
        assert_eq!(page.title, "Hi");
        assert!(matches!(page.blocks[2], Block::Field { ref value, .. } if value.is_empty()));
    }

    #[test]
    fn parses_image_metadata_and_a_png_payload() {
        let json = r#"{"title":"","url":"https://example.com","blocks":[{"type":"image","alt":"Cat","src":"https://example.com/cat.png","id":"img1","width":32,"height":16,"caption":"A cat"}]}"#;
        let page = parse_extraction(json).unwrap();
        match &page.blocks[0] {
            Block::Image {
                alt,
                width,
                height,
                caption,
                id,
                ..
            } => {
                assert_eq!(alt, "Cat");
                assert_eq!((*width, *height), (32, 16));
                assert_eq!(caption, "A cat");
                assert_eq!(id, "img1");
            }
            other => panic!("unexpected {other:?}"),
        }
        let png = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, b"png");
        let payload = parse_image_payload(&format!(r#"{{"kind":"png","data":"{png}"}}"#)).unwrap();
        assert_eq!(payload, ImagePayload::Bytes(b"png".to_vec()));
        assert_eq!(
            parse_image_payload(r#"{"kind":"pending"}"#).unwrap(),
            ImagePayload::Pending
        );
    }
}
