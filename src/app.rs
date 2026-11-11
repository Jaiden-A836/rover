//! Application state and the terminal event loop.

use crate::bookmarks::BookmarkStore;
use crate::browser::Capabilities;
use crate::browser::discovery::discover;
use crate::browser::profile::profile_dir;
use crate::browser::runtime::{EngineCommand, EngineEvent, EngineHandle};
use crate::browser::types::{BrowserFamily, BrowserRecord, BrowserSource, LaunchRequest};
use crate::cache::{self, PageCache};
use crate::content::present::{interactive, reveal};
use crate::content::{Block, ImagePreview, PageContent, VisualLine};
use crate::downloads::DownloadList;
use crate::error::RoverError;
use crate::history::History;
use crate::import_export::{self, DataCategory};
use crate::input::{self, Action};
use crate::interaction::{Interaction, InteractiveKind};
use crate::media::{self, ImageCache};
use crate::navigation::{Location, is_internal, resolve_location};
use crate::settings::{
    Density, HomeLayout, SettingKey, Settings, SidebarDefault, StartupBehavior, ThemeChoice,
};
use crate::storage::{self, JsonStore};
use crate::suggest::{self, Suggestion};
use crate::surface::{self, SurfaceCommand, SurfaceEvent, SurfaceHandle};
use crate::tabs::{Tab, TabSet};
use crate::terminal::TerminalCaps;
use crate::ui::{self, HitMap, HomePage, home_lines};
use crossterm::event::{
    DisableMouseCapture, EnableMouseCapture, Event, EventStream, MouseEvent, MouseEventKind,
};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use futures_util::StreamExt;
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::Position;
use std::io::{self, Stdout};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Which sidebar is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sidebar {
    /// No sidebar.
    Hidden,
    /// Bookmarks.
    Bookmarks,
    /// History.
    History,
    /// Downloads.
    Downloads,
}

/// How the active page is presented.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Presentation {
    /// Extracted text.
    Document,
    /// Browser screenshot.
    Screenshot,
    /// The page drawn in the terminal's browsing area.
    Native,
}

/// What the interface is focused on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
    /// Normal browsing.
    Browse,
    /// Help text.
    Help,
    /// Settings.
    Settings,
    /// Browser list.
    Browsers,
    /// Wallpaper file picker.
    Files,
    /// Single-line editor.
    Prompt(Prompt),
}

/// An open text prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prompt {
    /// What the text will change.
    pub kind: PromptKind,
    /// Label shown before the text.
    pub title: String,
    /// Editor contents.
    pub buffer: String,
    /// Cursor in characters.
    pub cursor: usize,
    /// Highlighted row in the location suggestion list.
    pub suggestion: usize,
}

/// Prompt destination.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PromptKind {
    /// Address bar.
    Location,
    /// Form field.
    Form { element_id: String, masked: bool },
    /// Bookmark title.
    BookmarkTitle { id: String },
    /// Bookmark URL.
    BookmarkUrl { id: String },
    /// New folder name.
    FolderName,
    /// Executable path.
    ManualBrowser,
    /// Profile directory.
    ProfileDir,
    /// Free-text setting.
    SettingText { key: SettingKey },
    /// Export or import request.
    Transfer { import: bool },
    /// Typed confirmation.
    Confirm {
        phrase: String,
        action: ConfirmAction,
    },
    /// Sidebar filter.
    SidebarFilter,
}

/// A confirmed destructive action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfirmAction {
    /// Delete local history.
    ClearHistory,
    /// Import a backup.
    Import {
        /// Backup path.
        path: PathBuf,
        /// Categories to replace.
        categories: Vec<DataCategory>,
    },
}

/// Command-line selection.
#[derive(Debug, Clone, Default)]
pub struct Startup {
    /// Override the data directory.
    pub data_dir: Option<PathBuf>,
    /// Browser id or name to select.
    pub browser: Option<String>,
    /// Print browsers and exit.
    pub list_browsers: bool,
    /// Launch a browser, open a test page, and exit.
    pub check_browser: bool,
}

/// Rover's interface state.
pub struct App {
    /// Local store.
    pub store: JsonStore,
    /// Settings.
    pub settings: Settings,
    /// Known browsers.
    pub browsers: Vec<BrowserRecord>,
    /// Open tabs.
    pub tabs: TabSet,
    /// Bookmarks.
    pub bookmarks: BookmarkStore,
    /// History.
    pub history: History,
    /// Downloads.
    pub downloads: DownloadList,
    /// Focus.
    pub mode: Mode,
    /// Sidebar.
    pub sidebar: Sidebar,
    /// Presentation.
    pub presentation: Presentation,
    /// Status text.
    pub status: String,
    /// Error text.
    pub error: Option<String>,
    /// Connected browser capabilities.
    pub capabilities: Capabilities,
    /// Browser label.
    pub browser_name: String,
    /// Browser version.
    pub browser_version: String,
    /// A control session is up.
    pub connected: bool,
    /// A launch is in progress.
    pub connecting: bool,
    /// Quit requested.
    pub quit: bool,
    /// Animation tick.
    pub tick: u64,
    /// Click targets.
    pub hits: HitMap,
    /// Cell under the pointer.
    pub hover: Option<Position>,
    /// First visible tab when the strip overflows.
    pub tab_scroll: usize,
    /// Terminal capabilities.
    pub caps: TerminalCaps,
    /// Decoded page images.
    pub(crate) images: ImageCache,
    /// Active terminal graphics protocol.
    pub(crate) graphics: crate::ui::graphics::Graphics,
    /// A viewport capture is already queued.
    frame_pending: bool,
    /// Increments for each installed capture.
    frame_seq: u64,
    /// Content width from the last frame.
    pub content_width: u16,
    /// Content height from the last frame.
    pub content_height: u16,
    /// Settings cursor.
    pub settings_index: usize,
    /// Browser-list cursor.
    pub browser_index: usize,
    /// Sidebar cursor.
    pub sidebar_index: usize,
    /// Sidebar filter.
    pub sidebar_filter: String,
    /// Id of the browser Rover last launched.
    pub active_browser: Option<String>,
    page_cache: PageCache,
    reopen_url: Option<String>,
    startup_done: bool,
    engine: Option<EngineHandle>,
    surface: Option<SurfaceHandle>,
    press: Option<Press>,
    picker_dir: PathBuf,
    picker_entries: Vec<PathBuf>,
    picker_index: usize,
    wallpaper_cache: Option<WallpaperCache>,
    last_title: String,
    pub(crate) term_cols: u16,
    pub(crate) term_rows: u16,
    reports: surface::Reports,
    dock_stamp: Option<(bool, u16, u16, u16, u16, u16, u16)>,
    pub(crate) dock_placed: bool,
    pub(crate) dock_detail: String,
    pub(crate) page_paused: bool,
}

struct WallpaperCache {
    path: String,
    cols: u16,
    rows: u16,
    image: Option<ImagePreview>,
}

struct Press {
    column: u16,
    row: u16,
    moved: bool,
    scroll: u16,
    sidebar_index: usize,
    settings_index: usize,
    browser_index: usize,
}

impl App {
    /// Load data and, when `launch` is set, start the browser task.
    pub fn open(
        data_dir: PathBuf,
        preferred: Option<&str>,
        launch: bool,
    ) -> Result<Self, RoverError> {
        let store = JsonStore::open(data_dir)?;
        let settings = store.load_settings()?;
        let bookmarks = store.load_bookmarks()?;
        let mut history = store.load_history()?;
        history.apply_retention(settings.privacy.history_retention_days);
        let downloads = store.load_downloads()?;
        let browsers = combine(discover(), store.load_browsers()?);
        let preferred = preferred.or(settings.general.default_browser_id.as_deref());
        let selected = pick_browser(&browsers, preferred);
        let browser_index = selected
            .as_ref()
            .and_then(|browser| browsers.iter().position(|item| item.id == browser.id))
            .unwrap_or(0);
        let caps = TerminalCaps::detect();
        let welcome = PageContent::welcome(
            browsers
                .iter()
                .filter(|browser| {
                    matches!(
                        browser.family,
                        BrowserFamily::Chromium | BrowserFamily::Firefox
                    )
                })
                .count(),
        );
        let sidebar = match settings.interface.sidebar {
            SidebarDefault::Hidden => Sidebar::Hidden,
            SidebarDefault::Bookmarks => Sidebar::Bookmarks,
            SidebarDefault::History => Sidebar::History,
            SidebarDefault::Downloads => Sidebar::Downloads,
        };
        let mut app = Self {
            store,
            settings,
            browsers,
            tabs: TabSet::with_welcome(welcome),
            bookmarks,
            history,
            downloads,
            mode: Mode::Browse,
            sidebar,
            presentation: Presentation::Document,
            status: "Enter a URL or a search.".into(),
            error: None,
            capabilities: Capabilities::none(),
            browser_name: selected
                .as_ref()
                .map(|browser| browser.name.clone())
                .unwrap_or_else(|| "no browser".into()),
            browser_version: String::new(),
            connected: false,
            connecting: false,
            quit: false,
            tick: 0,
            hits: HitMap::default(),
            hover: None,
            tab_scroll: 0,
            caps,
            images: ImageCache::default(),
            graphics: crate::ui::graphics::Graphics::text(),
            frame_pending: false,
            frame_seq: 0,
            content_width: 80,
            content_height: 24,
            settings_index: 0,
            browser_index,
            sidebar_index: 0,
            sidebar_filter: String::new(),
            active_browser: selected.as_ref().map(|browser| browser.id.clone()),
            page_cache: PageCache::new(8),
            reopen_url: None,
            startup_done: false,
            engine: None,
            surface: None,
            press: None,
            picker_dir: PathBuf::new(),
            picker_entries: Vec::new(),
            picker_index: 0,
            wallpaper_cache: None,
            last_title: String::new(),
            term_cols: 80,
            term_rows: 24,
            reports: surface::Reports::default(),
            dock_stamp: None,
            dock_placed: false,
            dock_detail: String::new(),
            page_paused: false,
        };
        if launch {
            app.engine = Some(EngineHandle::spawn());
            if selected.is_some() {
                app.launch_selected();
            } else {
                app.error = Some(
                    "No Chromium-family browser or Firefox was found. Press o to add one.".into(),
                );
            }
        }
        Ok(app)
    }

    /// Browser name shown in the navigation bar.
    pub fn browser_label(&self) -> String {
        if self.browser_version.is_empty() {
            self.browser_name.clone()
        } else {
            format!("{} {}", self.browser_name, self.browser_version)
        }
    }

