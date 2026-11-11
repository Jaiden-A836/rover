//! Place the webview over the terminal's content cells.
//!
//! A terminal cell grid cannot parent a native webview. Rover keeps one
//! borderless surface and moves it to the browsing rectangle. The engine is
//! unchanged: this module only decides where that surface is shown.

use std::io::{self, IsTerminal, Read, Write};
use std::time::{Duration, Instant};

/// Screen rectangle in logical points, origin at the top left.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Span {
    /// Left edge.
    pub x: f64,
    /// Top edge.
    pub y: f64,
    /// Width.
    pub width: f64,
    /// Height.
    pub height: f64,
}

/// One terminal cell rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cells {
    /// Column.
    pub x: u16,
    /// Row.
    pub y: u16,
    /// Width in columns.
    pub width: u16,
    /// Height in rows.
    pub height: u16,
}

/// Pixel geometry reported by the terminal.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Reports {
    /// Top-left of the text grid, when the terminal reported it.
    pub text_origin: Option<(f64, f64)>,
    /// Text grid size in pixels, width then height.
    pub text_size: Option<(f64, f64)>,
    /// Cell size in pixels, width then height.
    pub cell: Option<(f64, f64)>,
}

/// What the terminal wants the surface to cover.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DockTarget {
    /// Whether the browsing area should show the page.
    pub show: bool,
    /// Terminal columns.
    pub cols: u16,
    /// Terminal rows.
    pub rows: u16,
    /// Content cells inside the terminal.
    pub cells: Cells,
    /// Latest terminal reports.
    pub reports: Reports,
}

/// Cell grid in logical points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grid {
    /// Left of column 0.
    pub origin_x: f64,
    /// Top of row 0.
    pub origin_y: f64,
    /// Cell width.
    pub cell_width: f64,
    /// Cell height.
    pub cell_height: f64,
}

/// A window Rover can align to, and the process that owns it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OwnedWindow {
    /// Owner process.
    pub pid: i32,
    /// Window bounds.
    pub frame: Span,
}

/// Map `cells` through `grid`.
pub fn map_cells(grid: &Grid, cells: Cells) -> Span {
    Span {
        x: grid.origin_x + f64::from(cells.x) * grid.cell_width,
        y: grid.origin_y + f64::from(cells.y) * grid.cell_height,
        width: f64::from(cells.width) * grid.cell_width,
        height: f64::from(cells.height) * grid.cell_height,
    }
}

/// Keep the page inside `window` and clear of the terminal's own chrome.
///
/// Rover's tabs, address bar, and status row stay clickable even when the
/// text-grid origin is a few pixels high.
pub fn contain_page(mut frame: Span, window: Span, grid: &Grid, rows: u16) -> Span {
    // Rows 0–2 are the tabs, address bar, and bookmarks. The last row is status.
    let pad = 5.0;
    let min_y = grid.origin_y + 3.0 * grid.cell_height + pad;
    let status_top = grid.origin_y + f64::from(rows.saturating_sub(1)) * grid.cell_height;
    let max_bottom = status_top.min(window.y + window.height) - pad;
    if frame.y < min_y {
        frame.height -= min_y - frame.y;
        frame.y = min_y;
    }
    if frame.y + frame.height > max_bottom {
        frame.height = max_bottom - frame.y;
    }
    if frame.x < window.x {
        frame.width -= window.x - frame.x;
        frame.x = window.x;
    }
    let max_right = window.x + window.width;
    if frame.x + frame.width > max_right {
        frame.width = max_right - frame.x;
    }
    frame.width = frame.width.max(1.0);
    frame.height = frame.height.max(1.0);
    frame
}

