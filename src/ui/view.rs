//! Frame layout for the browsing interface.

use crate::app::{App, Mode, PromptKind, Sidebar};
use crate::content::present::interactive;
use crate::content::{LineStyle, VisualLine};
use crate::input::help_lines;
use crate::settings::SettingKey;
use crate::suggest::{self, Suggestion, SuggestionKind};
use crate::ui::{
    HitMap, LineHit, Panel, Theme, fit, layout_tabs, page_margin, plan, sidebar_width,
};
use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};
use std::sync::Arc;

/// Draw Rover into `frame` and record click targets.
pub fn draw(frame: &mut Frame, app: &mut App) {
    super::dots::set_indexed(app.caps.color && !app.caps.truecolor);
    draw_frame(frame, app);
    #[cfg(debug_assertions)]
    draw_debug(frame, app);
    if app.caps.color && !app.caps.truecolor {
        reduce_to_256(frame.buffer_mut());
    }
}

/// One line of debug stats on the bookmarks row, right-aligned. Debug builds
/// only. It sits above the page, so a picture drawn over the page never
/// covers it.
#[cfg(debug_assertions)]
fn draw_debug(frame: &mut Frame, app: &App) {
    if !app.debug.shown {
        return;
    }
    let area = frame.area();
    if area.height < 4 {
        return;
    }
    let text = format!(
        " {} {}x{} {} {} ",
        app.debug.line_short(),
        area.width,
        area.height,
        app.graphics.label(),
        app.mode_name()
    );
    let width = (text.chars().count() as u16).min(area.width);
    let rect = Rect::new(area.right() - width, area.y + 2, width, 1);
    let style = Style::default()
        .bg(ratatui::style::Color::Black)
        .fg(ratatui::style::Color::Yellow);
    frame.render_widget(ratatui::widgets::Clear, rect);
    frame.render_widget(Paragraph::new(text).style(style), rect);
}

/// Map a 24-bit colour to the nearest xterm 256-colour index.
pub(crate) fn rgb_to_256(r: u8, g: u8, b: u8) -> u8 {
    let level = |v: u8| -> u8 {
        if v < 48 {
            0
        } else if v < 115 {
            1
        } else {
            (v - 35) / 40
        }
    };
    let step = |i: u8| -> i32 { if i == 0 { 0 } else { 55 + 40 * i32::from(i) } };
    let (ri, gi, bi) = (level(r), level(g), level(b));
    let cube = 16 + 36 * ri + 6 * gi + bi;
    let dist = |c: (i32, i32, i32)| -> i32 {
        (c.0 - i32::from(r)).pow(2) + (c.1 - i32::from(g)).pow(2) + (c.2 - i32::from(b)).pow(2)
    };
    let cube_d = dist((step(ri), step(gi), step(bi)));
    let avg = (u16::from(r) + u16::from(g) + u16::from(b)) / 3;
    let gi2 = ((avg.saturating_sub(3)) / 10).min(23) as u8;
    let gv = 8 + 10 * i32::from(gi2);
    if dist((gv, gv, gv)) < cube_d {
        232 + gi2
    } else {
        cube
    }
}

/// Replace 24-bit colours so terminals without truecolor show the nearest palette entry.
fn reduce_to_256(buf: &mut ratatui::buffer::Buffer) {
    use ratatui::style::Color;
    let fix = |c: Color| match c {
        Color::Rgb(r, g, b) => Color::Indexed(rgb_to_256(r, g, b)),
        other => other,
    };
    for cell in &mut buf.content {
        // A Kitty image placeholder names its image by this exact colour.
        if cell.symbol().contains('\u{10EEEE}') {
            cell.bg = fix(cell.bg);
            continue;
        }
        cell.fg = fix(cell.fg);
        cell.bg = fix(cell.bg);
    }
}

fn draw_frame(frame: &mut Frame, app: &mut App) {
    let theme = Theme::resolve(app.settings.interface.theme, &app.caps);
    let area = frame.area();
    app.term_cols = area.width;
    app.term_rows = area.height;
    app.hits = HitMap::default();
    frame.render_widget(
        Block::default().style(Style::default().bg(theme.bg).fg(theme.text)),
        area,
    );
    let Some(regions) = plan(area) else {
        frame.render_widget(Paragraph::new("Enlarge the terminal to use Rover."), area);
        return;
    };
    draw_tabs(frame, app, regions.tabs, &theme);
    draw_tools(frame, app, regions.tools, regions.address.is_none(), &theme);
    if let Some(address) = regions.address {
        draw_address(frame, app, address, &theme);
    }
    draw_bookmarks(frame, app, regions.bookmarks, &theme);
    draw_body(frame, app, regions.body, &theme);
    draw_suggestions(frame, app, regions.body, &theme);
    draw_status(frame, app, regions.status, &theme);
}

fn draw_tools(frame: &mut Frame, app: &mut App, area: Rect, include_address: bool, theme: &Theme) {
    let chrome = theme.field;
    fill(frame, area, chrome);
    let can_back = app.tabs.current().is_some_and(|tab| tab.can_back);
    let can_forward = app.tabs.current().is_some_and(|tab| tab.can_forward);
    let wide = area.width >= 72;
    let pad = |symbol| {
        if wide {
            format!("  {symbol}  ")
        } else {
            format!(" {symbol} ")
        }
    };
    let mut x = area.x;
    let _inset = place(frame, area.y, &mut x, 1, " ", theme.steel, chrome);
    app.hits.back = Some(chip(
        frame,
        area.y,
        &mut x,
        &pad("‹"),
        if can_back { theme.text } else { theme.steel },
        theme.panel,
        chrome,
    ));
    app.hits.forward = Some(chip(
        frame,
        area.y,
        &mut x,
        &pad("›"),
        if can_forward { theme.text } else { theme.steel },
        theme.panel,
        chrome,
    ));
    app.hits.reload = Some(chip(
        frame,
        area.y,
        &mut x,
        &pad("↻"),
        theme.text,
        theme.panel,
        chrome,
    ));
    if app.is_loading() {
        app.hits.stop = Some(chip(
            frame,
            area.y,
            &mut x,
            &pad("×"),
            theme.rust,
            theme.panel,
            chrome,
        ));
    }
    if include_address {
        let left = x.saturating_add(1);
        let right = area.x + area.width - 1;
        let gap = right.saturating_sub(left);
        let browser_text = if gap > 40 && area.width >= 88 {
            format!(" {} ", fit(&app.browser_label(), 14))
        } else {
            String::new()
        };
        let browser_width = browser_text.chars().count() as u16;
        let url_width = gap.saturating_sub(browser_width);
        if url_width >= 8 {
            paint_address(
                frame,
                app,
                Rect {
                    x: left,
                    y: area.y,
                    width: url_width,
                    height: 1,
                },
                theme,
                false,
            );
            if browser_width > 0 {
                let browser_rect = Rect {
                    x: left + url_width,
                    y: area.y,
                    width: browser_width,
                    height: 1,
                };
                app.hits.browser = Some(browser_rect);
                frame.render_widget(
                    Line::from(Span::styled(
                        browser_text,
                        Style::default()
                            .fg(if app.connected {
                                theme.steel
                            } else {
                                theme.muted
                            })
                            .bg(theme.panel),
                    )),
                    browser_rect,
                );
            }
        }
    }
}