    /// Text in the location field.
    pub fn location_text(&self) -> String {
        if let Mode::Prompt(prompt) = &self.mode {
            let shown = if matches!(prompt.kind, PromptKind::Form { masked: true, .. }) {
                "•".repeat(prompt.buffer.chars().count())
            } else {
                prompt.buffer.clone()
            };
            if matches!(prompt.kind, PromptKind::Location) {
                return shown;
            }
            return format!("{} {}", prompt.title, shown);
        }
        self.tabs
            .current()
            .map(|tab| tab.url.clone())
            .unwrap_or_default()
    }

    pub(crate) fn page_lines(&self) -> Vec<VisualLine> {
        let width = self.content_width.max(8) as usize;
        let height = self.content_height.max(1) as usize;
        let Some(tab) = self.tabs.current() else {
            return Vec::new();
        };
        if tab.url == "rover://welcome" {
            let mut shortcuts = Vec::new();
            if self.settings.privacy.history_enabled {
                for entry in self.history.entries.iter().take(3) {
                    shortcuts.push((entry.title.clone(), entry.url.clone()));
                }
            }
            for item in self.bookmarks.search("") {
                let Some(url) = item.url else { continue };
                shortcuts.push((item.title, url));
                if shortcuts.len() == 4 {
                    break;
                }
            }
            shortcuts.truncate(4);
            return home_lines(HomePage {
                width,
                height,
                show_logo: self.settings.interface.show_logo,
                show_welcome: self.settings.interface.show_welcome,
                layout: self.settings.interface.home_layout,
                connected: self.connected,
                browser: &self.browser_name,
                shortcuts: &shortcuts,
            });
        }
        crate::content::present::layout(&tab.content, width, self.settings.interface.density)
    }

    /// Whether any tab is loading.
    pub fn is_loading(&self) -> bool {
        self.tabs.tabs.iter().any(|tab| tab.loading) || self.connecting
    }

    /// Current value of a setting.
    pub fn setting_value(&self, key: SettingKey) -> String {
        match key {
            SettingKey::SearchName => self.settings.general.search_name.clone(),
            SettingKey::SearchTemplate => self.settings.general.search_template.clone(),
            SettingKey::Homepage => self.settings.general.homepage.clone(),
            SettingKey::Startup => format!("{:?}", self.settings.general.startup).to_lowercase(),
            SettingKey::RenderEngine => {
                let engine = surface::select_engine(&self.settings.general.render_engine);
                format!("{}  {}", engine.name, engine.id)
            }
            SettingKey::DefaultBrowser => self
                .settings
                .general
                .default_browser_id
                .clone()
                .unwrap_or_else(|| "auto".into()),
            SettingKey::History => on_off(self.settings.privacy.history_enabled),
            SettingKey::HistoryDays => self.settings.privacy.history_retention_days.to_string(),
            SettingKey::ClearCookies => on_off(self.settings.privacy.clear_cookies_on_exit),
            SettingKey::ThirdPartyCookies => {
                on_off(self.settings.privacy.block_third_party_cookies)
            }
            SettingKey::PrivateSession => on_off(self.settings.privacy.private_session),
            SettingKey::Theme => format!("{:?}", self.settings.interface.theme).to_lowercase(),
            SettingKey::HomeLayout => match self.settings.interface.home_layout {
                HomeLayout::Standard => "standard".into(),
                HomeLayout::Minimal => "minimal".into(),
            },
            SettingKey::ShowLogo => on_off(self.settings.interface.show_logo),
            SettingKey::ShowWelcome => on_off(self.settings.interface.show_welcome),
            SettingKey::WallpaperEnabled => on_off(self.settings.interface.wallpaper_enabled),
            SettingKey::Wallpaper => {
                if self.settings.interface.wallpaper.is_empty() {
                    "built-in".into()
                } else {
                    self.settings.interface.wallpaper.clone()
                }
            }
            SettingKey::Density => format!("{:?}", self.settings.interface.density).to_lowercase(),
            SettingKey::Sidebar => format!("{:?}", self.settings.interface.sidebar).to_lowercase(),
            SettingKey::Headless => on_off(self.settings.browser.headless),
            SettingKey::DownloadDir => self
                .settings
                .browser
                .download_dir
                .clone()
                .unwrap_or_else(|| self.store.download_dir().display().to_string()),
            SettingKey::ClearHistory => "confirm".into(),
            SettingKey::ClearCache => "run".into(),
            SettingKey::Export => "path".into(),
            SettingKey::Import => "path".into(),
        }
    }

    /// Rows in the open sidebar.
    pub fn sidebar_rows(&self) -> Vec<String> {
        match self.sidebar {
            Sidebar::Hidden => Vec::new(),
            Sidebar::Bookmarks => self
                .bookmarks
                .search(&self.sidebar_filter)
                .into_iter()
                .map(|item| {
                    format!(
                        "{}{}{}",
                        "  ".repeat(item.depth),
                        if item.folder { "+ " } else { "" },
                        item.title
                    )
                })
                .collect(),
            Sidebar::History => self
                .history
                .search(&self.sidebar_filter)
                .into_iter()
                .map(|entry| format!("{}  {}", entry.title, entry.url))
                .collect(),
            Sidebar::Downloads => self
                .downloads
                .items
                .iter()
                .map(|item| format!("{}  {}  {:?}", item.filename, item.received, item.state))
                .collect(),
        }
    }

    /// Run the interface until the user quits.
    pub async fn run_tui(mut self) -> Result<(), RoverError> {
        let mut terminal = setup_terminal()?;
        let _guard = TerminalGuard;
        self.graphics = crate::ui::graphics::Graphics::detect(self.caps.color);
        self.reports = surface::probe_reports();
        let mut events = EventStream::new();
        while !self.quit {
            terminal.draw(|frame| ui::draw(frame, &mut self))?;
            self.sync_dock();
            self.set_window_title();
            let loading = self.is_loading();
            let wait = if matches!(self.mode, Mode::Prompt(_)) || loading {
                Duration::from_millis(500)
            } else {
                Duration::from_secs(2)
            };
            let wake = {
                let engine = &mut self.engine;
                let surface = &mut self.surface;
                tokio::select! {
                    event = events.next() => Wake::Terminal(event),
                    engine = recv_engine(engine) => Wake::Engine(engine),
                    surface = recv_surface(surface) => Wake::Surface(surface),
                    _ = tokio::time::sleep(wait) => Wake::Tick,
                }
            };
            match wake {
                Wake::Terminal(Some(Ok(event))) => self.on_terminal(event),
                Wake::Terminal(_) => {}
                Wake::Engine(Some(event)) => self.on_engine(event),
                Wake::Engine(None) => {}
                Wake::Surface(Some(event)) => self.on_surface(event),
                Wake::Surface(None) => {}
                Wake::Tick => {
                    self.tick = self.tick.wrapping_add(1);
                    if self.connected && (!loading || self.tick % 16 == 0) {
                        self.send(EngineCommand::Health);
                    }
                }
            }
        }
        drop(terminal);
        drop(_guard);
        self.shutdown().await;
        Ok(())
    }

    fn on_terminal(&mut self, event: Event) {
        match event {
            Event::Paste(text) => self.paste_text(&text),
            Event::Key(key) => {
                if let Some(action) = input::key_action(self, key) {
                    self.apply(action);
                }
            }
            Event::Mouse(mouse) => self.on_mouse(mouse),
            _ => {}
        }
    }

    fn on_mouse(&mut self, mouse: MouseEvent) {
        let position = Position::new(mouse.column, mouse.row);
        self.hover = Some(position);
        match mouse.kind {
            MouseEventKind::Down(_) => self.begin_press(position),
            MouseEventKind::Drag(_) => self.drag_press(position),
            MouseEventKind::Up(_)
            | MouseEventKind::ScrollUp
            | MouseEventKind::ScrollDown
            | MouseEventKind::ScrollLeft
            | MouseEventKind::ScrollRight => {
                let dragged = self.finish_press(mouse.kind);
                if dragged {
                    return;
                }
                if let Some(action) = input::mouse_action(&self.hits, mouse) {
                    self.prepare_mouse(action.clone());
                    self.apply(action);
                }
            }
            _ => {}
        }
    }

    fn begin_press(&mut self, position: Position) {
        let scroll = self.tabs.current().map(|tab| tab.scroll).unwrap_or(0);
        self.press = Some(Press {
            column: position.x,
            row: position.y,
            moved: false,
            scroll,
            sidebar_index: self.sidebar_index,
            settings_index: self.settings_index,
            browser_index: self.browser_index,
        });
    }

    fn drag_press(&mut self, position: Position) {
        let Some((origin, scroll, sidebar_index, settings_index, browser_index)) =
            self.press.as_mut().and_then(|press| {
                let dy = position.y as i32 - press.row as i32;
                let dx = position.x as i32 - press.column as i32;
                if dy.abs() < 1 && dx.abs() < 2 {
                    return None;
                }
                press.moved = true;
                Some((
                    Position::new(press.column, press.row),
                    press.scroll as i32 - dy,
                    press.sidebar_index as i32 + dy,
                    press.settings_index as i32 + dy,
                    press.browser_index as i32 + dy,
                ))
            })
        else {
            return;
        };
        let in_sidebar = self
            .hits
            .sidebar_area
            .is_some_and(|area| area.contains(origin));
        let in_list = self
            .hits
            .list_area
            .is_some_and(|area| area.contains(origin));
        let panel = self.hits.panel;
        if in_sidebar {
            let len = self.sidebar_rows().len();
            if len > 0 {
                self.sidebar_index = sidebar_index.clamp(0, len as i32 - 1) as usize;
            }
        } else if in_list && matches!(panel, Some(crate::ui::Panel::Settings)) {
            let len = SettingKey::all().len();
            self.settings_index = settings_index.clamp(0, len as i32 - 1) as usize;
        } else if in_list && matches!(panel, Some(crate::ui::Panel::Browsers { .. })) {
            let len = self.browsers.len();
            if len > 0 {
                self.browser_index = browser_index.clamp(0, len as i32 - 1) as usize;
            }
        } else {
            self.set_scroll(scroll);
        }
    }

    fn finish_press(&mut self, kind: MouseEventKind) -> bool {
        let moved = self.press.take().is_some_and(|press| press.moved);
        matches!(kind, MouseEventKind::Up(_)) && moved
    }

