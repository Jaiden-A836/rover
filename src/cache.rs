//! Small local cache of extracted pages and screenshots.
//!
//! The browser keeps its own HTTP cache inside its profile. This cache only
//! avoids repeating work inside Rover and can be deleted without affecting
//! bookmarks or history.

use crate::content::PageContent;
use crate::error::RoverError;
use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};

/// In-memory page cache.
#[derive(Debug, Default)]
pub struct PageCache {
    entries: VecDeque<(String, PageContent)>,
    limit: usize,
}

impl PageCache {
    /// Cache up to `limit` pages.
    pub fn new(limit: usize) -> Self {
        Self {
            entries: VecDeque::new(),
            limit: limit.max(1),
        }
    }

    /// Store a page, dropping the oldest entry when the cache is full.
    pub fn insert(&mut self, url: String, content: PageContent) {
        self.entries.retain(|(key, _)| key != &url);
        self.entries.push_front((url, content));
        while self.entries.len() > self.limit {
            self.entries.pop_back();
        }
    }

    /// Borrow a cached page.
    pub fn get(&self, url: &str) -> Option<&PageContent> {
        self.entries
            .iter()
            .find(|(key, _)| key == url)
            .map(|(_, content)| content)
    }

    /// Drop every cached page.
    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

/// Delete files inside `dir` without deleting `dir` itself.
///
/// Paths that do not stay inside the canonical directory are left alone.
pub fn clear_directory(dir: &Path) -> Result<(), RoverError> {
    if !dir.exists() {
        return Ok(());
    }
    let root = dir.canonicalize()?;
    for entry in fs::read_dir(&root)? {
        let entry = entry?;
        let path = entry.path();
        if !path.starts_with(&root) {
            continue;
        }
        if path.is_dir() {
            fs::remove_dir_all(&path)?;
        } else {
            fs::remove_file(&path)?;
        }
    }
    Ok(())
}

/// Write a screenshot under the cache directory and return its path.
pub fn write_screenshot(cache_dir: &Path, bytes: &[u8]) -> Result<PathBuf, RoverError> {
    fs::create_dir_all(cache_dir)?;
    let path = cache_dir.join("latest-screenshot.png");
    fs::write(&path, bytes)?;
    Ok(path)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::content::PageContent;

    #[test]
    fn evicts_the_oldest_page() {
        let mut cache = PageCache::new(1);
        cache.insert("https://a".into(), PageContent::empty("https://a"));
        cache.insert("https://b".into(), PageContent::empty("https://b"));
        assert!(cache.get("https://a").is_none());
        assert!(cache.get("https://b").is_some());
    }
}
