//! Wrap extracted blocks into terminal rows and downsample screenshots.

use crate::content::{
    Block, HalfCell, ImagePreview, InteractiveKind, InteractiveRef, LineStyle, PageContent,
    VisualLine,
};
use crate::settings::Density;

/// Lay out a page for a terminal width, in columns.
pub fn layout(content: &PageContent, width: usize, density: Density) -> Vec<VisualLine> {
    let width = width.max(8);
    let gap = density == Density::Comfortable;
    let mut lines = Vec::new();
    if let Some(error) = &content.error {
        push_wrapped(&mut lines, error, width, LineStyle::Muted, None, None, None);
        if gap {
            lines.push(blank());
        }
    }
    for block in &content.blocks {
        match block {
            Block::Heading { level, text } => {
                push_wrapped(
                    &mut lines,
                    text,
                    width,
                    LineStyle::Heading(*level),
                    None,
                    None,
                    None,
                );
            }
            Block::Paragraph { text } => {
                push_wrapped(&mut lines, text, width, LineStyle::Body, None, None, None);
            }
            Block::Link { text, href, id } => {
                let label = if text.is_empty() {
                    href.clone()
                } else {
                    text.clone()
                };
                push_wrapped(
                    &mut lines,
                    &label,
                    width,
                    LineStyle::Link,
                    Some(id.clone()),
                    Some(href.clone()),
                    Some(InteractiveKind::Link),
                );
            }
            Block::List { ordered, items } => {
                for (index, item) in items.iter().enumerate() {
                    let marker = if *ordered {
                        format!("{}. ", index + 1)
                    } else {
                        "- ".into()
                    };
                    push_wrapped(
                        &mut lines,
                        &format!("{marker}{item}"),
                        width,
                        LineStyle::Body,
                        None,
                        None,
                        None,
                    );
                }
            }
            Block::Table { rows } => {
                for row in rows {
                    let text = row.join(" | ");
                    push_wrapped(&mut lines, &text, width, LineStyle::Body, None, None, None);
                }
            }
            Block::Image {
                alt,
                src,
                width: px_w,
                height: px_h,
                caption,
                ..
            } => {
                let (cols, rows) = crate::media::fit_cells(*px_w, *px_h, width);
                let label = if alt.is_empty() {
                    "▢ image".to_string()
                } else {
                    format!("▢ {alt}")
                };
                for row in 0..rows {
                    lines.push(VisualLine {
                        text: if row == 0 {
                            format!("{label}  {cols}×{rows}")
                        } else {
                            String::new()
                        },
                        style: LineStyle::Muted,
                        element_id: None,
                        href: None,
                        kind: None,
                        centered: false,
                        image_id: Some(src.clone()),
                    });
                }
                if !caption.is_empty() {
                    push_wrapped(
                        &mut lines,
                        caption,
                        width,
                        LineStyle::Muted,
                        None,
                        None,
                        None,
                    );
                }
            }
            Block::Code { text } => {
                for line in text.lines() {
                    push_wrapped(&mut lines, line, width, LineStyle::Code, None, None, None);
                }
            }
            Block::Field {
                id,
                name,
                field,
                value,
            } => {
                let kind = match field.as_str() {
                    "password" => InteractiveKind::Password,
                    "file" => InteractiveKind::File,
                    _ => InteractiveKind::Field,
                };
                let shown = if *field == "password" {
                    "••••".to_string()
                } else {
                    value.clone()
                };
                let label = format!("{name} [{field}] {shown}");
                push_wrapped(
                    &mut lines,
                    &label,
                    width,
                    LineStyle::Control,
                    Some(id.clone()),
                    None,
                    Some(kind),
                );
            }
            Block::Button { id, text } => {
                push_wrapped(
                    &mut lines,
                    &format!("[ {text} ]"),
                    width,
                    LineStyle::Control,
                    Some(id.clone()),
                    None,
                    Some(InteractiveKind::Button),
                );
            }
        }
        if gap {
            lines.push(blank());
        }
    }
    if lines.is_empty() {
        lines.push(VisualLine {
            text: "This page has no extracted text.".into(),
            style: LineStyle::Muted,
            element_id: None,
            href: None,
            kind: None,
            centered: false,
            image_id: None,
        });
    }
    lines
}

/// Interactive rows in visual order.
pub fn interactive(lines: &[VisualLine]) -> Vec<InteractiveRef> {
    lines
        .iter()
        .enumerate()
        .filter_map(|(line, visual)| {
            visual.element_id.as_ref().map(|id| InteractiveRef {
                line,
                element_id: id.clone(),
                href: visual.href.clone(),
                kind: visual.kind.unwrap_or(InteractiveKind::Link),
                label: visual.text.clone(),
            })
        })
        .collect()
}

/// Downsample a PNG into half-block cells.
pub fn preview_png(bytes: &[u8], cols: u16, rows: u16) -> Option<ImagePreview> {
    preview_limited(bytes, cols, rows, 120, 40)
}

/// Downsample an image into half-block cells.
pub fn preview_image(bytes: &[u8], cols: u16, rows: u16) -> Option<ImagePreview> {
    preview_limited(bytes, cols, rows, 200, 80)
}