    fn prepare_mouse(&mut self, action: Action) {
        let leave_overlay = matches!(
            action,
            Action::SelectTab(_)
                | Action::CloseTabAt(_)
                | Action::NewTab
                | Action::Back
                | Action::Forward
                | Action::Reload
                | Action::Stop
                | Action::ActivateId { .. }
                | Action::SidebarActivate { .. }
                | Action::Location
                | Action::OpenLink { .. }
        );
        if leave_overlay
            && matches!(
                self.mode,
                Mode::Help | Mode::Settings | Mode::Browsers | Mode::Files | Mode::Prompt(_)
            )
        {
            self.mode = Mode::Browse;
        }
    }

    fn apply(&mut self, action: Action) {
        match action {
            Action::Quit => self.quit = true,
            Action::Location => self.prompt_location(),
            Action::OpenLink { url, new_tab } => self.navigate(url, new_tab),
            Action::Submit => self.submit_prompt(false),
            Action::SubmitForm => self.submit_prompt(true),
            Action::Cancel => self.cancel(),
            Action::Back => self.history_move(true),
            Action::Forward => self.history_move(false),
            Action::Reload => self.reload_tab(),
            Action::Stop => self.stop_tab(),
            Action::NewTab => self.new_tab(),
            Action::CloseTab => self.close_tab(),
            Action::CloseTabAt(index) => self.close_tab_at(index),
            Action::NextTab => self.cycle_tab(1),
            Action::PrevTab => self.cycle_tab(-1),
            Action::SelectTab(index) => {
                self.tabs.select(index);
                self.sync_surface_tab();
            }
            Action::ShiftTabs(delta) => self.cycle_tab(delta),
            Action::Move(delta) => self.move_selection(delta),
            Action::ScrollLines(delta) => self.scroll_lines(delta),
            Action::Top => self.jump(true),
            Action::Bottom => self.jump(false),
            Action::Activate { new_tab } => self.activate_selection(new_tab),
            Action::ActivateId {
                element_id,
                href,
                new_tab,
            } => {
                self.activate_element(element_id, href, new_tab);
            }
            Action::Help => self.toggle_mode(Mode::Help),
            Action::Settings => self.toggle_mode(Mode::Settings),
            Action::Browsers => self.toggle_mode(Mode::Browsers),
            Action::Sidebar(sidebar) => {
                self.sidebar = if self.sidebar == sidebar {
                    Sidebar::Hidden
                } else {
                    sidebar
                };
                self.sidebar_index = 0;
            }
            Action::Bookmark => self.bookmark_current(),
            Action::Presentation => self.cycle_presentation(),
            Action::Copy => self.copy_selection(),
            Action::Reconnect => self.launch_selected(),
            Action::SettingMove(delta) => {
                let len = SettingKey::all().len();
                self.settings_index = shift_index(self.settings_index, len, delta);
            }
            Action::SettingPick(index) => self.pick_setting(index),
            Action::SettingCycle(delta) => self.cycle_setting(delta),
            Action::SettingEdit => self.edit_setting(),
            Action::BrowserMove(delta) => {
                let len = self.browsers.len();
                self.browser_index = shift_index(self.browser_index, len, delta);
            }
            Action::BrowserPick(index) => {
                if self.browser_index == index {
                    self.connect_selected_browser();
                } else {
                    self.browser_index = index;
                }
            }
            Action::BrowserConnect => self.connect_selected_browser(),
            Action::PickerMove(delta) => self.picker_move(delta),
            Action::PickerOpen => self.picker_open(),
            Action::PickerPick(index) => {
                self.picker_index = index;
                self.picker_open();
            }
            Action::PickerUp => self.picker_up(),
            Action::BrowserAdd => {
                self.open_prompt(PromptKind::ManualBrowser, "Executable", String::new())
            }
            Action::BrowserProfile => {
                self.open_prompt(PromptKind::ProfileDir, "Profile directory", String::new())
            }
            Action::SidebarMove(delta) => self.move_sidebar(delta),
            Action::SidebarActivate { index, new_tab } => {
                self.sidebar_index = index;
                self.open_sidebar(new_tab);
            }
            Action::CloseSidebar => self.sidebar = Sidebar::Hidden,
            Action::SidebarOpen { new_tab } => self.open_sidebar(new_tab),
            Action::SidebarRemove => self.remove_sidebar(),
            Action::SidebarEdit => self.edit_sidebar_title(),
            Action::SidebarUrl => self.edit_sidebar_url(),
            Action::SidebarFolder => {
                self.open_prompt(PromptKind::FolderName, "Folder", String::new())
            }
            Action::SidebarFilter => self.open_prompt(
                PromptKind::SidebarFilter,
                "Filter",
                self.sidebar_filter.clone(),
            ),
            Action::RevealDownloads => self.reveal_downloads(),
            Action::Insert(ch) => self.insert_char(ch),
            Action::Backspace => self.backspace(),
            Action::MoveCursor(delta) => self.move_cursor(delta),
            Action::ClearLine => self.clear_prompt(),
            Action::PlaceCursor(cursor) => self.place_cursor(cursor),
            Action::SuggestMove(delta) => self.move_suggestion(delta),
            Action::ViewportClick { x, y } => self.click_viewport(x, y),
        }
    }

    fn on_engine(&mut self, event: EngineEvent) {
        match event {
            EngineEvent::Ready {
                capabilities,
                browser_name,
                version,
            } => {
                self.capabilities = capabilities;
                self.browser_name = browser_name;
                self.browser_version = version;
                self.connected = true;
                self.connecting = false;
                self.error = None;
                self.status = format!("{} connected.", self.browser_name);
                if let Some(url) = self.reopen_url.take() {
                    self.tabs = TabSet::with_welcome(PageContent::welcome(1));
                    self.navigate(url, false);
                    return;
                }
                if self.startup_done {
                    return;
                }
                self.startup_done = true;
                self.open_startup();
            }
            EngineEvent::Failed { message } => {
                self.connecting = false;
                self.frame_pending = false;
                self.fail(message);
            }
            EngineEvent::Disconnected => {
                self.connected = false;
                self.connecting = false;
                self.fail("The browser disconnected. Press r to reconnect.".into());
            }
            EngineEvent::TabOpened { tab, url, title } => self.install_tab(tab, url, title),
            EngineEvent::TabClosed { tab } => {
                self.tabs.close(&tab);
                if self.tabs.tabs.is_empty() {
                    self.tabs = TabSet::with_welcome(PageContent::welcome(1));
                }
            }
            EngineEvent::Page {
                tab,
                state,
                content,
            } => self.install_page(tab, state, content),
            EngineEvent::Viewport { tab, frame } => self.install_viewport(tab, frame),
            EngineEvent::ImageReady { src, image, error } => self.install_image(src, image, error),
            EngineEvent::Download { update } => {
                self.downloads.upsert(update);
                let _ = self.store.save_downloads(&self.downloads);
            }
            EngineEvent::CookiesCleared => self.status = "Cookies cleared.".into(),
            EngineEvent::Stopped => self.connected = false,
        }
    }

    fn open_startup(&mut self) {
        match self.settings.general.startup {
            StartupBehavior::Homepage => {
                let homepage = self.settings.general.homepage.clone();
                if !is_internal(&homepage) && homepage != "about:blank" {
                    self.navigate(homepage, false);
                }
            }
            StartupBehavior::Blank => self.new_tab(),
            StartupBehavior::Restore => {
                let session = self.store.load_session().unwrap_or_default();
                if session.tabs.is_empty() {
                    return;
                }
                for tab in session.tabs {
                    self.navigate(tab.url, true);
                }
            }
        }
    }

    fn navigate(&mut self, raw: String, new_tab: bool) {
        if raw == "rover://browsers" {
            self.mode = Mode::Browsers;
            return;
        }
        if raw == "rover://settings" {
            self.mode = Mode::Settings;
            return;
        }
        if raw == "rover://help" {
            self.mode = Mode::Help;
            return;
        }
        if raw == "rover://location" {
            self.prompt_location();
            return;
        }
        let location = match resolve_location(&raw, &self.settings.general.search_template) {
            Ok(location) => location,
            Err(err) => {
                self.fail(err.to_string());
                return;
            }
        };
        let url = match location {
            Location::Url(url) | Location::Search { url, .. } => url,
        };
        if self.surface.is_some() {
            self.navigate_surface(url, new_tab);
            return;
        }
        if !self.connected && !self.connecting {
            self.fail("No browser is connected.".into());
            return;
        }
        let local = self.tabs.current().is_some_and(Tab::is_local);
        if new_tab || local {
            self.send(EngineCommand::NewTab { url: Some(url) });
        } else if let Some(tab) = self.tabs.current() {
            let id = tab.id.clone();
            if let Some(tab) = self.tabs.current_mut() {
                tab.loading = true;
            }
            self.send(EngineCommand::Navigate { tab: id, url });
        }
    }

    fn prompt_location(&mut self) {
        let current = self
            .tabs
            .current()
            .map(|tab| tab.url.clone())
            .unwrap_or_default();
        let buffer = if current.starts_with("rover://") {
            String::new()
        } else {
            current
        };
        self.open_prompt(PromptKind::Location, "Search", buffer);
    }

    fn open_prompt(&mut self, kind: PromptKind, title: &str, buffer: String) {
        let cursor = buffer.chars().count();
        self.mode = Mode::Prompt(Prompt {
            kind,
            title: title.into(),
            buffer,
            cursor,
            suggestion: 0,
        });
    }

    pub(crate) fn location_suggestions(&self) -> Vec<Suggestion> {
        let Mode::Prompt(prompt) = &self.mode else {
            return Vec::new();
        };
        if !matches!(prompt.kind, PromptKind::Location) {
            return Vec::new();
        }
        suggest::suggestions(
            &prompt.buffer,
            &self.history,
            &self.bookmarks,
            &self.settings.general.search_template,
            self.settings.privacy.history_enabled,
        )
    }

