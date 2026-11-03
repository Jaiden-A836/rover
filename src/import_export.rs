//! Portable backup and restore.
//!
//! A backup is one JSON document. Import validates it, copies the current
//! data aside, and only then replaces the selected parts. It does not include
//! browser profiles.

use crate::bookmarks::BookmarkStore;
use crate::browser::types::BrowserRecord;
use crate::downloads::DownloadList;
use crate::error::RoverError;
use crate::history::History;
use crate::security::MAX_BACKUP_BYTES;
use crate::settings::Settings;
use crate::storage::JsonStore;
use crate::tabs::SessionState;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

/// Which part of a backup to move.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataCategory {
    /// Settings.
    Settings,
    /// Bookmarks.
    Bookmarks,
    /// History.
    History,
    /// Download metadata.
    Downloads,
    /// Manual browser records.
    Browsers,
    /// Saved tabs.
    Session,
}

impl DataCategory {
    /// Every category.
    pub fn all() -> &'static [DataCategory] {
        &[
            Self::Settings,
            Self::Bookmarks,
            Self::History,
            Self::Downloads,
            Self::Browsers,
            Self::Session,
        ]
    }

    fn name(self) -> &'static str {
        match self {
            Self::Settings => "settings",
            Self::Bookmarks => "bookmarks",
            Self::History => "history",
            Self::Downloads => "downloads",
            Self::Browsers => "browsers",
            Self::Session => "session",
        }
    }
}

/// Backup document, schema `rover.backup` version 1.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupFile {
    /// Document type. Must be `rover.backup`.
    pub schema: String,
    /// Schema version. This build writes version 1.
    pub version: u32,
    /// UTC timestamp.
    pub exported_at: String,
    /// Settings, when included.
    pub settings: Option<Settings>,
    /// Bookmarks, when included.
    pub bookmarks: Option<BookmarkStore>,
    /// History, when included.
    pub history: Option<History>,
    /// Download metadata, when included.
    pub downloads: Option<DownloadList>,
    /// Manual browsers, when included.
    pub browsers: Option<Vec<BrowserRecord>>,
    /// Saved tabs, when included.
    pub session: Option<SessionState>,
}

/// What an import changed.
#[derive(Debug, Clone)]
pub struct ImportReport {
    /// Categories that were replaced.
    pub imported: Vec<DataCategory>,
    /// Directory containing the previous data.
    pub backup_dir: PathBuf,
}

/// Write a backup containing the requested categories.
pub fn export(
    store: &JsonStore,
    path: &Path,
    categories: &[DataCategory],
) -> Result<(), RoverError> {
    let categories = if categories.is_empty() {
        DataCategory::all()
    } else {
        categories
    };
    let mut backup = BackupFile {
        schema: "rover.backup".into(),
        version: 1,
        exported_at: chrono::Utc::now().to_rfc3339(),
        settings: None,
        bookmarks: None,
        history: None,
        downloads: None,
        browsers: None,
        session: None,
    };
    for category in categories {
        match category {
            DataCategory::Settings => backup.settings = Some(store.load_settings()?),
            DataCategory::Bookmarks => backup.bookmarks = Some(store.load_bookmarks()?),
            DataCategory::History => backup.history = Some(store.load_history()?),
            DataCategory::Downloads => backup.downloads = Some(store.load_downloads()?),
            DataCategory::Browsers => backup.browsers = Some(store.load_browsers()?),
            DataCategory::Session => backup.session = Some(store.load_session()?),
        }
    }
    validate(&backup)?;
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    fs::write(path, serde_json::to_vec_pretty(&backup)?)?;
    Ok(())
}

/// Validate a backup, back up current data, then replace the requested parts.
///
/// Categories omitted from `categories` are left untouched. A category that was
/// requested but is missing from the file produces an error before anything is
/// replaced. The automatic backup is kept either way.
pub fn import(
    store: &JsonStore,
    path: &Path,
    categories: &[DataCategory],
) -> Result<ImportReport, RoverError> {
    let metadata = fs::metadata(path)?;
    if metadata.len() > MAX_BACKUP_BYTES {
        return Err(RoverError::InvalidBackup(format!(
            "backup is larger than {} bytes",
            MAX_BACKUP_BYTES
        )));
    }
    let bytes = fs::read(path)?;
    let backup: BackupFile = serde_json::from_slice(&bytes)?;
    validate(&backup)?;
    let categories = if categories.is_empty() {
        DataCategory::all()
    } else {
        categories
    };
    for category in categories {
        if !category_present(&backup, *category) {
            return Err(RoverError::InvalidBackup(format!(
                "the backup does not include {}",
                category.name()
            )));
        }
    }
    let backup_dir = store.backup()?;
    for category in categories {
        write_category(store, &backup, *category)?;
    }
    Ok(ImportReport {
        imported: categories.to_vec(),
        backup_dir,
    })
}