fn draw_bookmarks(frame: &mut Frame, app: &mut App, area: Rect, theme: &Theme) {
    fill(frame, area, theme.field);
    let links: Vec<(String, String)> = app
        .bookmarks
        .list()
        .into_iter()
        .filter_map(|item| {
            let url = item.url?;
            let title = if item.title.is_empty() {
                url.clone()
            } else {
                item.title
            };
            Some((title, url))
        })
        .collect();
    if links.is_empty() {
        frame.render_widget(
            Line::from(Span::styled(
                "  No bookmarks",
                Style::default().fg(theme.steel).bg(theme.field),
            )),
            area,
        );
        return;
    }
    let mut x = area.x + 1;
    let limit = area.x + area.width.saturating_sub(1);
    for (title, url) in links {
        let label = format!(" {} ", fit(&title, 22));
        let width = label.chars().count() as u16;
        if x.saturating_add(width) > limit {
            break;
        }
        let rect = Rect {
            x,
            y: area.y,
            width,
            height: 1,
        };
        let hovered = app.hover.is_some_and(|position| rect.contains(position));
        frame.render_widget(
            Line::from(Span::styled(
                label,
                Style::default()
                    .fg(if hovered { theme.text } else { theme.muted })
                    .bg(if hovered { theme.panel } else { theme.field }),
            )),
            rect,
        );
        app.hits.bookmark_links.push((rect, url));
        x += width;
    }
}

fn draw_suggestions(frame: &mut Frame, app: &mut App, body: Rect, theme: &Theme) {
    let (query, selected) = match &app.mode {
        Mode::Prompt(prompt) if matches!(prompt.kind, PromptKind::Location) => {
            (prompt.buffer.clone(), prompt.suggestion)
        }
        _ => return,
    };
    let items = suggest::suggestions(
        &query,
        &app.history,
        &app.bookmarks,
        &app.settings.general.search_template,
        app.settings.privacy.history_enabled,
    );
    if items.is_empty() || body.width < 8 || body.height == 0 {
        return;
    }
    let anchor = app.hits.url.unwrap_or(body);
    let width = anchor.width.min(body.width).max(8);
    let x = anchor
        .x
        .min(body.x.saturating_add(body.width.saturating_sub(width)));
    let visible = (items.len() as u16).min(body.height) as usize;
    let start = selected
        .saturating_add(1)
        .saturating_sub(visible)
        .min(items.len().saturating_sub(visible));
    for (offset, (index, item)) in items
        .iter()
        .enumerate()
        .skip(start)
        .take(visible)
        .enumerate()
    {
        let rect = Rect {
            x,
            y: body.y + offset as u16,
            width,
            height: 1,
        };
        let selected = index == selected;
        let bg = if selected { theme.panel } else { theme.field };
        fill(frame, rect, bg);
        frame.render_widget(
            suggestion_line(item, selected, width as usize, theme, bg),
            rect,
        );
        app.hits.suggestions.push((rect, item.value.clone()));
    }
}

fn suggestion_line(
    item: &Suggestion,
    selected: bool,
    width: usize,
    theme: &Theme,
    bg: ratatui::style::Color,
) -> Line<'static> {
    let glyph = match item.kind {
        SuggestionKind::Search | SuggestionKind::RecentSearch => "⌕",
        SuggestionKind::Bookmark => "★",
        SuggestionKind::History => "↺",
    };
    let mark = if selected { "▸" } else { " " };
    let lead = format!("{mark}{glyph} ");
    let detail_width = if width < 42 {
        0
    } else {
        (width / 3).clamp(12, 36)
    };
    let gap = if detail_width == 0 { 0 } else { 2 };
    let primary_width = width
        .saturating_sub(lead.chars().count())
        .saturating_sub(detail_width)
        .saturating_sub(gap);
    let primary = fit(&item.primary, primary_width);
    let detail = if detail_width == 0 {
        String::new()
    } else {
        fit(&item.detail, detail_width)
    };
    let pad = width
        .saturating_sub(lead.chars().count())
        .saturating_sub(primary.chars().count())
        .saturating_sub(gap)
        .saturating_sub(detail.chars().count());
    let text = Style::default().fg(theme.text).bg(bg);
    let mut spans = vec![
        Span::styled(
            lead,
            Style::default()
                .fg(if selected { theme.accent } else { theme.steel })
                .bg(bg),
        ),
        Span::styled(primary, text),
        Span::styled(" ".repeat(pad + gap), text),
    ];
    if detail_width > 0 {
        spans.push(Span::styled(
            detail,
            Style::default().fg(theme.steel).bg(bg),
        ));
    }
    Line::from(spans)
}

fn draw_address(frame: &mut Frame, app: &mut App, area: Rect, theme: &Theme) {
    fill(frame, area, theme.panel);
    let inset = Rect {
        x: area.x + 1,
        y: area.y,
        width: area.width.saturating_sub(2),
        height: 1,
    };
    paint_address(frame, app, inset, theme, true);
}

fn paint_address(frame: &mut Frame, app: &mut App, area: Rect, theme: &Theme, roomy: bool) {
    app.hits.url = Some(area);
    let url = app
        .tabs
        .current()
        .map(|tab| tab.url.clone())
        .unwrap_or_default();
    let label = security_label(&url);
    let focused = matches!(app.mode, Mode::Prompt(_));
    // Brave draws the omnibox as a lighter pill than the toolbar.
    let well = theme.panel;
    let _ = roomy;
    let mark = if area.width < 18 {
        " ".to_string()
    } else if focused || label == "Rover" || url.is_empty() {
        "  ⌕ ".to_string()
    } else {
        match label {
            "Secure" => "  ● ".to_string(),
            "Insecure" => "  ! ".to_string(),
            _ => "  ⌕ ".to_string(),
        }
    };
    let mark_color = if focused {
        theme.accent
    } else {
        match label {
            "Secure" => theme.ok,
            "Insecure" => theme.rust,
            _ => theme.steel,
        }
    };
    let shield = if !focused && area.width > 32 {
        " ◈ "
    } else {
        ""
    };
    let editing = match &app.mode {
        Mode::Prompt(prompt) => {
            app.hits.editing = true;
            let location = matches!(prompt.kind, PromptKind::Location);
            let caret = if location {
                prompt.cursor
            } else {
                prompt.title.chars().count() + 1 + prompt.cursor
            };
            app.hits.prompt_origin = if location {
                mark.chars().count() as u16
            } else {
                mark.chars().count() as u16 + prompt.title.chars().count() as u16 + 1
            };
            app.hits.prompt_caret = caret as u16;
            let shown = if matches!(prompt.kind, PromptKind::Form { masked: true, .. }) {
                "•".repeat(prompt.buffer.chars().count())
            } else {
                prompt.buffer.clone()
            };
            let text = if location {
                shown
            } else {
                format!("{} {shown}", prompt.title)
            };
            Some((text, caret, location))
        }
        _ => None,
    };
    let text_width = (area.width as usize)
        .saturating_sub(mark.chars().count())
        .saturating_sub(shield.chars().count());
    let blink = app.tick % 2 == 0;
    let mut spans = vec![Span::styled(mark, Style::default().fg(mark_color).bg(well))];
    if let Some((text, caret_at, location)) = editing {
        if location && text.is_empty() {
            spans.push(caret_bar(blink, theme.accent, well));
            spans.push(Span::styled(
                pad_end(search_hint(area.width), text_width.saturating_sub(1)),
                Style::default().fg(theme.muted).bg(well),
            ));
        } else {
            spans.extend(caret_spans(
                &text,
                caret_at,
                text_width,
                blink,
                theme.text,
                theme.accent,
                well,
            ));
        }
    } else if label == "Rover" || url.is_empty() {
        spans.push(Span::styled(
            pad_end(search_hint(area.width), text_width),
            Style::default().fg(theme.muted).bg(well),
        ));
    } else {
        let (host, path) = omnibox_text(&url);
        let host = fit(&host, text_width);
        let path_width = text_width.saturating_sub(host.chars().count());
        spans.push(Span::styled(host, Style::default().fg(theme.text).bg(well)));
        spans.push(Span::styled(
            pad_end(&path, path_width),
            Style::default().fg(theme.steel).bg(well),
        ));
    }
    if !shield.is_empty() {
        spans.push(Span::styled(
            shield.to_string(),
            Style::default().fg(theme.accent).bg(well),
        ));
    }
    frame.render_widget(Line::from(spans), area);
}