    fn submit_prompt(&mut self, submit_form: bool) {
        let Mode::Prompt(prompt) = self.mode.clone() else {
            return;
        };
        let text = prompt.buffer.trim().to_string();
        let picked = if matches!(prompt.kind, PromptKind::Location) {
            suggest::suggestions(
                &prompt.buffer,
                &self.history,
                &self.bookmarks,
                &self.settings.general.search_template,
                self.settings.privacy.history_enabled,
            )
            .into_iter()
            .nth(prompt.suggestion)
            .map(|item| item.value)
        } else {
            None
        };
        self.mode = Mode::Browse;
        match prompt.kind {
            PromptKind::Location => self.navigate(picked.unwrap_or(text), submit_form),
            PromptKind::Form { element_id, .. } => {
                self.interact(Interaction::SetValue {
                    element_id: element_id.clone(),
                    value: text,
                });
                if submit_form {
                    self.interact(Interaction::Submit { element_id });
                }
            }
            PromptKind::BookmarkTitle { id } => {
                if let Err(err) = self.bookmarks.rename(&id, &text) {
                    self.fail(err.to_string());
                } else {
                    let _ = self.store.save_bookmarks(&self.bookmarks);
                }
            }
            PromptKind::BookmarkUrl { id } => {
                if let Err(err) = self.bookmarks.set_url(&id, &text) {
                    self.fail(err.to_string());
                } else {
                    let _ = self.store.save_bookmarks(&self.bookmarks);
                }
            }
            PromptKind::FolderName => {
                if let Err(err) = self.bookmarks.add_folder(Some("bookmarks"), &text) {
                    self.fail(err.to_string());
                } else {
                    let _ = self.store.save_bookmarks(&self.bookmarks);
                }
            }
            PromptKind::ManualBrowser => self.add_browser(PathBuf::from(text)),
            PromptKind::ProfileDir => self.set_profile(PathBuf::from(text)),
            PromptKind::SettingText { key } => self.apply_setting_text(key, &text),
            PromptKind::Transfer { import } => self.start_transfer(import, &text),
            PromptKind::Confirm { phrase, action } => {
                if text == phrase {
                    self.run_confirm(action);
                } else {
                    self.status = "Confirmation did not match. Nothing was changed.".into();
                }
            }
            PromptKind::SidebarFilter => self.sidebar_filter = text,
        }
    }

    fn cancel(&mut self) {
        if matches!(
            self.mode,
            Mode::Prompt(_) | Mode::Help | Mode::Settings | Mode::Browsers | Mode::Files
        ) {
            self.mode = Mode::Browse;
            return;
        }
        if self.is_loading() {
            self.with_tab(|id| EngineCommand::Stop { tab: id });
            return;
        }
        self.error = None;
    }

    fn launch_selected(&mut self) {
        if self.surface.is_some() {
            let engine = surface::select_engine(&self.settings.general.render_engine);
            self.status = format!(
                "Installed browsers are not embedded. Rover renders with {} in its own window.",
                engine.name
            );
            self.mode = Mode::Browse;
            return;
        }
        let Some(browser) = self.selected_browser().cloned() else {
            self.fail("No browser is selected.".into());
            return;
        };
        if !matches!(
            browser.family,
            BrowserFamily::Chromium | BrowserFamily::Firefox
        ) {
            self.fail(format!(
                "{} cannot be controlled by Rover. Choose Chromium, Brave, Chrome, Edge, or Firefox.",
                browser.name
            ));
            return;
        }
        let profile = match profile_dir(
            self.store.root(),
            &browser,
            self.settings.privacy.private_session,
        ) {
            Ok(profile) => profile,
            Err(err) => {
                self.fail(err.to_string());
                return;
            }
        };
        let download = self
            .settings
            .browser
            .download_dir
            .as_ref()
            .map(PathBuf::from)
            .unwrap_or_else(|| self.store.download_dir());
        let request = LaunchRequest {
            profile_dir: profile,
            headless: self.settings.browser.headless,
            download_dir: download,
            extra_args: browser.extra_args.clone(),
            private_session: self.settings.privacy.private_session,
            block_third_party_cookies: self.settings.privacy.block_third_party_cookies,
        };
        self.connecting = true;
        self.connected = false;
        self.active_browser = Some(browser.id.clone());
        self.browser_name = browser.name.clone();
        self.settings.general.default_browser_id = Some(browser.id.clone());
        let _ = self.store.save_settings(&self.settings);
        self.send(EngineCommand::Launch { browser, request });
    }

    fn selected_browser(&self) -> Option<&BrowserRecord> {
        self.browsers.get(self.browser_index).or_else(|| {
            self.active_browser
                .as_ref()
                .and_then(|id| self.browsers.iter().find(|browser| &browser.id == id))
        })
    }

    fn connect_selected_browser(&mut self) {
        if self.browsers.is_empty() {
            self.fail("No browsers are available.".into());
            return;
        }
        self.launch_selected();
        self.mode = Mode::Browse;
    }

    fn add_browser(&mut self, path: PathBuf) {
        if !path.is_file() {
            self.fail(format!("{} is not a file.", path.display()));
            return;
        }
        let mut record = crate::browser::discovery::manual(&path);
        if self.browsers.iter().any(|browser| browser.id == record.id) {
            record.id = format!("{}-{}", record.id, self.browsers.len());
        }
        self.browsers.push(record);
        self.browser_index = self.browsers.len() - 1;
        let _ = self.save_browser_overrides();
        self.status = "Browser added. Press enter to connect.".into();
    }

    fn set_profile(&mut self, path: PathBuf) {
        if let Err(err) = crate::security::validate_profile_dir(&path) {
            self.fail(err.to_string());
            return;
        }
        let Some(browser) = self.browsers.get_mut(self.browser_index) else {
            return;
        };
        browser.profile_dir = Some(path);
        let _ = self.save_browser_overrides();
        self.status = "Profile directory saved. Reconnect to use it.".into();
    }

    fn save_browser_overrides(&self) -> Result<(), RoverError> {
        let saved: Vec<_> = self
            .browsers
            .iter()
            .filter(|browser| {
                browser.source == BrowserSource::Manual || browser.profile_dir.is_some()
            })
            .cloned()
            .collect();
        self.store.save_browsers(&saved)
    }

    fn history_move(&mut self, back: bool) {
        let allowed = self
            .tabs
            .current()
            .is_some_and(|tab| if back { tab.can_back } else { tab.can_forward });
        if !allowed {
            self.status = if back {
                "No previous page.".into()
            } else {
                "No next page.".into()
            };
            return;
        }
        if self.surface.is_some() {
            self.with_surface_tab(|id| {
                if back {
                    SurfaceCommand::Back { id }
                } else {
                    SurfaceCommand::Forward { id }
                }
            });
            return;
        }
        self.with_tab(|id| {
            if back {
                EngineCommand::Back { tab: id }
            } else {
                EngineCommand::Forward { tab: id }
            }
        });
    }

    fn close_tab(&mut self) {
        self.close_tab_at(self.tabs.active);
    }

    fn close_tab_at(&mut self, index: usize) {
        let Some(tab) = self.tabs.tabs.get(index) else {
            return;
        };
        if tab.is_local() {
            return;
        }
        let id = tab.id.clone();
        if self.surface.is_some() {
            self.send_surface(SurfaceCommand::Close { id });
            return;
        }
        self.send(EngineCommand::CloseTab { tab: id });
    }

    fn cycle_tab(&mut self, delta: i32) {
        let len = self.tabs.tabs.len() as i32;
        if len == 0 {
            return;
        }
        let next = (self.tabs.active as i32 + delta).rem_euclid(len) as usize;
        self.tabs.select(next);
        self.sync_surface_tab();
        if self.surface.is_some() {
            return;
        }
        if let Some(tab) = self.tabs.current() {
            if !tab.is_local() {
                let id = tab.id.clone();
                self.send(EngineCommand::Activate { tab: id });
            }
        }
    }

    fn move_selection(&mut self, delta: i32) {
        if !matches!(self.sidebar, Sidebar::Hidden) && matches!(self.mode, Mode::Browse) {
            // Keyboard movement stays on the page. Sidebar uses [ and ].
        }
        let height = self.content_height;
        let lines = self.page_lines();
        let Some(tab) = self.tabs.current_mut() else {
            return;
        };
        let targets = interactive(&lines);
        if targets.is_empty() {
            let max = lines.len().saturating_sub(height as usize) as i32;
            tab.scroll = (tab.scroll as i32 + delta).clamp(0, max.max(0)) as u16;
            return;
        }
        let last = targets.len() as i32 - 1;
        tab.selected = (tab.selected as i32 + delta).clamp(0, last) as usize;
        tab.scroll = reveal(targets[tab.selected].line, tab.scroll, height);
    }

    fn scroll_lines(&mut self, delta: i32) {
        if matches!(self.presentation, Presentation::Screenshot) {
            let Some(tab) = self.tabs.current() else {
                return;
            };
            if !tab.is_local() {
                let id = tab.id.clone();
                self.send(EngineCommand::Scroll {
                    tab: id,
                    delta_y: delta.saturating_mul(140),
                });
                self.frame_pending = false;
                self.request_frame();
                return;
            }
        }
        let height = self.content_height.max(1);
        let len = self.page_lines().len() as i32;
        let Some(tab) = self.tabs.current_mut() else {
            return;
        };
        let max = (len - height as i32).max(0);
        tab.scroll = (tab.scroll as i32 + delta).clamp(0, max) as u16;
    }

    fn set_scroll(&mut self, scroll: i32) {
        let height = self.content_height.max(1);
        let len = self.page_lines().len() as i32;
        let Some(tab) = self.tabs.current_mut() else {
            return;
        };
        let max = (len - height as i32).max(0);
        tab.scroll = scroll.clamp(0, max) as u16;
    }

    fn jump(&mut self, top: bool) {
        let Some(tab) = self.tabs.current_mut() else {
            return;
        };
        if top {
            tab.scroll = 0;
            tab.selected = 0;
        } else {
            tab.scroll = u16::MAX / 4;
            tab.selected = usize::MAX / 4;
        }
    }

    fn activate_selection(&mut self, new_tab: bool) {
        let selected = self.tabs.current().map(|tab| tab.selected).unwrap_or(0);
        let lines = self.page_lines();
        let targets = interactive(&lines);
        let Some(target) = targets.get(selected).cloned() else {
            return;
        };
        self.activate_element(target.element_id, target.href, new_tab);
    }

    fn activate_element(&mut self, element_id: String, href: Option<String>, new_tab: bool) {
        let located = interactive(&self.page_lines())
            .into_iter()
            .enumerate()
            .find(|(_, item)| item.element_id == element_id)
            .map(|(index, item)| (index, item.kind));
        let kind = if let Some((index, kind)) = located {
            if let Some(tab) = self.tabs.current_mut() {
                tab.selected = index;
            }
            kind
        } else {
            InteractiveKind::Link
        };
        match kind {
            InteractiveKind::Link => {
                if let Some(href) = href {
                    self.navigate(href, new_tab);
                }
            }
            InteractiveKind::Field | InteractiveKind::Password => {
                self.open_prompt(
                    PromptKind::Form {
                        element_id,
                        masked: kind == InteractiveKind::Password,
                    },
                    "Field",
                    String::new(),
                );
            }
            InteractiveKind::File => {
                self.status =
                    "File uploads need the browser window. Press f2 until the window opens.".into();
            }
            InteractiveKind::Button => self.interact(Interaction::Activate { element_id }),
        }
    }

