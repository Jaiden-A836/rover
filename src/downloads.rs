//! Download records.
//!
//! The selected browser performs the transfer when it supports downloads.
//! Rover stores the metadata needed to show progress and open the destination.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Lifecycle of one download.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DownloadState {
    /// The browser is still receiving the file.
    InProgress,
    /// The browser finished the file.
    Completed,
    /// The browser reported a failure.
    Failed,
    /// The transfer was canceled.
    Canceled,
}

/// Metadata for one download. The file itself stays in the download directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadRecord {
    /// Browser-assigned id when available, otherwise a local id.
    pub id: String,
    /// Source URL.
    pub url: String,
    /// Suggested or final file name.
    pub filename: String,
    /// Final path when the browser reported one.
    pub path: Option<PathBuf>,
    /// Bytes received.
    pub received: u64,
    /// Total bytes when known.
    pub total: Option<u64>,
    /// Current state.
    pub state: DownloadState,
    /// Failure detail when the download failed.
    pub error: Option<String>,
}

/// A progress event from a browser adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadUpdate {
    /// Download id.
    pub id: String,
    /// Source URL.
    pub url: String,
    /// File name.
    pub filename: String,
    /// Destination path, if known.
    pub path: Option<PathBuf>,
    /// Bytes received.
    pub received: u64,
    /// Total bytes, if known.
    pub total: Option<u64>,
    /// State.
    pub state: DownloadState,
    /// Error text.
    pub error: Option<String>,
}

/// Persisted download list, newest updates first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct DownloadList {
    /// Records.
    pub items: Vec<DownloadRecord>,
}

impl DownloadList {
    /// Insert or replace a record by id.
    pub fn upsert(&mut self, update: DownloadUpdate) {
        let record = DownloadRecord {
            id: update.id.clone(),
            url: update.url,
            filename: update.filename,
            path: update.path,
            received: update.received,
            total: update.total,
            state: update.state,
            error: update.error,
        };
        if let Some(existing) = self.items.iter_mut().find(|item| item.id == update.id) {
            *existing = record;
        } else {
            self.items.insert(0, record);
        }
        if self.items.len() > 1_000 {
            self.items.truncate(1_000);
        }
    }

    /// Remove a record. This does not delete the downloaded file.
    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.items.len();
        self.items.retain(|item| item.id != id);
        self.items.len() != before
    }

    /// Whether any transfer is unfinished.
    pub fn has_active(&self) -> bool {
        self.items
            .iter()
            .any(|item| item.state == DownloadState::InProgress)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn updates_progress_in_place() {
        let mut list = DownloadList::default();
        list.upsert(DownloadUpdate {
            id: "1".into(),
            url: "https://example.com/a".into(),
            filename: "a.bin".into(),
            path: None,
            received: 10,
            total: Some(100),
            state: DownloadState::InProgress,
            error: None,
        });
        list.upsert(DownloadUpdate {
            id: "1".into(),
            url: "https://example.com/a".into(),
            filename: "a.bin".into(),
            path: Some(PathBuf::from("/tmp/a.bin")),
            received: 100,
            total: Some(100),
            state: DownloadState::Completed,
            error: None,
        });
        assert_eq!(list.items.len(), 1);
        assert_eq!(list.items[0].state, DownloadState::Completed);
        assert!(!list.has_active());
    }
}