fn search_hint(width: u16) -> &'static str {
    if width > 36 {
        "Search or type a URL"
    } else {
        "Search"
    }
}

fn caret_bar(
    blink_on: bool,
    caret_color: ratatui::style::Color,
    well: ratatui::style::Color,
) -> Span<'static> {
    let color = if blink_on { caret_color } else { well };
    Span::styled("│", Style::default().fg(color).bg(well))
}

/// Split editable text so a vertical caret can blink without covering a letter.
fn caret_spans(
    text: &str,
    caret: usize,
    width: usize,
    blink_on: bool,
    text_color: ratatui::style::Color,
    caret_color: ratatui::style::Color,
    well: ratatui::style::Color,
) -> Vec<Span<'static>> {
    let room = width.saturating_sub(1);
    let padded = pad_end(text, room);
    let chars: Vec<char> = padded.chars().collect();
    let caret = caret.min(room);
    let before: String = chars.iter().take(caret).collect();
    let after: String = chars.iter().skip(caret).collect();
    let normal = Style::default().fg(text_color).bg(well);
    vec![
        Span::styled(before, normal),
        caret_bar(blink_on, caret_color, well),
        Span::styled(after, normal),
    ]
}

/// Host in the bright face of the bar, and the path after it.
fn omnibox_text(url: &str) -> (String, String) {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or(url);
    match rest.split_once('/') {
        Some((host, path)) => (host.to_string(), format!("/{path}")),
        None => (rest.to_string(), String::new()),
    }
}

fn security_label(url: &str) -> &'static str {
    if url.starts_with("https://") {
        "Secure"
    } else if url.starts_with("http://") {
        "Insecure"
    } else if url.starts_with("rover://") {
        "Rover"
    } else {
        "Address"
    }
}

fn draw_tabs(frame: &mut Frame, app: &mut App, area: Rect, theme: &Theme) {
    fill(frame, area, theme.bg);
    app.hits.tab_strip = Some(area);
    let tabs = layout_tabs(
        area.width,
        app.tabs.tabs.len(),
        app.tabs.active,
        app.tab_scroll,
    );
    app.tab_scroll = tabs.offset;
    if tabs.more_before {
        let rect = Rect {
            x: area.x,
            y: area.y,
            width: 2,
            height: 1,
        };
        frame.render_widget(
            Line::from(Span::styled(
                "<",
                Style::default().fg(theme.steel).bg(theme.bg),
            )),
            rect,
        );
        app.hits.tab_earlier = Some(rect);
    }
    for slot in tabs.slots {
        let Some(tab) = app.tabs.tabs.get(slot.index) else {
            continue;
        };
        let rect = Rect {
            x: area.x + slot.x,
            y: area.y,
            width: slot.width,
            height: 1,
        };
        let closable = !tab.is_local() && slot.width >= 12;
        let title_width = slot.width.saturating_sub(if closable { 2 } else { 0 });
        let marker = if tab.loading { "*" } else { "" };
        let title = pad_end(
            &format!(
                " {marker}{}",
                fit(&tab.title, title_width.saturating_sub(2) as usize)
            ),
            title_width as usize,
        );
        let hovered = app.hover.is_some_and(|position| rect.contains(position));
        let background = if slot.index == app.tabs.active {
            theme.field
        } else if hovered {
            theme.panel
        } else {
            theme.bg
        };
        let foreground = if slot.index == app.tabs.active {
            theme.accent
        } else {
            theme.steel
        };
        frame.render_widget(
            Line::from(Span::styled(
                fit(&title, title_width as usize),
                Style::default().fg(foreground).bg(background),
            )),
            rect,
        );
        if closable {
            let close = Rect {
                x: rect.x + rect.width - 2,
                y: area.y,
                width: 2,
                height: 1,
            };
            frame.render_widget(
                Line::from(Span::styled(
                    "x",
                    Style::default().fg(theme.rust).bg(background),
                )),
                close,
            );
            app.hits.tab_close.push((close, slot.index));
        }
        app.hits.tabs.push((rect, slot.index));
    }
    if tabs.more_after {
        let rect = Rect {
            x: area.x + area.width.saturating_sub(7),
            y: area.y,
            width: 2,
            height: 1,
        };
        frame.render_widget(
            Line::from(Span::styled(
                ">",
                Style::default().fg(theme.steel).bg(theme.bg),
            )),
            rect,
        );
        app.hits.tab_later = Some(rect);
    }
    let newer = Rect {
        x: area.x + area.width.saturating_sub(5),
        y: area.y,
        width: 5.min(area.width),
        height: 1,
    };
    frame.render_widget(
        Line::from(Span::styled(
            "  +  ",
            Style::default().fg(theme.accent).bg(theme.panel),
        )),
        newer,
    );
    app.hits.new_tab = Some(newer);
}

fn draw_body(frame: &mut Frame, app: &mut App, area: Rect, theme: &Theme) {
    let side = sidebar_width(area.width);
    let show_sidebar = !matches!(app.sidebar, Sidebar::Hidden) && side > 0;
    let (main, sidebar) = if show_sidebar {
        let sidebar_width = side;
        let [main, sidebar] =
            Layout::horizontal([Constraint::Min(10), Constraint::Length(sidebar_width)])
                .areas(area);
        (main, Some(sidebar))
    } else {
        (area, None)
    };
    app.hits.content = Some(main);
    let hover = app.hover;
    match app.mode {
        Mode::Help => draw_lines(
            frame,
            main,
            help_view(app),
            theme,
            ListDraw {
                hits: &mut app.hits,
                panel: Some(Panel::Help),
                hover,
                selected: None,
            },
        ),
        Mode::Settings => draw_settings(frame, app, main, theme, hover),
        Mode::Browsers => draw_lines(
            frame,
            main,
            browser_view(app),
            theme,
            ListDraw {
                hits: &mut app.hits,
                panel: Some(Panel::Browsers {
                    rows: app.browsers.len(),
                }),
                hover,
                selected: Some(app.browser_index + 1),
            },
        ),
        Mode::Files => {
            let rows = app.picker_len();
            let selected = app.picker_index();
            let lines = app.picker_rows();
            draw_lines(
                frame,
                main,
                lines,
                theme,
                ListDraw {
                    hits: &mut app.hits,
                    panel: Some(Panel::Files { rows }),
                    hover,
                    selected: Some(selected + 1),
                },
            );
        }
        Mode::Browse | Mode::Prompt(_) => {
            draw_page(frame, app, main, theme);
        }
    }
    if let Some(sidebar) = sidebar {
        draw_sidebar(frame, app, sidebar, theme);
    }
}

