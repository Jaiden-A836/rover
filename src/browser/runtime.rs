//! Background browser session.
//!
//! Commands are queued so the terminal loop never waits on a page load.

use crate::browser::capabilities::Capabilities;
use crate::browser::factory;
use crate::browser::types::{BrowserRecord, LaunchRequest, PageState};
use crate::content::PageContent;
use crate::downloads::DownloadUpdate;
use crate::error::RoverError;
use crate::interaction::{InputEvent, Interaction};
use crate::media;
use crate::resource_cache::{Kind, ResourceCache};
use image::DynamicImage;
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use uuid::Uuid;

/// Work for the browser task.
#[derive(Debug)]
pub enum EngineCommand {
    /// Replace the current browser.
    Launch {
        /// Browser to start.
        browser: BrowserRecord,
        /// Launch configuration.
        request: LaunchRequest,
    },
    /// Open a tab and optionally navigate.
    NewTab {
        /// URL, when the tab should leave `about:blank`.
        url: Option<String>,
    },
    /// Close a Rover tab.
    CloseTab {
        /// Rover tab id.
        tab: String,
    },
    /// Activate a tab.
    Activate {
        /// Rover tab id.
        tab: String,
    },
    /// Navigate a tab.
    Navigate {
        /// Rover tab id.
        tab: String,
        /// Destination URL.
        url: String,
    },
    /// Go back.
    Back {
        /// Rover tab id.
        tab: String,
    },
    /// Go forward.
    Forward {
        /// Rover tab id.
        tab: String,
    },
    /// Reload.
    Reload {
        /// Rover tab id.
        tab: String,
    },
    /// Stop loading.
    Stop {
        /// Rover tab id.
        tab: String,
    },
    /// Interact with the page.
    Interact {
        /// Rover tab id.
        tab: String,
        /// Action.
        action: Interaction,
    },
    /// Send a key press, text or click to the page as the user would.
    Input {
        /// Rover tab id.
        tab: String,
        /// What happened.
        event: InputEvent,
    },
    /// Read the page again without navigating, so typed text shows in the
    /// text view.
    Refresh {
        /// Rover tab id.
        tab: String,
    },
    /// Scroll the browser window and refresh the extraction.
    Scroll {
        /// Rover tab id.
        tab: String,
        /// Pixel delta.
        delta_y: i32,
    },
    /// Ask whether the page changed since its last scene.
    Probe {
        /// Rover tab id.
        tab: String,
        /// Where Rover's view is on the page. The browser page is scrolled to
        /// match, so content that loads on scroll (comments, lazy pictures)
        /// loads as it would in a normal window.
        view_y: f32,
    },
    /// Control the page's video and audio, and read where they are.
    Media {
        /// Rover tab id.
        tab: String,
        /// Rover's id for the element, or `None` for the page's main media.
        id: Option<String>,
        /// What to do.
        action: crate::playback::MediaAction,
        /// Width of the picture to return, 0 for none.
        frame: u32,
    },
    /// Take a picture of a part of the page as the browser draws it.
    Capture {
        /// Rover tab id.
        tab: String,
        /// The part, in page pixels: x, y, width, height.
        region: [f64; 4],
        /// Width of the picture in device pixels.
        pixel_width: u32,
    },
    /// Read the page layout for Rover's renderer.
    Scene {
        /// Rover tab id.
        tab: String,
        /// Layout width in CSS pixels.
        width: u32,
        /// Layout height in CSS pixels.
        height: u32,
        /// Where Rover is looking, so a long page is read around the view.
        view_y: f32,
    },
    /// Load images referenced by the current page.
    FetchImages {
        /// Rover tab id.
        tab: String,
        /// Element id and cache key, in document order.
        images: Vec<(String, String)>,
    },
    /// Load style sheets and font files the page's text needs.
    FetchFonts {
        /// Rover tab id.
        tab: String,
        /// Style sheets the page script could not read.
        sheets: Vec<String>,
        /// Font files, as written in `@font-face`.
        fonts: Vec<String>,
    },
    /// Keep fetched pictures, style sheets and fonts in this folder, or stop
    /// keeping them when `None`.
    SetResourceCache {
        /// Folder to use.
        dir: Option<PathBuf>,
    },
    /// Update the download directory.
    SetDownloadDir {
        /// Directory.
        path: PathBuf,
    },
    /// Clear cookies if the adapter supports it.
    ClearCookies,
    /// Check that the process is still alive.
    Health,
    /// Shut the browser down.
    Shutdown,
}