    fn interact(&mut self, action: Interaction) {
        let Some(tab) = self.tabs.current() else {
            return;
        };
        if tab.is_local() {
            return;
        }
        let id = tab.id.clone();
        if let Some(tab) = self.tabs.current_mut() {
            tab.loading = true;
        }
        self.send(EngineCommand::Interact { tab: id, action });
    }

    fn bookmark_current(&mut self) {
        let Some(tab) = self.tabs.current() else {
            return;
        };
        if !(tab.url.starts_with("http://") || tab.url.starts_with("https://")) {
            self.status = "Only http(s) pages can be bookmarked.".into();
            return;
        }
        let title = if tab.title.is_empty() {
            tab.url.clone()
        } else {
            tab.title.clone()
        };
        match self.bookmarks.add_link(None, &title, &tab.url) {
            Ok(_) => {
                let _ = self.store.save_bookmarks(&self.bookmarks);
                self.status = "Bookmark added.".into();
            }
            Err(err) => self.fail(err.to_string()),
        }
    }

    fn cycle_presentation(&mut self) {
        if self.surface.is_some() {
            if self.presentation == Presentation::Native {
                self.page_paused = !self.page_paused;
                self.dock_stamp = None;
                self.status = if self.page_paused {
                    "Page hidden. Press f2 to show it again.".into()
                } else {
                    "The page is in the browsing area.".into()
                };
                return;
            }
            self.page_paused = false;
            self.dock_stamp = None;
            self.presentation = Presentation::Native;
            self.status = "The page is in the browsing area.".into();
            return;
        }
        self.presentation = Presentation::Document;
        self.status = "The page stays in the terminal.".into();
    }

    fn copy_selection(&mut self) {
        let selected = self.tabs.current().map(|tab| tab.selected).unwrap_or(0);
        let lines = self.page_lines();
        let targets = interactive(&lines);
        let Some(target) = targets.get(selected) else {
            self.status = "Nothing to copy.".into();
            return;
        };
        if target.kind == InteractiveKind::Password {
            self.status = "Rover does not copy password fields.".into();
            return;
        }
        let text = target.href.clone().unwrap_or_else(|| target.label.clone());
        match copy_text(&text) {
            Ok(()) => self.status = "Copied.".into(),
            Err(err) => self.fail(err),
        }
    }

    fn pick_setting(&mut self, index: usize) {
        if self.settings_index == index {
            let cycles = SettingKey::all().get(index).is_some_and(|key| key.cycles());
            if cycles {
                self.cycle_setting(1);
            } else {
                self.edit_setting();
            }
        } else {
            self.settings_index = index;
        }
    }

    fn cycle_setting(&mut self, delta: i32) {
        let Some(key) = SettingKey::all().get(self.settings_index).copied() else {
            return;
        };
        if !key.cycles() {
            return;
        }
        let forward = delta >= 0;
        match key {
            SettingKey::Startup => {
                self.settings.general.startup =
                    cycle_startup(self.settings.general.startup, forward);
            }
            SettingKey::RenderEngine => self.cycle_render_engine(forward),
            SettingKey::DefaultBrowser => self.cycle_default_browser(forward),
            SettingKey::History => self.settings.privacy.history_enabled ^= true,
            SettingKey::ClearCookies => self.settings.privacy.clear_cookies_on_exit ^= true,
            SettingKey::ThirdPartyCookies => {
                self.settings.privacy.block_third_party_cookies ^= true
            }
            SettingKey::PrivateSession => self.settings.privacy.private_session ^= true,
            SettingKey::HomeLayout => {
                self.settings.interface.home_layout =
                    if self.settings.interface.home_layout == HomeLayout::Standard {
                        HomeLayout::Minimal
                    } else {
                        HomeLayout::Standard
                    };
            }
            SettingKey::ShowLogo => self.settings.interface.show_logo ^= true,
            SettingKey::ShowWelcome => self.settings.interface.show_welcome ^= true,
            SettingKey::WallpaperEnabled => {
                self.settings.interface.wallpaper_enabled ^= true;
                self.wallpaper_cache = None;
            }
            SettingKey::Theme => {
                self.settings.interface.theme =
                    if self.settings.interface.theme == ThemeChoice::Forge {
                        ThemeChoice::Terminal
                    } else {
                        ThemeChoice::Forge
                    };
            }
            SettingKey::Density => {
                self.settings.interface.density =
                    if self.settings.interface.density == Density::Compact {
                        Density::Comfortable
                    } else {
                        Density::Compact
                    };
            }
            SettingKey::Sidebar => {
                self.settings.interface.sidebar =
                    cycle_sidebar(self.settings.interface.sidebar, forward);
            }
            SettingKey::Headless => self.settings.browser.headless ^= true,
            SettingKey::SearchName => self.cycle_search(forward),
            _ => {}
        }
        let _ = self.store.save_settings(&self.settings);
    }

    fn cycle_search(&mut self, forward: bool) {
        let presets = Settings::search_presets();
        let current = presets
            .iter()
            .position(|(name, _)| *name == self.settings.general.search_name)
            .unwrap_or(0);
        let len = presets.len() as i32;
        let next = (current as i32 + if forward { 1 } else { -1 }).rem_euclid(len) as usize;
        self.settings.general.search_name = presets[next].0.into();
        self.settings.general.search_template = presets[next].1.into();
    }

    fn cycle_default_browser(&mut self, forward: bool) {
        if self.browsers.is_empty() {
            return;
        }
        let current = self
            .settings
            .general
            .default_browser_id
            .as_ref()
            .and_then(|id| self.browsers.iter().position(|browser| &browser.id == id))
            .unwrap_or(0);
        let len = self.browsers.len() as i32;
        let next = (current as i32 + if forward { 1 } else { -1 }).rem_euclid(len) as usize;
        self.settings.general.default_browser_id = Some(self.browsers[next].id.clone());
        self.browser_index = next;
    }

    fn edit_setting(&mut self) {
        let Some(key) = SettingKey::all().get(self.settings_index).copied() else {
            return;
        };
        match key {
            SettingKey::ClearHistory => self.open_prompt(
                PromptKind::Confirm {
                    phrase: "clear".into(),
                    action: ConfirmAction::ClearHistory,
                },
                "Type clear",
                String::new(),
            ),
            SettingKey::ClearCache => {
                self.page_cache.clear();
                let _ = cache::clear_directory(&self.store.cache_dir());
                self.status = "Cache cleared.".into();
            }
            SettingKey::Export => self.open_prompt(
                PromptKind::Transfer { import: false },
                "Export",
                self.default_backup(),
            ),
            SettingKey::Import => self.open_prompt(
                PromptKind::Transfer { import: true },
                "Import",
                self.default_backup(),
            ),
            SettingKey::Wallpaper => self.open_picker(),
            SettingKey::SearchName
            | SettingKey::SearchTemplate
            | SettingKey::Homepage
            | SettingKey::HistoryDays
            | SettingKey::DownloadDir => {
                self.open_prompt(
                    PromptKind::SettingText { key },
                    key.label(),
                    self.setting_value(key),
                );
            }
            _ => self.cycle_setting(1),
        }
    }

    fn apply_setting_text(&mut self, key: SettingKey, text: &str) {
        match key {
            SettingKey::SearchName => self.settings.general.search_name = text.into(),
            SettingKey::SearchTemplate => {
                if !text.contains("{query}") {
                    self.fail("The search template must contain {query}.".into());
                    return;
                }
                self.settings.general.search_template = text.into();
            }
            SettingKey::Homepage => self.settings.general.homepage = text.into(),
            SettingKey::Wallpaper => self.settings.interface.wallpaper = text.trim().to_string(),
            SettingKey::HistoryDays => match text.parse::<u32>() {
                Ok(days) => self.settings.privacy.history_retention_days = days,
                Err(_) => {
                    self.fail("History retention must be a number of days.".into());
                    return;
                }
            },
            SettingKey::DownloadDir => self.settings.browser.download_dir = Some(text.into()),
            _ => return,
        }
        let _ = self.store.save_settings(&self.settings);
        self.status = "Setting saved.".into();
    }

    fn default_backup(&self) -> String {
        format!(
            "all {}",
            self.store.root().join("rover-backup.json").display()
        )
    }

    fn start_transfer(&mut self, import: bool, text: &str) {
        let (categories, path) = match import_export::parse_transfer(text) {
            Ok(parsed) => parsed,
            Err(err) => {
                self.fail(err.to_string());
                return;
            }
        };
        if import {
            self.open_prompt(
                PromptKind::Confirm {
                    phrase: "import".into(),
                    action: ConfirmAction::Import { path, categories },
                },
                "Type import",
                String::new(),
            );
        } else if let Err(err) = import_export::export(&self.store, &path, &categories) {
            self.fail(err.to_string());
        } else {
            self.status = format!("Exported to {}.", path.display());
        }
    }

    fn run_confirm(&mut self, action: ConfirmAction) {
        match action {
            ConfirmAction::ClearHistory => {
                self.history.clear();
                let _ = self.store.save_history(&self.history);
                self.status = "History cleared.".into();
            }
            ConfirmAction::Import { path, categories } => {
                match import_export::import(&self.store, &path, &categories) {
                    Ok(report) => {
                        self.reload_data();
                        self.status = format!(
                            "Imported data. Previous data is in {}.",
                            report.backup_dir.display()
                        );
                    }
                    Err(err) => self.fail(err.to_string()),
                }
            }
        }
    }

    fn reload_data(&mut self) {
        if let Ok(settings) = self.store.load_settings() {
            self.settings = settings;
        }
        if let Ok(bookmarks) = self.store.load_bookmarks() {
            self.bookmarks = bookmarks;
        }
        if let Ok(history) = self.store.load_history() {
            self.history = history;
        }
        if let Ok(downloads) = self.store.load_downloads() {
            self.downloads = downloads;
        }
    }

    fn move_sidebar(&mut self, delta: i32) {
        let len = self.sidebar_rows().len();
        self.sidebar_index = shift_index(self.sidebar_index, len, delta);
    }

    fn open_sidebar(&mut self, new_tab: bool) {
        match self.sidebar {
            Sidebar::Bookmarks => {
                let items = self.bookmarks.search(&self.sidebar_filter);
                if let Some(item) = items.get(self.sidebar_index) {
                    if let Some(url) = item.url.clone() {
                        self.navigate(url, new_tab);
                    }
                }
            }
            Sidebar::History => {
                let items = self.history.search(&self.sidebar_filter);
                if let Some(entry) = items.get(self.sidebar_index) {
                    self.navigate(entry.url.clone(), new_tab);
                }
            }
            Sidebar::Downloads => self.reveal_downloads(),
            Sidebar::Hidden => {}
        }
    }