fn preview_limited(
    bytes: &[u8],
    cols: u16,
    rows: u16,
    max_cols: u16,
    max_rows: u16,
) -> Option<ImagePreview> {
    if cols < 2 || rows < 1 || bytes.is_empty() {
        return None;
    }
    let image = image::load_from_memory(bytes).ok()?;
    let rgba = image.to_rgba8();
    let (width, height) = rgba.dimensions();
    if width == 0 || height == 0 {
        return None;
    }
    let cols = cols.min(max_cols);
    let rows = rows.min(max_rows);
    let mut cells = Vec::with_capacity(usize::from(cols) * usize::from(rows));
    for row in 0..rows {
        let y0 = u32::from(row) * 2 * height / u32::from(rows).saturating_mul(2).max(1);
        let y1 = (u32::from(row) * 2 + 1) * height / u32::from(rows).saturating_mul(2).max(1);
        for col in 0..cols {
            let x = u32::from(col) * width / u32::from(cols).max(1);
            let top = rgba.get_pixel(x.min(width - 1), y0.min(height - 1));
            let bottom = rgba.get_pixel(x.min(width - 1), y1.min(height - 1));
            cells.push(HalfCell {
                top: [top[0], top[1], top[2]],
                bottom: [bottom[0], bottom[1], bottom[2]],
            });
        }
    }
    Some(ImagePreview { cols, rows, cells })
}

fn blank() -> VisualLine {
    VisualLine {
        text: String::new(),
        style: LineStyle::Body,
        element_id: None,
        href: None,
        kind: None,
        centered: false,
        image_id: None,
    }
}

fn push_wrapped(
    lines: &mut Vec<VisualLine>,
    text: &str,
    width: usize,
    style: LineStyle,
    element_id: Option<String>,
    href: Option<String>,
    kind: Option<InteractiveKind>,
) {
    let text = text.replace('\n', " ");
    if text.is_empty() {
        lines.push(VisualLine {
            text: String::new(),
            style,
            element_id,
            href,
            kind,
            centered: false,
            image_id: None,
        });
        return;
    }
    let mut rest = text.as_str();
    let mut first = true;
    while !rest.is_empty() {
        let (chunk, next) = split_width(rest, width);
        lines.push(VisualLine {
            text: chunk.to_string(),
            style,
            element_id: if first { element_id.clone() } else { None },
            href: if first { href.clone() } else { None },
            kind: if first { kind } else { None },
            centered: false,
            image_id: None,
        });
        first = false;
        if next.is_empty() {
            break;
        }
        rest = next;
    }
}

fn split_width(text: &str, width: usize) -> (&str, &str) {
    if text.chars().count() <= width {
        return (text, "");
    }
    let mut end = 0;
    let mut last_space = None;
    for (count, (index, ch)) in text.char_indices().enumerate() {
        if count == width {
            break;
        }
        end = index + ch.len_utf8();
        if ch.is_whitespace() {
            last_space = Some(end);
        }
    }
    let split = last_space.filter(|index| *index > width / 2).unwrap_or(end);
    let (left, right) = text.split_at(split);
    (left.trim_end(), right.trim_start())
}

/// Keep a selection visible inside a viewport.
pub fn reveal(selected_line: usize, scroll: u16, height: u16) -> u16 {
    let selected = u16::try_from(selected_line).unwrap_or(u16::MAX);
    if height == 0 {
        return scroll;
    }
    if selected < scroll {
        selected
    } else if selected >= scroll.saturating_add(height) {
        selected.saturating_sub(height - 1)
    } else {
        scroll
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn wraps_links_into_interactive_rows() {
        let page = PageContent {
            title: "T".into(),
            url: "https://example.com".into(),
            blocks: vec![Block::Link {
                text: "Example documentation link".into(),
                href: "https://example.com/docs".into(),
                id: "r1".into(),
            }],
            error: None,
        };
        let lines = layout(&page, 12, Density::Compact);
        assert!(lines.len() > 1);
        let links = interactive(&lines);
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].element_id, "r1");
    }

    #[test]
    fn places_an_image_between_paragraphs_and_keeps_its_caption() {
        let page = PageContent {
            title: "T".into(),
            url: "https://example.com".into(),
            blocks: vec![
                Block::Paragraph {
                    text: "Before".into(),
                },
                Block::Image {
                    alt: "Diagram".into(),
                    src: "https://example.com/diagram.png".into(),
                    id: "img1".into(),
                    width: 400,
                    height: 200,
                    caption: "Figure 1".into(),
                },
                Block::Paragraph {
                    text: "After".into(),
                },
            ],
            error: None,
        };
        let lines = layout(&page, 40, Density::Compact);
        let texts: Vec<_> = lines.iter().map(|line| line.text.as_str()).collect();
        let before = texts.iter().position(|text| *text == "Before").unwrap();
        let after = texts.iter().position(|text| *text == "After").unwrap();
        let caption = texts.iter().position(|text| *text == "Figure 1").unwrap();
        assert!(before < caption && caption < after);
        assert!(
            lines
                .iter()
                .any(|line| line.image_id.as_deref() == Some("https://example.com/diagram.png"))
        );
        assert!(lines.iter().any(|line| line.text.contains("Diagram")));
    }
}
