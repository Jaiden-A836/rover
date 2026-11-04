//! Native window and platform webview.
//!
//! This module runs on the main thread. The terminal sends [`SurfaceCommand`]
//! values through the tao proxy and receives [`SurfaceEvent`] values back.

use super::{EngineInfo, NavHistory, NavMove, SurfaceCommand, SurfaceEvent, platform_engine};
use crate::app::Startup;
use crate::error::RoverError;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tao::dpi::{LogicalPosition, LogicalSize};
use tao::event::{Event, StartCause, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::window::{Window, WindowBuilder};
use wry::{PageLoadEvent, Rect, WebContext, WebView, WebViewBuilder};

struct Slot {
    view: WebView,
    history: NavHistory,
    title: String,
    pending: Option<NavMove>,
}

struct Host {
    tabs: HashMap<String, Slot>,
    active: Option<String>,
    context: Option<WebContext>,
    window: Window,
    data_dir: PathBuf,
    download_dir: PathBuf,
    incognito: bool,
    announced: bool,
    engine: EngineInfo,
    proxy: EventLoopProxy<SurfaceCommand>,
    events: std::sync::mpsc::Sender<SurfaceEvent>,
}

/// Start the terminal on a worker thread and own the webview window on this thread.
pub fn launch(startup: Startup) -> Result<(), RoverError> {
    init_platform()?;
    let dir = super::prepare(startup.data_dir.as_deref())?;
    let _ = std::fs::create_dir_all(dir.join("webview"));
    let mut builder = EventLoopBuilder::<SurfaceCommand>::with_user_event();
    let event_loop = builder.build();
    let window = WindowBuilder::new()
        .with_title("Rover")
        .with_inner_size(LogicalSize::new(1100.0, 800.0))
        .with_focused(false)
        .with_visible(false)
        .build(&event_loop)
        .map_err(|err| RoverError::Launch(err.to_string()))?;
    let proxy = event_loop.create_proxy();
    let (tx, rx) = std::sync::mpsc::channel();
    let ui_proxy = proxy.clone();
    let ui_dir = dir.clone();
    let ui_startup = startup;
    std::thread::Builder::new()
        .name("rover-ui".into())
        .spawn(move || {
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run_interface(ui_startup, ui_dir, ui_proxy.clone(), rx)
            }));
            match outcome {
                Ok(Err(err)) => {
                    eprintln!("rover: {err}");
                    let _ = ui_proxy.send_event(SurfaceCommand::Shutdown);
                }
                Err(payload) => {
                    eprintln!("rover: {}", panic_message(&payload));
                    let _ = ui_proxy.send_event(SurfaceCommand::Shutdown);
                }
                Ok(Ok(())) => {}
            }
        })
        .map_err(RoverError::Io)?;
    let mut host = Host {
        tabs: HashMap::new(),
        active: None,
        context: None,
        window,
        data_dir: dir.join("webview"),
        download_dir: dir.join("downloads"),
        incognito: false,
        announced: false,
        engine: platform_engine(),
        proxy,
        events: tx,
    };
    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        pump_gtk();
        match event {
            Event::NewEvents(StartCause::Init) if !host.announced => {
                host.announced = true;
                let engine = host.engine;
                let _ = host.events.send(SurfaceEvent::Ready {
                    name: engine.name.to_string(),
                    id: engine.id.to_string(),
                    detail: engine.requirement.to_string(),
                });
            }
            Event::UserEvent(SurfaceCommand::Shutdown) => {
                *control_flow = ControlFlow::Exit;
            }
            Event::UserEvent(command) => host.handle(command),
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                host.window.set_visible(false);
            }
            Event::WindowEvent {
                event: WindowEvent::Resized(_),
                ..
            } => host.layout_active(),
            _ => {}
        }
    });
}

fn run_interface(
    startup: Startup,
    dir: PathBuf,
    proxy: EventLoopProxy<SurfaceCommand>,
    rx: std::sync::mpsc::Receiver<SurfaceEvent>,
) -> Result<(), RoverError> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|err| RoverError::Launch(err.to_string()))?;
    runtime.block_on(async move {
        crate::app::init_log(&dir);
        let mut app = crate::app::App::open(dir, startup.browser.as_deref(), false)?;
        app.attach_surface(proxy, rx);
        app.run_tui().await
    })
}

fn panic_message(payload: &Box<dyn std::any::Any + Send>) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_string()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "the terminal thread panicked".to_string()
    }
}

