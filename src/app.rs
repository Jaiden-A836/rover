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
use crate::interaction::{InputEvent, Interaction, InteractiveKind, Key, PageKey};
use crate::media::{self, ImageCache};
use crate::navigation::{Location, is_internal, resolve_location};
use crate::render::paint::{self, Band, BandRequest};
use crate::render::scene::Scene;
use crate::settings::{
    Density, HomeLayout, SettingKey, Settings, SidebarDefault, StartupBehavior, ThemeChoice,
};
use crate::storage::{self, JsonStore};
use crate::suggest::{self, Suggestion};
use crate::tabs::{Tab, TabSet};
use crate::terminal::TerminalCaps;
use crate::ui::{self, HitMap, HomePage, home_lines};
use crossterm::event::{
    DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture, Event,
    KeyEventKind, MouseEvent, MouseEventKind,
};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::Position;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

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

/// Shown while keys go to the page.
const TYPING_STATUS: &str = "Keys go to the page. Esc stops.";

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
/// Cache key of a player's current picture, followed by the element id.
const VIDEO_KEY: &str = "rover-video:";

/// Shown when the browser plays a video but will not hand over its picture.
const NO_PICTURE: &str = "This site does not let Rover read the picture; sound still plays.";

/// A picture of the page asked of the browser.
struct CaptureJob {
    tab: String,
    scene: Arc<Scene>,
    region: [f64; 4],
    /// The band a strip is put into, when this is not the whole band.
    band: Option<paint::Band>,
    #[cfg(debug_assertions)]
    started: Instant,
}

/// Playback of the page's video and audio.
#[derive(Debug, Default)]
struct Playback {
    /// The last report from the page.
    report: Option<crate::playback::MediaReport>,
    /// Tab the media belongs to.
    tab: String,
    /// Requests that have not been answered yet.
    in_flight: u32,
    /// Keep asking for pictures.
    polling: bool,
    /// When the last request went out.
    sent: Option<Instant>,
    /// The page's picture cannot be read, and the user has been told.
    tainted_told: bool,
    /// Players whose layout was read again to get a place for their picture.
    rescanned: std::collections::HashSet<String>,
}

impl Playback {
    /// Least time between pictures. The page answers only when the frame is new.
    fn gap(&self) -> Duration {
        Duration::from_millis(16)
    }