/// Result delivered back to the interface.
#[derive(Debug)]
pub enum EngineEvent {
    /// The browser is ready.
    Ready {
        /// Adapter capabilities.
        capabilities: Capabilities,
        /// Display name.
        browser_name: String,
        /// Version reported by the browser.
        version: String,
    },
    /// A command failed.
    Failed {
        /// User-facing message.
        message: String,
    },
    /// A tab was created.
    TabOpened {
        /// Rover tab id.
        tab: String,
        /// URL.
        url: String,
        /// Title.
        title: String,
    },
    /// A tab was closed in the browser.
    TabClosed {
        /// Rover tab id.
        tab: String,
    },
    /// A page was read.
    Page {
        /// Rover tab id.
        tab: String,
        /// Navigation state.
        state: PageState,
        /// Extracted content.
        content: PageContent,
    },
    /// Where the keyboard focus is after input.
    Typing {
        /// Rover tab id.
        tab: String,
        /// What has the focus.
        outcome: crate::interaction::InputOutcome,
    },
    /// How much the page has changed, and how long it has been quiet.
    Probe {
        /// Rover tab id.
        tab: String,
        /// Change counter.
        rev: u64,
        /// Milliseconds since the last change.
        quiet: u64,
        /// Some video or audio is playing.
        media: bool,
    },
    /// Where the page's media is, and its current picture.
    Media {
        /// Rover tab id.
        tab: String,
        /// The report, or why there is none.
        report: Result<crate::playback::MediaReport, String>,
        /// The picture, decoded.
        image: Option<Arc<DynamicImage>>,
        /// The user asked for this, as opposed to a routine look.
        asked: bool,
    },
    /// A picture of part of the page.
    Captured {
        /// Rover tab id.
        tab: String,
        /// The part that was asked for.
        region: [f64; 4],
        /// The picture, or why there is none.
        image: Result<Arc<DynamicImage>, String>,
    },
    /// The page layout for Rover's renderer.
    Scene {
        /// Rover tab id.
        tab: String,
        /// Parsed layout.
        scene: Box<crate::render::scene::Scene>,
    },
    /// Pixels for one extracted image.
    ImageReady {
        /// Cache key from the extracted page.
        src: String,
        /// Decoded bitmap.
        image: Option<Arc<DynamicImage>>,
        /// Why pixels are unavailable.
        error: Option<String>,
    },
    /// A style sheet fetched for its `@font-face` rules.
    SheetReady {
        /// Address of the sheet.
        url: String,
        /// Its text, when it could be read.
        css: Option<String>,
    },
    /// A font file fetched for a page, decoded to plain TrueType or OpenType.
    FontReady {
        /// Address of the file.
        url: String,
        /// The decoded font, when it could be read.
        data: Option<Vec<u8>>,
    },
    /// Download progress.
    Download {
        /// Update.
        update: DownloadUpdate,
    },
    /// Cookies were cleared.
    CookiesCleared,
    /// The browser process or socket is gone.
    Disconnected,
    /// The task is stopping.
    Stopped,
}

/// Handle used by the interface.
pub struct EngineHandle {
    tx: mpsc::UnboundedSender<EngineCommand>,
    rx: mpsc::UnboundedReceiver<EngineEvent>,
    task: JoinHandle<()>,
}

impl EngineHandle {
    /// Start the browser task.
    pub fn spawn() -> Self {
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let (evt_tx, evt_rx) = mpsc::unbounded_channel();
        let task = tokio::spawn(run(cmd_rx, evt_tx));
        Self {
            tx: cmd_tx,
            rx: evt_rx,
            task,
        }
    }

    /// Queue a command. A closed browser task drops the command.
    pub fn send(&self, command: EngineCommand) {
        let _ = self.tx.send(command);
    }