/// Choose the text-grid origin from a terminal report and a host window.
///
/// Returns none when the only available window is too large to be the
/// terminal grid. That happens inside an editor pane that does not report
/// its own screen position.
pub fn grid_for(reports: &Reports, cols: u16, rows: u16, window: Option<Span>) -> Option<Grid> {
    if cols < 2 || rows < 2 {
        return None;
    }
    let (mut reports, scale) = scaled(reports, window, cols);
    if scale > 1.0 {
        reports.text_origin = reports.text_origin.map(|origin| {
            let scaled = (origin.0 / scale, origin.1 / scale);
            match window {
                Some(window)
                    if point_distance(scaled, window) + 8.0 < point_distance(origin, window) =>
                {
                    scaled
                }
                _ => origin,
            }
        });
    }
    let cell = reports
        .cell
        .filter(|(width, height)| sane_cell(*width, *height));
    if let Some(window) = window {
        if let Some(seated) = seat_grid(window, cols, rows, cell) {
            if let Some((x, y)) = reports.text_origin {
                // Use a reported origin only when it does not pull the page up
                // over the address bar and bookmarks.
                if y + 2.0 >= seated.origin_y {
                    return Some(Grid {
                        origin_x: x,
                        origin_y: y,
                        cell_width: seated.cell_width,
                        cell_height: seated.cell_height,
                    });
                }
            }
            return Some(seated);
        }
    }
    let (Some((x, y)), Some((width, height))) = (reports.text_origin, cell) else {
        return None;
    };
    Some(Grid {
        origin_x: x,
        origin_y: y,
        cell_width: width,
        cell_height: height,
    })
}

/// Put the cell grid on the bottom of the window, under the title bar.
///
/// The spare height is the title bar and toolbar. Shrinking the cell to fill
/// that spare makes three rows shorter than the tabs, address bar, and
/// bookmarks, so the page covers them.
fn seat_grid(window: Span, cols: u16, rows: u16, cell: Option<(f64, f64)>) -> Option<Grid> {
    let cols_f = f64::from(cols);
    let rows_f = f64::from(rows);
    let (mut cell_width, mut cell_height) = cell.unwrap_or((
        window.width / cols_f,
        (window.height - title_inset()).max(1.0) / rows_f,
    ));
    // A missed retina scale makes the reported grid about twice the window.
    if cell_width * cols_f > window.width * 1.5 {
        cell_width = window.width / cols_f;
    }
    if cell_height * rows_f > window.height * 1.5 {
        cell_height = (window.height - title_inset()).max(1.0) / rows_f;
    }
    if !sane_cell(cell_width, cell_height) {
        return None;
    }
    let text_width = cell_width * cols_f;
    let text_height = cell_height * rows_f;
    let extra_w = window.width - text_width;
    let extra_h = window.height - text_height;
    // A few pixels of overlap is rounding. A much larger window is an editor.
    if extra_w < -16.0 || extra_h < -16.0 || extra_w > 180.0 || extra_h > 220.0 {
        return None;
    }
    Some(Grid {
        origin_x: window.x + extra_w.max(0.0) / 2.0,
        origin_y: window.y + extra_h.max(0.0),
        cell_width,
        cell_height,
    })
}

/// Read xterm window reports once. Empty when stdout is not a terminal.
pub fn probe_reports() -> Reports {
    if !io::stdout().is_terminal() {
        return Reports::default();
    }
    let mut out = io::stdout();
    if out.write_all(b"\x1b[13;2t\x1b[14t\x1b[16t").is_err() || out.flush().is_err() {
        return tty_size();
    }
    let bytes = read_reply(Duration::from_millis(280));
    let mut reports = parse_reports(&bytes);
    if reports.text_size.is_none() {
        reports.text_size = tty_size().text_size;
    }
    if reports.cell.is_none() {
        reports.cell = console_cell();
    }
    reports
}

/// Parse CSI 3, CSI 4, and CSI 6 window replies.
pub fn parse_reports(bytes: &[u8]) -> Reports {
    let mut reports = Reports::default();
    let mut index = 0;
    while index + 1 < bytes.len() {
        if bytes[index] == 0x1b && bytes[index + 1] == b'[' {
            index += 2;
            let start = index;
            while index < bytes.len() && bytes[index] != b't' && bytes[index] != 0x1b {
                index += 1;
            }
            if bytes.get(index) == Some(&b't') {
                apply_report(&mut reports, &bytes[start..index]);
                index += 1;
                continue;
            }
        }
        index += 1;
    }
    reports
}