impl Host {
    fn handle(&mut self, command: SurfaceCommand) {
        let result = match command {
            SurfaceCommand::Configure {
                download_dir,
                incognito,
            } => {
                self.download_dir = download_dir;
                self.incognito = incognito;
                let _ = std::fs::create_dir_all(&self.download_dir);
                Ok(())
            }
            SurfaceCommand::Open { id, url } => self.open_tab(id, url),
            SurfaceCommand::Navigate { id, url } => self.navigate(&id, &url),
            SurfaceCommand::Activate { id } => self.activate(&id),
            SurfaceCommand::Close { id } => {
                self.close(&id);
                Ok(())
            }
            SurfaceCommand::Back { id } => self.go(&id, true),
            SurfaceCommand::Forward { id } => self.go(&id, false),
            SurfaceCommand::Reload { id } => self.reload(&id),
            SurfaceCommand::Stop { id } => self.stop(&id),
            SurfaceCommand::SetVisible(visible) => {
                self.window.set_visible(visible);
                if visible {
                    self.layout_active();
                }
                Ok(())
            }
            SurfaceCommand::ClearData => self.clear_data(),
            SurfaceCommand::Loaded { id, finished, url } => {
                self.on_load(&id, finished, &url);
                Ok(())
            }
            SurfaceCommand::Title { id, title } => {
                self.on_title(&id, title);
                Ok(())
            }
            SurfaceCommand::Popup { url, .. } => {
                let _ = self.events.send(SurfaceEvent::Popup { url });
                Ok(())
            }
            SurfaceCommand::DownloadFinished { url, path, success } => {
                let filename = path
                    .as_ref()
                    .and_then(|path| path.file_name())
                    .and_then(|name| name.to_str())
                    .unwrap_or("download")
                    .to_string();
                let _ = self.events.send(SurfaceEvent::Download {
                    url,
                    filename,
                    path,
                    success,
                });
                Ok(())
            }
            SurfaceCommand::Shutdown => Ok(()),
        };
        if let Err(message) = result {
            let _ = self.events.send(SurfaceEvent::Failed { message });
        }
    }

    fn open_tab(&mut self, id: String, url: String) -> Result<(), String> {
        if !self.incognito && self.context.is_none() {
            let dir = self.data_dir.clone();
            self.context = Some(WebContext::new(Some(dir)));
        }
        let bounds = view_bounds(&self.window);
        let proxy = self.proxy.clone();
        let download_dir = self.download_dir.clone();
        let view = if self.incognito {
            assemble(
                WebViewBuilder::new().with_incognito(true),
                &self.window,
                &id,
                &url,
                bounds,
                &proxy,
                &download_dir,
            )?
        } else {
            let context = self
                .context
                .as_mut()
                .ok_or_else(|| "the webview profile is unavailable".to_string())?;
            assemble(
                WebViewBuilder::new_with_web_context(context),
                &self.window,
                &id,
                &url,
                bounds,
                &proxy,
                &download_dir,
            )?
        };
        self.hide_inactive(Some(&id));
        self.tabs.insert(
            id.clone(),
            Slot {
                view,
                history: NavHistory::start(url.clone()),
                title: String::new(),
                pending: Some(NavMove::Load),
            },
        );
        self.active = Some(id.clone());
        self.window.set_visible(true);
        self.layout_active();
        let _ = self.events.send(SurfaceEvent::Opened { id, url });
        Ok(())
    }

    fn navigate(&mut self, id: &str, url: &str) -> Result<(), String> {
        let slot = self
            .tabs
            .get_mut(id)
            .ok_or_else(|| "that tab has no page window".to_string())?;
        slot.history.note(NavMove::Load, url);
        slot.pending = Some(NavMove::Load);
        slot.view.load_url(url).map_err(|err| err.to_string())?;
        self.active = Some(id.to_string());
        self.window.set_visible(true);
        self.layout_active();
        Ok(())
    }

    fn activate(&mut self, id: &str) -> Result<(), String> {
        if !self.tabs.contains_key(id) {
            return Err("that tab has no page window".into());
        }
        self.active = Some(id.to_string());
        self.hide_inactive(Some(id));
        self.window.set_visible(true);
        self.layout_active();
        Ok(())
    }

    fn close(&mut self, id: &str) {
        self.tabs.remove(id);
        if self.active.as_deref() == Some(id) {
            self.active = None;
            self.window.set_visible(false);
        }
        let _ = self
            .events
            .send(SurfaceEvent::Closed { id: id.to_string() });
    }

