//! On-disk cache of page resources fetched by address.
//!
//! Pictures, style sheets and fonts are saved under their address so a page
//! that is opened again, or another page that shares them, does not fetch
//! them a second time. Only standard file operations are used, so it behaves
//! the same on every platform. Entries are written to a temporary file and
//! renamed into place, checked on every read, and dropped when they expire or
//! when the folder grows past its size limit, oldest use first. Deleting the
//! folder at any time is safe.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MAGIC: &[u8; 4] = b"RVC1";
/// Magic, saved-at seconds, address length, body length, body checksum.
const HEADER: usize = 4 + 8 + 4 + 8 + 8;
/// Entries larger than this are not worth keeping.
const MAX_ENTRY: usize = 12 * 1024 * 1024;
/// Look at the folder size after this many writes.
const EVICT_EVERY: u64 = 24;

/// What a resource is, which decides how long it stays fresh.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A picture.
    Image,
    /// A style sheet.
    Sheet,
    /// A font file.
    Font,
}

impl Kind {
    fn lifetime(self) -> Duration {
        match self {
            Self::Image | Self::Sheet => Duration::from_secs(24 * 60 * 60),
            Self::Font => Duration::from_secs(30 * 24 * 60 * 60),
        }
    }
}

/// A folder of cached resources.
#[derive(Debug)]
pub struct ResourceCache {
    dir: PathBuf,
    max_bytes: u64,
    writes: AtomicU64,
}

impl ResourceCache {
    /// Use `dir`, keeping at most `max_bytes` inside it.
    pub fn new(dir: PathBuf, max_bytes: u64) -> Self {
        Self {
            dir,
            max_bytes,
            writes: AtomicU64::new(0),
        }
    }

    /// Whether this address can be cached.
    pub fn accepts(url: &str) -> bool {
        url.starts_with("https://") || url.starts_with("http://")
    }

    /// The saved bytes for `url`, when present, fresh and intact.
    pub fn get(&self, url: &str, kind: Kind) -> Option<Vec<u8>> {
        if !Self::accepts(url) {
            return None;
        }
        let path = self.path_for(url);
        let data = fs::read(&path).ok()?;
        match decode(&data, url, kind) {
            Some(body) => {
                // Mark it as recently used so eviction keeps it.
                if let Ok(file) = fs::OpenOptions::new().write(true).open(&path) {
                    let _ = file.set_modified(SystemTime::now());
                }
                Some(body)
            }
            None => {
                let _ = fs::remove_file(&path);
                None
            }
        }
    }

    /// Save `bytes` for `url`. Failures are ignored: a cache that cannot be
    /// written is just a cache that misses.
    pub fn put(&self, url: &str, bytes: &[u8]) {
        if !Self::accepts(url) || bytes.is_empty() || bytes.len() > MAX_ENTRY {
            return;
        }
        if fs::create_dir_all(&self.dir).is_err() {
            return;
        }
        restrict(&self.dir, true);
        let path = self.path_for(url);
        let temp = self.dir.join(format!(
            "{}.{}.tmp",
            file_name(url),
            self.writes.load(Ordering::Relaxed)
        ));
        let written = fs::File::create(&temp).and_then(|mut file| {
            file.write_all(&encode(url, bytes))?;
            file.sync_all()
        });
        if written.is_err() || fs::rename(&temp, &path).is_err() {
            let _ = fs::remove_file(&temp);
            return;
        }
        restrict(&path, false);
        if self.writes.fetch_add(1, Ordering::Relaxed) % EVICT_EVERY == 0 {
            self.evict();
        }
    }

    /// Delete expired entries, stray temporary files and, when still over the
    /// limit, the least recently used entries.
    pub fn evict(&self) {
        let Ok(read) = fs::read_dir(&self.dir) else {
            return;
        };
        let now = SystemTime::now();
        let mut files: Vec<(SystemTime, u64, PathBuf)> = Vec::new();
        for entry in read.flatten() {
            let path = entry.path();
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let used = meta.modified().unwrap_or(UNIX_EPOCH);
            let age = now.duration_since(used).unwrap_or_default();
            let temporary = path.extension().is_some_and(|ext| ext == "tmp");
            if (temporary && age > Duration::from_secs(600)) || age > Kind::Font.lifetime() {
                let _ = fs::remove_file(&path);
                continue;
            }
            if !temporary {
                files.push((used, meta.len(), path));
            }
        }
        let mut total: u64 = files.iter().map(|(_, size, _)| size).sum();
        if total <= self.max_bytes {
            return;
        }
        files.sort_by_key(|(used, _, _)| *used);
        for (_, size, path) in files {
            if total <= self.max_bytes * 3 / 4 {
                break;
            }
            if fs::remove_file(&path).is_ok() {
                total = total.saturating_sub(size);
            }
        }
    }

    /// Total bytes held, for tests and diagnostics.
    pub fn size(&self) -> u64 {
        fs::read_dir(&self.dir)
            .map(|read| {
                read.flatten()
                    .filter_map(|entry| entry.metadata().ok())
                    .filter(|meta| meta.is_file())
                    .map(|meta| meta.len())
                    .sum()
            })
            .unwrap_or(0)
    }