    /// Next event.
    pub async fn recv(&mut self) -> Option<EngineEvent> {
        self.rx.recv().await
    }
}

impl Drop for EngineHandle {
    fn drop(&mut self) {
        let _ = self.tx.send(EngineCommand::Shutdown);
        self.task.abort();
    }
}

async fn run(
    mut commands: mpsc::UnboundedReceiver<EngineCommand>,
    events: mpsc::UnboundedSender<EngineEvent>,
) {
    let mut adapter: Option<Box<dyn crate::browser::adapter::BrowserAdapter>> = None;
    let mut tabs: HashMap<String, String> = HashMap::new();
    let mut queue: VecDeque<EngineCommand> = VecDeque::new();
    let mut cache: Option<Arc<ResourceCache>> = None;
    loop {
        if queue.is_empty() {
            match commands.recv().await {
                Some(command) => queue.push_back(command),
                None => break,
            }
        }
        while let Ok(command) = commands.try_recv() {
            queue.push_back(command);
        }
        // Pages, clicks and scenes go before downloads of pictures and fonts.
        let index = queue.iter().position(|c| !is_bulk(c)).unwrap_or(0);
        let Some(command) = queue.remove(index) else {
            continue;
        };
        if let Some(tab) = navigating(&command) {
            // Downloads queued for the page being left are no longer wanted.
            let (dropped, kept): (Vec<_>, Vec<_>) = queue
                .drain(..)
                .partition(|c| is_bulk(c) && bulk_tab(c) == Some(tab));
            queue.extend(kept);
            for command in dropped {
                if let EngineCommand::FetchImages { images, .. } = command {
                    for (_, src) in images {
                        let _ = events.send(EngineEvent::ImageReady {
                            src,
                            image: None,
                            error: Some("the page changed before this picture loaded".into()),
                        });
                    }
                }
            }
        }
        match command {
            EngineCommand::Shutdown => {
                if let Some(mut adapter) = adapter.take() {
                    let _ = adapter.disconnect().await;
                }
                let _ = events.send(EngineEvent::Stopped);
                break;
            }
            EngineCommand::Launch { browser, request } => {
                if let Some(mut old) = adapter.take() {
                    let _ = old.disconnect().await;
                }
                tabs.clear();
                match factory::launch(&browser, request).await {
                    Ok(launched) => {
                        let capabilities = launched.adapter.capabilities().clone();
                        adapter = Some(launched.adapter);
                        let _ = events.send(EngineEvent::Ready {
                            capabilities,
                            browser_name: browser.name,
                            version: launched.info.version,
                        });
                    }
                    Err(err) => {
                        let _ = events.send(EngineEvent::Failed {
                            message: err.to_string(),
                        });
                    }
                }
            }
            EngineCommand::Health => {
                let alive = match adapter.as_mut() {
                    Some(adapter) => adapter.is_running().await,
                    None => false,
                };
                if adapter.is_some() && !alive {
                    adapter = None;
                    tabs.clear();
                    let _ = events.send(EngineEvent::Disconnected);
                }
            }
            EngineCommand::SetResourceCache { dir } => {
                cache = dir.map(|dir| Arc::new(ResourceCache::new(dir, CACHE_BYTES)));
            }
            other => {
                let Some(adapter) = adapter.as_mut() else {
                    let _ = events.send(EngineEvent::Failed {
                        message: "No browser is connected.".into(),
                    });
                    continue;
                };
                if let Err(err) =
                    dispatch(adapter.as_mut(), &mut tabs, other, &events, cache.as_ref()).await
                {
                    if err.is_disconnected() {
                        let _ = events.send(EngineEvent::Disconnected);
                    } else {
                        let _ = events.send(EngineEvent::Failed {
                            message: err.to_string(),
                        });
                    }
                }
                if let Ok(updates) = adapter.poll_downloads().await {
                    for update in updates {
                        let _ = events.send(EngineEvent::Download { update });
                    }
                }
            }
        }
    }
}

