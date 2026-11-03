//! Frame layout for the browsing interface.

use crate::app::{App, Mode, Presentation, Sidebar};
use crate::content::present::{interactive, layout};
use crate::content::{LineStyle, VisualLine};
use crate::input::help_lines;
use crate::settings::SettingKey;
use crate::ui::{HitMap, LineHit, Theme, fit};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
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
    let can_back = app.tabs.current().is_some_and(|tab| tab.can_back);
    let can_forward = app.tabs.current().is_some_and(|tab| tab.can_forward);
    let mut x = area.x;
    app.hits.back = Some(place(
        frame,
        area.y,
        &mut x,
        3,
        "<",
        if can_back { theme.accent } else { theme.muted },
        theme,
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
            theme.muted
        },
        theme,
    ));
    app.hits.reload = Some(place(frame, area.y, &mut x, 3, "R", theme.accent, theme));
    app.hits.stop = Some(place(frame, area.y, &mut x, 3, "X", theme.danger, theme));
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
    let url = app.location_text();
    let url_style = if matches!(app.mode, Mode::Prompt(_)) {
        Style::default().fg(theme.accent).bg(theme.panel)
    } else {
        Style::default().fg(theme.text).bg(theme.bg)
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
            Style::default().fg(theme.accent),
        )),
        browser_rect,
    );
}

fn draw_tabs(frame: &mut Frame, app: &mut App, area: Rect, theme: &Theme) {
    let mut x = area.x;
    for (index, tab) in app.tabs.tabs.iter().enumerate() {
        if x + 6 >= area.right().saturating_sub(3) {
            break;
        }
        let width = 16.min(area.right().saturating_sub(4).saturating_sub(x));
        let title = format!(
            " {} {}",
            index + 1,
            fit(&tab.title, width.saturating_sub(3) as usize)
        );
        let style = if index == app.tabs.active {
            Style::default()
                .fg(theme.accent)
                .bg(theme.panel)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(theme.muted).bg(theme.bg)
        };
        let rect = Rect {
            x,
            y: area.y,
            width,
            height: 1,
        };
        frame.render_widget(
            Line::from(Span::styled(fit(&title, width as usize), style)),
            rect,
        );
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
    match app.mode {
        Mode::Help => draw_lines(frame, main, help_view(app), theme, false),
        Mode::Settings => draw_lines(frame, main, settings_view(app), theme, false),
        Mode::Browsers => draw_lines(frame, main, browser_view(app), theme, false),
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
        frame.render_widget(render_line(line, selected, theme), rect);
        if let Some(id) = &line.element_id {
            app.hits.lines.push(LineHit {
                y: rect.y,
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
    frame.render_widget(
        Line::from(Span::styled(
            title,
            Style::default().fg(theme.accent).bg(theme.panel),
        )),
        Rect {
            x: area.x,
            y: area.y,
            width: area.width,
            height: 1,
        },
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
        let style = if index == app.sidebar_index {
            Style::default().fg(theme.accent).bg(theme.panel)
        } else {
            Style::default().fg(theme.text).bg(theme.bg)
        };
        frame.render_widget(
            Line::from(Span::styled(fit(row, area.width as usize), style)),
            rect,
        );
        app.hits.sidebar.push((rect, index));
    }
}

fn draw_lines(frame: &mut Frame, area: Rect, lines: Vec<String>, theme: &Theme, _selected: bool) {
    for (index, line) in lines.iter().take(area.height as usize).enumerate() {
        frame.render_widget(
            Line::from(Span::styled(
                fit(line, area.width as usize),
                Style::default().fg(theme.text),
            )),
            Rect {
                x: area.x,
                y: area.y + index as u16,
                width: area.width,
                height: 1,
            },
        );
    }
}

fn draw_status(frame: &mut Frame, app: &App, area: Rect, theme: &Theme) {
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
    let left = format!(" {state}  {presentation}  ");
    let right = " ctrl+l url  ? help ";
    let middle_width = area
        .width
        .saturating_sub(left.chars().count() as u16)
        .saturating_sub(right.chars().count() as u16);
    let style = if app.error.is_some() {
        Style::default().fg(theme.danger).bg(theme.panel)
    } else {
        Style::default().fg(theme.muted).bg(theme.panel)
    };
    let text = format!("{left}{}{right}", fit(&message, middle_width as usize));
    frame.render_widget(
        Line::from(Span::styled(fit(&text, area.width as usize), style)),
        area,
    );
}

fn help_view(app: &App) -> Vec<String> {
    let mut lines = vec!["Rover".into(), String::new()];
    for (keys, action) in help_lines() {
        lines.push(format!("{keys:<28} {action}"));
    }
    lines.push(String::new());
    lines.push("Mouse: click links, tabs, and the navigation controls. Scroll to move.".into());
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
    lines.push("Left and right change toggles. Enter edits text. Esc closes.".into());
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
    lines.push("Enter connects. a adds a path. p sets a dedicated profile.".into());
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

fn render_line(line: &VisualLine, selected: bool, theme: &Theme) -> Line<'static> {
    let color = match line.style {
        LineStyle::Heading(_) => theme.accent,
        LineStyle::Link | LineStyle::Control => theme.accent,
        LineStyle::Code => theme.text,
        LineStyle::Muted => theme.muted,
        LineStyle::Body => theme.text,
    };
    let mut style = Style::default()
        .fg(color)
        .bg(if selected { theme.panel } else { theme.bg });
    if matches!(line.style, LineStyle::Heading(_)) {
        style = style.add_modifier(Modifier::BOLD);
    }
    Line::from(Span::styled(line.text.clone(), style))
}

fn place(
    frame: &mut Frame,
    y: u16,
    x: &mut u16,
    width: u16,
    text: &str,
    color: ratatui::style::Color,
    theme: &Theme,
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
            Style::default().fg(color).bg(theme.bg),
        )),
        rect,
    );
    *x += width;
    rect
}
