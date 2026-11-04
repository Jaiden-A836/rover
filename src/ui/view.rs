//! Frame layout for the browsing interface.

use crate::app::{App, Mode, Presentation, Sidebar};
use crate::content::present::{interactive, layout};
use crate::content::{LineStyle, VisualLine};
use crate::input::help_lines;
use crate::settings::SettingKey;
use crate::ui::{HitMap, LineHit, Panel, Theme, fit};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

/// Draw Rover into `frame` and record click targets.
pub fn draw(frame: &mut Frame, app: &mut App) {
    let theme = Theme::resolve(app.settings.interface.theme, &app.caps);
    let area = frame.area();
    app.hits = HitMap::default();
    frame.render_widget(
        Block::default().style(Style::default().bg(theme.bg).fg(theme.text)),
        area,
    );
    if area.width < 24 || area.height < 6 {
        frame.render_widget(Paragraph::new("Enlarge the terminal to use Rover."), area);
        return;
    }
    let [nav, tabs, body, status] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(1),
    ])
    .areas(area);
    draw_nav(frame, app, nav, &theme);
    draw_tabs(frame, app, tabs, &theme);
    draw_body(frame, app, body, &theme);
    draw_status(frame, app, status, &theme);
}

fn draw_nav(frame: &mut Frame, app: &mut App, area: Rect, theme: &Theme) {
    fill(frame, area, theme.panel);
    let can_back = app.tabs.current().is_some_and(|tab| tab.can_back);
    let can_forward = app.tabs.current().is_some_and(|tab| tab.can_forward);
    let mut x = area.x;
    let _mark = place(frame, area.y, &mut x, 3, "><", theme.accent, theme.panel);
    app.hits.back = Some(place(
        frame,
        area.y,
        &mut x,
        3,
        "<",
        if can_back { theme.accent } else { theme.steel },
        theme.panel,
    ));
    app.hits.forward = Some(place(
        frame,
        area.y,
        &mut x,
        3,
        ">",
        if can_forward {
            theme.accent
        } else {
            theme.steel
        },
        theme.panel,
    ));
    app.hits.reload = Some(place(
        frame,
        area.y,
        &mut x,
        3,
        "R",
        theme.accent,
        theme.panel,
    ));
    app.hits.stop = Some(place(
        frame,
        area.y,
        &mut x,
        3,
        "X",
        theme.rust,
        theme.panel,
    ));
    let browser = fit(&app.browser_label(), 18);
    let browser_width = (browser.chars().count() as u16)
        .saturating_add(1)
        .min(area.width / 3);
    let url_width = area
        .width
        .saturating_sub(x - area.x)
        .saturating_sub(browser_width);
    let url_rect = Rect {
        x,
        y: area.y,
        width: url_width,
        height: 1,
    };
    app.hits.url = Some(url_rect);
    if let Mode::Prompt(prompt) = &app.mode {
        app.hits.editing = true;
        app.hits.prompt_origin = prompt.title.chars().count() as u16 + 1;
    }
    let url = app.location_text();
    let url_style = if matches!(app.mode, Mode::Prompt(_)) {
        Style::default().fg(theme.accent).bg(theme.field)
    } else {
        Style::default().fg(theme.text).bg(theme.field)
    };
    frame.render_widget(
        Line::from(Span::styled(fit(&url, url_width as usize), url_style)),
        url_rect,
    );
    let browser_rect = Rect {
        x: area.x + area.width - browser_width,
        y: area.y,
        width: browser_width,
        height: 1,
    };
    app.hits.browser = Some(browser_rect);
    frame.render_widget(
        Line::from(Span::styled(
            fit(&browser, browser_width as usize),
            Style::default().fg(if app.connected {
                theme.accent
            } else {
                theme.steel
            }),
        )),
        browser_rect,
    );
}