fn is_bulk(command: &EngineCommand) -> bool {
    matches!(
        command,
        EngineCommand::FetchImages { .. } | EngineCommand::FetchFonts { .. }
    )
}

fn bulk_tab(command: &EngineCommand) -> Option<&str> {
    match command {
        EngineCommand::FetchImages { tab, .. } | EngineCommand::FetchFonts { tab, .. } => Some(tab),
        _ => None,
    }
}

fn navigating(command: &EngineCommand) -> Option<&str> {
    match command {
        EngineCommand::Navigate { tab, .. }
        | EngineCommand::Back { tab }
        | EngineCommand::Forward { tab }
        | EngineCommand::Reload { tab }
        | EngineCommand::CloseTab { tab } => Some(tab),
        _ => None,
    }
}

async fn dispatch(
    adapter: &mut dyn crate::browser::adapter::BrowserAdapter,
    tabs: &mut HashMap<String, String>,
    command: EngineCommand,
    events: &mpsc::UnboundedSender<EngineEvent>,
    cache: Option<&Arc<ResourceCache>>,
) -> Result<(), RoverError> {
    match command {
        EngineCommand::NewTab { url } => {
            let info = adapter.create_tab(url.as_deref()).await?;
            let tab = Uuid::new_v4().to_string();
            tabs.insert(tab.clone(), info.target_id.clone());
            let _ = events.send(EngineEvent::TabOpened {
                tab: tab.clone(),
                url: info.url.clone(),
                title: info.title.clone(),
            });
            if url.is_some() {
                publish_loading_page(adapter, &info.target_id, &tab, events).await?;
            }
        }
        EngineCommand::CloseTab { tab } => {
            if let Some(target) = tabs.remove(&tab) {
                adapter.close_tab(&target).await?;
            }
            let _ = events.send(EngineEvent::TabClosed { tab });
        }
        EngineCommand::Activate { tab } => {
            if let Some(target) = tabs.get(&tab) {
                adapter.activate_tab(target).await?;
            }
        }
        EngineCommand::Navigate { tab, url } => {
            let target = target_of(tabs, &tab)?;
            adapter.open_url(&target, &url).await?;
            publish_loading_page(adapter, &target, &tab, events).await?;
        }
        EngineCommand::Back { tab } => {
            let target = target_of(tabs, &tab)?;
            adapter.back(&target).await?;
            publish_loading_page(adapter, &target, &tab, events).await?;
        }
        EngineCommand::Forward { tab } => {
            let target = target_of(tabs, &tab)?;
            adapter.forward(&target).await?;
            publish_loading_page(adapter, &target, &tab, events).await?;
        }
        EngineCommand::Reload { tab } => {
            let target = target_of(tabs, &tab)?;
            adapter.reload(&target).await?;
            publish_loading_page(adapter, &target, &tab, events).await?;
        }
        EngineCommand::Stop { tab } => {
            if let Some(target) = tabs.get(&tab) {
                adapter.stop(target).await?;
            }
        }
        EngineCommand::Interact { tab, action } => {
            let target = target_of(tabs, &tab)?;
            adapter.interact(&target, &action).await?;
            publish_page(adapter, &target, &tab, events).await?;
        }
        EngineCommand::Input { tab, event } => {
            let target = target_of(tabs, &tab)?;
            let outcome = adapter.input(&target, &event).await?;
            if event.may_move_focus() {
                let _ = events.send(EngineEvent::Typing {
                    tab: tab.clone(),
                    outcome,
                });
            }
            if event.may_navigate() {
                publish_page(adapter, &target, &tab, events).await?;
            }
        }
        EngineCommand::Refresh { tab } => {
            let target = target_of(tabs, &tab)?;
            publish_page(adapter, &target, &tab, events).await?;
        }
        EngineCommand::Scroll { tab, delta_y } => {
            let target = target_of(tabs, &tab)?;
            adapter.scroll(&target, delta_y).await?;
            publish_page(adapter, &target, &tab, events).await?;
        }
        EngineCommand::Probe { tab, view_y } => {
            let target = target_of(tabs, &tab)?;
            // Best effort: a browser that cannot run page scripts keeps its place.
            let _ = adapter
                .page_script(
                    &target,
                    &format!(
                        "(function(){{var y={};if(Math.abs((window.scrollY||0)-y)>1)window.scrollTo(0,y);return \"1\";}})()",
                        view_y.max(0.0).round()
                    ),
                    false,
                )
                .await;
            let text = adapter.page_probe(&target).await?;
            let value: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
            let _ = events.send(EngineEvent::Probe {
                tab,
                rev: value
                    .get("rev")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0),
                quiet: value
                    .get("quiet")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0),
                media: value
                    .get("media")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false),
            });
        }
        EngineCommand::Media {
            tab,
            id,
            action,
            frame,
        } => {
            // A failed poll is reported as data, never as a browser error.
            let target = target_of(tabs, &tab)?;
            let script = crate::playback::media_script(id.as_deref(), action, frame)?;
            let report = adapter
                .page_script(
                    &target,
                    &script,
                    action != crate::playback::MediaAction::Poll,
                )
                .await
                .and_then(|text| crate::playback::MediaReport::parse(&text));
            let (report, image) = match report {
                Ok(mut report) => {
                    let mut image = report
                        .frame
                        .take()
                        .and_then(|url| crate::media::decode_data_url(&url).ok())
                        .map(Arc::new);
                    #[cfg(debug_assertions)]
                    if image.is_none() && report.tainted {
                        crate::debug::log_line(&format!("tainted video, rect {:?}", report.rect));
                    }
                    if image.is_none() && frame > 0 && report.playing() {
                        if let Some(region) = report.rect.filter(|r| r[2] >= 4.0 && r[3] >= 4.0) {
                            // The page does not let script read the picture:
                            // take it from the browser's own screen instead.
                            let shot = adapter
                                .capture_region(
                                    &target,
                                    region,
                                    frame.min(region[2].ceil() as u32),
                                    70,
                                )
                                .await;
                            #[cfg(debug_assertions)]
                            if let Err(err) = &shot {
                                crate::debug::log_line(&format!("video capture failed: {err}"));
                            }
                            #[cfg(debug_assertions)]
                            if let Ok(bytes) = &shot {
                                crate::debug::log_line(&format!(
                                    "video capture {} bytes, decode {:?}",
                                    bytes.len(),
                                    crate::media::decode(bytes).map(|i| (i.width(), i.height()))
                                ));
                            }
                            image = shot
                                .ok()
                                .and_then(|bytes| crate::media::decode(&bytes).ok())
                                .map(Arc::new);
                            if image.is_some() {
                                report.tainted = false;
                            }
                        }
                    }
                    (Ok(report), image)
                }
                Err(err) => (Err(err.to_string()), None),
            };
            let _ = events.send(EngineEvent::Media {
                tab,
                report,
                image,
                asked: action != crate::playback::MediaAction::Poll,
            });
        }
        EngineCommand::Capture {
            tab,
            region,
            pixel_width,
        } => {
            let target = target_of(tabs, &tab)?;
            let bytes = adapter
                .capture_region(&target, region, pixel_width, 90)
                .await
                .map_err(|err| err.to_string());
            // Decoding a tall picture takes a while: keep it off this task.
            let image = match bytes {
                Ok(bytes) => tokio::task::spawn_blocking(move || {
                    image::load_from_memory(&bytes)
                        .map(Arc::new)
                        .map_err(|err| format!("the picture was not readable: {err}"))
                })
                .await
                .unwrap_or_else(|_| Err("the picture could not be read".into())),
                Err(message) => Err(message),
            };
            let _ = events.send(EngineEvent::Captured { tab, region, image });
        }
        EngineCommand::Scene {
            tab,
            width,
            height,
            view_y,
        } => {
            let target = target_of(tabs, &tab)?;
            let _ = adapter
                .page_script(
                    &target,
                    &format!(
                        "(function(){{var y={};if(Math.abs((window.scrollY||0)-y)>1)window.scrollTo(0,y);return \"1\";}})()",
                        view_y.max(0.0).round()
                    ),
                    false,
                )
                .await;
            #[cfg(debug_assertions)]
            let began = std::time::Instant::now();
            let text = adapter.page_scene(&target, width, height).await?;
            #[cfg(debug_assertions)]
            let fetched = began.elapsed();
            let mut scene = crate::render::scene::Scene::parse(&text)?;
            #[cfg(debug_assertions)]
            crate::debug::log_line(&format!(
                "scene fetch {fetched:?} parse {:?} bytes {}",
                began.elapsed() - fetched,
                text.len()
            ));
            let mut loaded = std::collections::HashMap::new();
            for (index, src, _, _) in scene.frames().into_iter().take(4) {
                let inner = adapter.frame_scene(&target, &src).await.ok().flatten();
                if let Some(inner) =
                    inner.and_then(|text| crate::render::scene::Scene::parse(&text).ok())
                {
                    loaded.insert(index, inner);
                }
            }
            scene.embed_frames(loaded);
            let _ = events.send(EngineEvent::Scene {
                tab,
                scene: Box::new(scene),
            });
        }
        EngineCommand::FetchImages { tab, images } => {
            let target = target_of(tabs, &tab)?;
            let kinds = vec![Kind::Image; images.len()];
            let (hits, misses) = split_cached(cache, images, &kinds).await;
            let mut ready = hits;
            for group in misses.chunks(PARALLEL_READS) {
                let results = adapter.read_images(&target, group.to_vec()).await;
                remember(cache, &results);
                ready.extend(results);
                send_images(&mut ready, events).await;
            }
            send_images(&mut ready, events).await;
        }
        EngineCommand::FetchFonts { tab, sheets, fonts } => {
            let target = target_of(tabs, &tab)?;
            let jobs: Vec<(String, String)> = sheets
                .iter()
                .chain(fonts.iter())
                .map(|url| (String::new(), url.clone()))
                .collect();
            let kinds: Vec<Kind> = sheets
                .iter()
                .map(|_| Kind::Sheet)
                .chain(fonts.iter().map(|_| Kind::Font))
                .collect();
            let (mut found, misses) = split_cached(cache, jobs, &kinds).await;
            for group in misses.chunks(PARALLEL_READS) {
                let results = adapter.read_images(&target, group.to_vec()).await;
                remember(cache, &results);
                found.extend(results);
            }
            let mut by_url: HashMap<String, Result<Vec<u8>, RoverError>> =
                found.into_iter().collect();
            for url in sheets {
                let css = by_url
                    .remove(&url)
                    .and_then(Result::ok)
                    .map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
                let _ = events.send(EngineEvent::SheetReady { url, css });
            }
            let converted = futures_util::future::join_all(fonts.into_iter().map(|url| {
                let bytes = by_url.remove(&url).and_then(Result::ok);
                async move {
                    let data = match bytes {
                        Some(bytes) => tokio::task::spawn_blocking(move || {
                            crate::render::fonts::to_sfnt(&bytes)
                        })
                        .await
                        .ok()
                        .flatten(),
                        None => None,
                    };
                    EngineEvent::FontReady { url, data }
                }
            }))
            .await;
            for event in converted {
                let _ = events.send(event);
            }
        }
        EngineCommand::SetDownloadDir { path } => {
            if adapter.capabilities().downloads {
                adapter.set_download_dir(&path).await?;
            }
        }
        EngineCommand::ClearCookies => {
            if adapter.capabilities().cookies {
                adapter.clear_cookies().await?;
                let _ = events.send(EngineEvent::CookiesCleared);
            } else {
                return Err(RoverError::Unsupported("clear cookies"));
            }
        }
        EngineCommand::Launch { .. }
        | EngineCommand::SetResourceCache { .. }
        | EngineCommand::Health
        | EngineCommand::Shutdown => {}
    }
    Ok(())
}