/// Process ids from the parent up to init.
pub fn ancestor_pids() -> Vec<i32> {
    use std::sync::OnceLock;
    static PIDS: OnceLock<Vec<i32>> = OnceLock::new();
    PIDS.get_or_init(collect_ancestors).clone()
}

fn collect_ancestors() -> Vec<i32> {
    let mut pids = Vec::new();
    let mut pid = parent_pid(std::process::id() as i32);
    for _ in 0..12 {
        let Some(next) = pid else {
            break;
        };
        if next <= 1 || pids.contains(&next) {
            break;
        }
        pids.push(next);
        pid = parent_pid(next);
    }
    pids
}

/// The host window that best matches this terminal grid.
///
/// `prefer` is the process that owned the terminal window last time. The
/// frontmost app is included because Terminal.app is not always a parent:
/// `login` is root, and a normal process cannot read that parent link.
pub fn terminal_window(
    cols: u16,
    rows: u16,
    cell: Option<(f64, f64)>,
    prefer: Option<i32>,
) -> Option<OwnedWindow> {
    if let Some(pid) = prefer {
        if let Some(window) = choose_window(&windows_for(&[pid]), cols, rows, cell) {
            return Some(window);
        }
    }
    if let Some(window) = choose_window(&windows_for(&ancestor_pids()), cols, rows, cell) {
        return Some(window);
    }
    let front = front_pid().filter(|pid| *pid > 1 && *pid != std::process::id() as i32);
    front.and_then(|pid| choose_window(&windows_for(&[pid]), cols, rows, cell))
}

/// Whether the page should stay on screen.
///
/// `terminal` is the process that owns the terminal window.
pub fn foreground_allows(terminal: Option<i32>) -> bool {
    match front_pid() {
        None => true,
        Some(pid) if pid == std::process::id() as i32 => true,
        Some(pid) if terminal == Some(pid) => true,
        Some(pid) => ancestor_pids().contains(&pid),
    }
}

/// Bring the terminal application forward so later keys reach Rover's TUI.
pub fn activate_terminal() {
    let ancestors = ancestor_pids();
    let pid = windows_for(&ancestors)
        .first()
        .map(|window| window.pid)
        .or_else(|| ancestors.first().copied());
    if let Some(pid) = pid {
        activate_pid(pid);
    }
}

fn apply_report(reports: &mut Reports, body: &[u8]) {
    let text = String::from_utf8_lossy(body);
    let mut parts = text.split(';');
    let Some(code) = parts.next() else {
        return;
    };
    let numbers: Vec<f64> = parts.filter_map(|part| part.parse().ok()).collect();
    match (code, numbers.as_slice()) {
        ("3", [x, y, ..]) => reports.text_origin = Some((*x, *y)),
        ("4", [height, width, ..]) => reports.text_size = Some((*width, *height)),
        ("6", [height, width, ..]) => reports.cell = Some((*width, *height)),
        _ => {}
    }
}

fn scaled(reports: &Reports, window: Option<Span>, cols: u16) -> (Reports, f64) {
    let scale = pixel_scale(reports, window, cols);
    if scale <= 1.0 {
        return (*reports, 1.0);
    }
    let cell = reports
        .cell
        .map(|(width, height)| (width / scale, height / scale));
    let text_size = reports
        .text_size
        .map(|(width, height)| (width / scale, height / scale));
    (
        Reports {
            cell,
            text_size,
            text_origin: reports.text_origin,
        },
        scale,
    )
}

fn pixel_scale(reports: &Reports, window: Option<Span>, cols: u16) -> f64 {
    let Some(window) = window else {
        return 1.0;
    };
    if window.width < 80.0 {
        return 1.0;
    }
    let painted = reports
        .cell
        .map(|(width, _)| width * f64::from(cols))
        .or_else(|| reports.text_size.map(|(width, _)| width));
    match painted {
        Some(painted) if painted > window.width * 1.45 => {
            (painted / window.width).round().clamp(2.0, 4.0)
        }
        _ => 1.0,
    }
}