fn draw_tabs(frame: &mut Frame, app: &mut App, area: Rect, theme: &Theme) {
    fill(frame, area, theme.bg);
    let mut x = area.x;
    for (index, tab) in app.tabs.tabs.iter().enumerate() {
        if x + 6 >= area.right().saturating_sub(3) {
            break;
        }
        let width = 16.min(area.right().saturating_sub(4).saturating_sub(x));
        let closable = !tab.is_local();
        let title_width = width.saturating_sub(if closable { 2 } else { 0 });
        let title = format!(
            " {} {}",
            index + 1,
            fit(&tab.title, title_width.saturating_sub(3) as usize)
        );
        let hovered = hovered(app, x, area.y, width);
        let background = if index == app.tabs.active {
            theme.panel
        } else if hovered {
            theme.field
        } else {
            theme.bg
        };
        let foreground = if index == app.tabs.active || hovered {
            theme.text
        } else {
            theme.steel
        };
        let style = Style::default().fg(foreground).bg(background);
        let rect = Rect {
            x,
            y: area.y,
            width,
            height: 1,
        };
        frame.render_widget(
            Line::from(Span::styled(fit(&title, title_width as usize), style)),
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
            app.hits.tab_close.push((close, index));
        }
        app.hits.tabs.push((rect, index));
        x += width;
    }
    if x + 2 < area.right() {
        let rect = Rect {
            x,
            y: area.y,
            width: 2,
            height: 1,
        };
        frame.render_widget(
            Line::from(Span::styled("+", Style::default().fg(theme.accent))),
            rect,
        );
        app.hits.new_tab = Some(rect);
    }
}

fn draw_body(frame: &mut Frame, app: &mut App, area: Rect, theme: &Theme) {
    let show_sidebar = !matches!(app.sidebar, Sidebar::Hidden) && area.width >= 40;
    let (main, sidebar) = if show_sidebar {
        let sidebar_width = 28.min(area.width / 3).max(16);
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
        Mode::Settings => draw_lines(
            frame,
            main,
            settings_view(app),
            theme,
            ListDraw {
                hits: &mut app.hits,
                panel: Some(Panel::Settings),
                hover,
                selected: Some(app.settings_index + 1),
            },
        ),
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
        Mode::Browse | Mode::Prompt(_) => {
            if matches!(app.presentation, Presentation::Screenshot) {
                draw_screenshot(frame, app, main, theme);
            } else {
                draw_page(frame, app, main, theme);
            }
        }
    }
    if let Some(sidebar) = sidebar {
        draw_sidebar(frame, app, sidebar, theme);
    }
}

fn draw_page(frame: &mut Frame, app: &mut App, area: Rect, theme: &Theme) {
    let width = area.width as usize;
    app.content_width = area.width;
    app.content_height = area.height;
    let content = app
        .tabs
        .current()
        .map(|tab| tab.content.clone())
        .unwrap_or_default();
    let selected = app.tabs.current().map(|tab| tab.selected).unwrap_or(0);
    let scroll = app.tabs.current().map(|tab| tab.scroll).unwrap_or(0) as usize;
    let lines = layout(&content, width.max(8), app.settings.interface.density);
    let targets = interactive(&lines);
    let selected_line = targets.get(selected).map(|target| target.line);
    app.hits.content = Some(area);
    let visible = area.height as usize;
    for row in 0..visible {
        let index = scroll + row;
        let Some(line) = lines.get(index) else {
            break;
        };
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
    }
}