/// Parse `all path` or `bookmarks,history path`.
pub fn parse_transfer(input: &str) -> Result<(Vec<DataCategory>, PathBuf), RoverError> {
    let input = input.trim();
    if input.is_empty() {
        return Err(RoverError::InvalidInput(
            "enter a path, or categories and a path".into(),
        ));
    }
    let mut parts = input.split_whitespace();
    let first = parts.next().unwrap_or_default();
    if let Some(categories) = parse_categories(first) {
        let path = parts.collect::<Vec<_>>().join(" ");
        if path.is_empty() {
            return Err(RoverError::InvalidInput(
                "a backup path is required after the categories".into(),
            ));
        }
        Ok((categories, PathBuf::from(path)))
    } else {
        Ok((DataCategory::all().to_vec(), PathBuf::from(input)))
    }
}

fn parse_categories(token: &str) -> Option<Vec<DataCategory>> {
    if token == "all" {
        return Some(DataCategory::all().to_vec());
    }
    let mut categories = Vec::new();
    for part in token.split(',') {
        let category = match part {
            "settings" => DataCategory::Settings,
            "bookmarks" => DataCategory::Bookmarks,
            "history" => DataCategory::History,
            "downloads" => DataCategory::Downloads,
            "browsers" => DataCategory::Browsers,
            "session" => DataCategory::Session,
            _ => return None,
        };
        categories.push(category);
    }
    if categories.is_empty() {
        None
    } else {
        Some(categories)
    }
}

fn category_present(backup: &BackupFile, category: DataCategory) -> bool {
    match category {
        DataCategory::Settings => backup.settings.is_some(),
        DataCategory::Bookmarks => backup.bookmarks.is_some(),
        DataCategory::History => backup.history.is_some(),
        DataCategory::Downloads => backup.downloads.is_some(),
        DataCategory::Browsers => backup.browsers.is_some(),
        DataCategory::Session => backup.session.is_some(),
    }
}

fn write_category(
    store: &JsonStore,
    backup: &BackupFile,
    category: DataCategory,
) -> Result<(), RoverError> {
    match category {
        DataCategory::Settings => store.save_settings(
            backup
                .settings
                .as_ref()
                .ok_or_else(|| RoverError::InvalidBackup("settings are missing".into()))?,
        ),
        DataCategory::Bookmarks => store.save_bookmarks(
            backup
                .bookmarks
                .as_ref()
                .ok_or_else(|| RoverError::InvalidBackup("bookmarks are missing".into()))?,
        ),
        DataCategory::History => store.save_history(
            backup
                .history
                .as_ref()
                .ok_or_else(|| RoverError::InvalidBackup("history is missing".into()))?,
        ),
        DataCategory::Downloads => store.save_downloads(
            backup
                .downloads
                .as_ref()
                .ok_or_else(|| RoverError::InvalidBackup("downloads are missing".into()))?,
        ),
        DataCategory::Browsers => store.save_browsers(
            backup
                .browsers
                .as_ref()
                .ok_or_else(|| RoverError::InvalidBackup("browsers are missing".into()))?,
        ),
        DataCategory::Session => store.save_session(
            backup
                .session
                .as_ref()
                .ok_or_else(|| RoverError::InvalidBackup("session is missing".into()))?,
        ),
    }
}

fn validate(backup: &BackupFile) -> Result<(), RoverError> {
    if backup.schema != "rover.backup" {
        return Err(RoverError::InvalidBackup(
            "schema must be rover.backup".into(),
        ));
    }
    if backup.version != 1 {
        return Err(RoverError::InvalidBackup(format!(
            "unsupported backup version {}",
            backup.version
        )));
    }
    if let Some(bookmarks) = &backup.bookmarks {
        bookmarks.validate()?;
    }
    if let Some(history) = &backup.history {
        history.validate()?;
    }
    if let Some(settings) = &backup.settings {
        if !settings.general.search_template.contains("{query}") {
            return Err(RoverError::InvalidBackup(
                "the search URL template must contain {query}".into(),
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_refuses_a_bad_schema_and_keeps_a_backup() {
        let root = std::env::temp_dir().join(format!("rover-import-{}", uuid::Uuid::new_v4()));
        let store = JsonStore::open(root.clone()).unwrap();
        store.save_bookmarks(&BookmarkStore::default()).unwrap();
        let mut bookmarks = store.load_bookmarks().unwrap();
        bookmarks
            .add_link(None, "Example", "https://example.com")
            .unwrap();
        store.save_bookmarks(&bookmarks).unwrap();
        let export_path = root.join("backup.json");
        export(&store, &export_path, &[DataCategory::Bookmarks]).unwrap();
        bookmarks.remove(&bookmarks.list()[1].id);
        store.save_bookmarks(&bookmarks).unwrap();
        let report = import(&store, &export_path, &[DataCategory::Bookmarks]).unwrap();
        assert!(report.backup_dir.is_dir());
        assert_eq!(store.load_bookmarks().unwrap().search("example").len(), 1);
        fs::write(
            root.join("bad.json"),
            b"{\"schema\":\"nope\",\"version\":1}",
        )
        .unwrap();
        assert!(import(&store, &root.join("bad.json"), &[]).is_err());
        assert_eq!(store.load_bookmarks().unwrap().search("example").len(), 1);
        let _ = fs::remove_dir_all(root);
    }
}