fn draw_page(frame: &mut Frame, app: &mut App, area: Rect, theme: &Theme) {
    app.page_geom = None;
    if draw_lightbox(frame, app, area, theme) {
        return;
    }
    if draw_rendered(frame, app, area, theme) {
        return;
    }
    let margin = page_margin(area.width);
    let area = Rect {
        x: area.x + margin,
        y: area.y,
        width: area.width.saturating_sub(margin.saturating_mul(2)),
        height: area.height,
    };
    app.content_width = area.width;
    app.content_height = area.height;
    paint_wallpaper(frame, app, area);
    let selected = app.tabs.current().map(|tab| tab.selected).unwrap_or(0);
    let lines = app.page_lines();
    // Jumping to the bottom asks for more than exists; stop at the last page.
    let last = lines.len().saturating_sub(area.height as usize);
    let scroll = app
        .tabs
        .current()
        .map(|tab| tab.scroll as usize)
        .unwrap_or(0)
        .min(last);
    if let Some(tab) = app.tabs.current_mut() {
        tab.scroll = scroll as u16;
    }
    let targets = interactive(&lines);
    let selected_line = targets.get(selected).map(|target| target.line);
    app.hits.content = Some(area);
    let visible = area.height as usize;
    let mut row = 0;
    while row < visible {
        let index = scroll + row;
        let Some(line) = lines.get(index) else {
            break;
        };
        if let Some(src) = line.image_id.clone() {
            let (start, end) = image_span(&lines, index);
            let mut span = 1;
            while index + span < end && row + span < visible {
                span += 1;
            }
            let rect = Rect {
                x: area.x,
                y: area.y + row as u16,
                width: area.width,
                height: span as u16,
            };
            let fully_visible = scroll <= start && scroll + visible >= end;
            let ready = match app.images.get(&src) {
                Some(crate::media::ImageSlot::Ready(image)) => Some(image.clone()),
                _ => None,
            };
            let painted = fully_visible
                && ready
                    .as_ref()
                    .is_some_and(|image| app.graphics.paint(frame, rect, &src, image));
            if !painted {
                for offset in 0..span {
                    let line_rect = Rect {
                        x: rect.x,
                        y: rect.y + offset as u16,
                        width: rect.width,
                        height: 1,
                    };
                    let text = lines
                        .get(index + offset)
                        .cloned()
                        .unwrap_or_else(|| line.clone());
                    frame.render_widget(render_line(&text, false, false, theme), line_rect);
                }
            }
            row += span;
            continue;
        }
        let rect = Rect {
            x: area.x,
            y: area.y + row as u16,
            width: area.width,
            height: 1,
        };
        let selected = selected_line == Some(index);
        let hovered = app.hover.is_some_and(|position| rect.contains(position));
        frame.render_widget(render_line(line, selected, hovered, theme), rect);
        if let Some(id) = &line.element_id {
            app.hits.lines.push(LineHit {
                rect,
                element_id: id.clone(),
                href: line.href.clone(),
                kind: line
                    .kind
                    .unwrap_or(crate::interaction::InteractiveKind::Link),
            });
        }
        row += 1;
    }
}

fn image_span(lines: &[crate::content::VisualLine], index: usize) -> (usize, usize) {
    let Some(id) = lines.get(index).and_then(|line| line.image_id.clone()) else {
        return (index, index.saturating_add(1));
    };
    let mut start = index;
    while start > 0
        && lines
            .get(start - 1)
            .and_then(|line| line.image_id.as_deref())
            == Some(id.as_str())
    {
        start -= 1;
    }
    let mut end = index + 1;
    while lines.get(end).and_then(|line| line.image_id.as_deref()) == Some(id.as_str()) {
        end += 1;
    }
    (start, end)
}

fn paint_wallpaper(frame: &mut Frame, app: &mut App, area: Rect) {
    let home = app
        .tabs
        .current()
        .is_some_and(|tab| tab.url == "rover://welcome");
    if !home || !app.settings.interface.wallpaper_enabled {
        return;
    }
    let Some(preview) = app.cached_wallpaper(area.width, area.height) else {
        return;
    };
    for row in 0..preview.rows.min(area.height) {
        let mut spans = Vec::new();
        for col in 0..preview.cols.min(area.width) {
            let cell = &preview.cells[row as usize * preview.cols as usize + col as usize];
            spans.push(Span::styled(
                "▀",
                Style::default()
                    .fg(ratatui::style::Color::Rgb(
                        cell.top[0],
                        cell.top[1],
                        cell.top[2],
                    ))
                    .bg(ratatui::style::Color::Rgb(
                        cell.bottom[0],
                        cell.bottom[1],
                        cell.bottom[2],
                    )),
            ));
        }
        frame.render_widget(
            Line::from(spans),
            Rect {
                x: area.x,
                y: area.y + row,
                width: area.width,
                height: 1,
            },
        );
    }
}

/// Show the clicked picture as large as the page area allows, keeping its shape.
fn draw_lightbox(frame: &mut Frame, app: &mut App, area: Rect, theme: &Theme) -> bool {
    let Some(src) = app.lightbox.clone() else {
        return false;
    };
    let image = match app.images.get(&src) {
        Some(crate::media::ImageSlot::Ready(image)) => Arc::clone(image),
        _ => {
            app.lightbox = None;
            return false;
        }
    };
    let Some((cell_w, cell_h)) = app.graphics.cell_size() else {
        app.lightbox = None;
        return false;
    };
    let aspect = image.width().max(1) as f32 / image.height().max(1) as f32;
    let (cw, ch) = (f32::from(cell_w), f32::from(cell_h));
    let mut cols = f32::from(area.width);
    let mut rows = cols * cw / (aspect * ch);
    if rows > f32::from(area.height) {
        rows = f32::from(area.height);
        cols = rows * aspect * ch / cw;
    }
    let (cols, rows) = ((cols.floor() as u16).max(2), (rows.floor() as u16).max(2));
    let fitted = Rect {
        x: area.x + area.width.saturating_sub(cols) / 2,
        y: area.y + area.height.saturating_sub(rows) / 2,
        width: cols.min(area.width),
        height: rows.min(area.height),
    };
    fill(frame, area, theme.bg);
    let key = {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        src.hash(&mut hasher);
        format!(
            "lb:{:x}:{}x{}",
            hasher.finish(),
            fitted.width,
            fitted.height
        )
    };
    app.graphics.paint(frame, fitted, &key, &image);
    true
}

