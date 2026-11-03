//! JSON files in one data directory.
//!
//! The directory can be copied to another machine. Browser profiles are kept
//! beside this data but are not part of a Rover backup, because they can
//! contain cookies and site storage that belong to the browser.

use crate::bookmarks::BookmarkStore;
use crate::browser::types::BrowserRecord;
use crate::downloads::DownloadList;
use crate::error::RoverError;
use crate::history::History;
use crate::settings::Settings;
use crate::tabs::SessionState;
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::fs;
use std::path::{Path, PathBuf};

/// Local JSON store.
pub struct JsonStore {
    root: PathBuf,
}

impl JsonStore {
    /// Open or create a data directory.
    pub fn open(root: PathBuf) -> Result<Self, RoverError> {
        fs::create_dir_all(&root)?;
        fs::create_dir_all(root.join("cache"))?;
        fs::create_dir_all(root.join("downloads"))?;
        fs::create_dir_all(root.join("backups"))?;
        restrict_dir(&root)?;
        Ok(Self { root })
    }

    /// Data directory.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Cache directory.
    pub fn cache_dir(&self) -> PathBuf {
        self.root.join("cache")
    }

    /// Default download directory.
    pub fn download_dir(&self) -> PathBuf {
        self.root.join("downloads")
    }

    /// Load settings, or the defaults when the file is missing.
    pub fn load_settings(&self) -> Result<Settings, RoverError> {
        load_or_default(&self.root.join("settings.json"))
    }

    /// Save settings.
    pub fn save_settings(&self, settings: &Settings) -> Result<(), RoverError> {
        write_json(&self.root.join("settings.json"), settings)
    }

    /// Load bookmarks.
    pub fn load_bookmarks(&self) -> Result<BookmarkStore, RoverError> {
        load_or_default(&self.root.join("bookmarks.json"))
    }

    /// Save bookmarks.
    pub fn save_bookmarks(&self, bookmarks: &BookmarkStore) -> Result<(), RoverError> {
        write_json(&self.root.join("bookmarks.json"), bookmarks)
    }

    /// Load history.
    pub fn load_history(&self) -> Result<History, RoverError> {
        load_or_default(&self.root.join("history.json"))
    }

    /// Save history.
    pub fn save_history(&self, history: &History) -> Result<(), RoverError> {
        write_json(&self.root.join("history.json"), history)
    }

    /// Load download metadata.
    pub fn load_downloads(&self) -> Result<DownloadList, RoverError> {
        load_or_default(&self.root.join("downloads.json"))
    }

    /// Save download metadata.
    pub fn save_downloads(&self, downloads: &DownloadList) -> Result<(), RoverError> {
        write_json(&self.root.join("downloads.json"), downloads)
    }

    /// Load manually configured browsers.
    pub fn load_browsers(&self) -> Result<Vec<BrowserRecord>, RoverError> {
        load_or_default(&self.root.join("browsers.json"))
    }

    /// Save manually configured browsers.
    pub fn save_browsers(&self, browsers: &[BrowserRecord]) -> Result<(), RoverError> {
        write_json(&self.root.join("browsers.json"), &browsers)
    }

    /// Load the last session.
    pub fn load_session(&self) -> Result<SessionState, RoverError> {
        load_or_default(&self.root.join("session.json"))
    }

    /// Save the session.
    pub fn save_session(&self, session: &SessionState) -> Result<(), RoverError> {
        write_json(&self.root.join("session.json"), session)
    }

    /// Copy the current JSON data into a timestamped backup directory.
    pub fn backup(&self) -> Result<PathBuf, RoverError> {
        let stamp = chrono::Utc::now().format("%Y%m%dT%H%M%SZ");
        let dest = self
            .root
            .join("backups")
            .join(format!("pre-import-{stamp}"));
        fs::create_dir_all(&dest)?;
        for name in data_files() {
            let source = self.root.join(name);
            if source.is_file() {
                fs::copy(&source, dest.join(name))?;
            }
        }
        Ok(dest)
    }
}

/// The platform data directory, or `override_dir` when the user set one.
pub fn data_dir(override_dir: Option<&Path>) -> Result<PathBuf, RoverError> {
    if let Some(path) = override_dir {
        return Ok(path.to_path_buf());
    }
    if let Some(path) = std::env::var_os("ROVER_DATA_DIR") {
        return Ok(PathBuf::from(path));
    }
    directories::ProjectDirs::from("", "", "rover")
        .map(|dirs| dirs.data_dir().to_path_buf())
        .ok_or_else(|| RoverError::Storage("could not find a home directory for Rover data".into()))
}

fn data_files() -> &'static [&'static str] {
    &[
        "settings.json",
        "bookmarks.json",
        "history.json",
        "downloads.json",
        "browsers.json",
        "session.json",
    ]
}

fn load_or_default<T: Default + DeserializeOwned>(path: &Path) -> Result<T, RoverError> {
    if !path.exists() {
        return Ok(T::default());
    }
    let text = fs::read_to_string(path)?;
    if text.trim().is_empty() {
        return Ok(T::default());
    }
    serde_json::from_str(&text).map_err(RoverError::from)
}

fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<(), RoverError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let bytes = serde_json::to_vec_pretty(value)?;
    let temporary = path.with_extension("tmp");
    fs::write(&temporary, bytes)?;
    restrict_file(&temporary)?;
    fs::rename(&temporary, path)?;
    Ok(())
}

fn restrict_dir(path: &Path) -> Result<(), RoverError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    let _ = path;
    Ok(())
}

fn restrict_file(path: &Path) -> Result<(), RoverError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    }
    let _ = path;
    Ok(())
}

/// Open a directory in the system file manager.
pub fn open_directory(path: &Path) -> Result<(), RoverError> {
    #[cfg(target_os = "macos")]
    let mut command = std::process::Command::new("open");
    #[cfg(target_os = "windows")]
    let mut command = std::process::Command::new("explorer");
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut command = std::process::Command::new("xdg-open");
    command
        .arg(path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|err| RoverError::Storage(format!("could not open {}: {err}", path.display())))?;
    Ok(())
}