    fn remove_sidebar(&mut self) {
        match self.sidebar {
            Sidebar::Bookmarks => {
                let items = self.bookmarks.search(&self.sidebar_filter);
                if let Some(item) = items.get(self.sidebar_index) {
                    self.bookmarks.remove(&item.id);
                    let _ = self.store.save_bookmarks(&self.bookmarks);
                }
            }
            Sidebar::History => {
                let items = self.history.search(&self.sidebar_filter);
                if let Some(entry) = items.get(self.sidebar_index) {
                    let id = entry.id.clone();
                    self.history.remove(&id);
                    let _ = self.store.save_history(&self.history);
                }
            }
            Sidebar::Downloads => {
                if let Some(item) = self.downloads.items.get(self.sidebar_index) {
                    let id = item.id.clone();
                    self.downloads.remove(&id);
                    let _ = self.store.save_downloads(&self.downloads);
                }
            }
            Sidebar::Hidden => {}
        }
    }

    fn edit_sidebar_title(&mut self) {
        let items = self.bookmarks.search(&self.sidebar_filter);
        if let Some(item) = items.get(self.sidebar_index) {
            self.open_prompt(
                PromptKind::BookmarkTitle {
                    id: item.id.clone(),
                },
                "Title",
                item.title.clone(),
            );
        }
    }

    fn edit_sidebar_url(&mut self) {
        let items = self.bookmarks.search(&self.sidebar_filter);
        if let Some(item) = items.get(self.sidebar_index) {
            if let Some(url) = &item.url {
                self.open_prompt(
                    PromptKind::BookmarkUrl {
                        id: item.id.clone(),
                    },
                    "URL",
                    url.clone(),
                );
            }
        }
    }

    fn reveal_downloads(&mut self) {
        let dir = self
            .settings
            .browser
            .download_dir
            .as_ref()
            .map(PathBuf::from)
            .unwrap_or_else(|| self.store.download_dir());
        if let Err(err) = storage::open_directory(&dir) {
            self.fail(err.to_string());
        }
    }

    fn install_tab(&mut self, id: String, url: String, title: String) {
        let loading = url.starts_with("http://")
            || url.starts_with("https://")
            || url.starts_with("data:")
            || url.starts_with("file:");
        let content = if loading {
            PageContent::empty(&url)
        } else {
            PageContent {
                title: "New tab".into(),
                url: url.clone(),
                blocks: vec![Block::Paragraph {
                    text: "Enter a URL or a search.".into(),
                }],
                error: None,
            }
        };
        let tab = Tab {
            id,
            title: if title.is_empty() {
                "New tab".into()
            } else {
                title
            },
            url,
            loading,
            can_back: false,
            can_forward: false,
            content,
            scroll: 0,
            selected: 0,
            preview: None,
            frame: None,
            error: None,
        };
        self.tabs.open_browser_tab(tab);
    }

    fn install_page(
        &mut self,
        id: String,
        state: crate::browser::PageState,
        mut content: PageContent,
    ) {
        if content.title.is_empty() {
            content.title = state.title.clone();
        }
        if content.url.is_empty() {
            content.url = state.url.clone();
        }
        if state.error.is_some() {
            content.error = state.error.clone();
        }
        let title = if content.title.is_empty() {
            state.url.clone()
        } else {
            content.title.clone()
        };
        if let Some(tab) = self.tabs.tabs.iter_mut().find(|tab| tab.id == id) {
            let url_changed = tab.url != state.url;
            tab.title = title.clone();
            tab.url = state.url.clone();
            tab.loading = state.loading;
            tab.can_back = state.can_go_back;
            tab.can_forward = state.can_go_forward;
            tab.error = state.error.clone();
            tab.content = content.clone();
            if url_changed {
                tab.scroll = 0;
                tab.selected = 0;
                tab.preview = None;
                tab.frame = None;
            }
        }
        if !self.settings.privacy.private_session {
            self.history.record(
                &state.url,
                &title,
                self.settings.privacy.history_enabled,
                self.settings.privacy.history_retention_days,
            );
            let _ = self.store.save_history(&self.history);
        }
        let _ = self.store.save_session(&self.tabs.session_snapshot());
        self.request_images(&id, &content);
        self.page_cache.insert(state.url.clone(), content);
        if let Some(error) = state.error {
            self.error = Some(error);
        } else {
            self.error = None;
            if self.surface.is_none() {
                self.status = state.url;
            }
        }
    }

    fn request_images(&mut self, tab: &str, content: &PageContent) {
        let mut jobs = Vec::new();
        for block in &content.blocks {
            let crate::content::Block::Image { id, src, .. } = block else {
                continue;
            };
            if src.is_empty() || self.images.get(src).is_some() {
                continue;
            }
            if src.starts_with("data:") {
                match media::decode_data_url(src) {
                    Ok(image) => self.images.insert_ready(src, std::sync::Arc::new(image)),
                    Err(err) => self.images.insert_failed(src, err),
                }
                continue;
            }
            if id.is_empty() || self.images.get(src).is_some() {
                continue;
            }
            self.images.insert_pending(src);
            jobs.push((id.clone(), src.clone()));
            if jobs.len() == 6 {
                break;
            }
        }
        if jobs.is_empty() {
            return;
        }
        self.send(EngineCommand::FetchImages {
            tab: tab.to_string(),
            images: jobs,
        });
    }

    fn install_image(
        &mut self,
        src: String,
        image: Option<std::sync::Arc<image::DynamicImage>>,
        error: Option<String>,
    ) {
        if let Some(image) = image {
            self.images.insert_ready(&src, image);
            return;
        }
        let message = error.unwrap_or_else(|| "the image could not be shown".into());
        if message.contains("still loading") {
            self.images.remove(&src);
            return;
        }
        self.images.insert_failed(&src, message);
    }

    fn request_frame(&mut self) {
        if self.frame_pending || !matches!(self.presentation, Presentation::Screenshot) {
            return;
        }
        let Some(tab) = self.tabs.current() else {
            return;
        };
        if tab.is_local() || !self.connected {
            return;
        }
        let id = tab.id.clone();
        self.frame_pending = true;
        self.send(EngineCommand::Screenshot { tab: id });
    }

    fn install_viewport(&mut self, id: String, mut frame: crate::media::PageFrame) {
        self.frame_pending = false;
        self.frame_seq = self.frame_seq.wrapping_add(1);
        frame.generation = self.frame_seq;
        if let Some(tab) = self.tabs.tabs.iter_mut().find(|tab| tab.id == id) {
            tab.frame = Some(frame);
        }
    }

    fn click_viewport(&mut self, x: u32, y: u32) {
        let Some(tab) = self.tabs.current() else {
            return;
        };
        if tab.is_local() {
            return;
        }
        let id = tab.id.clone();
        self.send(EngineCommand::ViewportClick { tab: id, x, y });
        self.frame_pending = false;
        self.request_frame();
    }

    fn with_tab(&mut self, command: impl FnOnce(String) -> EngineCommand) {
        let Some(tab) = self.tabs.current() else {
            return;
        };
        if tab.is_local() {
            self.status = "Open a page first.".into();
            return;
        }
        let id = tab.id.clone();
        if let Some(tab) = self.tabs.current_mut() {
            tab.loading = true;
        }
        self.send(command(id));
    }

    fn toggle_mode(&mut self, mode: Mode) {
        self.mode = if self.mode == mode {
            Mode::Browse
        } else {
            mode
        };
    }

    fn insert_char(&mut self, ch: char) {
        let Mode::Prompt(prompt) = &mut self.mode else {
            return;
        };
        let index = char_byte(prompt.buffer.as_str(), prompt.cursor);
        prompt.buffer.insert(index, ch);
        prompt.cursor += 1;
        prompt.suggestion = 0;
    }

    fn backspace(&mut self) {
        let Mode::Prompt(prompt) = &mut self.mode else {
            return;
        };
        if prompt.cursor == 0 {
            return;
        }
        prompt.cursor -= 1;
        let index = char_byte(prompt.buffer.as_str(), prompt.cursor);
        prompt.buffer.remove(index);
        prompt.suggestion = 0;
    }

    fn move_cursor(&mut self, delta: i32) {
        let Mode::Prompt(prompt) = &mut self.mode else {
            return;
        };
        let len = prompt.buffer.chars().count() as i32;
        prompt.cursor = (prompt.cursor as i32 + delta).clamp(0, len) as usize;
    }

    pub(crate) fn picker_rows(&self) -> Vec<String> {
        let mut rows = vec![format!("Folder  {}", self.picker_dir.display())];
        if self.picker_entries.is_empty() {
            rows.push("This folder has no visible files.".into());
        }
        for path in &self.picker_entries {
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("file");
            let marker = if path.is_dir() { "> " } else { "  " };
            rows.push(format!("{marker}{name}"));
        }
        rows
    }

    pub(crate) fn picker_len(&self) -> usize {
        self.picker_entries.len()
    }

    pub(crate) fn picker_index(&self) -> usize {
        self.picker_index
    }

    pub(crate) fn cached_wallpaper(&mut self, cols: u16, rows: u16) -> Option<ImagePreview> {
        if !self.caps.truecolor || !self.settings.interface.wallpaper_enabled {
            return None;
        }
        let path = self.settings.interface.wallpaper.clone();
        if path.is_empty() {
            return None;
        }
        if let Some(cache) = &self.wallpaper_cache {
            if cache.path == path && cache.cols == cols && cache.rows == rows {
                return cache.image.clone();
            }
        }
        let image = ui::wallpaper::load(Path::new(&path), cols, rows);
        self.wallpaper_cache = Some(WallpaperCache {
            path,
            cols,
            rows,
            image: image.clone(),
        });
        image
    }