/// Reads in flight at once. More than this only queues inside the browser.
const PARALLEL_READS: usize = 8;
/// Most disk the resource cache may use.
const CACHE_BYTES: u64 = 256 * 1024 * 1024;

type Fetched = Vec<(String, Result<Vec<u8>, RoverError>)>;

/// Split `jobs` into those the disk cache already holds and those it does not.
async fn split_cached(
    cache: Option<&Arc<ResourceCache>>,
    jobs: Vec<(String, String)>,
    kinds: &[Kind],
) -> (Fetched, Vec<(String, String)>) {
    let Some(cache) = cache else {
        return (Vec::new(), jobs);
    };
    let cache = Arc::clone(cache);
    let kinds = kinds.to_vec();
    let all = jobs.clone();
    let looked = tokio::task::spawn_blocking(move || {
        all.iter()
            .zip(kinds)
            .map(|((_, url), kind)| cache.get(url, kind))
            .collect::<Vec<_>>()
    })
    .await
    .unwrap_or_default();
    let mut hits = Vec::new();
    let mut misses = Vec::new();
    for (index, job) in jobs.into_iter().enumerate() {
        match looked.get(index).cloned().flatten() {
            Some(bytes) => hits.push((job.1, Ok(bytes))),
            None => misses.push(job),
        }
    }
    (hits, misses)
}