/// Draw the page with Rover's renderer. Returns false when the text view should be used.
fn draw_rendered(frame: &mut Frame, app: &mut App, area: Rect, theme: &Theme) -> bool {
    if !app.rendered_active() || area.width < 4 || area.height < 3 {
        return false;
    }
    let Some((cell_w, cell_h)) = app.graphics.cell_size() else {
        return false;
    };
    let ring = app.ring;
    let Some(tab) = app.tabs.current_mut() else {
        return false;
    };
    let Some(scene) = tab.scene.clone() else {
        return false;
    };
    let px_w = f32::from(area.width) * f32::from(cell_w);
    let px_h = f32::from(area.height) * f32::from(cell_h);
    let vw = scene.width;
    let vh = vw * px_h / px_w;
    let scale = (px_w / vw).clamp(0.5, 3.0);
    tab.view_y = tab.view_y.clamp(0.0, (scene.height - vh).max(0.0));
    let view_y = tab.view_y;
    let selected = tab.selected;
    let band = tab.band.clone();
    let grid = tab.grid.clone();
    let key_tab = tab.id.clone();
    app.page_geom = Some(crate::app::PageGeom {
        area,
        vw,
        vh,
        scale,
    });
    app.hits.content = Some(area);
    app.hits.page = Some(area);
    let Some(band) = band else {
        fill(frame, area, theme.bg);
        frame.render_widget(
            Paragraph::new("Drawing the page...").alignment(Alignment::Center),
            Rect {
                y: area.y + area.height / 2,
                height: 1,
                ..area
            },
        );
        return true;
    };
    let outline = if ring {
        scene.hits.get(selected).map(|hit| hit.rect)
    } else {
        None
    };
    // Half blocks: cells were reduced once, off the input thread, so a scroll
    // only picks rows. The view snaps to a whole row so rows line up.
    if let (true, Some(grid)) = (app.graphics.is_halfblocks(), grid) {
        let row = vh / f32::from(area.height);
        let first = ((view_y - band.top) / row).round();
        if grid.width() == area.width && first >= 0.0 {
            let snapped = band.top + first * row;
            if let Some(tab) = app.tabs.current_mut() {
                tab.view_y = snapped;
            }
            fill(frame, area, theme.bg);
            grid.draw_from(frame.buffer_mut(), area, first as u16);
            if let Some(rect) = outline {
                outline_cells(frame.buffer_mut(), area, rect, snapped, vw, row, false);
            }
            super::dots::overlay_text(frame.buffer_mut(), area, &scene, snapped, vw, vh);
            return true;
        }
    }
    // Kitty: the band was sent once; scrolling picks which rows of it show.
    // Cells cannot be changed inside a Kitty image without breaking the rest
    // of its row, so a selection ring is cut into the pixels instead, below.
    if app.graphics.reuses_bands() && outline.is_none() {
        let row = vh / f32::from(area.height);
        let first = ((view_y - band.top) / row).round();
        let total = (band.height / row).round();
        if first >= 0.0 && total >= 1.0 {
            let key = format!(
                "band:{key_tab}:{}:{}x{}",
                Arc::as_ptr(&band.image) as usize,
                area.width,
                area.height
            );
            let snapped = band.top + first * row;
            if app.graphics.paint_band_rows(
                frame,
                area,
                &key,
                &band.image,
                total as u16,
                first as u16,
            ) {
                if let Some(tab) = app.tabs.current_mut() {
                    tab.view_y = snapped;
                }
                if let Some(rect) = outline {
                    outline_cells(frame.buffer_mut(), area, rect, snapped, vw, row, true);
                }
                return true;
            }
        }
    }
    let offset = ((view_y - band.top) * band.scale).round() as i64;
    let key = format!(
        "pg:{key_tab}:{}:{offset}:{}:{}x{}:{}",
        Arc::as_ptr(&band.image) as usize,
        outline.is_some() as u8 * (selected as u8).wrapping_add(1),
        area.width,
        area.height,
        selected
    );
    let image = if app.graphics.has(&key) {
        image::DynamicImage::new_rgba8(1, 1)
    } else {
        crop_band(&band, &scene, view_y, vw, vh, outline)
    };
    if !app.graphics.paint(frame, area, &key, &image) {
        fill(frame, area, theme.bg);
    } else if app.graphics.is_halfblocks() {
        super::dots::overlay_text(frame.buffer_mut(), area, &scene, view_y, vw, vh);
    }
    true
}

/// Mark the cells on the edge of `rect` orange, to show the selected control.
/// With `solid` the cells are emptied first.
fn outline_cells(
    buffer: &mut ratatui::buffer::Buffer,
    area: Rect,
    rect: crate::render::scene::Rect,
    view_y: f32,
    vw: f32,
    row: f32,
    solid: bool,
) {
    let cols = f32::from(area.width);
    let x0 = (rect.x / vw * cols).floor() as i32;
    let x1 = ((rect.x + rect.w) / vw * cols).ceil() as i32 - 1;
    let y0 = ((rect.y - view_y) / row).floor() as i32;
    let y1 = ((rect.y + rect.h - view_y) / row).ceil() as i32 - 1;
    let color = ratatui::style::Color::Rgb(255, 140, 0);
    for y in y0.max(0)..=y1.min(i32::from(area.height) - 1) {
        for x in x0.max(0)..=x1.min(i32::from(area.width) - 1) {
            if x == x0 || x == x1 || y == y0 || y == y1 {
                let cell = &mut buffer[(area.x + x as u16, area.y + y as u16)];
                if solid {
                    // Over a Kitty image the cell's text is the image, so
                    // the cell is replaced rather than recoloured.
                    cell.set_symbol(" ").set_fg(ratatui::style::Color::Reset);
                }
                cell.set_bg(color);
            }
        }
    }
}

/// Cut the visible window out of a painted band, outlining the selected region.
fn crop_band(
    band: &crate::render::paint::Band,
    scene: &crate::render::scene::Scene,
    view_y: f32,
    vw: f32,
    vh: f32,
    outline: Option<crate::render::scene::Rect>,
) -> image::DynamicImage {
    let out_w = (vw * band.scale).round().max(1.0) as u32;
    let out_h = (vh * band.scale).round().max(1.0) as u32;
    let bg = scene.bg;
    let mut out =
        image::RgbaImage::from_pixel(out_w, out_h, image::Rgba([bg[0], bg[1], bg[2], 255]));
    let converted;
    let source = match band.image.as_rgba8() {
        Some(rgba) => rgba,
        None => {
            converted = band.image.to_rgba8();
            &converted
        }
    };
    let offset = ((view_y - band.top) * band.scale).round() as i64;
    let src_y0 = offset.max(0);
    let src_y1 = (offset + i64::from(out_h)).min(i64::from(source.height()));
    if src_y1 > src_y0 {
        let width = out_w.min(source.width());
        let view =
            image::imageops::crop_imm(source, 0, src_y0 as u32, width, (src_y1 - src_y0) as u32)
                .to_image();
        image::imageops::overlay(&mut out, &view, 0, src_y0 - offset);
    }
    if let Some(rect) = outline {
        let thickness = (2.0 * band.scale).ceil().max(2.0) as i64;
        let x0 = (rect.x * band.scale) as i64 - thickness;
        let y0 = ((rect.y - view_y) * band.scale) as i64 - thickness;
        let x1 = ((rect.x + rect.w) * band.scale) as i64 + thickness;
        let y1 = ((rect.y + rect.h - view_y) * band.scale) as i64 + thickness;
        let color = image::Rgba([255, 140, 0, 255]);
        for t in 0..thickness {
            for x in x0..=x1 {
                put(&mut out, x, y0 + t, color);
                put(&mut out, x, y1 - t, color);
            }
            for y in y0..=y1 {
                put(&mut out, x0 + t, y, color);
                put(&mut out, x1 - t, y, color);
            }
        }
    }
    image::DynamicImage::ImageRgba8(out)
}