fn point_distance(origin: (f64, f64), window: Span) -> f64 {
    (origin.0 - window.x).abs() + (origin.1 - window.y).abs()
}

fn title_inset() -> f64 {
    #[cfg(target_os = "macos")]
    {
        28.0
    }
    #[cfg(not(target_os = "macos"))]
    {
        0.0
    }
}

fn sane_cell(width: f64, height: f64) -> bool {
    (4.0..=22.0).contains(&width) && (8.0..=40.0).contains(&height)
}

fn read_reply(limit: Duration) -> Vec<u8> {
    let mut bytes = Vec::new();
    let started = Instant::now();
    while started.elapsed() < limit {
        if !stdin_ready(20) {
            if !bytes.is_empty() {
                break;
            }
            continue;
        }
        let mut buf = [0; 128];
        match io::stdin().read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(count) => bytes.extend_from_slice(&buf[..count]),
        }
    }
    bytes
}

fn tty_size() -> Reports {
    Reports {
        text_size: tty_pixels(),
        ..Reports::default()
    }
}

fn choose_window(
    windows: &[OwnedWindow],
    cols: u16,
    rows: u16,
    cell: Option<(f64, f64)>,
) -> Option<OwnedWindow> {
    let mut best: Option<(f64, OwnedWindow)> = None;
    for window in windows {
        if window.frame.width < 200.0 || window.frame.height < 100.0 {
            continue;
        }
        let score = match cell {
            Some((width, height)) => {
                let text_w = width * f64::from(cols);
                let text_h = height * f64::from(rows);
                if window.frame.width + 48.0 < text_w || window.frame.height + 48.0 < text_h {
                    continue;
                }
                (window.frame.width - text_w).abs() + (window.frame.height - text_h).abs()
            }
            None => {
                let width = window.frame.width / f64::from(cols.max(1));
                let height = window.frame.height / f64::from(rows.max(1));
                if !sane_cell(width, height) {
                    continue;
                }
                0.0
            }
        };
        if best.as_ref().is_none_or(|(current, _)| score < *current) {
            best = Some((score, *window));
        }
    }
    best.map(|(_, window)| window)
}

#[cfg(unix)]
fn stdin_ready(timeout_ms: i32) -> bool {
    let mut fds = [libc::pollfd {
        fd: 0,
        events: libc::POLLIN,
        revents: 0,
    }];
    unsafe { libc::poll(fds.as_mut_ptr(), 1, timeout_ms) > 0 }
}

#[cfg(unix)]
fn tty_pixels() -> Option<(f64, f64)> {
    let mut size = libc::winsize {
        ws_row: 0,
        ws_col: 0,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    let ok = unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut size) } == 0;
    if !ok || size.ws_xpixel == 0 || size.ws_ypixel == 0 {
        return None;
    }
    Some((f64::from(size.ws_xpixel), f64::from(size.ws_ypixel)))
}

#[cfg(not(unix))]
fn stdin_ready(timeout_ms: i32) -> bool {
    let _ = timeout_ms;
    false
}

#[cfg(not(unix))]
fn tty_pixels() -> Option<(f64, f64)> {
    None
}

#[cfg(all(unix, not(target_os = "macos")))]
fn parent_pid(pid: i32) -> Option<i32> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let rest = text.rsplit_once(')')?.1;
    rest.split_whitespace().nth(1)?.parse().ok()
}

#[cfg(all(unix, not(target_os = "macos")))]
fn windows_for(_pids: &[i32]) -> Vec<OwnedWindow> {
    Vec::new()
}

#[cfg(all(unix, not(target_os = "macos")))]
fn front_pid() -> Option<i32> {
    None
}

#[cfg(all(unix, not(target_os = "macos")))]
fn console_cell() -> Option<(f64, f64)> {
    None
}

#[cfg(all(unix, not(target_os = "macos")))]
fn activate_pid(_pid: i32) {}

