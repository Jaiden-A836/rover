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

/// What a tab had painted for one address, kept so going back to it shows
/// at once. The page is always fetched again afterwards, so a changed page
/// replaces this.
#[derive(Debug, Clone)]
pub struct PaintSnapshot {
    /// Address the snapshot belongs to.
    pub url: String,
    /// Layout the pixels were painted from.
    pub scene: std::sync::Arc<crate::render::scene::Scene>,
    /// Painted pixels.
    pub band: Option<crate::render::paint::Band>,
    /// The pixels reduced to terminal cells.
    pub grid: Option<std::sync::Arc<crate::ui::dots::Grid>>,
}

impl PaintSnapshot {
    fn bytes(&self) -> usize {
        self.band
            .as_ref()
            .map_or(0, |band| band.image.as_bytes().len())
    }
}

/// Painted pages of tabs that moved on, newest first, limited by count and
/// by the memory their pixels take.
#[derive(Debug)]
pub struct PaintCache {
    entries: VecDeque<PaintSnapshot>,
    max_entries: usize,
    max_bytes: usize,
}

impl PaintCache {
    /// Keep at most `max_entries` snapshots holding `max_bytes` of pixels.
    pub fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            entries: VecDeque::new(),
            max_entries: max_entries.max(1),
            max_bytes,
        }
    }

    /// Store a snapshot, replacing one for the same address and dropping the
    /// oldest until the limits hold.
    pub fn insert(&mut self, snapshot: PaintSnapshot) {
        self.entries.retain(|entry| entry.url != snapshot.url);
        self.entries.push_front(snapshot);
        while self.entries.len() > self.max_entries
            || (self.entries.len() > 1
                && self.entries.iter().map(PaintSnapshot::bytes).sum::<usize>() > self.max_bytes)
        {
            self.entries.pop_back();
        }
    }

    /// Remove and return the snapshot for an address.
    pub fn take(&mut self, url: &str) -> Option<PaintSnapshot> {
        let index = self.entries.iter().position(|entry| entry.url == url)?;
        self.entries.remove(index)
    }

    /// Number of snapshots held.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether nothing is held.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod paint_cache_tests {
    use super::*;
    use crate::render::paint::Band;
    use image::DynamicImage;
    use std::sync::Arc;

    #[allow(clippy::unwrap_used)]
    fn shot(url: &str, side: u32) -> PaintSnapshot {
        PaintSnapshot {
            url: url.into(),
            scene: Arc::new(
                crate::render::scene::Scene::parse(r#"{"width":1,"height":1,"items":[]}"#).unwrap(),
            ),
            band: Some(Band {
                top: 0.0,
                height: 1.0,
                scale: 1.0,
                image: Arc::new(DynamicImage::new_rgba8(side, side)),
            }),
            grid: None,
        }
    }

    #[test]
    fn take_removes_and_replace_keeps_one() {
        let mut cache = PaintCache::new(4, usize::MAX);
        cache.insert(shot("a", 2));
        cache.insert(shot("a", 3));
        assert_eq!(cache.len(), 1);
        assert!(cache.take("a").is_some());
        assert!(cache.take("a").is_none());
    }

    #[test]
    fn count_and_bytes_are_bounded() {
        let mut cache = PaintCache::new(2, usize::MAX);
        for url in ["a", "b", "c"] {
            cache.insert(shot(url, 2));
        }
        assert!(cache.take("a").is_none());
        assert!(cache.take("c").is_some());

        let mut cache = PaintCache::new(10, 100);
        cache.insert(shot("a", 4)); // 64 bytes
        cache.insert(shot("b", 4)); // 128 total: evicts "a"
        assert!(cache.take("a").is_none());
        assert!(cache.take("b").is_some());
    }
}