    fn go(&mut self, id: &str, back: bool) -> Result<(), String> {
        let slot = self
            .tabs
            .get_mut(id)
            .ok_or_else(|| "that tab has no page window".to_string())?;
        let blocked = (back && !slot.history.can_back()) || (!back && !slot.history.can_forward());
        if blocked {
            return Ok(());
        }
        if back {
            slot.history.note(NavMove::Back, "");
            slot.pending = Some(NavMove::Back);
            slot.view.go_back().map_err(|err| err.to_string())?;
        } else {
            slot.history.note(NavMove::Forward, "");
            slot.pending = Some(NavMove::Forward);
            slot.view.go_forward().map_err(|err| err.to_string())?;
        }
        Ok(())
    }

    fn reload(&mut self, id: &str) -> Result<(), String> {
        let slot = self
            .tabs
            .get_mut(id)
            .ok_or_else(|| "that tab has no page window".to_string())?;
        slot.pending = Some(NavMove::Reload);
        slot.view.reload().map_err(|err| err.to_string())
    }

    fn stop(&mut self, id: &str) -> Result<(), String> {
        let slot = self
            .tabs
            .get_mut(id)
            .ok_or_else(|| "that tab has no page window".to_string())?;
        slot.view
            .evaluate_script("window.stop()")
            .map_err(|err| err.to_string())
    }

    fn clear_data(&mut self) -> Result<(), String> {
        for slot in self.tabs.values() {
            slot.view
                .clear_all_browsing_data()
                .map_err(|err| err.to_string())?;
        }
        Ok(())
    }

    fn on_load(&mut self, id: &str, finished: bool, url: &str) {
        let Some(slot) = self.tabs.get_mut(id) else {
            return;
        };
        if finished {
            match slot.pending.take() {
                Some(NavMove::Follow) | None => slot.history.note(NavMove::Follow, url),
                Some(_) => slot.history.commit(url),
            }
        }
        let title = slot.title.clone();
        let can_back = slot.history.can_back();
        let can_forward = slot.history.can_forward();
        if finished && !title.is_empty() && self.active.as_deref() == Some(id) {
            self.window.set_title(&format!("{title} — Rover"));
        }
        let _ = self.events.send(SurfaceEvent::Navigated {
            id: id.to_string(),
            url: url.to_string(),
            title,
            can_back,
            can_forward,
            loading: !finished,
        });
    }

    fn on_title(&mut self, id: &str, title: String) {
        let Some(slot) = self.tabs.get_mut(id) else {
            return;
        };
        slot.title = title.clone();
        if self.active.as_deref() == Some(id) && !title.is_empty() {
            self.window.set_title(&format!("{title} — Rover"));
        }
        let _ = self.events.send(SurfaceEvent::Title {
            id: id.to_string(),
            title,
        });
    }

    fn hide_inactive(&self, except: Option<&str>) {
        for (id, slot) in &self.tabs {
            let _ = slot.view.set_visible(except == Some(id.as_str()));
        }
    }

    fn layout_active(&self) {
        let Some(id) = &self.active else {
            return;
        };
        let Some(slot) = self.tabs.get(id) else {
            return;
        };
        let _ = slot.view.set_bounds(view_bounds(&self.window));
        let _ = slot.view.set_visible(true);
    }
}

fn assemble(
    builder: WebViewBuilder<'_>,
    window: &Window,
    id: &str,
    url: &str,
    bounds: Rect,
    proxy: &EventLoopProxy<SurfaceCommand>,
    download_dir: &Path,
) -> Result<WebView, String> {
    let tab_id = id.to_string();
    let dir = download_dir.to_path_buf();
    builder
        .with_bounds(bounds)
        .with_visible(true)
        .with_url(url)
        .with_clipboard(true)
        .with_navigation_handler(|next| !next.starts_with("javascript:"))
        .with_on_page_load_handler({
            let proxy = proxy.clone();
            let tab_id = tab_id.clone();
            move |event, loaded| {
                let finished = matches!(event, PageLoadEvent::Finished);
                let _ = proxy.send_event(SurfaceCommand::Loaded {
                    id: tab_id.clone(),
                    finished,
                    url: loaded,
                });
            }
        })
        .with_document_title_changed_handler({
            let proxy = proxy.clone();
            let tab_id = tab_id.clone();
            move |title| {
                let _ = proxy.send_event(SurfaceCommand::Title {
                    id: tab_id.clone(),
                    title,
                });
            }
        })
        .with_new_window_req_handler({
            let proxy = proxy.clone();
            let tab_id = tab_id.clone();
            move |target, _features| {
                let _ = proxy.send_event(SurfaceCommand::Popup {
                    id: tab_id.clone(),
                    url: target,
                });
                wry::NewWindowResponse::Deny
            }
        })
        .with_download_started_handler(move |source, destination| {
            *destination = unique_download(&dir, &source);
            true
        })
        .with_download_completed_handler({
            let proxy = proxy.clone();
            move |source, path, success| {
                let _ = proxy.send_event(SurfaceCommand::DownloadFinished {
                    url: source,
                    path,
                    success,
                });
            }
        })
        .build_as_child(window)
        .map_err(|err| err.to_string())
}

