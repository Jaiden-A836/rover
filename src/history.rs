//! Local browsing history.
//!
//! History is written only on this computer and only when recording is enabled.
//! Rover never transmits it.

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// One visited page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryEntry {
    /// Stable id.
    pub id: String,
    /// Visited URL without credentials.
    pub url: String,
    /// Page title captured at the time of the visit.
    pub title: String,
    /// When the visit was recorded.
    pub visited_at: DateTime<Utc>,
}

/// Visit list, newest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct History {
    /// Entries.
    pub entries: Vec<HistoryEntry>,
}

impl History {
    /// Maximum entries kept on disk.
    pub const CAP: usize = 5_000;

    /// Record a visit when history is enabled.
    ///
    /// Consecutive visits to the same URL update the existing timestamp instead
    /// of inserting another row. Non-http(s) URLs are ignored.
    pub fn record(&mut self, url: &str, title: &str, enabled: bool, retention_days: u32) {
        if !enabled || !(url.starts_with("https://") || url.starts_with("http://")) {
            return;
        }
        let title = if title.trim().is_empty() {
            url.to_string()
        } else {
            title.to_string()
        };
        if self.entries.first().is_some_and(|entry| entry.url == url) {
            if let Some(entry) = self.entries.first_mut() {
                entry.title = title;
                entry.visited_at = Utc::now();
            }
        } else {
            self.entries.insert(
                0,
                HistoryEntry {
                    id: Uuid::new_v4().to_string(),
                    url: url.to_string(),
                    title,
                    visited_at: Utc::now(),
                },
            );
        }
        self.apply_retention(retention_days);
        if self.entries.len() > Self::CAP {
            self.entries.truncate(Self::CAP);
        }
    }

    /// Drop entries older than `days`. Zero disables the age limit.
    pub fn apply_retention(&mut self, days: u32) {
        if days == 0 {
            return;
        }
        let cutoff = Utc::now() - Duration::days(i64::from(days));
        self.entries.retain(|entry| entry.visited_at >= cutoff);
    }

    /// Case-insensitive search over titles and URLs.
    pub fn search(&self, query: &str) -> Vec<&HistoryEntry> {
        let query = query.trim().to_ascii_lowercase();
        self.entries
            .iter()
            .filter(|entry| {
                query.is_empty()
                    || entry.title.to_ascii_lowercase().contains(&query)
                    || entry.url.to_ascii_lowercase().contains(&query)
            })
            .collect()
    }

    /// Remove one entry.
    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.entries.len();
        self.entries.retain(|entry| entry.id != id);
        self.entries.len() != before
    }

    /// Remove every entry.
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Reject oversized imported history.
    pub fn validate(&self) -> Result<(), crate::error::RoverError> {
        if self.entries.len() > Self::CAP {
            return Err(crate::error::RoverError::InvalidBackup(format!(
                "history has more than {} entries",
                Self::CAP
            )));
        }
        for entry in &self.entries {
            if entry.url.chars().count() > crate::security::MAX_URL_LEN
                || entry.title.chars().count() > crate::security::MAX_TEXT_LEN
            {
                return Err(crate::error::RoverError::InvalidBackup(
                    "a history entry is too long".into(),
                ));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn skips_recording_when_disabled_and_ignores_internal_pages() {
        let mut history = History::default();
        history.record("https://example.com", "Example", false, 90);
        history.record("rover://welcome", "Welcome", true, 90);
        assert!(history.entries.is_empty());
        history.record("https://example.com", "Example", true, 90);
        history.record("https://example.com", "Example again", true, 90);
        assert_eq!(history.entries.len(), 1);
        assert_eq!(history.entries[0].title, "Example again");
    }

    #[test]
    fn searches_and_clears() {
        let mut history = History::default();
        history.record("https://example.com/a", "Alpha", true, 0);
        history.record("https://example.org/b", "Beta", true, 0);
        assert_eq!(history.search("beta").len(), 1);
        history.clear();
        assert!(history.entries.is_empty());
    }
}