    fn open_picker(&mut self) {
        let start = if self.settings.interface.wallpaper.is_empty() {
            directories::UserDirs::new()
                .map(|dirs| dirs.home_dir().to_path_buf())
                .unwrap_or_else(|| PathBuf::from("."))
        } else {
            let path = PathBuf::from(&self.settings.interface.wallpaper);
            if path.is_dir() {
                path
            } else {
                path.parent()
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| PathBuf::from("."))
            }
        };
        self.read_picker(&start);
        self.mode = Mode::Files;
    }

    fn read_picker(&mut self, dir: &Path) {
        let mut entries = Vec::new();
        if let Ok(read) = std::fs::read_dir(dir) {
            for item in read.flatten() {
                let path = item.path();
                let hidden = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with('.'));
                if hidden {
                    continue;
                }
                entries.push(path);
            }
        }
        entries.sort_by(|left, right| {
            right
                .is_dir()
                .cmp(&left.is_dir())
                .then_with(|| left.file_name().cmp(&right.file_name()))
        });
        entries.truncate(200);
        self.picker_dir = dir.to_path_buf();
        self.picker_index = 0;
        self.picker_entries = entries;
    }

    fn picker_move(&mut self, delta: i32) {
        let len = self.picker_entries.len();
        self.picker_index = shift_index(self.picker_index, len, delta);
    }

    fn picker_open(&mut self) {
        let Some(path) = self.picker_entries.get(self.picker_index).cloned() else {
            return;
        };
        if path.is_dir() {
            self.read_picker(&path);
            return;
        }
        self.settings.interface.wallpaper = path.display().to_string();
        self.settings.interface.wallpaper_enabled = true;
        self.wallpaper_cache = None;
        let _ = self.store.save_settings(&self.settings);
        self.mode = Mode::Settings;
        self.status = "Wallpaper selected. It appears when the terminal supports truecolor.".into();
    }

    fn picker_up(&mut self) {
        let Some(parent) = self.picker_dir.parent() else {
            return;
        };
        let parent = parent.to_path_buf();
        if parent != self.picker_dir {
            self.read_picker(&parent);
        }
    }

    fn paste_text(&mut self, text: &str) {
        let text = text.replace(['\n', '\r', '\t'], "");
        if text.is_empty() {
            return;
        }
        if let Mode::Prompt(prompt) = &mut self.mode {
            let index = char_byte(prompt.buffer.as_str(), prompt.cursor);
            prompt.buffer.insert_str(index, &text);
            prompt.cursor += text.chars().count();
            prompt.suggestion = 0;
            return;
        }
        self.open_prompt(PromptKind::Location, "Search", text);
    }

    fn set_window_title(&mut self) {
        let page = self
            .tabs
            .current()
            .map(|tab| tab.title.clone())
            .unwrap_or_default();
        let title = if page.is_empty() || page == "Rover" {
            "Rover".to_string()
        } else {
            format!("{page} - Rover")
        };
        if title == self.last_title {
            return;
        }
        self.last_title = title.clone();
        let _ = execute!(io::stdout(), crossterm::terminal::SetTitle(title));
    }

    fn place_cursor(&mut self, cursor: usize) {
        let Mode::Prompt(prompt) = &mut self.mode else {
            return;
        };
        let len = prompt.buffer.chars().count();
        prompt.cursor = cursor.min(len);
    }

    fn clear_prompt(&mut self) {
        let Mode::Prompt(prompt) = &mut self.mode else {
            return;
        };
        prompt.buffer.clear();
        prompt.cursor = 0;
        prompt.suggestion = 0;
    }

    fn move_suggestion(&mut self, delta: i32) {
        let count = self.location_suggestions().len() as i32;
        let Mode::Prompt(prompt) = &mut self.mode else {
            return;
        };
        if count == 0 {
            return;
        }
        let next = prompt.suggestion as i32 + delta;
        prompt.suggestion = next.clamp(0, count - 1) as usize;
    }

    fn fail(&mut self, message: String) {
        if let Some(tab) = self.tabs.current_mut() {
            tab.loading = false;
        }
        self.error = Some(message);
    }

    fn send(&mut self, command: EngineCommand) {
        if let Some(engine) = &self.engine {
            engine.send(command);
        }
    }

    async fn shutdown(&mut self) {
        if self.settings.privacy.clear_cookies_on_exit && self.connected {
            if self.surface.is_some() {
                self.send_surface(SurfaceCommand::ClearData);
            } else {
                self.send(EngineCommand::ClearCookies);
            }
            tokio::time::sleep(Duration::from_millis(400)).await;
        }
        if self.surface.is_some() {
            self.send_surface(SurfaceCommand::Shutdown);
            return;
        }
        self.send(EngineCommand::Shutdown);
        tokio::time::sleep(Duration::from_millis(200)).await;
    }

    pub(crate) fn attach_surface(
        &mut self,
        proxy: tao::event_loop::EventLoopProxy<SurfaceCommand>,
        incoming: std::sync::mpsc::Receiver<SurfaceEvent>,
    ) {
        let download = self
            .settings
            .browser
            .download_dir
            .as_ref()
            .map(PathBuf::from)
            .unwrap_or_else(|| self.store.download_dir());
        let engine = surface::select_engine(&self.settings.general.render_engine);
        self.settings.general.render_engine = engine.id.to_string();
        self.browser_name = engine.name.to_string();
        self.connecting = true;
        self.presentation = Presentation::Native;
        self.status = "Starting the Rover window.".into();
        self.surface = Some(surface::attach(proxy, incoming));
        self.send_surface(SurfaceCommand::Configure {
            download_dir: download,
            incognito: self.settings.privacy.private_session,
        });
    }

    fn navigate_surface(&mut self, url: String, new_tab: bool) {
        let replace = self.tabs.current().is_some_and(Tab::is_local);
        if new_tab || replace {
            self.open_surface_tab(Some(url));
            return;
        }
        let Some(tab) = self.tabs.current() else {
            self.open_surface_tab(Some(url));
            return;
        };
        let id = tab.id.clone();
        if let Some(tab) = self.tabs.current_mut() {
            tab.loading = true;
            tab.url = url.clone();
        }
        self.send_surface(SurfaceCommand::Navigate { id, url });
    }

    fn open_surface_tab(&mut self, url: Option<String>) {
        let id = uuid::Uuid::new_v4().to_string();
        let url = url.unwrap_or_else(|| "about:blank".into());
        self.send_surface(SurfaceCommand::Open { id, url });
    }

    fn new_tab(&mut self) {
        if self.surface.is_some() {
            self.open_surface_tab(None);
            return;
        }
        self.send(EngineCommand::NewTab { url: None });
    }

    fn reload_tab(&mut self) {
        if self.surface.is_some() {
            self.with_surface_tab(|id| SurfaceCommand::Reload { id });
            return;
        }
        self.with_tab(|id| EngineCommand::Reload { tab: id });
    }

    fn stop_tab(&mut self) {
        if self.surface.is_some() {
            self.with_surface_tab(|id| SurfaceCommand::Stop { id });
            return;
        }
        self.with_tab(|id| EngineCommand::Stop { tab: id });
    }

    fn with_surface_tab(&mut self, command: impl FnOnce(String) -> SurfaceCommand) {
        let Some(tab) = self.tabs.current() else {
            return;
        };
        if tab.is_local() {
            return;
        }
        let id = tab.id.clone();
        self.send_surface(command(id));
    }

    fn sync_surface_tab(&mut self) {
        if self.surface.is_none() {
            return;
        }
        let Some(tab) = self.tabs.current() else {
            return;
        };
        if tab.is_local() {
            self.send_surface(SurfaceCommand::SetVisible(false));
            return;
        }
        let id = tab.id.clone();
        self.send_surface(SurfaceCommand::Activate { id });
    }

    fn sync_dock(&mut self) {
        if self.surface.is_none() {
            return;
        }
        let show = matches!(self.presentation, Presentation::Native)
            && !self.page_paused
            && matches!(self.mode, Mode::Browse)
            && self.tabs.current().is_some_and(|tab| !tab.is_local());
        let mut area = self.hits.content.unwrap_or_default();
        // Tabs, the address bar, and the status row stay outside the page.
        if area.y < 3 {
            let shift = 3 - area.y;
            area.y = 3;
            area.height = area.height.saturating_sub(shift);
        }
        if area.y + area.height >= self.term_rows {
            area.height = self.term_rows.saturating_sub(area.y.saturating_add(1));
        }
        let stamp = (
            show,
            self.term_cols,
            self.term_rows,
            area.x,
            area.y,
            area.width,
            area.height,
        );
        if self.dock_stamp == Some(stamp) {
            return;
        }
        self.dock_stamp = Some(stamp);
        self.send_surface(SurfaceCommand::Dock(surface::DockTarget {
            show: show && area.width > 1 && area.height > 1,
            cols: self.term_cols.max(1),
            rows: self.term_rows.max(1),
            cells: surface::Cells {
                x: area.x,
                y: area.y,
                width: area.width,
                height: area.height,
            },
            reports: self.reports,
        }));
    }

    fn on_shortcut(&mut self, shortcut: surface::Shortcut) {
        let action = match shortcut {
            surface::Shortcut::Address => Action::Location,
            surface::Shortcut::NewTab => Action::NewTab,
            surface::Shortcut::CloseTab => Action::CloseTab,
            surface::Shortcut::Reload => Action::Reload,
            surface::Shortcut::Quit => Action::Quit,
            surface::Shortcut::Help => Action::Help,
            surface::Shortcut::Presentation => Action::Presentation,
            surface::Shortcut::Cancel => {
                self.page_paused = true;
                self.dock_stamp = None;
                self.status = "Page hidden. Press f2 to show it again.".into();
                Action::Cancel
            }
        };
        self.apply(action);
    }

    fn send_surface(&mut self, command: SurfaceCommand) {
        if let Some(surface) = &self.surface {
            surface.send(command);
        }
    }

    fn cycle_render_engine(&mut self, forward: bool) {
        let available: Vec<_> = surface::engines()
            .iter()
            .copied()
            .filter(|engine| engine.available)
            .collect();
        if available.is_empty() {
            self.status = surface::platform_engine().requirement.into();
            return;
        }
        let current = available
            .iter()
            .position(|engine| engine.id == self.settings.general.render_engine)
            .unwrap_or(0);
        let len = available.len() as i32;
        let next = (current as i32 + if forward { 1 } else { -1 }).rem_euclid(len) as usize;
        self.settings.general.render_engine = available[next].id.to_string();
        self.browser_name = available[next].name.to_string();
        self.status = available[next].requirement.into();
    }

    fn on_surface(&mut self, event: SurfaceEvent) {
        match event {
            SurfaceEvent::Ready { name, id, detail } => {
                self.connecting = false;
                self.connected = true;
                self.browser_name = name;
                self.browser_version = id;
                self.capabilities = Capabilities::embedded();
                self.presentation = Presentation::Native;
                self.status = detail;
                self.error = None;
                if self.startup_done {
                    return;
                }
                self.startup_done = true;
                self.open_startup();
            }
            SurfaceEvent::Placement { placed, detail } => {
                self.dock_placed = placed;
                self.dock_detail = detail;
            }
            SurfaceEvent::Shortcut(shortcut) => self.on_shortcut(shortcut),
            SurfaceEvent::Failed { message } => {
                self.connecting = false;
                self.fail(message);
            }
            SurfaceEvent::Opened { id, url } => {
                self.install_tab(id, url, String::new());
            }
            SurfaceEvent::Navigated {
                id,
                url,
                title,
                can_back,
                can_forward,
                loading,
            } => self.install_surface_page(id, url, title, can_back, can_forward, loading),
            SurfaceEvent::Title { id, title } => {
                if let Some(tab) = self.tabs.tabs.iter_mut().find(|tab| tab.id == id) {
                    if !title.is_empty() {
                        tab.title = title;
                    }
                }
                self.set_window_title();
            }
            SurfaceEvent::Closed { id } => {
                self.tabs.close(&id);
                if self.tabs.tabs.is_empty() {
                    self.tabs = TabSet::with_welcome(PageContent::welcome(1));
                }
                self.sync_surface_tab();
            }
            SurfaceEvent::Popup { url } => self.navigate(url, true),
            SurfaceEvent::Download {
                url,
                filename,
                path,
                success,
            } => {
                self.downloads.upsert(crate::downloads::DownloadUpdate {
                    id: uuid::Uuid::new_v4().to_string(),
                    url,
                    filename,
                    path,
                    received: 0,
                    total: None,
                    state: if success {
                        crate::downloads::DownloadState::Completed
                    } else {
                        crate::downloads::DownloadState::Failed
                    },
                    error: None,
                });
                let _ = self.store.save_downloads(&self.downloads);
            }
        }
    }

    fn install_surface_page(
        &mut self,
        id: String,
        url: String,
        title: String,
        can_back: bool,
        can_forward: bool,
        loading: bool,
    ) {
        let shown = if title.is_empty() {
            url.clone()
        } else {
            title.clone()
        };
        let content = PageContent {
            title: shown.clone(),
            url: url.clone(),
            blocks: vec![
                Block::Heading {
                    level: 1,
                    text: shown.clone(),
                },
                Block::Paragraph {
                    text: "Rendered in Rover's window. Address, tabs, and history stay in this terminal.".into(),
                },
            ],
            error: None,
        };
        if let Some(tab) = self.tabs.tabs.iter_mut().find(|tab| tab.id == id) {
            let url_changed = tab.url != url;
            if !title.is_empty() {
                tab.title = title.clone();
            }
            tab.url = url.clone();
            tab.loading = loading;
            tab.can_back = can_back;
            tab.can_forward = can_forward;
            tab.content = content;
            if url_changed {
                tab.scroll = 0;
                tab.selected = 0;
            }
        }
        if !loading
            && !self.settings.privacy.private_session
            && (url.starts_with("http://") || url.starts_with("https://"))
        {
            self.history.record(
                &url,
                &shown,
                self.settings.privacy.history_enabled,
                self.settings.privacy.history_retention_days,
            );
            let _ = self.store.save_history(&self.history);
            let _ = self.store.save_session(&self.tabs.session_snapshot());
        }
        if loading {
            if self.surface.is_none() {
                self.status = format!("Loading {url}");
            }
        } else {
            self.error = None;
            if self.surface.is_none() {
                self.status = url;
            }
        }
    }
}