fn put(image: &mut image::RgbaImage, x: i64, y: i64, color: image::Rgba<u8>) {
    if x >= 0 && y >= 0 && (x as u32) < image.width() && (y as u32) < image.height() {
        image.put_pixel(x as u32, y as u32, color);
    }
}

fn draw_sidebar(frame: &mut Frame, app: &mut App, area: Rect, theme: &Theme) {
    app.hits.sidebar_area = Some(area);
    let title = match app.sidebar {
        Sidebar::Bookmarks => "Bookmarks",
        Sidebar::History => "History",
        Sidebar::Downloads => "Downloads",
        Sidebar::Hidden => "",
    };
    fill(frame, area, theme.bg);
    let title_rect = Rect {
        x: area.x,
        y: area.y,
        width: area.width,
        height: 1,
    };
    app.hits.sidebar_title = Some(title_rect);
    frame.render_widget(
        Line::from(Span::styled(
            pad_end(&format!(" {title}   close"), area.width as usize),
            Style::default().fg(theme.text).bg(theme.panel),
        )),
        title_rect,
    );
    let rows = app.sidebar_rows();
    for (index, row) in rows
        .iter()
        .enumerate()
        .take(area.height.saturating_sub(1) as usize)
    {
        let rect = Rect {
            x: area.x,
            y: area.y + 1 + index as u16,
            width: area.width,
            height: 1,
        };
        let row_text = pad_end(
            &fit(row, area.width.saturating_sub(1) as usize),
            area.width.saturating_sub(1) as usize,
        );
        let hovered = app.hover.is_some_and(|position| rect.contains(position));
        let line = if index == app.sidebar_index {
            Line::from(vec![
                Span::styled(">", Style::default().fg(theme.accent).bg(theme.panel)),
                Span::styled(row_text, Style::default().fg(theme.text).bg(theme.panel)),
            ])
        } else {
            let bg = if hovered { theme.field } else { theme.bg };
            Line::from(Span::styled(
                format!(" {row_text}"),
                Style::default().fg(theme.text).bg(bg),
            ))
        };
        frame.render_widget(line, rect);
        app.hits.sidebar.push((rect, index));
    }
}

struct ListDraw<'a> {
    hits: &'a mut HitMap,
    panel: Option<Panel>,
    hover: Option<Position>,
    selected: Option<usize>,
}

fn draw_lines(
    frame: &mut Frame,
    area: Rect,
    lines: Vec<String>,
    theme: &Theme,
    list: ListDraw<'_>,
) {
    list.hits.panel = list.panel;
    list.hits.list_area = Some(area);
    let clickable = match list.panel {
        Some(Panel::Settings) => crate::settings::SettingKey::all().len(),
        Some(Panel::Browsers { rows } | Panel::Files { rows }) => rows,
        Some(Panel::Help) | None => 0,
    };
    for (index, line) in lines.iter().take(area.height as usize).enumerate() {
        let rect = Rect {
            x: area.x,
            y: area.y + index as u16,
            width: area.width,
            height: 1,
        };
        if index > 0 && index <= clickable {
            list.hits.list_rows.push((rect, index - 1));
        }
        let chosen = list.selected == Some(index);
        let under_pointer = list.hover.is_some_and(|position| rect.contains(position));
        let bg = if chosen {
            theme.panel
        } else if under_pointer {
            theme.field
        } else {
            theme.bg
        };
        let fitted = pad_end(&fit(line, area.width as usize), area.width as usize);
        let rendered = if let Some(rest) = fitted.strip_prefix('>') {
            Line::from(vec![
                Span::styled(">", Style::default().fg(theme.accent).bg(bg)),
                Span::styled(rest.to_string(), Style::default().fg(theme.text).bg(bg)),
            ])
        } else {
            let mut style = Style::default().fg(theme.text).bg(bg);
            if index == 0 {
                style = style.add_modifier(Modifier::BOLD);
            }
            Line::from(Span::styled(fitted, style))
        };
        frame.render_widget(rendered, rect);
    }
}

fn draw_status(frame: &mut Frame, app: &mut App, area: Rect, theme: &Theme) {
    let spinner = ["|", "/", "-", "\\"][(app.tick as usize) % 4];
    let state = if app.connecting {
        format!("{spinner} starting")
    } else if app.is_loading() {
        format!("{spinner} loading")
    } else if app.connected {
        "Ready".to_string()
    } else {
        "Offline".to_string()
    };
    let message = app.error.clone().unwrap_or_else(|| app.status.clone());
    let presentation = {
        let graphics = app.graphics.label();
        if graphics == "text" || !app.graphics.draws_pixels() {
            "Page".to_string()
        } else {
            format!("Page {graphics}")
        }
    };
    let state_label = format!(" {state}  ");
    let mode_label = format!("{presentation} ");
    let right = " Help ";
    let state_width = state_label.chars().count() as u16;
    let mode_width = mode_label.chars().count() as u16;
    let help_width = right.chars().count() as u16;
    let middle_width = area
        .width
        .saturating_sub(state_width)
        .saturating_sub(mode_width)
        .saturating_sub(help_width);
    app.hits.help = Some(Rect {
        x: area.x + area.width.saturating_sub(help_width),
        y: area.y,
        width: help_width,
        height: 1,
    });
    let state_color = if app.error.is_some() {
        theme.danger
    } else if app.connecting || app.is_loading() {
        theme.warn
    } else if app.connected {
        theme.ok
    } else {
        theme.steel
    };
    let message_color = if app.error.is_some() {
        theme.danger
    } else {
        theme.muted
    };
    let bar = Style::default().bg(theme.bg);
    frame.render_widget(
        Line::from(vec![
            Span::styled(state_label, bar.fg(state_color)),
            Span::styled(mode_label, bar.fg(theme.accent)),
            Span::styled(
                pad_end(&fit(&message, middle_width as usize), middle_width as usize),
                bar.fg(message_color),
            ),
            Span::styled(right, bar.fg(theme.steel)),
        ]),
        area,
    );
}

fn help_view(app: &App) -> Vec<String> {
    let mut lines = vec!["Rover".into(), String::new()];
    for (keys, action) in help_lines() {
        lines.push(format!("{keys:<28} {action}"));
    }
    lines.push(String::new());
    lines.push(
        "Mouse: click controls and links. Drag or scroll to move. Right-click a tab to close it."
            .into(),
    );
    if app.graphics.draws_pixels() {
        lines.push(format!("Rendered pages use {}.", app.graphics.label()));
    }
    let start = app
        .tabs
        .current()
        .map(|tab| tab.scroll as usize)
        .unwrap_or(0);
    lines.into_iter().skip(start).collect()
}