/// Save what was fetched, without making the caller wait for the disk.
fn remember(cache: Option<&Arc<ResourceCache>>, results: &[(String, Result<Vec<u8>, RoverError>)]) {
    let Some(cache) = cache else {
        return;
    };
    let saved: Vec<(String, Vec<u8>)> = results
        .iter()
        .filter_map(|(url, result)| Some((url.clone(), result.as_ref().ok()?.clone())))
        .collect();
    if saved.is_empty() {
        return;
    }
    let cache = Arc::clone(cache);
    tokio::task::spawn_blocking(move || {
        for (url, bytes) in saved {
            cache.put(&url, &bytes);
        }
    });
}

/// Decode what is ready, in parallel, and report each picture.
async fn send_images(ready: &mut Fetched, events: &mpsc::UnboundedSender<EngineEvent>) {
    let batch = std::mem::take(ready);
    let decoded =
        futures_util::future::join_all(batch.into_iter().map(|(src, result)| async move {
            match result {
                Ok(bytes) => decode_ready(src, bytes).await,
                Err(err) => EngineEvent::ImageReady {
                    src,
                    image: None,
                    error: Some(err.to_string()),
                },
            }
        }))
        .await;
    for event in decoded {
        let _ = events.send(event);
    }
}

async fn decode_ready(src: String, bytes: Vec<u8>) -> EngineEvent {
    let decoded = tokio::task::spawn_blocking(move || media::decode(&bytes)).await;
    match decoded {
        Ok(Ok(image)) => EngineEvent::ImageReady {
            src,
            image: Some(Arc::new(image)),
            error: None,
        },
        Ok(Err(err)) => EngineEvent::ImageReady {
            src,
            image: None,
            error: Some(err),
        },
        Err(_) => EngineEvent::ImageReady {
            src,
            image: None,
            error: Some("image decoding stopped".into()),
        },
    }
}

/// Publish a page as soon as it can be read, then once more if it finishes
/// loading shortly after, so late content shows without holding the first view.
async fn publish_loading_page(
    adapter: &mut dyn crate::browser::adapter::BrowserAdapter,
    target: &str,
    tab: &str,
    events: &mpsc::UnboundedSender<EngineEvent>,
) -> Result<(), RoverError> {
    publish_page(adapter, target, tab, events).await?;
    if adapter.settle(target, Duration::from_millis(1500)).await {
        publish_page(adapter, target, tab, events).await?;
    }
    Ok(())
}

async fn publish_page(
    adapter: &mut dyn crate::browser::adapter::BrowserAdapter,
    target: &str,
    tab: &str,
    events: &mpsc::UnboundedSender<EngineEvent>,
) -> Result<(), RoverError> {
    let state = adapter.page_state(target).await?;
    let content = adapter.page_content(target).await?;
    let _ = events.send(EngineEvent::Page {
        tab: tab.to_string(),
        state,
        content,
    });
    Ok(())
}

fn target_of(tabs: &HashMap<String, String>, tab: &str) -> Result<String, RoverError> {
    tabs.get(tab)
        .cloned()
        .ok_or_else(|| RoverError::Connection("that tab is not attached to the browser".into()))
}