    /// The page says media is playing, so start asking for pictures.
    fn hint(&mut self, tab: &str, playing: bool) {
        if playing && !self.polling && self.in_flight == 0 {
            self.polling = true;
            self.tab = tab.to_string();
        }
    }
}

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
    fonts: crate::render::fonts::FontBook,
    /// Active terminal graphics protocol.
    pub(crate) graphics: crate::ui::graphics::Graphics,
    /// Content width from the last frame.
    pub content_width: u16,
    /// Content height from the last frame.
    pub content_height: u16,
    /// Settings cursor.
    pub settings_index: usize,
    /// Browser-list cursor.
    pub browser_index: usize,
    /// Installed engines, their versions and update advice.
    pub updates: crate::browser::update::board::UpdateBoard,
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
    press: Option<Press>,
    /// Draw pages with Rover's renderer when the terminal can show pixels.
    pub(crate) rendered: bool,
    /// Placement of the rendered page in the terminal, from the last draw.
    pub(crate) page_geom: Option<PageGeom>,
    /// A keyboard-selected region is outlined in the rendered page.
    pub(crate) ring: bool,
    /// A link move that ran off the part of the page the scene covers: the
    /// direction, and where to continue from once the next part is read.
    edge_move: Option<(i32, f32)>,
    raster_tx: tokio::sync::mpsc::UnboundedSender<RasterDone>,
    raster_rx: tokio::sync::mpsc::UnboundedReceiver<RasterDone>,
    raster_busy: bool,
    raster_dirty: bool,
    /// With `raster_dirty`: repaint everything, not just `raster_span`.
    raster_full: bool,
    raster_span: Option<(f32, f32)>,
    /// The page columns `raster_span` covers, or unbounded.
    raster_cols: Option<(f32, f32)>,
    scene_busy: bool,
    probe_busy: bool,
    /// Video and audio the page is playing.
    playback: Playback,
    /// When the page layout was last read, and how many reads in a row changed it.
    /// The browser picture being waited for.
    capture: Option<CaptureJob>,
    /// The browser could not take pictures of pages: Rover paints them.
    native_failed: bool,
    /// Pictures in a row the browser could not take.
    native_errors: u8,
    /// Timing of page-change probes and scene rereads.
    refresh: crate::refresh::Refresh,
    /// Keys go to the focused page element instead of Rover.
    pub typing: bool,
    /// When typed input should next be redrawn from the page.
    typing_due: Option<Instant>,
    /// Where the pointer last rested on the page, as a terminal cell.
    hover_cell: Option<(u16, u16)>,
    /// A page point waiting to be sent once the last send is old enough.
    hover_pending: Option<(i32, i32)>,
    /// When the pointer was last sent to the page.
    hover_sent: Option<Instant>,
    /// When to read the page again so hover styles show.
    hover_refresh: Option<Instant>,
    /// The quick read after the last hover is done; a late one is next.
    hover_settled: bool,
    /// Stats box and counters, present only in debug builds.
    #[cfg(debug_assertions)]
    pub debug: crate::debug::Debug,
    /// The focused page element takes text, so characters are inserted.
    page_editable: bool,
    /// The focused page element is a drop-down list.
    page_select: bool,
    /// Page zoom as an index into `ZOOM_STEPS`.
    zoom: usize,
    /// Source of the picture shown full size over the page, if any.
    pub lightbox: Option<String>,
    scene_tried: std::collections::HashSet<String>,
    paint_cache: crate::cache::PaintCache,
    /// Tabs still loading from the saved session.
    restore_pending: usize,
    picker_dir: PathBuf,
    picker_entries: Vec<PathBuf>,
    picker_index: usize,
    wallpaper_cache: Option<WallpaperCache>,
    last_title: String,
    pub(crate) term_cols: u16,
    pub(crate) term_rows: u16,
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
                        BrowserFamily::Chromium | BrowserFamily::Firefox | BrowserFamily::Safari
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
        let (raster_tx, raster_rx) = tokio::sync::mpsc::unbounded_channel();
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
            fonts: crate::render::fonts::FontBook::default(),
            graphics: crate::ui::graphics::Graphics::text(),
            content_width: 80,
            content_height: 24,
            settings_index: 0,
            browser_index,
            updates: crate::browser::update::board::UpdateBoard::default(),
            sidebar_index: 0,
            sidebar_filter: String::new(),
            active_browser: selected.as_ref().map(|browser| browser.id.clone()),
            page_cache: PageCache::new(8),
            reopen_url: None,
            startup_done: false,
            engine: None,
            press: None,
            rendered: true,
            page_geom: None,
            ring: false,
            edge_move: None,
            raster_tx,
            raster_rx,
            raster_busy: false,
            raster_dirty: false,
            raster_full: false,
            raster_span: None,
            raster_cols: None,
            scene_busy: false,
            probe_busy: false,
            playback: Playback::default(),
            capture: None,
            native_failed: false,
            native_errors: 0,
            refresh: crate::refresh::Refresh::new(Instant::now()),
            typing: false,
            typing_due: None,
            hover_cell: None,
            hover_pending: None,
            hover_sent: None,
            hover_refresh: None,
            hover_settled: false,
            #[cfg(debug_assertions)]
            debug: crate::debug::Debug::new(),
            page_editable: true,
            page_select: false,
            zoom: DEFAULT_ZOOM,
            lightbox: None,
            scene_tried: std::collections::HashSet::new(),
            paint_cache: crate::cache::PaintCache::new(6, 96 << 20),
            restore_pending: 0,
            picker_dir: PathBuf::new(),
            picker_entries: Vec::new(),
            picker_index: 0,
            wallpaper_cache: None,
            last_title: String::new(),
            term_cols: 80,
            term_rows: 24,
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
            SettingKey::RestoreTabs => on_off(self.settings.general.restore_tabs),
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
            SettingKey::MuteAudio => on_off(self.settings.browser.mute_audio),
            SettingKey::NativePicture => on_off(self.settings.browser.native_picture),
            SettingKey::ProtectedVideo => on_off(self.settings.browser.protected_video),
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
        let (idle_tx, mut idle_rx) = tokio::sync::mpsc::unbounded_channel::<()>();
        let (mut terminal, out_state) = setup_terminal(idle_tx)?;
        let _guard = TerminalGuard;
        self.graphics = crate::ui::graphics::Graphics::detect(self.caps.color);
        let (event_tx, mut events) = tokio::sync::mpsc::unbounded_channel::<io::Result<Event>>();
        #[cfg(debug_assertions)]
        crate::debug::start();
        std::thread::spawn(move || {
            loop {
                let read = crossterm::event::read();
                // Checked on this thread so it works even when the main loop is stuck.
                #[cfg(debug_assertions)]
                if let Ok(Event::Key(key)) = &read
                    && key.kind != KeyEventKind::Release
                    && crate::debug::is_force_quit(key)
                {
                    crate::debug::force_quit();
                }
                let failed = read.is_err();
                if event_tx.send(read).is_err() || failed {
                    break;
                }
            }
        });
        let mut needs_draw = true;
        let mut hangup = std::pin::pin!(hangup_signal());
        while !self.quit {
            #[cfg(debug_assertions)]
            crate::debug::beat();
            if needs_draw && !out_state.busy() {
                #[cfg(debug_assertions)]
                let drawing = Instant::now();
                terminal.draw(|frame| ui::draw(frame, &mut self))?;
                #[cfg(debug_assertions)]
                self.debug.frame(drawing.elapsed(), Instant::now());
                needs_draw = false;
            }
            #[cfg(debug_assertions)]
            {
                let summary = format!(
                    "mode {} tabs {} view_y {:?} status {:?}",
                    self.mode_name(),
                    self.tabs.tabs.len(),
                    self.tabs.current().map(|tab| tab.view_y),
                    self.status
                );
                self.debug.roll(Instant::now(), &summary);
            }
            self.after_draw();
            self.set_window_title();
            let loading = self.is_loading();
            self.poll_media();
            let wait = if self.typing_due.is_some()
                || self.hover_pending.is_some()
                || self.hover_refresh.is_some()
            {
                Duration::from_millis(40)
            } else if self.playback.polling {
                self.playback.gap()
            } else if self.rendered_active() && !loading {
                // Wake for the next page-change check, not a fixed half second.
                self.refresh
                    .until_next(Instant::now())
                    .clamp(Duration::from_millis(20), Duration::from_millis(500))
            } else if matches!(self.mode, Mode::Prompt(_)) || loading {
                Duration::from_millis(500)
            } else {
                Duration::from_secs(2)
            };
            let wake = {
                let engine = &mut self.engine;
                let raster = &mut self.raster_rx;
                let update = &mut self.updates.rx;
                tokio::select! {
                    event = events.recv() => Wake::Terminal(event),
                    engine = recv_engine(engine) => Wake::Engine(engine),
                    done = raster.recv() => Wake::Raster(done),
                    message = update.recv() => Wake::Update(message),
                    _ = idle_rx.recv() => Wake::Idle,
                () = &mut hangup => Wake::Hangup,
                    _ = tokio::time::sleep(wait) => Wake::Tick,
                }
            };
            // A tick repaints only what animates (spinner, caret); a probe
            // answer changes nothing until it asks for a new reading.
            needs_draw |= match &wake {
                Wake::Idle | Wake::Engine(Some(EngineEvent::Probe { .. })) => false,
                Wake::Tick => self.animating(),
                _ => true,
            };
            #[cfg(debug_assertions)]
            self.debug.wake(match &wake {
                Wake::Terminal(_) => crate::debug::Source::Terminal,
                Wake::Engine(_) => crate::debug::Source::Engine,
                Wake::Raster(_) => crate::debug::Source::Raster,
                Wake::Tick => crate::debug::Source::Tick,
                _ => crate::debug::Source::Other,
            });
            match wake {
                Wake::Terminal(Some(Ok(event))) => {
                    self.on_terminal(event);
                    // Apply input that queued up while the last frame drew, so
                    // a burst of wheel events costs one frame, not one each.
                    while !self.quit {
                        let Ok(Ok(next)) = events.try_recv() else {
                            break;
                        };
                        self.on_terminal(next);
                    }
                }
                Wake::Terminal(Some(Err(_)) | None) | Wake::Hangup => {
                    // The terminal closed (or Rover was told to stop). Leave
                    // the loop so the browser is shut down, not orphaned.
                    self.quit = true;
                }
                Wake::Engine(Some(event)) => self.on_engine(event),
                Wake::Engine(None) => {}
                Wake::Raster(Some(done)) => self.install_raster(done),
                Wake::Raster(None) => {}
                Wake::Update(Some(message)) => {
                    let checked = matches!(
                        message,
                        crate::browser::update::board::UpdateMsg::Checked(_)
                    );
                    self.updates.apply(message, &self.browsers);
                    if checked {
                        self.status = "Update check finished.".into();
                    }
                }
                Wake::Update(None) => {}
                Wake::Idle => while idle_rx.try_recv().is_ok() {},
                Wake::Tick => {
                    self.tick = self.tick.wrapping_add(1);
                    self.redraw_typed();
                    self.refresh_hover();
                    if loading {
                        self.refresh_scene();
                    } else if self.refresh.due(Instant::now()) {
                        self.probe_page();
                    }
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

    #[cfg(debug_assertions)]
    pub(crate) fn mode_name(&self) -> String {
        let text = format!("{:?}", self.mode);
        text.split(['(', ' ', '{']).next().unwrap_or("").to_string()
    }

    fn on_terminal(&mut self, event: Event) {
        #[cfg(debug_assertions)]
        if let Event::Key(key) = &event
            && key.kind != KeyEventKind::Release
            && key.code == crossterm::event::KeyCode::F(12)
        {
            self.debug.shown = !self.debug.shown;
            return;
        }
        match event {
            Event::Paste(text) => self.paste_text(&text),
            Event::Key(key) if key.kind != KeyEventKind::Release => {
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
            MouseEventKind::Moved => self.page_hover(position),
            MouseEventKind::Up(_)
            | MouseEventKind::ScrollUp
            | MouseEventKind::ScrollDown
            | MouseEventKind::ScrollLeft
            | MouseEventKind::ScrollRight => {
                self.hover_cell = None;
                let dragged = self.finish_press(mouse.kind);
                if dragged {
                    return;
                }
                if let Some(action) = input::mouse_action(&self.hits, mouse) {
                    self.prepare_mouse(action.clone());
                    self.apply(action);
                }
            }
        }
    }

    /// Tell the page where the pointer rests so hover styles and menus show.
    fn page_hover(&mut self, position: Position) {
        if !matches!(self.mode, Mode::Browse) || self.lightbox.is_some() || !self.live_input() {
            return;
        }
        let Some(geom) = self.page_geom else {
            return;
        };
        if !geom.area.contains(position) {
            self.hover_cell = None;
            self.hover_pending = None;
            return;
        }
        let cell = (position.x, position.y);
        if self.hover_cell == Some(cell) {
            return;
        }
        self.hover_cell = Some(cell);
        let Some(tab) = self.tabs.current() else {
            return;
        };
        let fx = (f32::from(position.x - geom.area.x) + 0.5) / f32::from(geom.area.width.max(1))
            * geom.vw;
        let fy = tab.view_y
            + (f32::from(position.y - geom.area.y) + 0.5) / f32::from(geom.area.height.max(1))
                * geom.vh;
        self.hover_pending = Some((fx.round() as i32, fy.round() as i32));
        self.flush_hover();
    }

    /// Send the waiting pointer position, at most about every 60 ms.
    fn flush_hover(&mut self) {
        let Some((x, y)) = self.hover_pending else {
            return;
        };
        if self
            .hover_sent
            .is_some_and(|sent| sent.elapsed() < Duration::from_millis(30))
        {
            return;
        }
        self.hover_pending = None;
        self.hover_sent = Some(Instant::now());
        self.hover_refresh = Some(Instant::now());
        self.hover_settled = false;
        self.send_input(InputEvent::Hover { x, y });
    }

    /// Read the page again shortly after the pointer moved onto something.
    fn refresh_hover(&mut self) {
        self.flush_hover();
        let Some(at) = self.hover_refresh else {
            return;
        };
        if at.elapsed() < Duration::from_millis(40) || self.scene_busy {
            return;
        }
        // Read once quickly, then again for styles that fade in.
        self.hover_refresh = if self.hover_settled {
            None
        } else {
            Some(Instant::now() + Duration::from_millis(160))
        };
        self.hover_settled = !self.hover_settled;
        self.refresh_typed();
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
                if dy.abs() < 2 && dx.abs() < 3 {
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
        if self.typing
            && matches!(
                action,
                Action::SelectTab(_)
                    | Action::NextTab
                    | Action::PrevTab
                    | Action::NewTab
                    | Action::CloseTab
                    | Action::CloseTabAt(_)
                    | Action::Back
                    | Action::Forward
                    | Action::Reload
                    | Action::OpenLink { .. }
            )
        {
            self.typing = false;
            self.typing_due = None;
        }
        match action {
            Action::PageKey(key) => self.page_key(key),
            Action::StopTyping => self.stop_typing(),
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
            }
            Action::ShiftTabs(delta) => self.cycle_tab(delta),
            Action::Move(delta) => self.move_selection(delta),
            Action::ScrollLines(delta) => {
                self.refresh.activity();
                self.scroll_lines(delta);
            }
            Action::ScrollScreen(sign) => {
                self.refresh.activity();
                self.scroll_screen(sign);
            }
            Action::Top => self.jump(true),
            Action::Bottom => self.jump(false),
            Action::Activate { new_tab } => self.activate_selection(new_tab),
            Action::PageClick { col, row, new_tab } => self.page_click(col, row, new_tab),
            Action::ToggleRendered => self.toggle_rendered(),
            Action::Media(action) => self.media_command(None, action),
            Action::Zoom(step) => self
                .set_zoom((self.zoom as i32 + step).clamp(0, ZOOM_STEPS.len() as i32 - 1) as usize),
            Action::ZoomReset => self.set_zoom(DEFAULT_ZOOM),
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
            Action::BrowserCheckUpdates => self.check_updates(),
            Action::BrowserCopyUpdate => self.copy_update_command(),
            Action::BrowserOpenUpdater => self.open_updater(),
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
            Action::DeleteForward => self.delete_forward(),
            Action::DeleteWord => self.delete_word(),
            Action::MoveWord(direction) => self.move_word(direction),
            Action::ClearLine => self.clear_prompt(),
            Action::PlaceCursor(cursor) => self.place_cursor(cursor),
            Action::SuggestMove(delta) => self.move_suggestion(delta),
        }
    }

    /// Control the page's media. `id` names an element, or `None` for the main one.
    fn media_command(&mut self, id: Option<String>, action: crate::playback::MediaAction) {
        if !self.connected {
            return;
        }
        let Some(tab) = self.tabs.current().filter(|tab| !tab.is_local()) else {
            self.status = "Open a page first.".into();
            return;
        };
        let tab = tab.id.clone();
        // A selected player takes the key; otherwise the page picks.
        let id = id.or_else(|| self.selected_media_id());
        self.playback.in_flight += 1;
        self.playback.tab = tab.clone();
        self.playback.sent = Some(Instant::now());
        self.send(EngineCommand::Media {
            tab,
            id,
            action,
            frame: crate::playback::FRAME_WIDTH,
        });
    }

    /// The selected link-like item, when it is a player.
    fn selected_media_id(&self) -> Option<String> {
        let tab = self.tabs.current()?;
        let scene = tab.scene.as_ref()?;
        let hit = scene.hits.get(tab.selected)?;
        (hit.k == InteractiveKind::Media).then(|| hit.id.clone())
    }

    /// While media plays, ask for the next picture as soon as the last one is in.
    fn poll_media(&mut self) {
        if !self.playback.polling || self.playback.in_flight > 0 || !self.connected {
            return;
        }
        let Some(tab) = self.tabs.current() else {
            return;
        };
        if tab.id != self.playback.tab || tab.is_local() {
            self.playback.polling = false;
            return;
        }
        if self
            .playback
            .sent
            .is_some_and(|sent| sent.elapsed() < self.playback.gap())
        {
            return;
        }
        let tab = tab.id.clone();
        self.playback.in_flight += 1;
        self.playback.sent = Some(Instant::now());
        self.send(EngineCommand::Media {
            tab,
            id: None,
            action: crate::playback::MediaAction::Poll,
            frame: if self.rendered_active() && self.video_in_view() {
                crate::playback::FRAME_WIDTH
            } else {
                0
            },
        });
    }

    /// Whether the playing picture is on screen, or not known yet. A video
    /// scrolled out of sight is not worth capturing and painting.
    fn video_in_view(&self) -> bool {
        let (Some(geom), Some(tab), Some(report)) = (
            self.page_geom,
            self.tabs.current(),
            self.playback.report.as_ref(),
        ) else {
            return true;
        };
        let Some(scene) = tab.scene.as_ref() else {
            return true;
        };
        let (top, bottom) = (tab.view_y, tab.view_y + geom.vh);
        let mut known = false;
        for item in &scene.items {
            if let crate::render::scene::Item::Image { id, rect, .. } = item {
                if *id == report.id {
                    known = true;
                    if rect.touches_span(top, bottom) {
                        return true;
                    }
                }
            }
        }
        !known
    }

    fn on_media(
        &mut self,
        tab: &str,
        report: Result<crate::playback::MediaReport, String>,
        image: Option<Arc<image::DynamicImage>>,
        announce: bool,
    ) {
        self.playback.in_flight = self.playback.in_flight.saturating_sub(1);
        let report = match report {
            Ok(report) => report,
            Err(message) => {
                self.playback.polling = false;
                if announce {
                    self.status = format!("Media: {message}");
                }
                return;
            }
        };
        self.playback.polling = report.playing();
        if self.playback.polling {
            self.playback.tab = tab.to_string();
        }
        if let Some(image) = image {
            let key = format!("{VIDEO_KEY}{}", report.id);
            self.images.insert_ready(&key, image);
            self.show_video(tab, &report.id, &key);
        }
        let lost = !report.ok && self.playback.report.is_some();
        if announce || lost || (self.playback.polling && self.status_is_media()) {
            self.status = report.status();
        }
        if report.tainted && report.playing() && !self.playback.tainted_told {
            self.playback.tainted_told = true;
            self.status = NO_PICTURE.into();
        } else if !report.tainted && self.status == NO_PICTURE {
            self.status = report.status();
        }
        self.playback.report = Some(report);
    }

    fn status_is_media(&self) -> bool {
        self.status.starts_with("video ") || self.status.starts_with("audio ")
    }

    /// Point the page's picture items for a player at its live frames and
    /// repaint just that place.
    fn show_video(&mut self, tab: &str, id: &str, key: &str) {
        let current = self.tabs.current().is_some_and(|page| page.id == tab);
        let Some(page) = self.tabs.tabs.iter_mut().find(|page| page.id == tab) else {
            return;
        };
        let Some(scene) = page.scene.as_mut() else {
            return;
        };
        let mut span: Option<(f32, f32)> = None;
        let mut cols: Option<(f32, f32)> = None;
        let mut retarget = false;
        for item in &scene.items {
            if let crate::render::scene::Item::Image {
                id: item_id,
                src,
                rect,
                ..
            } = item
            {
                if item_id == id {
                    retarget |= src != key;
                    span = Some(match span {
                        Some((a, b)) => (a.min(rect.y), b.max(rect.y + rect.h)),
                        None => (rect.y, rect.y + rect.h),
                    });
                    cols = Some(match cols {
                        Some((a, b)) => (a.min(rect.x), b.max(rect.x + rect.w)),
                        None => (rect.x, rect.x + rect.w),
                    });
                }
            }
        }
        if retarget {
            // Only the first picture changes the scene. Copying it for every
            // frame would make each finished paint look out of date.
            for item in &mut Arc::make_mut(scene).items {
                if let crate::render::scene::Item::Image {
                    id: item_id, src, ..
                } = item
                {
                    if item_id == id {
                        *src = key.to_string();
                    }
                }
            }
        }
        match span {
            Some((a, b)) if current => self.mark_area(a, b, cols),
            Some(_) => {}
            None if current && self.playback.rescanned.insert(id.to_string()) => {
                // The page has no picture item for this player yet, because it
                // had nothing to show when the layout was read. Read it again.
                self.refresh_scene();
            }
            None => {}
        }
    }

    /// True while something on screen changes with time alone.
    fn animating(&self) -> bool {
        self.connecting
            || self.is_loading()
            || self.typing_due.is_some()
            || matches!(self.mode, Mode::Prompt(_))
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
                self.scene_busy = false;
                self.probe_busy = false;
                if self.capture.take().is_some() {
                    self.raster_busy = false;
                    self.mark_full();
                }
                self.refresh.failed(Instant::now());
                self.fail(message);
            }
            EngineEvent::Disconnected => {
                self.connected = false;
                self.connecting = false;
                self.capture = None;
                self.raster_busy = false;
                self.fail("The browser disconnected. Press r to reconnect.".into());
            }
            EngineEvent::TabOpened { tab, url, title } => self.install_tab(tab, url, title),
            EngineEvent::TabClosed { tab } => {
                if self.capture.as_ref().is_some_and(|job| job.tab == tab) {
                    self.capture = None;
                    self.raster_busy = false;
                }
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
            EngineEvent::Scene { tab, scene } => self.install_scene(tab, *scene),
            EngineEvent::Typing { tab, outcome } => self.on_typing(&tab, outcome),
            EngineEvent::Probe {
                tab,
                rev,
                quiet,
                media,
            } => {
                self.on_probe(&tab, rev, quiet);
                self.playback.hint(&tab, media);
            }
            EngineEvent::Media {
                tab,
                report,
                image,
                asked,
            } => self.on_media(&tab, report, image, asked),
            EngineEvent::Captured { tab, region, image } => self.on_captured(&tab, region, image),
            EngineEvent::ImageReady { src, image, error } => self.install_image(src, image, error),
            EngineEvent::SheetReady { url, css } => {
                if self.fonts.insert_sheet(&url, css.as_deref()) {
                    self.request_fonts();
                }
            }
            EngineEvent::FontReady { url, data } => {
                if self.fonts.insert_font(&url, data) {
                    // Every glyph on the page may change shape.
                    self.mark_full();
                }
            }
            EngineEvent::Download { update } => {
                self.downloads.upsert(update);
                let _ = self.store.save_downloads(&self.downloads);
            }
            EngineEvent::CookiesCleared => self.status = "Cookies cleared.".into(),
            EngineEvent::Stopped => self.connected = false,
        }
    }

    fn open_startup(&mut self) {
        let wanted = self.settings.general.restore_tabs && !self.settings.privacy.private_session;
        if wanted || self.settings.general.startup == StartupBehavior::Restore {
            let session = self.store.load_session().unwrap_or_default();
            if !session.tabs.is_empty() {
                // Hold the saved session until these tabs have loaded, so a
                // half-restored set never replaces the full one.
                self.restore_pending = session.tabs.len();
                for tab in session.tabs {
                    self.navigate(tab.url, true);
                }
                return;
            }
        }
        match self.settings.general.startup {
            StartupBehavior::Homepage | StartupBehavior::Restore => {
                let homepage = self.settings.general.homepage.clone();
                if !is_internal(&homepage) && homepage != "about:blank" {
                    self.navigate(homepage, false);
                }
            }
            StartupBehavior::Blank => self.new_tab(),
        }
    }

    /// Write the open tabs for the next launch.
    fn save_session(&mut self) {
        if self.settings.privacy.private_session || self.restore_pending > 0 {
            return;
        }
        let _ = self.store.save_session(&self.tabs.session_snapshot());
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
        if self.lightbox.take().is_some() {
            return;
        }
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
        let Some(browser) = self.selected_browser().cloned() else {
            self.fail("No browser is selected.".into());
            return;
        };
        if !matches!(
            browser.family,
            BrowserFamily::Chromium | BrowserFamily::Firefox | BrowserFamily::Safari
        ) {
            self.fail(format!(
                "{} cannot be controlled by Rover. Choose Chromium, Brave, Chrome, Edge, Vivaldi, Firefox, or Safari.",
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
            mute_audio: self.settings.browser.mute_audio,
            protected_video: self.settings.browser.protected_video,
        };
        self.connecting = true;
        self.connected = false;
        self.active_browser = Some(browser.id.clone());
        self.browser_name = browser.name.clone();
        self.settings.general.default_browser_id = Some(browser.id.clone());
        let _ = self.store.save_settings(&self.settings);
        let resources = (!self.settings.privacy.private_session)
            .then(|| self.store.cache_dir().join("resources"));
        self.send(EngineCommand::SetResourceCache { dir: resources });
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
        self.send(EngineCommand::CloseTab { tab: id });
    }

    fn cycle_tab(&mut self, delta: i32) {
        let len = self.tabs.tabs.len() as i32;
        if len == 0 {
            return;
        }
        let next = (self.tabs.active as i32 + delta).rem_euclid(len) as usize;
        self.tabs.select(next);
        if let Some(tab) = self.tabs.current() {
            if !tab.is_local() {
                let id = tab.id.clone();
                self.send(EngineCommand::Activate { tab: id });
            }
        }
    }

    fn move_selection(&mut self, delta: i32) {
        if self.rendered_active() {
            self.move_hit(delta);
            return;
        }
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
        if self.rendered_active() {
            self.scroll_page(delta as f32 * self.css_per_row());
            return;
        }
        let height = self.content_height.max(1);
        let len = self.page_lines().len() as i32;
        let Some(tab) = self.tabs.current_mut() else {
            return;
        };
        let max = (len - height as i32).max(0);
        tab.scroll = (tab.scroll as i32 + delta).clamp(0, max) as u16;
    }

    /// Move by almost a screen, keeping a few rows in view for context.
    fn scroll_screen(&mut self, sign: i32) {
        if self.rendered_active() {
            let vh = self.page_geom.map_or(600.0, |geom| geom.vh);
            self.scroll_page(sign as f32 * vh * 0.875);
            return;
        }
        let rows = (i32::from(self.content_height.max(1)) - 2).max(1);
        self.scroll_lines(sign * rows);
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
        if self.rendered_active() {
            self.scroll_page(if top { -1.0e9 } else { 1.0e9 });
            return;
        }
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
        if self.rendered_active() {
            self.activate_hit_selected(new_tab);
            return;
        }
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
        self.activate_kind(kind, element_id, href, new_tab);
    }

    fn activate_kind(
        &mut self,
        kind: InteractiveKind,
        element_id: String,
        href: Option<String>,
        new_tab: bool,
    ) {
        match kind {
            InteractiveKind::Link => {
                if let Some(href) = href {
                    self.navigate(href, new_tab);
                }
            }
            InteractiveKind::Field | InteractiveKind::Password if self.live_input() => {
                self.typing = true;
                self.page_editable = true;
                self.status = TYPING_STATUS.into();
                self.send_input(InputEvent::Focus { element_id });
            }
            InteractiveKind::Field | InteractiveKind::Password | InteractiveKind::Select => {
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
                self.status = "File uploads are not supported in the terminal.".into();
            }
            InteractiveKind::Button => self.interact(Interaction::Activate { element_id }),
            InteractiveKind::Media => {
                self.media_command(Some(element_id), crate::playback::MediaAction::Toggle);
            }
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

    /// Look up the newest versions. This is the only thing in Rover that
    /// contacts a browser vendor, and only when the user asks.
    fn check_updates(&mut self) {
        match self
            .updates
            .check(self.settings.privacy.private_session, &self.browsers)
        {
            Ok(hosts) => {
                self.status = format!("Checking for updates. Contacting {}.", hosts.join(" and "));
            }
            Err(refusal) => self.status = refusal.message().into(),
        }
    }

    fn selected_guidance(&self) -> Option<crate::browser::update::guidance::Guidance> {
        let browser = self.browsers.get(self.browser_index)?;
        self.updates
            .inspection(&browser.id)
            .map(|found| found.guidance.clone())
    }

    fn copy_update_command(&mut self) {
        let Some(guidance) = self.selected_guidance() else {
            self.status = "Still reading the installed browsers.".into();
            return;
        };
        let Some(command) = guidance.command() else {
            self.status = "No command for this browser. Read the steps below, or press u.".into();
            return;
        };
        match copy_text(command) {
            Ok(()) => self.status = format!("Copied: {command}"),
            Err(err) => self.fail(err),
        }
    }

    fn open_updater(&mut self) {
        let Some(browser) = self.browsers.get(self.browser_index).cloned() else {
            return;
        };
        let Some(guidance) = self.selected_guidance() else {
            self.status = "Still reading the installed browsers.".into();
            return;
        };
        let Some(page) = guidance.about_page() else {
            self.status =
                "Rover has no update page to open for this browser. Read the steps below.".into();
            return;
        };
        let (program, args) = crate::browser::update::open_command(
            crate::browser::update::Platform::current(),
            &browser.executable,
            page,
        );
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        match crate::browser::update::system::spawn_detached(&program, &args) {
            Ok(()) => self.status = format!("Opened {page} in {}.", browser.name),
            Err(err) => self.fail(format!("could not open {}: {err}", browser.name)),
        }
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
            SettingKey::RestoreTabs => self.settings.general.restore_tabs ^= true,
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
            SettingKey::MuteAudio => self.settings.browser.mute_audio ^= true,
            SettingKey::NativePicture => {
                self.settings.browser.native_picture ^= true;
                self.native_failed = false;
                self.mark_full();
            }
            SettingKey::ProtectedVideo => self.settings.browser.protected_video ^= true,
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
            error: None,
            scene: None,
            view_y: 0.0,
            band: None,
            grid: None,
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
            let old_url = std::mem::replace(&mut tab.url, state.url.clone());
            tab.title = title.clone();
            tab.loading = state.loading;
            tab.can_back = state.can_go_back;
            tab.can_forward = state.can_go_forward;
            tab.error = state.error.clone();
            tab.content = content.clone();
            if url_changed {
                if let Some(scene) = tab.scene.take() {
                    self.paint_cache.insert(crate::cache::PaintSnapshot {
                        url: old_url,
                        scene,
                        band: tab.band.take(),
                        grid: tab.grid.take(),
                    });
                }
                tab.scroll = 0;
                tab.selected = 0;
                tab.preview = None;
                tab.scene = None;
                tab.band = None;
                tab.grid = None;
                tab.view_y = 0.0;
                self.scene_tried.remove(&id);
                // Back to a page painted before: show it while the fresh
                // layout is fetched. A changed page replaces it.
                if let Some(old) = self.paint_cache.take(&state.url) {
                    tab.scene = Some(old.scene);
                    tab.band = old.band;
                    tab.grid = old.grid;
                }
            }
        }
        self.refresh_scene_for(&id);
        if !self.settings.privacy.private_session {
            self.history.record(
                &state.url,
                &title,
                self.settings.privacy.history_enabled,
                self.settings.privacy.history_retention_days,
            );
            let _ = self.store.save_history(&self.history);
        }
        self.restore_pending = self.restore_pending.saturating_sub(1);
        self.save_session();
        self.request_images(&id, &content);
        self.page_cache.insert(state.url.clone(), content);
        if let Some(error) = state.error {
            self.error = Some(error);
        } else {
            self.error = None;
            self.status = state.url;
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
            // Only the places that draw this image need repainting.
            let span = self
                .tabs
                .current()
                .and_then(|tab| tab.scene.as_ref())
                .map(|scene| {
                    scene
                        .items
                        .iter()
                        .filter_map(|item| match item {
                            crate::render::scene::Item::Image { rect, src: s, .. } if *s == src => {
                                Some((rect.y, rect.y + rect.h))
                            }
                            _ => None,
                        })
                        .fold(None, |acc: Option<(f32, f32)>, (a, b)| {
                            Some(acc.map_or((a, b), |(x, y)| (x.min(a), y.max(b))))
                        })
                });
            match span {
                Some(Some((a, b))) => self.mark_span(a, b),
                Some(None) => {}
                None => self.mark_full(),
            }
            return;
        }
        let message = error.unwrap_or_else(|| "the image could not be shown".into());
        if message.contains("still loading") {
            self.images.remove(&src);
            return;
        }
        self.images.insert_failed(&src, message);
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

    fn delete_forward(&mut self) {
        let Mode::Prompt(prompt) = &mut self.mode else {
            return;
        };
        if prompt.cursor >= prompt.buffer.chars().count() {
            return;
        }
        let index = char_byte(prompt.buffer.as_str(), prompt.cursor);
        prompt.buffer.remove(index);
        prompt.suggestion = 0;
    }

    fn delete_word(&mut self) {
        let Mode::Prompt(prompt) = &mut self.mode else {
            return;
        };
        let to = word_edge(&prompt.buffer, prompt.cursor, -1);
        let (from, end) = (
            char_byte(&prompt.buffer, to),
            char_byte(&prompt.buffer, prompt.cursor),
        );
        prompt.buffer.replace_range(from..end, "");
        prompt.cursor = to;
        prompt.suggestion = 0;
    }

    fn move_word(&mut self, direction: i32) {
        if let Mode::Prompt(prompt) = &mut self.mode {
            prompt.cursor = word_edge(&prompt.buffer, prompt.cursor, direction);
        }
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

    /// Whether the page can be typed into through the browser.
    fn live_input(&self) -> bool {
        self.connected && self.tabs.current().is_some_and(|tab| !tab.is_local())
    }

    fn send_input(&mut self, event: InputEvent) {
        let Some(tab) = self.tabs.current().filter(|tab| !tab.is_local()) else {
            return;
        };
        let id = tab.id.clone();
        if matches!(event, InputEvent::Key(_) | InputEvent::Text(_)) {
            self.typing_due.get_or_insert_with(Instant::now);
        }
        self.send(EngineCommand::Input { tab: id, event });
    }

    fn page_key(&mut self, key: PageKey) {
        if self.page_select {
            let step = match key.key {
                Key::Up | Key::Left => Some(-1),
                Key::Down | Key::Right => Some(1),
                _ => None,
            };
            if let Some(step) = step {
                self.send_input(InputEvent::SelectStep(step));
                return;
            }
        }
        match key.typed_char() {
            Some(ch) if self.page_editable => self.send_input(InputEvent::Text(ch.to_string())),
            _ => self.send_input(InputEvent::Key(key)),
        }
    }

    fn stop_typing(&mut self) {
        self.typing = false;
        self.typing_due = None;
        self.status = "Stopped typing in the page.".into();
        self.send_input(InputEvent::Blur);
        self.refresh_typed();
    }

    fn on_typing(&mut self, id: &str, outcome: crate::interaction::InputOutcome) {
        if self.tabs.current().is_none_or(|tab| tab.id != id) {
            return;
        }
        self.page_editable = outcome.editable;
        self.page_select = outcome.select;
        if outcome.focused {
            if !self.typing {
                self.typing = true;
                self.status = TYPING_STATUS.into();
            }
        } else if self.typing {
            self.typing = false;
            self.typing_due = None;
            self.status.clear();
        }
        self.refresh_typed();
    }

    /// Redraw the page from the browser a moment after typing.
    fn redraw_typed(&mut self) {
        let Some(due) = self.typing_due else {
            return;
        };
        if due.elapsed() < Duration::from_millis(30) || self.scene_busy {
            return;
        }
        self.typing_due = None;
        self.refresh_typed();
    }

    /// Show what the page now holds: a fresh layout when Rover draws the
    /// page, a fresh reading when it shows text.
    fn refresh_typed(&mut self) {
        if self.can_render() {
            self.refresh_scene();
        } else if let Some(tab) = self.tabs.current().filter(|tab| !tab.is_local()) {
            let tab = tab.id.clone();
            self.send(EngineCommand::Refresh { tab });
        }
    }

    fn paste_text(&mut self, text: &str) {
        if self.typing && matches!(self.mode, Mode::Browse) {
            let text = text.replace("\r\n", "\n").replace('\r', "\n");
            if !text.is_empty() {
                self.send_input(InputEvent::Text(text));
            }
            return;
        }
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

    /// Whether Rover can paint pages as pixels in this terminal.
    pub(crate) fn can_render(&self) -> bool {
        self.rendered && self.graphics.draws_pixels()
    }

    /// Whether the current tab is shown by Rover's renderer.
    pub(crate) fn rendered_active(&self) -> bool {
        self.can_render()
            && self
                .tabs
                .current()
                .is_some_and(|tab| !tab.is_local() && tab.scene.is_some())
    }

    fn css_per_row(&self) -> f32 {
        self.page_geom
            .map(|geom| geom.vh / f32::from(geom.area.height.max(1)))
            .unwrap_or(20.0)
    }

    fn scroll_page(&mut self, delta: f32) {
        let vh = self.page_geom.map(|geom| geom.vh).unwrap_or(600.0);
        self.ring = false;
        self.edge_move = None;
        let Some(tab) = self.tabs.current_mut() else {
            return;
        };
        let Some(scene) = tab.scene.as_ref() else {
            return;
        };
        let max = (scene.height - vh).max(0.0);
        tab.view_y = (tab.view_y + delta).clamp(0.0, max);
    }

    fn move_hit(&mut self, delta: i32) {
        let vh = self.page_geom.map(|geom| geom.vh).unwrap_or(600.0);
        let Some(tab) = self.tabs.current_mut() else {
            return;
        };
        let Some(scene) = tab.scene.clone() else {
            return;
        };
        let last = scene.hits.len() as i32 - 1;
        // The scene of a long page holds only the links near the view. At the
        // edge of them, move the view to the edge so the next part is read.
        if let Some((top, bottom)) = scene.win {
            let first = scene
                .hits
                .iter()
                .position(|hit| hit.rect.y + hit.rect.h > tab.view_y);
            let (at_end, at_start) = if self.ring {
                (tab.selected as i32 >= last, tab.selected == 0)
            } else {
                (first.is_none(), first == Some(0))
            };
            let max = (scene.height - vh).max(0.0);
            let anchor = if self.ring && last >= 0 {
                scene.hits[(tab.selected as i32).clamp(0, last) as usize]
                    .rect
                    .y
            } else {
                tab.view_y
            };
            if delta > 0 && at_end && bottom < scene.height - 1.0 {
                tab.view_y = (bottom - vh).clamp(0.0, max);
                self.edge_move = Some((1, anchor));
                return;
            }
            if delta < 0 && at_start && top > 0.0 {
                tab.view_y = (top + vh * 0.2).clamp(0.0, max);
                self.edge_move = Some((-1, anchor));
                return;
            }
        }
        if scene.hits.is_empty() {
            return;
        }
        let next = if self.ring {
            (tab.selected as i32 + delta).clamp(0, last)
        } else {
            // Start from the first region on screen.
            let first = scene
                .hits
                .iter()
                .position(|hit| hit.rect.y + hit.rect.h > tab.view_y)
                .unwrap_or(0) as i32;
            if delta > 0 { first } else { first - 1 }.clamp(0, last)
        } as usize;
        tab.selected = next;
        let rect = scene.hits[next].rect;
        if rect.y < tab.view_y || rect.y + rect.h > tab.view_y + vh {
            tab.view_y = (rect.y - vh / 3.0).clamp(0.0, (scene.height - vh).max(0.0));
        }
        let hit = &scene.hits[next];
        self.status = match &hit.href {
            Some(href) => format!("{}  {href}", hit.label),
            None => hit.label.clone(),
        };
        self.ring = true;
    }

    fn activate_hit_selected(&mut self, new_tab: bool) {
        let Some(tab) = self.tabs.current() else {
            return;
        };
        let Some(hit) = tab
            .scene
            .as_ref()
            .and_then(|scene| scene.hits.get(tab.selected))
            .cloned()
        else {
            return;
        };
        if self.live_input()
            && matches!(hit.k, InteractiveKind::Button | InteractiveKind::Media)
            && !new_tab
        {
            let r = hit.rect;
            self.real_click(
                r.x + r.w / 2.0,
                r.y + r.h / 2.0,
                hit.k == InteractiveKind::Media,
            );
            return;
        }
        self.activate_kind(hit.k, hit.id, hit.href, new_tab);
    }

    fn page_click(&mut self, col: u16, row: u16, new_tab: bool) {
        if self.lightbox.take().is_some() {
            return;
        }
        let Some(geom) = self.page_geom else {
            return;
        };
        let Some(tab) = self.tabs.current_mut() else {
            return;
        };
        let Some(scene) = tab.scene.clone() else {
            return;
        };
        let fx = (f32::from(col.saturating_sub(geom.area.x)) + 0.5)
            / f32::from(geom.area.width.max(1))
            * geom.vw;
        let fy = tab.view_y
            + (f32::from(row.saturating_sub(geom.area.y)) + 0.5)
                / f32::from(geom.area.height.max(1))
                * geom.vh;
        let slack = (geom.vh / f32::from(geom.area.height.max(1))) * 0.6;
        let Some(index) = scene.hit_near(fx, fy, slack) else {
            let picture = scene.items.iter().rev().find_map(|item| match item {
                crate::render::scene::Item::Image { rect, src, .. }
                    if rect.contains(fx, fy) && !src.is_empty() =>
                {
                    Some(src.clone())
                }
                _ => None,
            });
            if let Some(src) = picture {
                // A picture may be a control the page handles itself, such as
                // a challenge tile. Click through to the page; the full-size
                // view is for pictures with nothing to click, so only
                // ctrl-click opens it.
                if new_tab && matches!(self.images.get(&src), Some(media::ImageSlot::Ready(_))) {
                    self.lightbox = Some(src);
                    self.status = "Picture view. Esc closes.".into();
                    return;
                }
            }
            self.real_click(fx, fy, false);
            return;
        };
        tab.selected = index;
        self.ring = false;
        let hit = scene.hits[index].clone();
        self.typing = false;
        if matches!(hit.k, InteractiveKind::Field | InteractiveKind::Password) && self.live_input()
        {
            // A real click puts the caret where it was clicked.
            let rect = &hit.rect;
            let x = fx.clamp(rect.x + 1.0, (rect.x + rect.w - 1.0).max(rect.x + 1.0));
            let y = fy.clamp(rect.y + 1.0, (rect.y + rect.h - 1.0).max(rect.y + 1.0));
            self.typing = true;
            self.page_editable = true;
            self.status = TYPING_STATUS.into();
            self.send_input(InputEvent::Click {
                x: x.round() as i32,
                y: y.round() as i32,
            });
            return;
        }
        if self.live_input()
            && matches!(hit.k, InteractiveKind::Button | InteractiveKind::Media)
            && !new_tab
        {
            self.real_click(fx, fy, hit.k == InteractiveKind::Media);
            return;
        }
        self.activate_kind(hit.k, hit.id, hit.href, new_tab);
    }

    /// Press and release the real mouse at a page point, so the page sees a
    /// trusted click with user activation. A player is polled afterwards so
    /// Rover follows playback the click started.
    fn real_click(&mut self, x: f32, y: f32, media: bool) {
        if !self.live_input() {
            self.interact(Interaction::ClickAt {
                x: x.round() as i32,
                y: y.round() as i32,
            });
            return;
        }
        self.send_input(InputEvent::Click {
            x: x.round() as i32,
            y: y.round() as i32,
        });
        if media {
            self.media_command(None, crate::playback::MediaAction::Poll);
        }
        self.refresh_scene();
    }

    fn set_zoom(&mut self, index: usize) {
        self.zoom = index;
        self.status = format!("Zoom {}%.", ZOOM_STEPS[index]);
        self.raster_dirty = true;
        self.refresh_scene();
    }

    fn toggle_rendered(&mut self) {
        if !self.graphics.draws_pixels() {
            self.status = "This terminal cannot show pictures, so Rover shows page text.".into();
            return;
        }
        self.rendered = !self.rendered;
        self.ring = false;
        if self.rendered {
            self.status = "Rover is drawing the page.".into();
            self.refresh_scene();
        } else {
            self.status = "Page text view.".into();
        }
    }

    /// Layout size handed to the browser, in CSS pixels.
    fn scene_viewport(&self) -> (u32, u32) {
        if self.graphics.is_halfblocks() {
            return halfblock_viewport(self.term_cols, self.term_rows, ZOOM_STEPS[self.zoom]);
        }
        let cell = self.graphics.cell_size().unwrap_or((8, 16));
        layout_viewport(self.term_cols, self.term_rows, cell)
    }

    fn refresh_scene(&mut self) {
        let Some(tab) = self.tabs.current() else {
            return;
        };
        if tab.is_local() {
            return;
        }
        let id = tab.id.clone();
        self.refresh_scene_for(&id);
    }

    fn refresh_scene_for(&mut self, id: &str) {
        if !self.can_render() || self.scene_busy || !self.connected {
            return;
        }
        if self.tabs.current().is_none_or(|tab| tab.id != id) {
            return;
        }
        let (width, height) = self.scene_viewport();
        let view_y = self.tabs.current().map_or(0.0, |tab| tab.view_y);
        self.scene_busy = true;
        self.send(EngineCommand::Scene {
            tab: id.to_string(),
            width,
            height,
            view_y,
        });
    }

    /// Ask the page, cheaply, whether JavaScript changed it.
    fn probe_page(&mut self) {
        if !self.rendered_active() || self.probe_busy || self.scene_busy || !self.connected {
            return;
        }
        let Some(tab) = self.tabs.current() else {
            return;
        };
        if tab.scene.is_none() {
            return;
        }
        self.probe_busy = true;
        let id = tab.id.clone();
        let view_y = tab.view_y;
        self.send(EngineCommand::Probe { tab: id, view_y });
    }

    fn on_probe(&mut self, id: &str, rev: u64, quiet: u64) {
        self.probe_busy = false;
        let Some(tab) = self.tabs.current().filter(|tab| tab.id == id) else {
            return;
        };
        let Some(scene) = &tab.scene else {
            return;
        };
        let changed = scene.rev != rev;
        if self.refresh.probed(Instant::now(), changed, quiet) {
            self.refresh_scene();
        }
    }

    fn install_scene(&mut self, id: String, scene: Scene) {
        self.install_scene_parts(id.clone(), scene);
        self.finish_edge_move(&id);
    }

    /// Carry on a link move that waited for the next part of the page.
    fn finish_edge_move(&mut self, id: &str) {
        let Some((delta, anchor)) = self.edge_move else {
            return;
        };
        let vh = self.page_geom.map_or(600.0, |geom| geom.vh);
        let Some(tab) = self.tabs.current_mut().filter(|tab| tab.id == id) else {
            return;
        };
        let Some(scene) = tab.scene.clone() else {
            self.edge_move = None;
            return;
        };
        let found = if delta > 0 {
            scene.hits.iter().position(|hit| hit.rect.y > anchor + 0.5)
        } else {
            scene.hits.iter().rposition(|hit| hit.rect.y < anchor - 0.5)
        };
        let max = (scene.height - vh).max(0.0);
        let Some(index) = found else {
            let (top, bottom) = scene.win.unwrap_or((0.0, scene.height));
            if delta > 0 && bottom < scene.height - 1.0 {
                tab.view_y = (bottom - vh).clamp(0.0, max);
            } else if delta < 0 && top > 0.0 {
                tab.view_y = (top + vh * 0.2).clamp(0.0, max);
            } else {
                self.edge_move = None;
            }
            return;
        };
        tab.selected = index;
        let hit = &scene.hits[index];
        if hit.rect.y < tab.view_y || hit.rect.y + hit.rect.h > tab.view_y + vh {
            tab.view_y = (hit.rect.y - vh / 3.0).clamp(0.0, max);
        }
        self.status = match &hit.href {
            Some(href) => format!("{}  {href}", hit.label),
            None => hit.label.clone(),
        };
        self.ring = true;
        self.edge_move = None;
    }

    fn install_scene_parts(&mut self, id: String, scene: Scene) {
        self.scene_busy = false;
        let plan = self.fonts.plan(&scene);
        if !plan.sheets.is_empty() || !plan.fonts.is_empty() {
            self.send(EngineCommand::FetchFonts {
                tab: id.clone(),
                sheets: plan.sheets,
                fonts: plan.fonts,
            });
        }
        let Some(tab) = self.tabs.tabs.iter_mut().find(|tab| tab.id == id) else {
            return;
        };
        let change = tab.scene.as_ref().map(|old| scene.changed_span(old));
        let hits_same = tab.scene.as_ref().is_some_and(|old| old.hits == scene.hits);
        if matches!(change, Some(Some(None))) && hits_same {
            // Only the counter moved. Keep the painted band.
            self.refresh.installed(Instant::now(), false);
            if let Some(old) = tab.scene.as_mut() {
                Arc::make_mut(old).rev = scene.rev;
            }
            return;
        }
        self.refresh.installed(Instant::now(), true);
        // Keep the selected link selected when the page shifts under it.
        let old_hit = tab
            .scene
            .as_ref()
            .and_then(|old| old.hits.get(tab.selected));
        let kept = old_hit
            .and_then(|hit| scene.hits.iter().position(|next| next.id == hit.id))
            .or_else(|| {
                // The link left the part of the page that is read: take the
                // one nearest to where it was.
                let at = old_hit?.rect.y;
                scene
                    .hits
                    .iter()
                    .enumerate()
                    .min_by(|a, b| (a.1.rect.y - at).abs().total_cmp(&(b.1.rect.y - at).abs()))
                    .map(|(index, _)| index)
            });
        tab.selected = kept.unwrap_or(tab.selected.min(scene.hits.len().saturating_sub(1)));
        tab.view_y = tab.view_y.min((scene.height - 1.0).max(0.0));
        let scene = Arc::new(scene);
        tab.scene = Some(scene);
        match change {
            Some(Some(None)) => {}
            Some(Some(Some((from, to)))) => self.mark_span(from, to),
            _ => self.mark_full(),
        }
    }

    fn mark_full(&mut self) {
        self.raster_dirty = true;
        self.raster_full = true;
        self.raster_span = None;
        self.raster_cols = None;
    }

    /// Something changed between `from` and `to` (page pixels) only.
    fn mark_span(&mut self, from: f32, to: f32) {
        self.mark_area(from, to, None);
    }

    /// Note that the page changed between `from` and `to` (and, when known,
    /// only within the columns `cols`), so just that much is repainted.
    fn mark_area(&mut self, from: f32, to: f32, cols: Option<(f32, f32)>) {
        self.raster_dirty = true;
        if !self.raster_full {
            let cols = cols.unwrap_or((f32::NEG_INFINITY, f32::INFINITY));
            self.raster_cols = Some(match (self.raster_span, self.raster_cols) {
                (Some(_), Some((a, b))) => (a.min(cols.0), b.max(cols.1)),
                _ => cols,
            });
            self.raster_span = Some(match self.raster_span {
                Some((a, b)) => (a.min(from), b.max(to)),
                None => (from, to),
            });
        }
    }

    fn install_raster(&mut self, done: RasterDone) {
        self.raster_busy = false;
        match done.result {
            Ok(band) => {
                if let Some(tab) = self.tabs.tabs.iter_mut().find(|tab| tab.id == done.tab) {
                    if tab
                        .scene
                        .as_ref()
                        .is_some_and(|scene| Arc::ptr_eq(scene, &done.scene))
                    {
                        tab.band = Some(band);
                        tab.grid = done.grid;
                    } else {
                        self.mark_full();
                    }
                }
            }
            Err(message) => {
                if let Some(tab) = self.tabs.tabs.iter_mut().find(|tab| tab.id == done.tab) {
                    tab.scene = None;
                    tab.band = None;
                    tab.grid = None;
                }
                self.status = message;
            }
        }
    }

    /// Ask for fonts the current page needs now that more is known about it.
    fn request_fonts(&mut self) {
        let Some(tab) = self.tabs.current() else {
            return;
        };
        let Some(scene) = tab.scene.clone() else {
            return;
        };
        let id = tab.id.clone();
        let plan = self.fonts.plan(&scene);
        if !plan.sheets.is_empty() || !plan.fonts.is_empty() {
            self.send(EngineCommand::FetchFonts {
                tab: id,
                sheets: plan.sheets,
                fonts: plan.fonts,
            });
        }
    }

    /// Fetch the images near the viewport, nearest first, a few at a time.
    ///
    /// Images far from the view are not loaded until the reader scrolls toward
    /// them, and the cache drops the least recently used ones over its budget.
    fn request_scene_images(&mut self) {
        const IN_FLIGHT: usize = 16;
        let Some(geom) = self.page_geom else {
            return;
        };
        let Some(tab) = self.tabs.current() else {
            return;
        };
        let Some(scene) = tab.scene.clone() else {
            return;
        };
        let id = tab.id.clone();
        let (from, to) = (tab.view_y - geom.vh * 2.0, tab.view_y + geom.vh * 4.0);
        let centre = tab.view_y + geom.vh / 2.0;
        let mut wanted: Vec<(f32, String, String)> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for item in &scene.items {
            let crate::render::scene::Item::Image { rect, id, src, .. } = item else {
                continue;
            };
            if src.is_empty() || !rect.touches_span(from, to) || !seen.insert(src.as_str()) {
                continue;
            }
            self.images.touch(src);
            if src.starts_with(VIDEO_KEY) {
                // Frames arrive from the player, not from a fetch.
                continue;
            }
            if self.images.get(src).is_some() {
                continue;
            }
            if src.starts_with("data:") {
                match media::decode_data_url(src) {
                    Ok(image) => self.images.insert_ready(src, Arc::new(image)),
                    Err(err) => self.images.insert_failed(src, err),
                }
                self.mark_full();
                continue;
            }
            if id.is_empty() && !src.starts_with("http") {
                continue;
            }
            let distance = (rect.y + rect.h / 2.0 - centre).abs();
            wanted.push((distance, id.clone(), src.clone()));
        }
        let room = IN_FLIGHT.saturating_sub(self.images.pending());
        if room == 0 || wanted.is_empty() {
            return;
        }
        wanted.sort_by(|a, b| a.0.total_cmp(&b.0));
        let jobs: Vec<(String, String)> = wanted
            .into_iter()
            .take(room)
            .map(|(_, element, src)| (element, src))
            .collect();
        for (_, src) in &jobs {
            self.images.insert_pending(src);
        }
        for chunk in jobs.chunks(8) {
            self.send(EngineCommand::FetchImages {
                tab: id.clone(),
                images: chunk.to_vec(),
            });
        }
    }

    /// Work that depends on what the last draw placed on screen.
    fn after_draw(&mut self) {
        if matches!(self.mode, Mode::Browsers) {
            self.updates.inspect_if_needed(&self.browsers);
        }
        if self.can_render() && !self.scene_busy && self.connected {
            let missing = self
                .tabs
                .current()
                .filter(|tab| !tab.is_local() && tab.scene.is_none())
                .map(|tab| tab.id.clone());
            if let Some(id) = missing {
                if self.scene_tried.insert(id.clone()) {
                    self.refresh_scene_for(&id);
                }
            }
        }
        if !self.rendered_active() {
            return;
        }
        let (want_width, _) = self.scene_viewport();
        let stale_width = self
            .tabs
            .current()
            .and_then(|tab| tab.scene.as_ref())
            .is_some_and(|scene| (scene.width - want_width as f32).abs() > 24.0);
        if stale_width || self.view_left_window() {
            self.refresh_scene();
        }
        if !self.native_active() {
            self.request_scene_images();
        }
        self.spawn_raster();
    }

    /// Whether the view has come near the edge of the part of a long page that
    /// the scene covers, so the next part must be read.
    fn view_left_window(&self) -> bool {
        let (Some(geom), Some(tab)) = (self.page_geom, self.tabs.current()) else {
            return false;
        };
        let Some(scene) = tab.scene.as_ref() else {
            return false;
        };
        let Some((top, bottom)) = scene.win else {
            return false;
        };
        let near = geom.vh * 0.5;
        (top > 0.0 && tab.view_y - near < top)
            || (bottom < scene.height - 1.0 && tab.view_y + geom.vh + near > bottom)
    }

    /// Whether pages are shown as the browser draws them, not painted by Rover.
    fn native_active(&self) -> bool {
        self.settings.browser.native_picture
            && !self.native_failed
            && self.capabilities.screenshots
            && !self.graphics.is_halfblocks()
    }

    /// Ask the browser for a picture of the band, or of the part of it that
    /// changed.
    fn send_capture(
        &mut self,
        scene: Arc<Scene>,
        tab: String,
        (top, height): (f32, f32),
        scale: f32,
        patch: Option<((f32, f32), paint::Band)>,
        cols: Option<(f32, f32)>,
    ) {
        let width = scene.width.max(1.0);
        let (region, pixel_width, band) = match patch {
            Some((span, band)) => {
                let (first, last) = paint::patch_rows(&band, span);
                let per_css = band.image.height() as f32 / band.height.max(1.0);
                let y0 = band.top + first as f32 / per_css;
                let h = (last - first) as f32 / per_css;
                let (x0, x1) = match cols {
                    Some((a, b)) if a.is_finite() && b.is_finite() => {
                        ((a - 2.0).clamp(0.0, width), (b + 2.0).clamp(0.0, width))
                    }
                    _ => (0.0, width),
                };
                let pixels = ((x1 - x0) * band.scale).round().max(1.0) as u32;
                (
                    [x0, y0, (x1 - x0).max(1.0), h.max(1.0)].map(f64::from),
                    pixels,
                    Some(band),
                )
            }
            None => {
                let top = top.max(0.0);
                let height = height.min((scene.height - top).max(1.0)).max(1.0);
                let scale = scale.clamp(0.25, 3.0).min(6000.0 / width.max(height));
                (
                    [0.0, top, width, height].map(f64::from),
                    (width * scale).round().max(1.0) as u32,
                    None,
                )
            }
        };
        self.capture = Some(CaptureJob {
            tab: tab.clone(),
            scene,
            region,
            band,
            #[cfg(debug_assertions)]
            started: Instant::now(),
        });
        self.raster_busy = true;
        self.raster_dirty = false;
        self.raster_full = false;
        self.raster_span = None;
        self.send(EngineCommand::Capture {
            tab,
            region,
            pixel_width,
        });
    }

    /// The browser's picture arrived: put it in the band off the main loop.
    fn on_captured(
        &mut self,
        tab: &str,
        region: [f64; 4],
        image: Result<Arc<image::DynamicImage>, String>,
    ) {
        let Some(job) = self.capture.take() else {
            return;
        };
        if job.tab != tab || job.region != region {
            // Not the picture that was asked for: ask again.
            self.capture = Some(job);
            return;
        }
        let image = match image {
            Ok(image) => image,
            Err(message) => {
                // Try again; after a few failures in a row Rover paints.
                self.raster_busy = false;
                self.native_errors = self.native_errors.saturating_add(1);
                if self.native_errors >= 3 {
                    self.native_failed = true;
                    self.status =
                        format!("Browser pictures failed ({message}). Rover paints pages.");
                }
                self.mark_full();
                return;
            }
        };
        self.native_errors = 0;
        #[cfg(debug_assertions)]
        crate::debug::log_line(&format!(
            "capture {:?} px {}x{} strip {}",
            job.started.elapsed(),
            image.width(),
            image.height(),
            job.band.is_some()
        ));
        let tx = self.raster_tx.clone();
        tokio::task::spawn_blocking(move || {
            let band = paint::compose_capture(job.band.as_ref(), region, &image);
            let _ = tx.send(RasterDone {
                tab: job.tab,
                scene: job.scene,
                result: Ok(band),
                grid: None,
            });
        });
    }

    fn spawn_raster(&mut self) {
        if self.raster_busy {
            return;
        }
        let Some(geom) = self.page_geom else {
            return;
        };
        let Some(tab) = self.tabs.current() else {
            return;
        };
        let Some(scene) = tab.scene.clone() else {
            return;
        };
        let covers = tab.band.as_ref().is_some_and(|band| {
            band.top <= tab.view_y + 0.5
                && (band.top + band.height >= tab.view_y + geom.vh - 0.5
                    || band.top + band.height >= scene.height - 0.5)
                && (band.scale - geom.scale).abs() < 0.06
        }) && (!self.graphics.is_halfblocks()
            || tab
                .grid
                .as_ref()
                .is_some_and(|grid| grid.width() == geom.area.width));
        if covers && !self.raster_dirty {
            return;
        }
        let patch = match (covers, self.raster_full, self.raster_span, tab.band.clone()) {
            (true, false, Some(span), Some(band)) => Some((span, band)),
            _ => None,
        };
        // The cells already built, so a patch redoes only the rows it touched.
        let old_grid = tab.grid.clone();
        let (top, height) = match &patch {
            Some((_, band)) => (band.top, band.height),
            None if self.graphics.is_halfblocks() || self.graphics.reuses_bands() => {
                // Whole cell rows, counted from the top of the page, so the
                // band's cells line up with the screen at every scroll step.
                let row = geom.vh / f32::from(geom.area.height.max(1));
                let top = ((tab.view_y - geom.vh).max(0.0) / row).floor() * row;
                (top, (geom.vh * 3.0 / row).ceil() * row)
            }
            None => ((tab.view_y - geom.vh).max(0.0), geom.vh * 3.0),
        };
        if self.native_active() {
            let id = tab.id.clone();
            let cols = self.raster_cols.take();
            self.send_capture(scene, id, (top, height), geom.scale, patch, cols);
            return;
        }
        let cells = self
            .graphics
            .is_halfblocks()
            .then(|| (geom.area.width, [scene.bg[0], scene.bg[1], scene.bg[2]]));
        let mut images = std::collections::HashMap::new();
        for item in &scene.items {
            if let crate::render::scene::Item::Image { rect, src, .. } = item {
                if rect.touches_span(top, top + height) {
                    if let Some(media::ImageSlot::Ready(image)) = self.images.get(src) {
                        images.insert(src.clone(), image.clone());
                    }
                }
            }
        }
        // Half blocks show the page's text as terminal characters, so the
        // pixels leave it out.
        let paint_scene = if self.graphics.is_halfblocks() {
            Arc::new(scene.without_text())
        } else {
            scene.clone()
        };
        let request = BandRequest {
            scene: paint_scene,
            images,
            top,
            height,
            scale: geom.scale,
            fonts: self.fonts.database(&scene, &paint::system_fonts()),
        };
        let id = tab.id.clone();
        let tx = self.raster_tx.clone();
        self.raster_busy = true;
        self.raster_dirty = false;
        self.raster_full = false;
        self.raster_span = None;
        let cols = self.raster_cols.take();
        #[cfg(debug_assertions)]
        let is_patch = patch.is_some();
        tokio::task::spawn_blocking(move || {
            #[cfg(debug_assertions)]
            let started = Instant::now();
            let rows = patch.as_ref().map(|(span, band)| {
                let (first, last) = paint::patch_rows(band, *span);
                let cell_h = u32::from(ui::graphics::HALFBLOCK_CELL.1);
                (
                    (first / cell_h) as u16,
                    last.div_ceil(cell_h).min(u32::from(u16::MAX)) as u16,
                )
            });
            let result = match patch {
                Some((span, band)) => paint::patch_band_cols(
                    &band,
                    &request.scene,
                    request.images,
                    span,
                    cols,
                    request.fonts,
                ),
                None => paint::paint_band(&request),
            };
            #[cfg(debug_assertions)]
            let painted = started.elapsed();
            let grid = match (&result, cells) {
                (Ok(band), Some((cols, bg))) => Some(Arc::new(match (&old_grid, rows) {
                    (Some(old), Some((from, to))) => old.patch(&band.image, cols, bg, from, to),
                    _ => ui::dots::Grid::band(&band.image, cols, bg),
                })),
                _ => None,
            };
            #[cfg(debug_assertions)]
            crate::debug::log_line(&format!(
                "raster paint {painted:?} grid {:?} patch {}",
                started.elapsed() - painted,
                is_patch
            ));
            let _ = tx.send(RasterDone {
                tab: id,
                scene,
                result,
                grid,
            });
        });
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
        self.save_session();
        if self.settings.privacy.clear_cookies_on_exit && self.connected {
            self.send(EngineCommand::ClearCookies);
            tokio::time::sleep(Duration::from_millis(400)).await;
        }
        self.send(EngineCommand::Shutdown);
        tokio::time::sleep(Duration::from_millis(200)).await;
        if self.settings.privacy.clear_cookies_on_exit {
            // Saved pictures can be as personal as cookies.
            let _ = cache::clear_directory(&self.store.cache_dir().join("resources"));
        }
    }

    fn new_tab(&mut self) {
        self.send(EngineCommand::NewTab { url: None });
    }

    fn reload_tab(&mut self) {
        self.with_tab(|id| EngineCommand::Reload { tab: id });
    }

    fn stop_tab(&mut self) {
        self.with_tab(|id| EngineCommand::Stop { tab: id });
    }
}

/// Where the rendered page sits in the terminal.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PageGeom {
    /// Terminal cells showing the page.
    pub area: ratatui::layout::Rect,
    /// Visible width in CSS pixels.
    pub vw: f32,
    /// Visible height in CSS pixels.
    pub vh: f32,
    /// Device pixels per CSS pixel.
    pub scale: f32,
}

struct RasterDone {
    tab: String,
    scene: Arc<Scene>,
    result: Result<Band, String>,
    grid: Option<Arc<ui::dots::Grid>>,
}

enum Wake {
    Terminal(Option<std::io::Result<Event>>),
    Engine(Option<EngineEvent>),
    Raster(Option<RasterDone>),
    Update(Option<crate::browser::update::board::UpdateMsg>),
    /// The terminal took the last frame.
    Idle,
    Tick,
    /// The terminal went away, or Rover was told to stop.
    Hangup,
}

/// Completes when the terminal hangs up or Rover is asked to terminate.
async fn hangup_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let (Ok(mut hup), Ok(mut term)) = (
            signal(SignalKind::hangup()),
            signal(SignalKind::terminate()),
        ) else {
            return std::future::pending().await;
        };
        tokio::select! {
            _ = hup.recv() => {}
            _ = term.recv() => {}
        }
    }
    #[cfg(windows)]
    {
        use tokio::signal::windows::{ctrl_close, ctrl_shutdown};
        let (Ok(mut close), Ok(mut shutdown)) = (ctrl_close(), ctrl_shutdown()) else {
            return std::future::pending().await;
        };
        tokio::select! {
            _ = close.recv() => {}
            _ = shutdown.recv() => {}
        }
    }
    #[cfg(not(any(unix, windows)))]
    std::future::pending::<()>().await;
}

async fn recv_engine(engine: &mut Option<EngineHandle>) -> Option<EngineEvent> {
    match engine.as_mut() {
        Some(engine) => engine.recv().await,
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
        Err(_)
            if crate::browser::update::system::copy_with_tool(
                crate::browser::update::Platform::current(),
                text,
            ) =>
        {
            Ok(())
        }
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

type Screen = Terminal<CrosstermBackend<crate::terminal::AsyncOut>>;

fn setup_terminal(
    idle: tokio::sync::mpsc::UnboundedSender<()>,
) -> io::Result<(Screen, crate::terminal::OutState)> {
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    if let Err(err) = execute!(stdout, EnterAlternateScreen, crossterm::cursor::Hide) {
        let _ = disable_raw_mode();
        return Err(err);
    }
    if crate::terminal::TerminalCaps::detect().mouse {
        let _ = execute!(stdout, EnableMouseCapture);
    }
    let _ = execute!(stdout, EnableBracketedPaste);
    let (out, state) = crate::terminal::AsyncOut::start(idle);
    Ok((Terminal::new(CrosstermBackend::new(out))?, state))
}

struct TerminalGuard;

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let _ = execute!(
            io::stdout(),
            LeaveAlternateScreen,
            DisableMouseCapture,
            DisableBracketedPaste,
            crossterm::cursor::Show
        );
    }
}

/// CSS size of the page's window for a terminal of `cols` x `rows` cells.
///
/// A terminal cell is about 8x16 CSS pixels on an ordinary screen, so a cell
/// twice that size means a high-density screen and the page is laid out at
/// half the pixel width, as a browser window would be. Without this a wide
/// terminal got a page laid out at a fixed 1440 pixels, stretched to fit.
pub fn layout_viewport(cols: u16, rows: u16, cell: (u16, u16)) -> (u32, u32) {
    let density = (f32::from(cell.1) / 16.0).clamp(1.0, 3.0);
    let css = |cells: u16, pixels: u16, low: f32, high: f32| {
        ((f32::from(cells) * f32::from(pixels) / density).round()).clamp(low, high) as u32
    };
    (
        css(cols, cell.0, 800.0, 2560.0),
        css(rows, cell.1, 600.0, 1600.0),
    )
}

/// Page zoom levels, in percent.
const ZOOM_STEPS: [u32; 6] = [75, 100, 125, 150, 200, 250];

/// Index of 100% in `ZOOM_STEPS`.
const DEFAULT_ZOOM: usize = 1;

/// CSS size of the page's window in the half-block renderer.
///
/// At 100% pages are laid out at a desktop browser width, not a fixed pixel
/// count per cell, so a page is not blown up on a wide terminal. Zooming in
/// narrows the layout, which gives every picture more cells. The height keeps
/// pixels square (a cell is twice as tall as wide).
fn halfblock_viewport(cols: u16, rows: u16, zoom: u32) -> (u32, u32) {
    let base = (u32::from(cols) * 4).clamp(1024, 2560);
    let width = (base * 100 / zoom.max(1)).max(320);
    let per_cell = f64::from(width) / f64::from(cols.max(1));
    let height = (f64::from(rows) * per_cell * 2.0).round() as u32;
    (width, height.clamp(240, 3200))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    #[test]
    fn halfblock_layout_uses_a_desktop_width_with_square_pixels() {
        assert_eq!(super::halfblock_viewport(200, 55, 100), (1024, 563));
        assert_eq!(super::halfblock_viewport(362, 95, 100).0, 1448);
        assert_eq!(super::halfblock_viewport(900, 50, 100).0, 2560);
        assert_eq!(super::halfblock_viewport(200, 55, 200).0, 512);
    }

    #[test]
    fn layout_follows_the_terminal_pixel_size_and_density() {
        // 8x16 cells: one CSS pixel per terminal pixel.
        assert_eq!(layout_viewport(160, 50, (8, 16)), (1280, 800));
        // Cells twice the size are a high-density screen: same layout, twice
        // the pixels, instead of a smaller page stretched to the window.
        assert_eq!(layout_viewport(160, 50, (16, 32)), (1280, 800));
        // A wide window is used, not capped at 1440.
        assert_eq!(layout_viewport(300, 60, (14, 28)).0, 2400);
        // Small terminals still get a desktop-width page.
        assert_eq!(layout_viewport(60, 20, (8, 16)), (800, 600));
    }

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

    fn scrolling_app(cols: u16, rows: u16) -> (App, Terminal<TestBackend>, std::path::PathBuf) {
        let root = std::env::temp_dir().join(format!("rover-scroll-{}", uuid::Uuid::new_v4()));
        let mut app = App::open(root.clone(), None, false).expect("app");
        app.graphics = crate::ui::graphics::Graphics::halfblocks();
        app.install_tab("t1".into(), "https://example.test/".into(), "Test".into());
        let scene = Scene::parse(
            r#"{"width":800,"height":100000,"bg":[255,255,255,255],"items":[
              {"t":"box","x":0,"y":0,"w":800,"h":600,"bg":[200,0,0,255]}],"hits":[]}"#,
        )
        .expect("scene");
        app.install_scene("t1".into(), scene);
        let mut terminal = Terminal::new(TestBackend::new(cols, rows)).expect("terminal");
        terminal
            .draw(|frame| ui::draw(frame, &mut app))
            .expect("draw");
        (app, terminal, root)
    }

    fn press(app: &mut App, code: crossterm::event::KeyCode, mods: crossterm::event::KeyModifiers) {
        app.on_terminal(crossterm::event::Event::Key(
            crossterm::event::KeyEvent::new(code, mods),
        ));
    }

    fn view_y(app: &App) -> f32 {
        app.tabs.current().expect("tab").view_y
    }

    fn viewport(app: &App) -> f32 {
        app.page_geom.expect("geometry").vh
    }

    #[test]
    fn page_keys_move_most_of_a_viewport() {
        use crossterm::event::{KeyCode, KeyModifiers};
        let (mut app, _terminal, root) = scrolling_app(100, 30);
        let step = viewport(&app) * 0.875;
        press(&mut app, KeyCode::PageDown, KeyModifiers::NONE);
        assert!((view_y(&app) - step).abs() < 0.5);
        press(&mut app, KeyCode::Char(' '), KeyModifiers::NONE);
        assert!((view_y(&app) - 2.0 * step).abs() < 0.5);
        press(&mut app, KeyCode::Char(' '), KeyModifiers::SHIFT);
        assert!((view_y(&app) - step).abs() < 0.5);
        press(&mut app, KeyCode::PageUp, KeyModifiers::NONE);
        assert!(view_y(&app).abs() < 0.5);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn page_keys_stop_at_both_ends() {
        use crossterm::event::{KeyCode, KeyModifiers};
        let (mut app, _terminal, root) = scrolling_app(100, 30);
        press(&mut app, KeyCode::PageUp, KeyModifiers::NONE);
        assert_eq!(view_y(&app), 0.0);
        for _ in 0..400 {
            press(&mut app, KeyCode::PageDown, KeyModifiers::NONE);
        }
        let max = 100000.0 - viewport(&app);
        assert!((view_y(&app) - max).abs() < 0.5);
        press(&mut app, KeyCode::PageDown, KeyModifiers::NONE);
        assert!((view_y(&app) - max).abs() < 0.5);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn page_step_follows_the_viewport_after_a_resize() {
        use crossterm::event::{KeyCode, KeyModifiers};
        let (mut app, mut terminal, root) = scrolling_app(100, 30);
        let small = viewport(&app);
        press(&mut app, KeyCode::PageDown, KeyModifiers::NONE);
        let first = view_y(&app);
        terminal.backend_mut().resize(100, 60);
        terminal
            .draw(|frame| ui::draw(frame, &mut app))
            .expect("draw");
        let large = viewport(&app);
        assert!(large > small * 1.5);
        press(&mut app, KeyCode::PageDown, KeyModifiers::NONE);
        assert!((view_y(&app) - first - large * 0.875).abs() < 0.5);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn line_scrolling_moves_one_row() {
        let (mut app, _terminal, root) = scrolling_app(100, 30);
        let row = app.css_per_row();
        app.scroll_lines(1);
        assert!((view_y(&app) - row).abs() < 0.01);
        app.scroll_lines(-1);
        assert!(view_y(&app).abs() < 0.01);
        app.scroll_lines(-1);
        assert_eq!(view_y(&app), 0.0);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn scrolling_makes_the_page_checked_soon_again() {
        use crossterm::event::{KeyCode, KeyModifiers};
        let (mut app, _terminal, root) = scrolling_app(100, 30);
        for _ in 0..6 {
            app.refresh.probed(Instant::now(), false, 0);
        }
        assert_eq!(app.refresh.probe_gap(), Duration::from_millis(500));
        press(&mut app, KeyCode::PageDown, KeyModifiers::NONE);
        assert_eq!(app.refresh.probe_gap(), Duration::from_millis(60));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_failed_probe_does_not_stop_later_probes() {
        let (mut app, _terminal, root) = scrolling_app(100, 30);
        app.probe_busy = true;
        app.on_engine(EngineEvent::Failed {
            message: "gone".into(),
        });
        assert!(!app.probe_busy);
        assert!(!app.scene_busy);
        let _ = std::fs::remove_dir_all(root);
    }

    fn native_app() -> (App, Terminal<TestBackend>, std::path::PathBuf) {
        let (mut app, mut terminal, root) = scrolling_app(100, 30);
        app.graphics = crate::ui::graphics::Graphics::kitty();
        app.capabilities = crate::browser::Capabilities::chromium();
        terminal
            .draw(|frame| ui::draw(frame, &mut app))
            .expect("draw");
        (app, terminal, root)
    }

    #[test]
    fn browser_pictures_are_used_only_where_they_can_be() {
        let (mut app, _terminal, root) = native_app();
        assert!(app.native_active());
        app.settings.browser.native_picture = false;
        assert!(!app.native_active());
        app.settings.browser.native_picture = true;
        app.capabilities = crate::browser::Capabilities::safari();
        assert!(!app.native_active(), "Safari cannot take pictures");
        app.capabilities = crate::browser::Capabilities::firefox();
        assert!(app.native_active());
        app.native_failed = true;
        assert!(!app.native_active());
        app.native_failed = false;
        app.graphics = crate::ui::graphics::Graphics::halfblocks();
        assert!(!app.native_active(), "half blocks keep Rover's painter");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_first_picture_asks_for_the_band_around_the_view() {
        let (mut app, _terminal, root) = native_app();
        app.after_draw();
        let job = app.capture.as_ref().expect("a picture was asked for");
        assert!(app.raster_busy);
        assert_eq!(job.region[0], 0.0);
        assert_eq!(job.region[1], 0.0);
        assert_eq!(job.region[2], 800.0);
        assert!(job.region[3] >= f64::from(viewport(&app)) * 2.9);
        assert!(job.band.is_none());
        // Nothing more is asked while that picture is on its way.
        let before = job.region;
        app.after_draw();
        assert_eq!(app.capture.as_ref().expect("job").region, before);
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn a_browser_picture_becomes_the_band_and_a_change_asks_for_a_strip() {
        let (mut app, _terminal, root) = native_app();
        app.after_draw();
        let region = app.capture.as_ref().expect("job").region;
        let scale = f64::from(app.page_geom.expect("geometry").scale);
        let (w, h) = (
            (region[2] * scale).round() as u32,
            (region[3] * scale).round() as u32,
        );
        let image = Arc::new(image::DynamicImage::new_rgb8(w, h));
        app.on_captured("t1", region, Ok(image));
        let done = app.raster_rx.recv().await.expect("band");
        app.install_raster(done);
        assert!(!app.raster_busy);
        let band = app
            .tabs
            .current()
            .and_then(|tab| tab.band.clone())
            .expect("band");
        assert_eq!(band.top, 0.0);
        assert!((f64::from(band.scale) - scale).abs() < 1e-2);
        // Part of the page changes: only that part is asked for.
        app.mark_area(100.0, 200.0, Some((50.0, 150.0)));
        app.after_draw();
        let strip = app.capture.as_ref().expect("strip job");
        assert!(strip.band.is_some());
        assert!(strip.region[1] <= 100.0 && strip.region[1] + strip.region[3] >= 200.0);
        assert!(strip.region[0] <= 50.0 && strip.region[0] + strip.region[2] >= 150.0);
        assert!(strip.region[2] < 800.0, "narrow change, narrow picture");
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn a_picture_for_an_old_page_is_dropped() {
        let (mut app, _terminal, root) = native_app();
        app.after_draw();
        let region = app.capture.as_ref().expect("job").region;
        let image = Arc::new(image::DynamicImage::new_rgb8(
            region[2] as u32,
            region[3] as u32,
        ));
        app.on_captured("t1", region, Ok(image));
        // A new page is read before the picture is installed.
        let scene = Scene::parse(
            r#"{"width":800,"height":100000,"bg":[255,255,255,255],"items":[],"hits":[]}"#,
        )
        .expect("scene");
        app.install_scene("t1".into(), scene);
        let done = app.raster_rx.recv().await.expect("band");
        app.install_raster(done);
        let tab = app.tabs.current().expect("tab");
        assert!(tab.band.is_none(), "the old picture was not installed");
        assert!(app.raster_dirty || app.raster_full);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_picture_for_another_tab_or_region_is_ignored() {
        let (mut app, _terminal, root) = native_app();
        app.after_draw();
        let region = app.capture.as_ref().expect("job").region;
        let image = Arc::new(image::DynamicImage::new_rgb8(10, 10));
        app.on_captured("other", region, Ok(image.clone()));
        app.on_captured("t1", [1.0, 2.0, 3.0, 4.0], Ok(image));
        assert!(app.capture.is_some());
        assert!(app.raster_busy);
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn repeated_failures_fall_back_to_rovers_painter_and_a_good_one_resets() {
        let (mut app, _terminal, root) = native_app();
        for round in 1..=3 {
            app.after_draw();
            let region = app.capture.as_ref().expect("job").region;
            app.on_captured("t1", region, Err("no picture".into()));
            assert!(!app.raster_busy);
            assert_eq!(app.native_failed, round == 3);
        }
        assert!(!app.native_active());
        assert!(app.status.contains("Rover paints"));
        let _ = std::fs::remove_dir_all(root);
        let (mut app, _terminal, root) = native_app();
        app.after_draw();
        let region = app.capture.as_ref().expect("job").region;
        app.on_captured("t1", region, Err("one failure".into()));
        assert_eq!(app.native_errors, 1);
        app.after_draw();
        let region = app.capture.as_ref().expect("job").region;
        app.on_captured(
            "t1",
            region,
            Ok(Arc::new(image::DynamicImage::new_rgb8(10, 10))),
        );
        assert_eq!(app.native_errors, 0);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_failed_command_or_closed_tab_frees_the_capture() {
        let (mut app, _terminal, root) = native_app();
        app.after_draw();
        assert!(app.capture.is_some());
        app.on_engine(EngineEvent::Failed {
            message: "gone".into(),
        });
        assert!(app.capture.is_none());
        assert!(!app.raster_busy);
        app.after_draw();
        assert!(app.capture.is_some());
        app.on_engine(EngineEvent::TabClosed { tab: "t1".into() });
        assert!(app.capture.is_none());
        assert!(!app.raster_busy);
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn rendered_page_is_painted_by_rover_into_the_terminal() {
        let root = std::env::temp_dir().join(format!("rover-render-{}", uuid::Uuid::new_v4()));
        let mut app = App::open(root.clone(), None, false).expect("app");
        app.graphics = crate::ui::graphics::Graphics::halfblocks();
        app.install_tab("t1".into(), "https://example.test/".into(), "Test".into());
        let scene = Scene::parse(
            r#"{"width":800,"height":1600,"bg":[255,255,255,255],"items":[
              {"t":"box","x":0,"y":0,"w":800,"h":600,"bg":[200,0,0,255]}],
              "hits":[{"x":10,"y":10,"w":100,"h":30,"id":"r1","href":"https://example.test/next","k":"link","label":"Next"}]}"#,
        )
        .expect("scene");
        app.install_scene("t1".into(), scene);
        let mut terminal = Terminal::new(TestBackend::new(100, 30)).expect("terminal");
        terminal
            .draw(|frame| ui::draw(frame, &mut app))
            .expect("draw");
        app.after_draw();
        let done = app.raster_rx.recv().await.expect("raster");
        app.install_raster(done);
        terminal
            .draw(|frame| ui::draw(frame, &mut app))
            .expect("draw");
        let geom = app.page_geom.expect("page placed");
        let cell = terminal
            .backend()
            .buffer()
            .cell((geom.area.x + 2, geom.area.y + 2))
            .expect("cell")
            .clone();
        assert_ne!(cell.bg, ratatui::style::Color::Reset);
        app.page_click(geom.area.x + 1, geom.area.y + 1, false);
        assert!(app.rendered_active());
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn an_unchanged_scene_does_not_repaint() {
        let root = std::env::temp_dir().join(format!("rover-render-{}", uuid::Uuid::new_v4()));
        let mut app = App::open(root.clone(), None, false).expect("app");
        app.install_tab("t1".into(), "https://example.test/".into(), "Test".into());
        let json = r#"{"width":800,"height":900,"rev":1,"bg":[255,255,255,255],"items":[
              {"t":"box","x":0,"y":0,"w":800,"h":100,"bg":[1,2,3,255]}]}"#;
        app.install_scene("t1".into(), Scene::parse(json).expect("scene"));
        app.raster_dirty = false;
        let same = json.replace(r#""rev":1"#, r#""rev":2"#);
        app.install_scene("t1".into(), Scene::parse(&same).expect("scene"));
        assert!(!app.raster_dirty, "same items keep the painted band");
        assert_eq!(
            app.tabs
                .current()
                .and_then(|t| t.scene.as_ref())
                .map(|s| s.rev),
            Some(2)
        );
        let changed = same.replace("[1,2,3,255]", "[9,9,9,255]");
        app.install_scene("t1".into(), Scene::parse(&changed).expect("scene"));
        assert!(app.raster_dirty);
        let _ = std::fs::remove_dir_all(root);
    }

    mod updates_screen {
        use super::*;
        use crate::browser::update::feed::FakeFeed;
        use crate::browser::update::product::FeedKind;
        use crate::browser::update::system::FakeSystem;
        use crate::browser::update::version::Version;
        use crate::browser::update::{Platform, board::UpdateBoard};
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        use std::sync::Arc;

        const CHROME: &str = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";

        fn record(id: &str, name: &str, family: BrowserFamily, exe: &str) -> BrowserRecord {
            BrowserRecord {
                id: id.into(),
                name: name.into(),
                family,
                executable: PathBuf::from(exe),
                profile_dir: None,
                extra_args: Vec::new(),
                source: BrowserSource::Discovered,
            }
        }

        fn app_with_browsers() -> (App, Arc<FakeFeed>, PathBuf) {
            let root = std::env::temp_dir().join(format!("rover-upd-{}", uuid::Uuid::new_v4()));
            let mut app = App::open(root.clone(), None, false).expect("app");
            app.browsers = vec![
                record(
                    "google-chrome",
                    "Google Chrome",
                    BrowserFamily::Chromium,
                    CHROME,
                ),
                record(
                    "safari",
                    "Safari",
                    BrowserFamily::Safari,
                    "/Applications/Safari.app/Contents/MacOS/Safari",
                ),
            ];
            app.browser_index = 0;
            let system = FakeSystem::default()
                .file("/opt/homebrew/Caskroom/google-chrome/130.0/x", "")
                .file(CHROME, "")
                .file(
                    "/Applications/Google Chrome.app/Contents/Info.plist",
                    "<key>CFBundleShortVersionString</key><string>130.0.6723.92</string>",
                );
            let feed = Arc::new(FakeFeed::new(vec![(
                FeedKind::Chrome,
                Ok(Version::parse("131.0.6778.86").expect("version")),
            )]));
            app.updates = UpdateBoard::with(
                Platform::MacOs,
                Arc::new(system),
                feed.clone() as Arc<dyn crate::browser::update::feed::Feed + Send + Sync>,
            );
            app.mode = Mode::Browsers;
            (app, feed, root)
        }

        async fn settle(app: &mut App, messages: usize) {
            for _ in 0..messages {
                let message = app.updates.rx.recv().await.expect("worker result");
                app.updates.apply(message, &app.browsers);
            }
        }

        fn screen(app: &mut App) -> String {
            let mut terminal = Terminal::new(TestBackend::new(170, 50)).expect("terminal");
            terminal.draw(|frame| ui::draw(frame, app)).expect("draw");
            let buffer = terminal.backend().buffer();
            let mut text = String::new();
            for y in 0..buffer.area().height {
                for x in 0..buffer.area().width {
                    if let Some(cell) = buffer.cell((x, y)) {
                        text.push_str(cell.symbol());
                    }
                }
                text.push('\n');
            }
            text
        }

        #[tokio::test]
        async fn screen_lists_versions_sources_and_unsupported_engines() {
            let (mut app, feed, root) = app_with_browsers();
            app.after_draw();
            settle(&mut app, 1).await;
            let text = screen(&mut app);
            assert!(text.contains("130.0.6723.92"), "{text}");
            assert!(text.contains("installed through Homebrew"), "{text}");
            assert!(
                text.contains("brew upgrade --cask --greedy google-chrome"),
                "{text}"
            );
            assert!(text.contains("Why --greedy"), "{text}");
            assert!(text.contains("Safari"), "unsupported engines stay listed");
            assert!(text.contains("cannot check"), "{text}");
            assert!(
                feed.asked.lock().expect("lock").is_empty(),
                "opening the screen contacts no one"
            );
            let _ = std::fs::remove_dir_all(root);
        }

        #[tokio::test]
        async fn checking_reports_an_update_and_names_the_servers() {
            let (mut app, feed, root) = app_with_browsers();
            app.apply(Action::BrowserCheckUpdates);
            assert!(
                app.status.contains("versionhistory.googleapis.com"),
                "{}",
                app.status
            );
            settle(&mut app, 2).await;
            let text = screen(&mut app);
            assert!(text.contains("update 131.0.6778.86 available"), "{text}");
            assert_eq!(feed.asked.lock().expect("lock").len(), 1);
            let _ = std::fs::remove_dir_all(root);
        }

        #[tokio::test]
        async fn private_session_blocks_the_check() {
            let (mut app, feed, root) = app_with_browsers();
            app.settings.privacy.private_session = true;
            app.apply(Action::BrowserCheckUpdates);
            assert!(app.status.contains("private session"), "{}", app.status);
            tokio::time::sleep(Duration::from_millis(50)).await;
            assert!(feed.asked.lock().expect("lock").is_empty());
            assert!(app.updates.rx.try_recv().is_err());
            let _ = std::fs::remove_dir_all(root);
        }

        #[tokio::test]
        async fn update_keys_map_to_actions_only_on_this_screen() {
            let (mut app, _feed, root) = app_with_browsers();
            let press = |ch| KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE);
            assert!(matches!(
                input::key_action(&app, press('c')),
                Some(Action::BrowserCheckUpdates)
            ));
            assert!(matches!(
                input::key_action(&app, press('y')),
                Some(Action::BrowserCopyUpdate)
            ));
            assert!(matches!(
                input::key_action(&app, press('u')),
                Some(Action::BrowserOpenUpdater)
            ));
            app.mode = Mode::Browse;
            assert!(!matches!(
                input::key_action(&app, press('c')),
                Some(Action::BrowserCheckUpdates)
            ));
            let _ = std::fs::remove_dir_all(root);
        }

        #[tokio::test]
        async fn copy_and_open_explain_themselves_when_there_is_nothing_to_do() {
            let (mut app, _feed, root) = app_with_browsers();
            app.apply(Action::BrowserCopyUpdate);
            assert!(app.status.contains("Still reading"), "{}", app.status);
            app.after_draw();
            settle(&mut app, 1).await;
            app.browser_index = 1;
            app.apply(Action::BrowserCopyUpdate);
            assert!(app.status.contains("No command"), "{}", app.status);
            app.apply(Action::BrowserOpenUpdater);
            assert!(app.status.contains("no update page"), "{}", app.status);
            let _ = std::fs::remove_dir_all(root);
        }
    }
}

/// The character index a word away from `cursor` in `text`: the start of the
/// word before it, or the end of the word after it.
fn word_edge(text: &str, cursor: usize, direction: i32) -> usize {
    let chars: Vec<char> = text.chars().collect();
    let word = |c: &char| c.is_alphanumeric();
    let mut at = cursor.min(chars.len());
    if direction < 0 {
        while at > 0 && !word(&chars[at - 1]) {
            at -= 1;
        }
        while at > 0 && word(&chars[at - 1]) {
            at -= 1;
        }
    } else {
        while at < chars.len() && !word(&chars[at]) {
            at += 1;
        }
        while at < chars.len() && word(&chars[at]) {
            at += 1;
        }
    }
    at
}

#[cfg(test)]
mod word_tests {
    use super::word_edge;

    #[test]
    fn words_are_skipped_whole() {
        let text = "open rover.dev now";
        assert_eq!(word_edge(text, 18, -1), 15);
        assert_eq!(word_edge(text, 15, -1), 11);
        assert_eq!(word_edge(text, 0, 1), 4);
        assert_eq!(word_edge(text, 4, 1), 10);
        assert_eq!(word_edge(text, 18, 1), 18);
        assert_eq!(word_edge("héllo wörld", 11, -1), 6);
    }
}
