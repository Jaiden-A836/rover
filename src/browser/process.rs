//! Browser process launch and shutdown.
//!
//! Rover starts the browser in its own process group on Unix so the helpers
//! the browser spawns can be signaled together. The debug port is always bound
//! to loopback by the caller.

use crate::error::RoverError;
use crate::security::{LOOPBACK, partition_browser_args};
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::process::{Child, Command};
use tokio::time::{Instant, sleep};

/// A browser process Rover started.
pub struct ManagedProcess {
    child: Child,
    pid: u32,
}

impl ManagedProcess {
    /// Spawn an executable with browser arguments.
    pub fn spawn(program: &Path, args: &[String]) -> Result<Self, RoverError> {
        let mut command = Command::new(program);
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        #[cfg(unix)]
        {
            // SAFETY: `pre_exec` runs in the forked child before `exec`.
            // `setpgid(0, 0)` is async-signal-safe and puts the browser in a
            // new process group so Rover can signal that group on shutdown.
            unsafe {
                command.pre_exec(|| {
                    let rc = libc::setpgid(0, 0);
                    if rc == 0 {
                        Ok(())
                    } else {
                        Err(std::io::Error::last_os_error())
                    }
                });
            }
        }
        let child = command.spawn().map_err(|err| {
            RoverError::Launch(format!("could not start {}: {err}", program.display()))
        })?;
        let pid = child
            .id()
            .ok_or_else(|| RoverError::Launch("the browser process exited immediately".into()))?;
        #[cfg(debug_assertions)]
        crate::debug::track(pid);
        Ok(Self { child, pid })
    }

    /// Process id.
    pub fn id(&self) -> u32 {
        self.pid
    }

    /// Poll whether the process has exited.
    pub fn try_wait(&mut self) -> Result<bool, RoverError> {
        Ok(self
            .child
            .try_wait()
            .map_err(|err| RoverError::Launch(err.to_string()))?
            .is_some())
    }
}

impl Drop for ManagedProcess {
    fn drop(&mut self) {
        #[cfg(debug_assertions)]
        crate::debug::untrack(self.pid);
        terminate_tree(self.pid);
        let _ = self.child.start_kill();
    }
}

/// Signal the browser process group.
pub fn terminate_tree(pid: u32) {
    #[cfg(unix)]
    {
        // SAFETY: the pid belongs to a browser Rover spawned with `setpgid`.
        // A negative pid sends SIGTERM to that process group. The call is
        // ignored when the process has already exited.
        unsafe {
            libc::kill(-(pid as i32), libc::SIGTERM);
        }
    }
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

/// Ask the operating system for an unused loopback port.
pub fn free_loopback_port() -> Result<u16, RoverError> {
    let listener = std::net::TcpListener::bind((LOOPBACK, 0))?;
    let port = listener.local_addr()?.port();
    drop(listener);
    Ok(port)
}

/// Wait until a loopback port accepts connections or the process exits.
pub async fn wait_for_port(port: u16, process: &mut ManagedProcess) -> Result<(), RoverError> {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if process.try_wait()? {
            return Err(RoverError::Launch(
                "the browser exited before its control port opened".into(),
            ));
        }
        if TcpStream::connect((LOOPBACK, port)).await.is_ok() {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(RoverError::Launch(
                "timed out waiting for the browser control port".into(),
            ));
        }
        sleep(Duration::from_millis(50)).await;
    }
}

/// Arguments for a Chromium-family browser.
///
/// The returned list binds remote debugging to loopback and does not disable
/// certificate checks, the sandbox, or site isolation.
pub fn chromium_args(
    port: u16,
    profile: &Path,
    headless: bool,
    extra: &[String],
) -> (Vec<String>, Vec<String>) {
    let (extra, rejected) = partition_browser_args(extra);
    let mut args = vec![
        format!("--remote-debugging-port={port}"),
        format!("--remote-debugging-address={LOOPBACK}"),
        format!("--remote-allow-origins=http://{LOOPBACK}:{port}"),
        format!("--user-data-dir={}", profile.display()),
        "--no-first-run".into(),
        "--no-default-browser-check".into(),
        "--disable-sync".into(),
        "--disable-extensions".into(),
        "--disable-background-networking".into(),
        "--disable-component-update".into(),
        "--disable-default-apps".into(),
        "--no-pings".into(),
        "--mute-audio".into(),
    ];
    if headless {
        args.push("--headless=new".into());
    } else {
        // The page window sits beside the terminal. The terminal keeps the chrome.
        args.push("--window-size=1100,840".into());
        args.push("--window-position=720,40".into());
    }
    args.extend(extra);
    (args, rejected)
}

/// Arguments for Firefox's remote agent.
///
/// Firefox does not need a separate driver. BiDi support depends on the
/// installed Firefox version and is not claimed for builds that reject the
/// session.
pub fn firefox_args(
    port: u16,
    profile: &Path,
    headless: bool,
    extra: &[String],
) -> (Vec<String>, Vec<String>) {
    let (extra, rejected) = partition_browser_args(extra);
    let mut args = vec![
        "--profile".into(),
        profile.display().to_string(),
        format!("--remote-debugging-port={port}"),
        format!("--remote-allow-hosts={LOOPBACK}"),
        // Newer Firefox refuses a socket whose Origin is not listed.
        format!("--remote-allow-origins=http://{LOOPBACK}:{port}"),
        "--no-remote".into(),
    ];
    if headless {
        args.push("--headless".into());
    }
    args.extend(extra);
    (args, rejected)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn chromium_args_stay_on_loopback_and_keep_security_checks() {
        let (args, rejected) = chromium_args(
            9333,
            Path::new("/tmp/rover-profile"),
            true,
            &[
                "--ignore-certificate-errors".into(),
                "--disable-sync".into(),
            ],
        );
        let joined = args.join(" ");
        assert!(joined.contains("--remote-debugging-address=127.0.0.1"));
        assert!(joined.contains("--remote-debugging-port=9333"));
        assert!(!joined.contains("0.0.0.0"));
        assert!(!joined.contains("ignore-certificate-errors"));
        assert!(!joined.contains("no-sandbox"));
        assert_eq!(rejected, vec!["--ignore-certificate-errors".to_string()]);
        assert!(joined.contains("--headless=new"));
    }
}