#[cfg(target_os = "macos")]
fn parent_pid(pid: i32) -> Option<i32> {
    #[repr(C)]
    struct Info {
        flags: u32,
        status: u32,
        xstatus: u32,
        pid: u32,
        ppid: u32,
        rest: [u8; 1024],
    }
    let mut info = std::mem::MaybeUninit::<Info>::zeroed();
    let wrote = unsafe {
        proc_pidinfo(
            pid,
            3,
            0,
            info.as_mut_ptr().cast(),
            std::mem::size_of::<Info>() as i32,
        )
    };
    if wrote >= 20 {
        let info = unsafe { info.assume_init() };
        let parent = info.ppid as i32;
        if parent > 1 {
            return Some(parent);
        }
    }
    // `login` runs as root. proc_pidinfo on it fails, which used to hide
    // Terminal.app, the process that actually owns the window.
    let output = std::process::Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "ppid="])
        .output()
        .ok()?;
    let parent = String::from_utf8(output.stdout).ok()?.trim().parse().ok()?;
    (parent > 1).then_some(parent)
}

#[cfg(target_os = "macos")]
fn console_cell() -> Option<(f64, f64)> {
    None
}

#[cfg(target_os = "macos")]
fn windows_for(pids: &[i32]) -> Vec<OwnedWindow> {
    use core_foundation::array::{CFArray, CFArrayRef};
    use core_foundation::base::TCFType;
    use core_foundation::dictionary::CFDictionary;
    use core_graphics::window::{
        CGWindowListCopyWindowInfo, kCGWindowBounds, kCGWindowLayer,
        kCGWindowListExcludeDesktopElements, kCGWindowListOptionOnScreenOnly, kCGWindowOwnerPID,
    };

    let raw = unsafe {
        CGWindowListCopyWindowInfo(
            kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements,
            0,
        )
    };
    if raw.is_null() {
        return Vec::new();
    }
    let array: CFArray = unsafe { CFArray::wrap_under_create_rule(raw as CFArrayRef) };
    let mut windows = Vec::new();
    for item in array.iter() {
        let dict: CFDictionary = unsafe { CFDictionary::wrap_under_get_rule(*item as _) };
        let layer = dict_f64(&dict, unsafe { cf_key(kCGWindowLayer) });
        if layer.is_some_and(|layer| layer.round() as i32 != 0) {
            continue;
        }
        let Some(pid) = dict_f64(&dict, unsafe { cf_key(kCGWindowOwnerPID) }) else {
            continue;
        };
        let pid = pid.round() as i32;
        if !pids.contains(&pid) {
            continue;
        }
        let Some(frame) = window_frame(&dict, unsafe { cf_key(kCGWindowBounds) }) else {
            continue;
        };
        windows.push(OwnedWindow { pid, frame });
    }
    windows
}

#[cfg(target_os = "macos")]
fn window_frame(
    dict: &core_foundation::dictionary::CFDictionary,
    key: core_foundation::string::CFString,
) -> Option<Span> {
    use core_foundation::base::TCFType;
    use core_foundation::dictionary::CFDictionary;
    use std::ffi::c_void;

    let value = unsafe {
        core_foundation::dictionary::CFDictionaryGetValue(
            dict.as_concrete_TypeRef(),
            key.as_concrete_TypeRef() as *const c_void,
        )
    };
    if value.is_null() {
        return None;
    }
    let bounds: CFDictionary = unsafe { CFDictionary::wrap_under_get_rule(value as _) };
    let x = dict_f64(&bounds, core_foundation::string::CFString::new("X"))?;
    let y = dict_f64(&bounds, core_foundation::string::CFString::new("Y"))?;
    let width = dict_f64(&bounds, core_foundation::string::CFString::new("Width"))?;
    let height = dict_f64(&bounds, core_foundation::string::CFString::new("Height"))?;
    (width > 1.0 && height > 1.0).then_some(Span {
        x,
        y,
        width,
        height,
    })
}