fn draw_settings(
    frame: &mut Frame,
    app: &mut App,
    area: Rect,
    theme: &Theme,
    hover: Option<Position>,
) {
    app.hits.panel = Some(Panel::Settings);
    app.hits.list_area = Some(area);
    let mut rows: Vec<(String, Option<usize>)> = Vec::new();
    let mut section = "";
    for (index, key) in SettingKey::all().iter().enumerate() {
        let next = setting_section(*key);
        if next != section {
            rows.push((next.to_string(), None));
            section = next;
        }
        let marker = if index == app.settings_index {
            ">"
        } else {
            " "
        };
        rows.push((
            format!("{marker} {:<24} {}", key.label(), app.setting_value(*key)),
            Some(index),
        ));
    }
    rows.push((String::new(), None));
    rows.push((
        "Choose Wallpaper file to browse for an image. Turn custom wallpaper off to use Forge."
            .into(),
        None,
    ));
    let selected_row = rows
        .iter()
        .position(|(_, key)| key.is_some_and(|index| index == app.settings_index))
        .unwrap_or(0);
    let window = area.height as usize;
    let start = selected_row.saturating_sub(window.saturating_sub(2));
    for (offset, (line, key_index)) in rows.iter().skip(start).enumerate() {
        if offset >= window {
            break;
        }
        let rect = Rect {
            x: area.x,
            y: area.y + offset as u16,
            width: area.width,
            height: 1,
        };
        if let Some(index) = key_index {
            app.hits.list_rows.push((rect, *index));
        }
        let chosen = key_index.is_some_and(|index| index == app.settings_index);
        let under = hover.is_some_and(|position| rect.contains(position));
        let header = matches!(
            line.as_str(),
            "General" | "Appearance" | "Home" | "Browser" | "Privacy" | "Storage"
        );
        let bg = if chosen {
            theme.panel
        } else if under && key_index.is_some() {
            theme.field
        } else {
            theme.bg
        };
        let fg = if header { theme.accent } else { theme.text };
        let mut style = Style::default().fg(fg).bg(bg);
        if header {
            style = style.add_modifier(Modifier::BOLD);
        }
        frame.render_widget(
            Line::from(Span::styled(
                pad_end(&fit(line, area.width as usize), area.width as usize),
                style,
            )),
            rect,
        );
    }
}

fn setting_section(key: SettingKey) -> &'static str {
    match key {
        SettingKey::SearchName
        | SettingKey::SearchTemplate
        | SettingKey::Homepage
        | SettingKey::Startup
        | SettingKey::RestoreTabs
        | SettingKey::DefaultBrowser => "General",
        SettingKey::Theme | SettingKey::Density | SettingKey::Sidebar => "Appearance",
        SettingKey::HomeLayout
        | SettingKey::ShowLogo
        | SettingKey::ShowWelcome
        | SettingKey::WallpaperEnabled
        | SettingKey::Wallpaper => "Home",
        SettingKey::Headless
        | SettingKey::MuteAudio
        | SettingKey::NativePicture
        | SettingKey::ProtectedVideo
        | SettingKey::DownloadDir => "Browser",
        SettingKey::History
        | SettingKey::HistoryDays
        | SettingKey::ClearCookies
        | SettingKey::ThirdPartyCookies
        | SettingKey::PrivateSession => "Privacy",
        SettingKey::ClearHistory
        | SettingKey::ClearCache
        | SettingKey::Export
        | SettingKey::Import => "Storage",
    }
}

fn browser_view(app: &App) -> Vec<String> {
    let mut lines = vec!["Browsers".into()];
    if app.browsers.is_empty() {
        lines.push("None found. Press a to enter an executable path.".into());
    }
    for (index, browser) in app.browsers.iter().enumerate() {
        let marker = if index == app.browser_index { ">" } else { " " };
        let current = if app.active_browser.as_deref() == Some(browser.id.as_str()) {
            "  in use"
        } else {
            ""
        };
        let inspection = app.updates.inspection(&browser.id);
        let version = inspection
            .and_then(|found| found.version.as_ref())
            .map_or_else(
                || {
                    if inspection.is_some() {
                        "version unknown".into()
                    } else {
                        "reading...".into()
                    }
                },
                ToString::to_string,
            );
        let status = app
            .updates
            .status(browser)
            .map_or_else(String::new, |status| format!("  {}", status.label()));
        lines.push(format!(
            "{marker} {}  {version}{status}{current}  {}",
            browser.name,
            browser.executable.display()
        ));
    }
    let width = usize::from(app.content_width).max(30);
    let mut notes = vec![String::new()];
    notes.extend(update_details(app));
    notes.push(String::new());
    notes.push("Enter uses a browser. a adds a path. p sets a profile directory.".into());
    notes.push(
        "c checks for updates. y copies the update command. u opens the browser's own update page."
            .into(),
    );
    notes.push(
        "c is the only time Rover contacts a browser vendor: versionhistory.googleapis.com for \
         Chrome, product-details.mozilla.org for Firefox. It never does in a private session."
            .into(),
    );
    notes.push(
        "Rover never installs or changes a browser. Update it any way you normally do.".into(),
    );
    for note in notes {
        lines.extend(wrap_words(&note, width));
    }
    if app.connected {
        lines.push(String::new());
        lines.push("Capabilities of the connected browser:".into());
        for (name, enabled) in app.capabilities.entries() {
            lines.push(format!(
                "  {name:<22} {}",
                if enabled { "yes" } else { "no" }
            ));
        }
    }
    lines
}

/// Break `text` into lines of at most `width` characters at spaces. Leading
/// spaces carry over to every line, so an indented note stays indented.
fn wrap_words(text: &str, width: usize) -> Vec<String> {
    let indent: String = text.chars().take_while(|c| *c == ' ').collect();
    let mut lines = Vec::new();
    let mut line = indent.clone();
    for word in text.trim_start().split(' ') {
        let used = line.chars().count();
        let blank = line.len() == indent.len();
        if !blank && used + 1 + word.chars().count() > width {
            lines.push(std::mem::replace(&mut line, indent.clone()));
        }
        if line.len() > indent.len() {
            line.push(' ');
        }
        line.push_str(word);
    }
    lines.push(line);
    lines
}

/// The selected browser's install source and what to do about an update.
fn update_details(app: &App) -> Vec<String> {
    let Some(browser) = app.browsers.get(app.browser_index) else {
        return Vec::new();
    };
    let Some(found) = app.updates.inspection(&browser.id) else {
        return vec![format!("{}: reading what is installed...", browser.name)];
    };
    let how = match found.source {
        crate::browser::update::source::InstallSource::SelfUpdating => {
            "installed directly from the vendor and updates itself".to_string()
        }
        crate::browser::update::source::InstallSource::Unknown => {
            "Rover cannot tell how it was installed".to_string()
        }
        _ => format!("installed through {}", found.source.label()),
    };
    let mut lines = vec![format!("{}: {how}", browser.name)];
    if let Some(status) = app.updates.status(browser) {
        match &status {
            crate::browser::update::Status::CheckFailed(reason) => {
                lines.push(format!("Update check failed: {reason}."));
            }
            crate::browser::update::Status::Unsupported => lines.push(
                "Rover cannot look up the newest version of this browser. Updating it still works the usual way."
                    .into(),
            ),
            crate::browser::update::Status::Available { facilitated: false, .. } => lines.push(
                "A newer version exists, but Rover cannot tell how to update this install, so it only gives general steps."
                    .into(),
            ),
            _ => {}
        }
    }
    // Brave numbers its releases differently from the Chromium it reports, so
    // the two cannot be compared.
    if let (true, Some(installed)) = (
        app.connected
            && app.active_browser.as_deref() == Some(browser.id.as_str())
            && found.product != crate::browser::update::product::Product::Brave,
        found.version.as_ref(),
    ) {
        if !app.browser_version.is_empty()
            && crate::browser::update::version::Version::parse(
                app.browser_version.rsplit('/').next().unwrap_or_default(),
            )
            .is_some_and(|running| &running < installed)
        {
            lines.push(format!(
                "Rover is running {}; version {installed} is installed. Press Enter to reconnect and use it.",
                app.browser_version
            ));
        }
    }
    lines.extend(found.guidance.lines.iter().map(|line| format!("  {line}")));
    lines
}