    fn path_for(&self, url: &str) -> PathBuf {
        self.dir.join(format!("{}.bin", file_name(url)))
    }
}

/// A stable file name for an address. Not a security boundary: the address is
/// stored inside the file and compared on every read.
fn file_name(url: &str) -> String {
    format!("{:016x}", fnv(url.as_bytes()))
}

/// 64-bit FNV-1a. Unlike the standard hasher it gives the same answer in
/// every build, so cached files stay findable after an update.
fn fnv(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

fn encode(url: &str, body: &[u8]) -> Vec<u8> {
    let saved = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let mut out = Vec::with_capacity(HEADER + url.len() + body.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&saved.to_le_bytes());
    out.extend_from_slice(&(url.len() as u32).to_le_bytes());
    out.extend_from_slice(&(body.len() as u64).to_le_bytes());
    out.extend_from_slice(&fnv(body).to_le_bytes());
    out.extend_from_slice(url.as_bytes());
    out.extend_from_slice(body);
    out
}

fn decode(data: &[u8], url: &str, kind: Kind) -> Option<Vec<u8>> {
    if data.len() < HEADER || &data[..4] != MAGIC {
        return None;
    }
    let saved = u64::from_le_bytes(data[4..12].try_into().ok()?);
    let url_len = u32::from_le_bytes(data[12..16].try_into().ok()?) as usize;
    let body_len = usize::try_from(u64::from_le_bytes(data[16..24].try_into().ok()?)).ok()?;
    let checksum = u64::from_le_bytes(data[24..32].try_into().ok()?);
    let body_at = HEADER.checked_add(url_len)?;
    if data.len() != body_at.checked_add(body_len)? || &data[HEADER..body_at] != url.as_bytes() {
        return None;
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    if now.saturating_sub(saved) > kind.lifetime().as_secs() {
        return None;
    }
    let body = &data[body_at..];
    (fnv(body) == checksum).then(|| body.to_vec())
}

#[cfg(unix)]
fn restrict(path: &Path, dir: bool) {
    use std::os::unix::fs::PermissionsExt;
    let mode = if dir { 0o700 } else { 0o600 };
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(mode));
}

#[cfg(not(unix))]
fn restrict(_path: &Path, _dir: bool) {}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rover-rc-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn stores_and_returns_bytes() {
        let dir = scratch("roundtrip");
        let cache = ResourceCache::new(dir.clone(), 1 << 20);
        assert!(cache.get("https://a.test/x.png", Kind::Image).is_none());
        cache.put("https://a.test/x.png", b"pixels");
        assert_eq!(
            cache.get("https://a.test/x.png", Kind::Image).as_deref(),
            Some(&b"pixels"[..])
        );
        assert!(cache.get("https://a.test/y.png", Kind::Image).is_none());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn ignores_addresses_that_are_not_http() {
        let dir = scratch("scheme");
        let cache = ResourceCache::new(dir.clone(), 1 << 20);
        cache.put("data:image/png;base64,AAAA", b"x");
        cache.put("file:///etc/passwd", b"x");
        assert_eq!(cache.size(), 0);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn rejects_corrupt_and_foreign_files() {
        let dir = scratch("corrupt");
        let cache = ResourceCache::new(dir.clone(), 1 << 20);
        let url = "https://a.test/f.woff2";
        cache.put(url, b"fontdata");
        let path = cache.path_for(url);
        let mut bytes = fs::read(&path).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 0xff;
        fs::write(&path, &bytes).unwrap();
        assert!(cache.get(url, Kind::Font).is_none());
        assert!(!path.exists(), "a bad entry is removed");
        // A file written for another address under the same name is refused.
        fs::write(&path, encode("https://other.test/", b"fontdata")).unwrap();
        assert!(cache.get(url, Kind::Font).is_none());
        fs::write(&path, b"junk").unwrap();
        assert!(cache.get(url, Kind::Font).is_none());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn expired_entries_are_not_returned() {
        let dir = scratch("expired");
        let cache = ResourceCache::new(dir.clone(), 1 << 20);
        let url = "https://a.test/s.css";
        let mut data = encode(url, b"body{}");
        data[4..12].copy_from_slice(&0u64.to_le_bytes());
        fs::create_dir_all(&dir).unwrap();
        fs::write(cache.path_for(url), data).unwrap();
        assert!(cache.get(url, Kind::Sheet).is_none());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn oldest_entries_go_first_when_over_the_limit() {
        let dir = scratch("evict");
        let cache = ResourceCache::new(dir.clone(), 4000);
        let body = vec![7u8; 1000];
        for index in 0..8 {
            cache.put(&format!("https://a.test/{index}.png"), &body);
            std::thread::sleep(Duration::from_millis(15));
        }
        cache.evict();
        assert!(cache.size() <= 4000, "size is {}", cache.size());
        assert!(
            cache.get("https://a.test/7.png", Kind::Image).is_some(),
            "the newest entry stays"
        );
        assert!(cache.get("https://a.test/0.png", Kind::Image).is_none());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn file_names_are_stable() {
        assert_eq!(file_name("https://a.test/"), file_name("https://a.test/"));
        assert_ne!(file_name("https://a.test/1"), file_name("https://a.test/2"));
        assert_eq!(fnv(b""), 0xcbf2_9ce4_8422_2325);
    }
}