#[cfg(target_os = "macos")]
fn dict_f64(
    dict: &core_foundation::dictionary::CFDictionary,
    key: core_foundation::string::CFString,
) -> Option<f64> {
    use core_foundation::base::TCFType;
    use core_foundation::number::CFNumber;
    use std::ffi::c_void;

    let value = unsafe {
        core_foundation::dictionary::CFDictionaryGetValue(
            dict.as_concrete_TypeRef(),
            key.as_concrete_TypeRef() as *const c_void,
        )
    };
    if value.is_null() {
        return None;
    }
    let number = unsafe { CFNumber::wrap_under_get_rule(value as _) };
    number
        .to_f64()
        .or_else(|| number.to_i64().map(|value| value as f64))
}

#[cfg(target_os = "macos")]
unsafe fn cf_key(key: core_foundation::string::CFStringRef) -> core_foundation::string::CFString {
    use core_foundation::base::TCFType;
    unsafe { core_foundation::string::CFString::wrap_under_get_rule(key) }
}

#[cfg(target_os = "macos")]
fn front_pid() -> Option<i32> {
    let workspace = objc2_app_kit::NSWorkspace::sharedWorkspace();
    workspace
        .frontmostApplication()
        .map(|app| app.processIdentifier())
}

#[cfg(target_os = "macos")]
fn activate_pid(pid: i32) {
    use objc2_app_kit::{NSApplicationActivationOptions, NSRunningApplication};
    let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(pid) else {
        return;
    };
    #[allow(deprecated)]
    let options = NSApplicationActivationOptions::ActivateAllWindows
        | NSApplicationActivationOptions::ActivateIgnoringOtherApps;
    let _ = app.activateWithOptions(options);
}

#[cfg(target_os = "macos")]
#[link(name = "proc")]
unsafe extern "C" {
    fn proc_pidinfo(
        pid: i32,
        flavor: i32,
        arg: u64,
        buffer: *mut std::ffi::c_void,
        size: i32,
    ) -> i32;
}

#[cfg(windows)]
fn parent_pid(pid: i32) -> Option<i32> {
    use std::ffi::c_void;
    #[repr(C)]
    struct Info {
        reserved1: *mut c_void,
        peb: *mut c_void,
        reserved2_0: *mut c_void,
        reserved2_1: *mut c_void,
        pid: usize,
        parent: usize,
    }
    let handle = unsafe { OpenProcess(0x1000, 0, pid as u32) };
    if handle.is_null() {
        return None;
    }
    let mut info = std::mem::MaybeUninit::<Info>::uninit();
    let mut written = 0u32;
    let status = unsafe {
        NtQueryInformationProcess(
            handle,
            0,
            info.as_mut_ptr().cast(),
            std::mem::size_of::<Info>() as u32,
            &mut written,
        )
    };
    unsafe { CloseHandle(handle) };
    if status != 0 {
        return None;
    }
    let parent = unsafe { info.assume_init().parent } as i32;
    (parent > 0).then_some(parent)
}

#[cfg(windows)]
fn console_cell() -> Option<(f64, f64)> {
    #[repr(C)]
    struct Coord {
        x: i16,
        y: i16,
    }
    #[repr(C)]
    struct Font {
        index: u32,
        size: Coord,
    }
    let handle = unsafe { GetStdHandle(-11i32 as u32) };
    let mut font = Font {
        index: 0,
        size: Coord { x: 0, y: 0 },
    };
    let ok = unsafe { GetCurrentConsoleFont(handle, 0, (&mut font as *mut Font).cast()) } != 0;
    if !ok || font.size.x <= 0 || font.size.y <= 0 {
        return None;
    }
    Some((f64::from(font.size.x), f64::from(font.size.y)))
}

