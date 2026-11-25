//! The only place update code touches the computer: files, environment,
//! helper programs and the clipboard. Everything else asks a [`System`], so
//! tests can describe any operating system with a fake.

use crate::browser::update::Platform;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Longest a helper program may run before it is stopped.
const RUN_LIMIT: Duration = Duration::from_secs(20);

/// What update code may ask about the computer.
pub trait System {
    /// Whether a file or folder exists.
    fn exists(&self, path: &Path) -> bool;
    /// Whether `path` is a folder.
    fn is_dir(&self, path: &Path) -> bool;
    /// The path with symbolic links resolved, when it exists.
    fn canonical(&self, path: &Path) -> Option<PathBuf>;
    /// Entries of a folder, empty when it cannot be read.
    fn read_dir(&self, path: &Path) -> Vec<PathBuf>;
    /// A whole text file.
    fn read_to_string(&self, path: &Path) -> Option<String>;
    /// An environment variable.
    fn env(&self, name: &str) -> Option<String>;
    /// The user's home folder.
    fn home(&self) -> Option<PathBuf>;
    /// Run a program and return its standard output when it exits normally.
    /// A missing program, a failure or a timeout give `None`.
    fn run(&self, program: &str, args: &[&str]) -> Option<String>;
}

/// The real computer.
#[derive(Debug, Default, Clone, Copy)]
pub struct RealSystem;

impl System for RealSystem {
    fn exists(&self, path: &Path) -> bool {
        path.exists()
    }

    fn is_dir(&self, path: &Path) -> bool {
        path.is_dir()
    }

    fn canonical(&self, path: &Path) -> Option<PathBuf> {
        path.canonicalize().ok()
    }

    fn read_dir(&self, path: &Path) -> Vec<PathBuf> {
        std::fs::read_dir(path)
            .map(|read| read.flatten().map(|entry| entry.path()).collect())
            .unwrap_or_default()
    }

    fn read_to_string(&self, path: &Path) -> Option<String> {
        // Property lists and release files are small; refuse anything large.
        if std::fs::metadata(path).ok()?.len() > 4 * 1024 * 1024 {
            return None;
        }
        std::fs::read_to_string(path).ok()
    }

    fn env(&self, name: &str) -> Option<String> {
        std::env::var(name).ok().filter(|value| !value.is_empty())
    }

    fn home(&self) -> Option<PathBuf> {
        directories::BaseDirs::new().map(|dirs| dirs.home_dir().to_path_buf())
    }

    fn run(&self, program: &str, args: &[&str]) -> Option<String> {
        let mut command = Command::new(program);
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        hide_window(&mut command);
        let mut child = command.spawn().ok()?;
        let mut pipe = child.stdout.take()?;
        let reader = std::thread::spawn(move || {
            let mut out = Vec::new();
            let _ = pipe.by_ref().take(1024 * 1024).read_to_end(&mut out);
            out
        });
        let deadline = Instant::now() + RUN_LIMIT;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Some(status),
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
            }
        };
        let out = reader.join().ok()?;
        status
            .filter(|status| status.success())
            .map(|_| String::from_utf8_lossy(&out).into_owned())
    }
}

#[cfg(windows)]
fn hide_window(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn hide_window(_command: &mut Command) {}

/// Start a program that keeps running on its own, such as the user's browser
/// opened on its update page. Nothing is waited for or captured.
pub fn spawn_detached(program: &Path, args: &[&str]) -> std::io::Result<()> {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    command.spawn().map(|_| ())
}

/// Programs that put text on the clipboard, in the order to try them.
pub fn clipboard_tools(platform: Platform) -> &'static [(&'static str, &'static [&'static str])] {
    match platform {
        Platform::MacOs => &[("pbcopy", &[])],
        Platform::Windows => &[("clip", &[])],
        Platform::Linux => &[
            ("wl-copy", &[]),
            ("xclip", &["-selection", "clipboard"]),
            ("xsel", &["--clipboard", "--input"]),
        ],
    }
}