fn view_bounds(window: &Window) -> Rect {
    let size = window.inner_size().to_logical::<f64>(window.scale_factor());
    Rect {
        position: LogicalPosition::new(0.0, 0.0).into(),
        size: LogicalSize::new(size.width.max(1.0), size.height.max(1.0)).into(),
    }
}

fn unique_download(dir: &Path, url: &str) -> PathBuf {
    let name = download_name(url);
    let candidate = dir.join(&name);
    if !candidate.exists() {
        return candidate;
    }
    let stem = Path::new(&name)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("download");
    let extension = Path::new(&name)
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| format!(".{ext}"))
        .unwrap_or_default();
    for index in 1..1000 {
        let path = dir.join(format!("{stem}-{index}{extension}"));
        if !path.exists() {
            return path;
        }
    }
    dir.join(format!("{stem}-{}", uuid::Uuid::new_v4()))
}

fn download_name(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let mut name = path.rsplit('/').next().unwrap_or("download").to_string();
    name.retain(|ch| !matches!(ch, '/' | '\\' | '\0'));
    if name.is_empty() || name == "." || name == ".." {
        "download".into()
    } else {
        name
    }
}

fn init_platform() -> Result<(), RoverError> {
    #[cfg(target_os = "linux")]
    {
        gtk::init().map_err(|err| {
            RoverError::Launch(format!(
                "WebKitGTK could not start ({err}). Install WebKitGTK 4.1."
            ))
        })?;
    }
    Ok(())
}

fn pump_gtk() {
    #[cfg(target_os = "linux")]
    {
        let _ = gtk::main_iteration_do(false);
    }
}

/// Render a scripted image, then load `url`, and print both results.
///
/// The window loop exits the process when the check finishes.
pub fn probe(data_dir: PathBuf, url: &str) -> Result<(), RoverError> {
    init_platform()?;
    let engine = platform_engine();
    println!(
        "engine: {} ({}) — {}",
        engine.name, engine.id, engine.requirement
    );
    let mut builder = EventLoopBuilder::<String>::with_user_event();
    let event_loop = builder.build();
    let window = WindowBuilder::new()
        .with_title("Rover surface check")
        .with_inner_size(LogicalSize::new(900.0, 700.0))
        .with_visible(true)
        .build(&event_loop)
        .map_err(|err| RoverError::Launch(err.to_string()))?;
    let proxy = event_loop.create_proxy();
    let mut context = WebContext::new(Some(data_dir));
    let webview = WebViewBuilder::new_with_web_context(&mut context)
        .with_html(PROBE_HTML)
        .with_document_title_changed_handler({
            let proxy = proxy.clone();
            move |title| {
                let _ = proxy.send_event(title);
            }
        })
        .build(&window)
        .map_err(|err| RoverError::Launch(err.to_string()))?;
    let target = url.to_string();
    let started = Instant::now();
    let limit = Duration::from_secs(25);
    let mut saw_script = false;
    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::WaitUntil(started + limit);
        pump_gtk();
        let _profile = &context;
        if started.elapsed() > limit {
            eprintln!("rover: surface check timed out");
            *control_flow = ControlFlow::ExitWithCode(1);
            return;
        }
        if let Event::UserEvent(title) = event {
            if !saw_script && title.starts_with("rover-js-ok") {
                saw_script = true;
                println!("javascript: {title}");
                if let Err(err) = webview.load_url(&target) {
                    eprintln!("rover: navigation failed: {err}");
                    *control_flow = ControlFlow::ExitWithCode(1);
                }
                return;
            }
            if saw_script && !title.is_empty() && !title.starts_with("rover-js-ok") {
                let current = webview.url().unwrap_or_default();
                println!("page: {title}");
                println!("url: {current}");
                *control_flow = ControlFlow::Exit;
            }
        }
    });
}

const PROBE_HTML: &str = r#"<!DOCTYPE html>
<html>
<head><title>loading</title></head>
<body>
<p>Rover surface probe</p>
<script>
const image = new Image();
image.onload = () => {
  document.title = "rover-js-ok " + image.naturalWidth + "x" + image.naturalHeight;
};
image.onerror = () => { document.title = "rover-js-fail"; };
image.src = "data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7";
</script>
</body>
</html>"#;