#[cfg(test)]
mod wrap_tests {
    use super::wrap_words;

    #[test]
    fn wraps_at_spaces_and_keeps_the_indent() {
        let lines = wrap_words("  one two three four", 12);
        assert_eq!(lines, ["  one two", "  three four"]);
        assert!(wrap_words("", 10) == [""]);
        // A word longer than the width stays whole on its own line.
        assert_eq!(wrap_words("aaaaaaaaaaaa b", 5), ["aaaaaaaaaaaa", "b"]);
        assert!(wrap_words("some words here", 80).len() == 1);
    }
}

fn render_line(line: &VisualLine, selected: bool, hovered: bool, theme: &Theme) -> Line<'static> {
    let linked = line.element_id.is_some();
    let (color, background, bold) = match line.style {
        LineStyle::Heading(_) => (theme.accent, None, true),
        LineStyle::Link => (
            if selected { theme.text } else { theme.accent },
            if selected || hovered {
                Some(theme.field)
            } else {
                None
            },
            selected,
        ),
        LineStyle::Control => (
            if selected || hovered {
                theme.accent
            } else {
                theme.muted
            },
            Some(theme.panel),
            selected || hovered,
        ),
        LineStyle::Muted => (theme.steel, None, false),
        LineStyle::Body | LineStyle::Code => (
            theme.text,
            Some(if selected || (hovered && linked) {
                theme.panel
            } else {
                theme.bg
            }),
            false,
        ),
    };
    let mut style = Style::default().fg(color);
    if let Some(background) = background {
        style = style.bg(background);
    }
    if bold {
        style = style.add_modifier(Modifier::BOLD);
    }
    let rendered = Line::from(Span::styled(line.text.clone(), style));
    if line.centered {
        rendered.alignment(Alignment::Center)
    } else {
        rendered
    }
}

fn fill(frame: &mut Frame, area: Rect, color: ratatui::style::Color) {
    paint_rows(frame, Rect { height: 1, ..area }, color);
}

fn paint_rows(frame: &mut Frame, area: Rect, color: ratatui::style::Color) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let text = " ".repeat(area.width as usize);
    for y in 0..area.height {
        frame.render_widget(
            Line::from(Span::styled(text.clone(), Style::default().bg(color))),
            Rect {
                x: area.x,
                y: area.y + y,
                width: area.width,
                height: 1,
            },
        );
    }
}

fn pad_end(text: &str, width: usize) -> String {
    let count = text.chars().count();
    if count >= width {
        return fit(text, width);
    }
    let mut out = text.to_string();
    out.extend(std::iter::repeat_n(' ', width - count));
    out
}

fn chip(
    frame: &mut Frame,
    y: u16,
    x: &mut u16,
    text: &str,
    color: ratatui::style::Color,
    background: ratatui::style::Color,
    bar: ratatui::style::Color,
) -> Rect {
    let rect = place(
        frame,
        y,
        x,
        text.chars().count() as u16,
        text,
        color,
        background,
    );
    let _gap = place(frame, y, x, 1, " ", color, bar);
    rect
}

fn place(
    frame: &mut Frame,
    y: u16,
    x: &mut u16,
    width: u16,
    text: &str,
    color: ratatui::style::Color,
    background: ratatui::style::Color,
) -> Rect {
    let rect = Rect {
        x: *x,
        y,
        width,
        height: 1,
    };
    frame.render_widget(
        Line::from(Span::styled(
            fit(text, width as usize),
            Style::default().fg(color).bg(background),
        )),
        rect,
    );
    *x += width;
    rect
}

#[cfg(test)]
mod tests {
    #[test]
    fn colour_reduction_keeps_the_kitty_image_id() {
        use ratatui::buffer::Buffer;
        use ratatui::layout::Rect;
        use ratatui::style::Color;
        let mut buf = Buffer::empty(Rect::new(0, 0, 2, 1));
        buf[(0, 0)]
            .set_symbol("\u{10EEEE}")
            .set_fg(Color::Rgb(95, 15, 230));
        buf[(1, 0)].set_symbol("a").set_fg(Color::Rgb(95, 15, 230));
        super::reduce_to_256(&mut buf);
        assert_eq!(buf[(0, 0)].fg, Color::Rgb(95, 15, 230));
        assert!(matches!(buf[(1, 0)].fg, Color::Indexed(_)));
    }

    #[test]
    fn rgb_maps_to_the_nearest_256_colour() {
        use super::rgb_to_256;
        assert_eq!(rgb_to_256(0, 0, 0), 16);
        assert_eq!(rgb_to_256(255, 255, 255), 231);
        assert_eq!(rgb_to_256(255, 0, 0), 196);
        assert_eq!(rgb_to_256(0, 0, 255), 21);
        assert!((232..=255).contains(&rgb_to_256(128, 128, 128)));
    }

    use super::*;
    use ratatui::buffer::Buffer;
    use ratatui::style::Color;
    use ratatui::widgets::Widget;

    fn theme() -> Theme {
        Theme {
            colored: true,
            truecolor: true,
            bg: Color::Rgb(1, 1, 1),
            panel: Color::Rgb(2, 2, 2),
            field: Color::Rgb(9, 9, 9),
            border: Color::Rgb(3, 3, 3),
            text: Color::Rgb(4, 4, 4),
            muted: Color::Rgb(5, 5, 5),
            steel: Color::Rgb(6, 6, 6),
            accent: Color::Rgb(7, 7, 7),
            rust: Color::Rgb(8, 8, 8),
            danger: Color::Rgb(10, 10, 10),
            ok: Color::Rgb(11, 11, 11),
            warn: Color::Rgb(12, 12, 12),
        }
    }

    #[test]
    fn centered_field_does_not_paint_from_the_left_edge() {
        let line = VisualLine {
            text: "│ Search │".to_string(),
            style: LineStyle::Control,
            element_id: Some("welcome-search".to_string()),
            href: Some("rover://location".to_string()),
            kind: Some(crate::interaction::InteractiveKind::Link),
            centered: true,
            image_id: None,
        };
        let mut buf = Buffer::empty(Rect::new(0, 0, 40, 1));
        render_line(&line, false, false, &theme()).render(buf.area, &mut buf);
        assert_ne!(buf[(0, 0)].bg, Color::Rgb(9, 9, 9));
        assert_ne!(buf[(39, 0)].bg, Color::Rgb(9, 9, 9));
        assert_eq!(buf[(16, 0)].bg, Color::Rgb(2, 2, 2));
    }

    #[test]
    fn omnibox_shows_the_host_ahead_of_the_path() {
        let (host, path) = omnibox_text("https://chatgpt.com/c/abc");
        assert_eq!(host, "chatgpt.com");
        assert_eq!(path, "/c/abc");
    }

    #[test]
    fn caret_marks_the_character_being_edited() {
        let spans = caret_spans("ab", 1, 4, true, Color::White, Color::Red, Color::Black);
        let text: String = spans.iter().map(|span| span.content.clone()).collect();
        assert_eq!(text, "a│b ");
        assert_eq!(spans[1].content.as_ref(), "│");
        assert_eq!(spans[1].style.fg, Some(Color::Red));
    }
}