#[cfg(windows)]
fn windows_for(pids: &[i32]) -> Vec<OwnedWindow> {
    let hwnd = unsafe { GetConsoleWindow() };
    if hwnd.is_null() || unsafe { IsWindowVisible(hwnd) } == 0 {
        return Vec::new();
    }
    #[repr(C)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }
    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }
    let mut rect = Rect {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    if unsafe { GetClientRect(hwnd, (&mut rect as *mut Rect).cast()) } == 0 {
        return Vec::new();
    }
    let mut origin = Point { x: 0, y: 0 };
    if unsafe { ClientToScreen(hwnd, (&mut origin as *mut Point).cast()) } == 0 {
        return Vec::new();
    }
    let width = f64::from(rect.right - rect.left);
    let height = f64::from(rect.bottom - rect.top);
    if width < 50.0 || height < 50.0 {
        return Vec::new();
    }
    let mut owner = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, &mut owner) };
    let pid = if pids.contains(&(owner as i32)) {
        owner as i32
    } else {
        pids.first().copied().unwrap_or(owner as i32)
    };
    vec![OwnedWindow {
        pid,
        frame: Span {
            x: f64::from(origin.x),
            y: f64::from(origin.y),
            width,
            height,
        },
    }]
}

#[cfg(windows)]
fn front_pid() -> Option<i32> {
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.is_null() {
        return None;
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    Some(pid as i32)
}

#[cfg(windows)]
fn activate_pid(_pid: i32) {
    let hwnd = unsafe { GetConsoleWindow() };
    if !hwnd.is_null() {
        unsafe { SetForegroundWindow(hwnd) };
    }
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetConsoleWindow() -> *mut std::ffi::c_void;
    fn GetStdHandle(id: u32) -> *mut std::ffi::c_void;
    fn GetCurrentConsoleFont(
        handle: *mut std::ffi::c_void,
        maximum: i32,
        font: *mut std::ffi::c_void,
    ) -> i32;
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut std::ffi::c_void;
    fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
}

#[cfg(windows)]
#[link(name = "user32")]
unsafe extern "system" {
    fn GetClientRect(hwnd: *mut std::ffi::c_void, rect: *mut std::ffi::c_void) -> i32;
    fn ClientToScreen(hwnd: *mut std::ffi::c_void, point: *mut std::ffi::c_void) -> i32;
    fn GetForegroundWindow() -> *mut std::ffi::c_void;
    fn IsWindowVisible(hwnd: *mut std::ffi::c_void) -> i32;
    fn GetWindowThreadProcessId(hwnd: *mut std::ffi::c_void, pid: *mut u32) -> u32;
    fn SetForegroundWindow(hwnd: *mut std::ffi::c_void) -> i32;
}

#[cfg(windows)]
#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQueryInformationProcess(
        process: *mut std::ffi::c_void,
        class: u32,
        info: *mut std::ffi::c_void,
        length: u32,
        written: *mut u32,
    ) -> i32;
}

#[cfg(not(any(unix, windows)))]
fn parent_pid(_pid: i32) -> Option<i32> {
    None
}

#[cfg(not(any(unix, windows)))]
fn windows_for(_pids: &[i32]) -> Vec<OwnedWindow> {
    Vec::new()
}

#[cfg(not(any(unix, windows)))]
fn front_pid() -> Option<i32> {
    None
}

#[cfg(not(any(unix, windows)))]
fn console_cell() -> Option<(f64, f64)> {
    None
}