fn draw_screenshot(frame: &mut Frame, app: &mut App, area: Rect, theme: &Theme) {
    app.content_width = area.width;
    app.content_height = area.height;
    let preview = app.tabs.current().and_then(|tab| tab.preview.clone());
    let Some(preview) = preview else {
        frame.render_widget(
            Paragraph::new(
                "No screenshot yet. Rover will capture one when the browser supports it.",
            ),
            area,
        );
        return;
    };
    if !theme.truecolor {
        frame.render_widget(
            Paragraph::new("This terminal is not advertising truecolor. The screenshot was saved in the cache directory."),
            area,
        );
        return;
    }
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

fn draw_sidebar(frame: &mut Frame, app: &mut App, area: Rect, theme: &Theme) {
    app.hits.sidebar_area = Some(area);
    let title = match app.sidebar {
        Sidebar::Bookmarks => "Bookmarks",
        Sidebar::History => "History",
        Sidebar::Downloads => "Downloads",
        Sidebar::Hidden => "",
    };
    let title_rect = Rect {
        x: area.x,
        y: area.y,
        width: area.width,
        height: 1,
    };
    app.hits.sidebar_title = Some(title_rect);
    frame.render_widget(
        Line::from(Span::styled(
            format!("{title}  x"),
            Style::default().fg(theme.steel).bg(theme.panel),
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
        let row_text = fit(row, area.width.saturating_sub(1) as usize);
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
        Some(Panel::Browsers { rows }) => rows,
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
        let fitted = fit(line, area.width as usize);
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
        "ready".to_string()
    } else {
        "offline".to_string()
    };
    let message = app.error.clone().unwrap_or_else(|| app.status.clone());
    let presentation = match app.presentation {
        Presentation::Document => "text",
        Presentation::Screenshot => "screenshot",
        Presentation::Native => "window",
    };
    let state_label = format!(" {state}  ");
    let mode_label = format!("{presentation} ");
    let right = " ? help ";
    let state_width = state_label.chars().count() as u16;
    let mode_width = mode_label.chars().count() as u16;
    let help_width = right.chars().count() as u16;
    let middle_width = area
        .width
        .saturating_sub(state_width)
        .saturating_sub(mode_width)
        .saturating_sub(help_width);
    app.hits.presentation = Some(Rect {
        x: area.x + state_width,
        y: area.y,
        width: mode_width,
        height: 1,
    });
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
    let bar = Style::default().bg(theme.panel);
    frame.render_widget(
        Line::from(vec![
            Span::styled(state_label, bar.fg(state_color)),
            Span::styled(mode_label, bar.fg(theme.accent)),
            Span::styled(fit(&message, middle_width as usize), bar.fg(message_color)),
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
    if app.caps.kitty_graphics {
        lines
            .push("Kitty graphics were detected. Screenshots use truecolor blocks instead.".into());
    }
    let start = app
        .tabs
        .current()
        .map(|tab| tab.scroll as usize)
        .unwrap_or(0);
    lines.into_iter().skip(start).collect()
}

fn settings_view(app: &App) -> Vec<String> {
    let mut lines = vec!["Settings".into()];
    for (index, key) in SettingKey::all().iter().enumerate() {
        let marker = if index == app.settings_index {
            ">"
        } else {
            " "
        };
        lines.push(format!(
            "{marker} {:<28} {}",
            key.label(),
            app.setting_value(*key)
        ));
    }
    lines.push(String::new());
    lines.push("Click a row to select it. Click it again to change it. Esc closes.".into());
    lines
}

fn browser_view(app: &App) -> Vec<String> {
    let mut lines = vec!["Browsers".into()];
    if app.browsers.is_empty() {
        lines.push("None found. Press a to enter an executable path.".into());
    }
    for (index, browser) in app.browsers.iter().enumerate() {
        let marker = if index == app.browser_index { ">" } else { " " };
        let current = if app.active_browser.as_deref() == Some(browser.id.as_str()) {
            " connected"
        } else {
            ""
        };
        lines.push(format!(
            "{marker} {}  {}  {}{current}",
            browser.name,
            browser.family.label(),
            browser.executable.display()
        ));
    }
    lines.push(String::new());
    lines.push("Click selects. Click again connects. a adds a path. p sets a profile.".into());
    if app.connected {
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

fn render_line(line: &VisualLine, selected: bool, hovered: bool, theme: &Theme) -> Line<'static> {
    let color = match line.style {
        LineStyle::Heading(_) | LineStyle::Body | LineStyle::Code => theme.text,
        LineStyle::Link | LineStyle::Control => theme.accent,
        LineStyle::Muted => theme.muted,
    };
    let mut style = Style::default().fg(color).bg(if selected {
        theme.panel
    } else if hovered && line.element_id.is_some() {
        theme.field
    } else {
        theme.bg
    });
    if matches!(line.style, LineStyle::Heading(_)) {
        style = style.add_modifier(Modifier::BOLD);
    }
    Line::from(Span::styled(line.text.clone(), style))
}

fn fill(frame: &mut Frame, area: Rect, color: ratatui::style::Color) {
    frame.render_widget(
        Line::from(Span::styled(
            " ".repeat(area.width as usize),
            Style::default().bg(color),
        )),
        area,
    );
}

fn hovered(app: &App, x: u16, y: u16, width: u16) -> bool {
    app.hover.is_some_and(|position| {
        Rect {
            x,
            y,
            width,
            height: 1,
        }
        .contains(position)
    })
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
