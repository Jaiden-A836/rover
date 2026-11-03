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
    var MAX_BLOCKS = 300;
    var MAX_TEXT = 500;
    var skip = { SCRIPT:1, STYLE:1, NOSCRIPT:1, SVG:1, CANVAS:1, TEMPLATE:1, HEAD:1 };
    var blocks = [];
    function clip(value) {
      var text = String(value || "").replace(/\s+/g, " ").trim();
      if (text.length > MAX_TEXT) text = text.slice(0, MAX_TEXT);
      return text;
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
      push({ type: "link", text: clip(anchor.innerText) || href, href: href, id: ensureId(anchor) });
    }
    function walk(el) {
      if (!el || el.nodeType !== 1 || blocks.length >= MAX_BLOCKS) return;
      var tag = el.tagName;
      if (skip[tag] || el.hidden) return;
      if (el.getAttribute && el.getAttribute("aria-hidden") === "true") return;
      if (/^H[1-6]$/.test(tag)) {
        push({ type: "heading", level: Number(tag.substring(1)), text: clip(el.innerText) });
        el.querySelectorAll("a[href]").forEach(linkOf);
        return;
      }
      if (tag === "P" || tag === "BLOCKQUOTE") {
        var paragraph = clip(el.innerText);
        if (paragraph) push({ type: "paragraph", text: paragraph });
        el.querySelectorAll("a[href]").forEach(linkOf);
        return;
      }
      if (tag === "PRE") {
        push({ type: "code", text: String(el.innerText || "").slice(0, 2000) });
        return;
      }
      if (tag === "A" && el.href) {
        linkOf(el);
        return;
      }
      if (tag === "IMG") {
        push({ type: "image", alt: clip(el.alt || ""), src: el.currentSrc || el.src || "" });
        return;
      }
      if (tag === "UL" || tag === "OL") {
        var items = [];
        var children = el.children || [];
        for (var i = 0; i < children.length && items.length < 40; i++) {
          if (children[i].tagName === "LI") items.push(clip(children[i].innerText));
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
        Block::Image { alt, src } => Block::Image {
            alt: limit(&sanitize_terminal_text(&alt)),
            src: sanitize_terminal_text(&src),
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
}
