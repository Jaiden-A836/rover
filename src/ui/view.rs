//! Frame layout for the browsing interface.

use crate::app::{App, Mode, Presentation, Sidebar};
use crate::content::present::interactive;
use crate::content::{LineStyle, VisualLine};
use crate::input::help_lines;
use crate::settings::SettingKey;
use crate::ui::{
    HitMap, LineHit, Panel, Theme, fit, layout_tabs, page_margin, plan, sidebar_width,
};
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
    let Some(regions) = plan(area) else {
        frame.render_widget(Paragraph::new("Enlarge the terminal to use Rover."), area);
        return;
    };
    draw_tabs(frame, app, regions.tabs, &theme);
    draw_tools(frame, app, regions.tools, regions.address.is_none(), &theme);
    if let Some(address) = regions.address {
        draw_address(frame, app, address, &theme);
    }
    draw_body(frame, app, regions.body, &theme);
    draw_status(frame, app, regions.status, &theme);
}

fn draw_tools(frame: &mut Frame, app: &mut App, area: Rect, include_address: bool, theme: &Theme) {
    fill(frame, area, theme.panel);
    let wide = area.width >= 90;
    let medium = area.width >= 64;
    let can_back = app.tabs.current().is_some_and(|tab| tab.can_back);
    let can_forward = app.tabs.current().is_some_and(|tab| tab.can_forward);
    let mut x = area.x;
    let _inset = place(frame, area.y, &mut x, 1, " ", theme.steel, theme.panel);
    app.hits.back = Some(chip(
        frame,
        area.y,
        &mut x,
        if medium { " Back " } else { " < " },
        if can_back { theme.text } else { theme.steel },
        theme.field,
        theme.panel,
    ));
    app.hits.forward = Some(chip(
        frame,
        area.y,
        &mut x,
        if wide {
            " Forward "
        } else if medium {
            " Fwd "
        } else {
            " > "
        },
        if can_forward { theme.text } else { theme.steel },
        theme.field,
        theme.panel,
    ));
    app.hits.reload = Some(chip(
        frame,
        area.y,
        &mut x,
        if wide { " Reload " } else { " R " },
        theme.text,
        theme.field,
        theme.panel,
    ));
    app.hits.stop = Some(chip(
        frame,
        area.y,
        &mut x,
        if wide { " Stop " } else { " X " },
        theme.rust,
        theme.field,
        theme.panel,
    ));
    let browser_limit = if wide {
        18
    } else if medium {
        12
    } else {
        0
    };
    if browser_limit > 0 {
        let browser = fit(&app.browser_label(), browser_limit);
        let browser_text = format!(" {browser} ");
        let browser_width = browser_text.chars().count() as u16;
        let browser_rect = Rect {
            x: area.x + area.width - browser_width,
            y: area.y,
            width: browser_width,
            height: 1,
        };
        app.hits.browser = Some(browser_rect);
        frame.render_widget(
            Line::from(Span::styled(
                fit(&browser_text, browser_width as usize),
                Style::default()
                    .fg(if app.connected { theme.ok } else { theme.steel })
                    .bg(theme.field),
            )),
            browser_rect,
        );
    }
    if include_address {
        let browser_width = app.hits.browser.map(|rect| rect.width).unwrap_or(0);
        let url_width = area
            .width
            .saturating_sub(x - area.x)
            .saturating_sub(browser_width)
            .saturating_sub(1);
        paint_address(
            frame,
            app,
            Rect {
                x,
                y: area.y,
                width: url_width,
                height: 1,
            },
            theme,
            false,
        );
    }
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
    let label = security_label(
        &app.tabs
            .current()
            .map(|tab| tab.url.clone())
            .unwrap_or_default(),
    );
    let prefix = if roomy {
        format!(" {label}  ")
    } else if area.width > 24 {
        format!(" {label} ")
    } else {
        " ".to_string()
    };
    if let Mode::Prompt(prompt) = &app.mode {
        app.hits.editing = true;
        app.hits.prompt_origin =
            prefix.chars().count() as u16 + prompt.title.chars().count() as u16 + 1;
    }
    let focused = matches!(app.mode, Mode::Prompt(_));
    let url = format!("{prefix}{}", app.location_text());
    let style = if focused {
        Style::default().fg(theme.accent).bg(theme.field)
    } else {
        Style::default().fg(theme.text).bg(theme.field)
    };
    frame.render_widget(
        Line::from(Span::styled(fit(&url, area.width as usize), style)),
        area,
    );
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
    fill(frame, area, theme.field);
    app.hits.tab_strip = Some(area);
    if area.width >= 56 {
        frame.render_widget(
            Line::from(Span::styled(
                " Rover  ",
                Style::default().fg(theme.accent).bg(theme.field),
            )),
            Rect {
                x: area.x,
                y: area.y,
                width: 8.min(area.width),
                height: 1,
            },
        );
    }
    let tabs = layout_tabs(
        area.width,
        app.tabs.tabs.len(),
        app.tabs.active,
        app.tab_scroll,
    );
    app.tab_scroll = tabs.offset;
    if tabs.more_before {
        let rect = Rect {
            x: area.x + if area.width >= 56 { 8 } else { 0 },
            y: area.y,
            width: 2,
            height: 1,
        };
        frame.render_widget(
            Line::from(Span::styled(
                "<",
                Style::default().fg(theme.steel).bg(theme.field),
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
        let title = format!(
            " {marker}{}",
            fit(&tab.title, title_width.saturating_sub(2) as usize)
        );
        let hovered = app.hover.is_some_and(|position| rect.contains(position));
        let background = if slot.index == app.tabs.active {
            theme.panel
        } else if hovered {
            theme.bg
        } else {
            theme.field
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
            x: area.x + area.width.saturating_sub(5),
            y: area.y,
            width: 2,
            height: 1,
        };
        frame.render_widget(
            Line::from(Span::styled(
                ">",
                Style::default().fg(theme.steel).bg(theme.field),
            )),
            rect,
        );
        app.hits.tab_later = Some(rect);
    }
    let newer = Rect {
        x: area.x + area.width.saturating_sub(3),
        y: area.y,
        width: 3.min(area.width),
        height: 1,
    };
    frame.render_widget(
        Line::from(Span::styled(
            " + ",
            Style::default().fg(theme.accent).bg(theme.field),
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
    let scroll = app.tabs.current().map(|tab| tab.scroll).unwrap_or(0) as usize;
    let lines = app.page_lines();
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
            format!(" {title}   close"),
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
        "Ready".to_string()
    } else {
        "Offline".to_string()
    };
    let message = app.error.clone().unwrap_or_else(|| app.status.clone());
    let presentation = match app.presentation {
        Presentation::Document => "Text",
        Presentation::Screenshot => "Picture",
        Presentation::Native => "Window",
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
            Line::from(Span::styled(fit(line, area.width as usize), style)),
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
        | SettingKey::DefaultBrowser => "General",
        SettingKey::Theme | SettingKey::Density | SettingKey::Sidebar => "Appearance",
        SettingKey::HomeLayout
        | SettingKey::ShowLogo
        | SettingKey::ShowWelcome
        | SettingKey::WallpaperEnabled
        | SettingKey::Wallpaper => "Home",
        SettingKey::Headless | SettingKey::DownloadDir => "Browser",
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
    let linked = line.element_id.is_some();
    let (color, background, bold) = match line.style {
        LineStyle::Heading(_) => (theme.accent, theme.bg, true),
        LineStyle::Link | LineStyle::Control => (
            theme.accent,
            if selected || hovered {
                theme.panel
            } else {
                theme.field
            },
            false,
        ),
        LineStyle::Muted => (theme.steel, theme.bg, false),
        LineStyle::Body | LineStyle::Code => (
            theme.text,
            if selected || (hovered && linked) {
                theme.panel
            } else {
                theme.bg
            },
            false,
        ),
    };
    let mut style = Style::default().fg(color).bg(background);
    if bold {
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