/// Copy `text` with the first clipboard program that works. Returns whether
/// one did.
pub fn copy_with_tool(platform: Platform, text: &str) -> bool {
    clipboard_tools(platform).iter().any(|(program, args)| {
        let mut command = Command::new(program);
        command
            .args(*args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        hide_window(&mut command);
        let Ok(mut child) = command.spawn() else {
            return false;
        };
        let wrote = child
            .stdin
            .take()
            .is_some_and(|mut stdin| stdin.write_all(text.as_bytes()).is_ok());
        // wl-copy and xclip stay running to serve the selection, so do not wait.
        if !wrote {
            let _ = child.kill();
            let _ = child.wait();
            return false;
        }
        std::thread::sleep(Duration::from_millis(60));
        match child.try_wait() {
            Ok(Some(status)) => status.success(),
            Ok(None) => true,
            Err(_) => false,
        }
    })
}

/// A scripted computer for tests.
#[cfg(test)]
#[derive(Default)]
pub struct FakeSystem {
    pub files: std::collections::HashMap<PathBuf, String>,
    pub dirs: std::collections::HashSet<PathBuf>,
    pub links: std::collections::HashMap<PathBuf, PathBuf>,
    pub vars: std::collections::HashMap<String, String>,
    pub programs: std::collections::HashMap<String, String>,
    pub home: Option<PathBuf>,
    pub calls: std::sync::Mutex<Vec<String>>,
}

#[cfg(test)]
impl FakeSystem {
    pub fn file(mut self, path: &str, text: &str) -> Self {
        self.files.insert(PathBuf::from(path), text.into());
        self
    }

    pub fn dir(mut self, path: &str) -> Self {
        self.dirs.insert(PathBuf::from(path));
        self
    }

    pub fn link(mut self, from: &str, to: &str) -> Self {
        self.links.insert(PathBuf::from(from), PathBuf::from(to));
        self
    }

    pub fn var(mut self, name: &str, value: &str) -> Self {
        self.vars.insert(name.into(), value.into());
        self
    }

    /// `command` is the program and arguments joined by single spaces.
    pub fn program(mut self, command: &str, output: &str) -> Self {
        self.programs.insert(command.into(), output.into());
        self
    }

    pub fn home(mut self, path: &str) -> Self {
        self.home = Some(PathBuf::from(path));
        self
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
impl System for FakeSystem {
    fn exists(&self, path: &Path) -> bool {
        self.files.contains_key(path)
            || self.dirs.contains(path)
            || self.links.contains_key(path)
            || self.files.keys().any(|file| file.starts_with(path))
            || self.dirs.iter().any(|dir| dir.starts_with(path))
    }

    fn is_dir(&self, path: &Path) -> bool {
        self.dirs.contains(path)
            || self
                .files
                .keys()
                .any(|file| file != path && file.starts_with(path))
            || self
                .dirs
                .iter()
                .any(|dir| dir != path && dir.starts_with(path))
    }

    fn canonical(&self, path: &Path) -> Option<PathBuf> {
        if let Some(target) = self.links.get(path) {
            return Some(target.clone());
        }
        self.exists(path).then(|| path.to_path_buf())
    }

    fn read_dir(&self, path: &Path) -> Vec<PathBuf> {
        let mut found: Vec<PathBuf> = self
            .files
            .keys()
            .chain(self.dirs.iter())
            .filter_map(|entry| {
                let rest = entry.strip_prefix(path).ok()?;
                let first = rest.components().next()?;
                Some(path.join(first))
            })
            .collect();
        found.sort();
        found.dedup();
        found
    }

    fn read_to_string(&self, path: &Path) -> Option<String> {
        self.files.get(path).cloned()
    }

    fn env(&self, name: &str) -> Option<String> {
        self.vars.get(name).cloned()
    }

    fn home(&self) -> Option<PathBuf> {
        self.home.clone()
    }

    fn run(&self, program: &str, args: &[&str]) -> Option<String> {
        let command = std::iter::once(program)
            .chain(args.iter().copied())
            .collect::<Vec<_>>()
            .join(" ");
        self.calls.lock().unwrap().push(command.clone());
        self.programs.get(&command).cloned()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn fake_resolves_links_and_folders() {
        let sys = FakeSystem::default()
            .file("/opt/homebrew/Caskroom/firefox/131.0/.metadata/x", "")
            .link(
                "/Applications/Firefox.app",
                "/opt/homebrew/Caskroom/firefox/131.0/Firefox.app",
            );
        assert!(sys.is_dir(Path::new("/opt/homebrew/Caskroom/firefox")));
        assert!(!sys.exists(Path::new("/opt/homebrew/Caskroom/chrome")));
        assert_eq!(
            sys.read_dir(Path::new("/opt/homebrew/Caskroom/firefox")),
            vec![PathBuf::from("/opt/homebrew/Caskroom/firefox/131.0")]
        );
        assert_eq!(
            sys.canonical(Path::new("/Applications/Firefox.app"))
                .unwrap(),
            PathBuf::from("/opt/homebrew/Caskroom/firefox/131.0/Firefox.app")
        );
    }

    #[test]
    fn every_platform_has_clipboard_tools() {
        for platform in [Platform::MacOs, Platform::Windows, Platform::Linux] {
            assert!(!clipboard_tools(platform).is_empty());
        }
        let linux: Vec<&str> = clipboard_tools(Platform::Linux)
            .iter()
            .map(|t| t.0)
            .collect();
        assert_eq!(linux, ["wl-copy", "xclip", "xsel"]);
    }

    #[cfg(unix)]
    #[test]
    fn real_system_runs_programs_and_reports_failure() {
        let sys = RealSystem;
        assert_eq!(sys.run("echo", &["hi"]).as_deref(), Some("hi\n"));
        assert!(sys.run("false", &[]).is_none());
        assert!(sys.run("rover-no-such-program", &[]).is_none());
    }
}