enum Wake {
    Terminal(Option<std::io::Result<Event>>),
    Engine(Option<EngineEvent>),
    Surface(Option<SurfaceEvent>),
    Tick,
}

async fn recv_engine(engine: &mut Option<EngineHandle>) -> Option<EngineEvent> {
    match engine.as_mut() {
        Some(engine) => engine.recv().await,
        None => std::future::pending().await,
    }
}

async fn recv_surface(surface: &mut Option<SurfaceHandle>) -> Option<SurfaceEvent> {
    match surface.as_mut() {
        Some(surface) => surface.recv().await,
        None => std::future::pending().await,
    }
}

/// List browsers or check one, otherwise run the interface.
pub async fn execute(startup: Startup) -> Result<(), RoverError> {
    let dir = storage::data_dir(startup.data_dir.as_deref())?;
    init_log(&dir);
    if startup.list_browsers {
        for browser in discover() {
            println!(
                "{}\t{}\t{}\t{}",
                browser.id,
                browser.family.label(),
                browser.name,
                browser.executable.display()
            );
        }
        return Ok(());
    }
    if startup.check_browser {
        let browsers = discover();
        let browser = pick_browser(&browsers, startup.browser.as_deref()).ok_or_else(|| {
            RoverError::BrowserNotFound("no Chromium-family browser or Firefox was found".into())
        })?;
        let summary = crate::browser::factory::probe(&browser).await?;
        println!("{summary}");
        return Ok(());
    }
    let app = App::open(dir, startup.browser.as_deref(), true)?;
    app.run_tui().await
}

fn combine(mut discovered: Vec<BrowserRecord>, saved: Vec<BrowserRecord>) -> Vec<BrowserRecord> {
    for record in saved {
        if let Some(existing) = discovered
            .iter_mut()
            .find(|browser| browser.id == record.id)
        {
            existing.profile_dir = record.profile_dir.clone();
            existing.extra_args = record.extra_args.clone();
            if record.source == BrowserSource::Manual {
                *existing = record;
            }
        } else {
            discovered.push(record);
        }
    }
    discovered.sort_by(|left, right| left.name.cmp(&right.name));
    discovered
}

fn pick_browser(browsers: &[BrowserRecord], preferred: Option<&str>) -> Option<BrowserRecord> {
    if let Some(preferred) = preferred {
        if let Some(browser) = browsers.iter().find(|browser| {
            browser.id.eq_ignore_ascii_case(preferred)
                || browser.name.eq_ignore_ascii_case(preferred)
        }) {
            return Some(browser.clone());
        }
    }
    browsers
        .iter()
        .find(|browser| browser.family == BrowserFamily::Chromium)
        .cloned()
        .or_else(|| {
            browsers
                .iter()
                .find(|browser| browser.family == BrowserFamily::Firefox)
                .cloned()
        })
}

fn cycle_startup(current: StartupBehavior, forward: bool) -> StartupBehavior {
    let values = [
        StartupBehavior::Homepage,
        StartupBehavior::Blank,
        StartupBehavior::Restore,
    ];
    cycle_slice(&values, current, forward)
}

fn cycle_sidebar(current: SidebarDefault, forward: bool) -> SidebarDefault {
    let values = [
        SidebarDefault::Hidden,
        SidebarDefault::Bookmarks,
        SidebarDefault::History,
        SidebarDefault::Downloads,
    ];
    cycle_slice(&values, current, forward)
}

fn cycle_slice<T: Copy + PartialEq>(values: &[T], current: T, forward: bool) -> T {
    let index = values
        .iter()
        .position(|value| *value == current)
        .unwrap_or(0);
    let len = values.len() as i32;
    let next = (index as i32 + if forward { 1 } else { -1 }).rem_euclid(len) as usize;
    values[next]
}

fn shift_index(index: usize, len: usize, delta: i32) -> usize {
    if len == 0 {
        return 0;
    }
    (index as i32 + delta).clamp(0, len as i32 - 1) as usize
}

fn on_off(value: bool) -> String {
    if value { "on".into() } else { "off".into() }
}

fn char_byte(text: &str, cursor: usize) -> usize {
    text.char_indices()
        .nth(cursor)
        .map(|(index, _)| index)
        .unwrap_or(text.len())
}

fn copy_text(text: &str) -> Result<(), String> {
    if text.chars().count() > 100_000 {
        return Err("the selection is too large to copy".into());
    }
    match arboard::Clipboard::new().and_then(|mut clipboard| clipboard.set_text(text.to_string())) {
        Ok(()) => Ok(()),
        Err(err) => {
            use base64::Engine;
            use std::io::Write;
            let encoded = base64::engine::general_purpose::STANDARD.encode(text.as_bytes());
            let mut out = io::stdout().lock();
            write!(out, "\u{1b}]52;c;{encoded}\u{7}").map_err(|error| error.to_string())?;
            out.flush().map_err(|error| error.to_string())?;
            let _ = err;
            Ok(())
        }
    }
}

pub(crate) fn init_log(dir: &Path) {
    let path = dir.join("rover.log");
    let Ok(file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    else {
        return;
    };
    let directive = std::env::var("ROVER_LOG").unwrap_or_else(|_| "warn".into());
    let filter = tracing_subscriber::EnvFilter::try_new(directive)
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn"));
    let _ = tracing_subscriber::fmt()
        .with_writer(file)
        .with_env_filter(filter)
        .with_ansi(false)
        .try_init();
}

fn setup_terminal() -> io::Result<Terminal<CrosstermBackend<Stdout>>> {
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    if let Err(err) = execute!(stdout, EnterAlternateScreen, crossterm::cursor::Hide) {
        let _ = disable_raw_mode();
        return Err(err);
    }
    let _ = execute!(stdout, EnableMouseCapture);
    Terminal::new(CrosstermBackend::new(stdout))
}

struct TerminalGuard;

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let _ = execute!(
            io::stdout(),
            LeaveAlternateScreen,
            DisableMouseCapture,
            crossterm::cursor::Show
        );
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;

    #[test]
    fn welcome_screen_mentions_rover() {
        let root = std::env::temp_dir().join(format!("rover-ui-{}", uuid::Uuid::new_v4()));
        let mut app = App::open(root.clone(), None, false).expect("app");
        let backend = TestBackend::new(80, 24);
        let mut terminal = Terminal::new(backend).expect("terminal");
        terminal
            .draw(|frame| ui::draw(frame, &mut app))
            .expect("draw");
        let mut text = String::new();
        let buffer = terminal.backend().buffer();
        for y in 0..buffer.area().height {
            for x in 0..buffer.area().width {
                if let Some(cell) = buffer.cell((x, y)) {
                    text.push_str(cell.symbol());
                }
            }
        }
        assert!(text.contains("Rover"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn interface_draws_at_several_terminal_sizes() {
        for (width, height) in [(60, 18), (80, 24), (120, 40), (160, 50)] {
            let root =
                std::env::temp_dir().join(format!("rover-size-{}-{}", width, uuid::Uuid::new_v4()));
            let mut app = App::open(root.clone(), None, false).expect("app");
            let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("terminal");
            terminal
                .draw(|frame| ui::draw(frame, &mut app))
                .expect("draw");
            let mut text = String::new();
            let buffer = terminal.backend().buffer();
            for y in 0..buffer.area().height {
                for x in 0..buffer.area().width {
                    if let Some(cell) = buffer.cell((x, y)) {
                        text.push_str(cell.symbol());
                    }
                }
            }
            assert!(text.contains("Rover"), "{width}x{height}");
            assert!(!text.contains('█'), "{width}x{height}");
            let _ = std::fs::remove_dir_all(root);
        }
    }
}