#[cfg(not(any(unix, windows)))]
fn activate_pid(_pid: i32) {}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn reports_parse_origin_size_and_cell() {
        let reports = parse_reports(b"\x1b[3;40;70t\x1b[4;540;800t\x1b[6;18;8t");
        assert_eq!(reports.text_origin, Some((40.0, 70.0)));
        assert_eq!(reports.text_size, Some((800.0, 540.0)));
        assert_eq!(reports.cell, Some((8.0, 18.0)));
    }

    #[test]
    fn the_page_stays_below_the_terminal_chrome() {
        let window = Span {
            x: 0.0,
            y: 40.0,
            width: 800.0,
            height: 600.0,
        };
        let grid = Grid {
            origin_x: 0.0,
            origin_y: 40.0,
            cell_width: 8.0,
            cell_height: 18.0,
        };
        let cells = Cells {
            x: 0,
            y: 3,
            width: 100,
            height: 28,
        };
        let frame = map_cells(&grid, cells);
        let kept = contain_page(frame, window, &grid, 32);
        let top = grid.origin_y + 3.0 * 18.0;
        assert!(kept.y >= top);
        assert!(kept.y + kept.height <= grid.origin_y + 31.0 * 18.0);
    }

    #[test]
    fn cells_map_from_the_grid_origin() {
        let grid = Grid {
            origin_x: 10.0,
            origin_y: 20.0,
            cell_width: 8.0,
            cell_height: 18.0,
        };
        let span = map_cells(
            &grid,
            Cells {
                x: 2,
                y: 3,
                width: 10,
                height: 4,
            },
        );
        assert_eq!(span.x, 26.0);
        assert_eq!(span.y, 74.0);
        assert_eq!(span.width, 80.0);
        assert_eq!(span.height, 72.0);
    }

    #[test]
    fn reported_origin_is_the_text_grid() {
        let reports = Reports {
            text_origin: Some((100.0, 140.0)),
            text_size: None,
            cell: Some((8.0, 18.0)),
        };
        let grid = grid_for(&reports, 80, 24, None).expect("grid");
        assert_eq!(grid.origin_x, 100.0);
        assert_eq!(grid.origin_y, 140.0);
    }

    #[test]
    fn title_bar_is_excluded_when_the_report_is_the_window() {
        let reports = Reports {
            text_origin: Some((100.0, 80.0)),
            text_size: None,
            cell: Some((8.0, 18.0)),
        };
        let window = Span {
            x: 100.0,
            y: 80.0,
            width: 800.0,
            height: 600.0,
        };
        let grid = grid_for(&reports, 100, 30, Some(window)).expect("grid");
        assert_eq!(grid.origin_x, 100.0);
        assert_eq!(grid.origin_y, 140.0);
    }

    #[test]
    fn retina_pixels_are_scaled_to_points() {
        let reports = Reports {
            text_origin: Some((200.0, 160.0)),
            text_size: Some((1600.0, 1080.0)),
            cell: Some((16.0, 36.0)),
        };
        let window = Span {
            x: 100.0,
            y: 80.0,
            width: 800.0,
            height: 600.0,
        };
        let grid = grid_for(&reports, 100, 30, Some(window)).expect("grid");
        assert!((grid.cell_width - 8.0).abs() < 0.1);
        assert!((grid.cell_height - 18.0).abs() < 0.1);
        assert!((grid.origin_x - 100.0).abs() < 0.1);
        assert!((grid.origin_y - 140.0).abs() < 0.1);
    }

    #[test]
    fn a_tall_title_bar_does_not_shrink_text_rows() {
        let cell = 18.0;
        let rows = 40u16;
        let title = 64.0;
        let window = Span {
            x: 0.0,
            y: 100.0,
            width: 800.0,
            height: title + cell * f64::from(rows),
        };
        let reports = Reports {
            text_origin: None,
            text_size: None,
            cell: Some((8.0, cell)),
        };
        let grid = grid_for(&reports, 100, rows, Some(window)).expect("grid");
        assert!((grid.cell_height - cell).abs() < 0.1);
        assert!((grid.origin_y - (window.y + title)).abs() < 1.0);
        let frame = map_cells(
            &grid,
            Cells {
                x: 0,
                y: 0,
                width: 100,
                height: rows,
            },
        );
        let kept = contain_page(frame, window, &grid, rows);
        assert!(kept.y >= grid.origin_y + 3.0 * cell);
        assert!(kept.y + kept.height <= grid.origin_y + f64::from(rows - 1) * cell);
    }

    #[test]
    fn an_editor_window_is_not_used_as_the_terminal() {
        let reports = Reports {
            text_origin: None,
            text_size: None,
            cell: Some((8.0, 18.0)),
        };
        let window = Span {
            x: 0.0,
            y: 0.0,
            width: 1600.0,
            height: 1000.0,
        };
        assert!(grid_for(&reports, 80, 24, Some(window)).is_none());
    }
}
