//! On-disk cache of streamed files with least-recently-used eviction.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

use sha2::{Digest, Sha256};

use crate::error::{io_err, Result};
use crate::fetch::Fetcher;
use crate::text::sanitize_file_name;

/// Files are stored flat as `<hash of key>-<sanitized name>`; the file's
/// modification time doubles as its "last used" stamp.
pub struct FileCache {
    dir: PathBuf,
    limit_bytes: AtomicU64,
}

fn key_hash(key: &str) -> String {
    let digest = Sha256::digest(key.as_bytes());
    digest.iter().take(10).map(|b| format!("{b:02x}")).collect()
}

fn touch(path: &Path) {
    if let Ok(file) = fs::File::options().append(true).open(path) {
        let _ = file.set_modified(SystemTime::now());
    }
}

impl FileCache {
    pub fn new(dir: impl Into<PathBuf>, limit_bytes: u64) -> Result<Self> {
        let dir = dir.into();
        fs::create_dir_all(&dir).map_err(io_err(&dir))?;
        Ok(FileCache { dir, limit_bytes: AtomicU64::new(limit_bytes) })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn limit_bytes(&self) -> u64 {
        self.limit_bytes.load(Ordering::Relaxed)
    }

    pub fn set_limit_bytes(&self, limit: u64) {
        self.limit_bytes.store(limit, Ordering::Relaxed);
    }

    /// Where the entry for `key` lives (whether or not it exists yet).
    pub fn path_for(&self, key: &str, file_name: &str) -> PathBuf {
        self.dir.join(format!("{}-{}", key_hash(key), sanitize_file_name(file_name)))
    }

    /// The cached file for `key`, marking it as just used.
    pub fn get(&self, key: &str, file_name: &str) -> Option<PathBuf> {
        let path = self.path_for(key, file_name);
        if path.is_file() {
            touch(&path);
            Some(path)
        } else {
            None
        }
    }

    /// Return the cached file for `key`, or create it by calling `fill`
    /// with the destination path. Afterwards older entries are evicted to
    /// get back under the limit; the entry just returned is never evicted.
    pub fn get_or_insert_with(
        &self,
        key: &str,
        file_name: &str,
        fill: impl FnOnce(&Path) -> Result<()>,
    ) -> Result<PathBuf> {
        if let Some(path) = self.get(key, file_name) {
            return Ok(path);
        }
        let path = self.path_for(key, file_name);
        fill(&path)?;
        touch(&path);
        self.evict(&[&path]);
        Ok(path)
    }

    /// Download `url` into the cache under `key` unless it is already there.
    pub fn fetch(
        &self,
        fetcher: &dyn Fetcher,
        key: &str,
        url: &str,
        file_name: &str,
        max_bytes: u64,
        progress: &dyn Fn(u64, Option<u64>),
    ) -> Result<PathBuf> {
        self.get_or_insert_with(key, file_name, |dest| {
            fetcher.download(url, dest, max_bytes, progress).map(|_| ())
        })
    }

    /// Drop the entry for `key` (e.g. a download that turned out to be an
    /// error page rather than the file).
    pub fn remove(&self, key: &str, file_name: &str) {
        let _ = fs::remove_file(self.path_for(key, file_name));
    }

    fn entries(&self) -> Vec<(PathBuf, u64, SystemTime)> {
        let Ok(read) = fs::read_dir(&self.dir) else { return Vec::new() };
        read.filter_map(|entry| {
            let entry = entry.ok()?;
            let meta = entry.metadata().ok()?;
            if !meta.is_file() {
                return None;
            }
            Some((entry.path(), meta.len(), meta.modified().unwrap_or(SystemTime::UNIX_EPOCH)))
        })
        .collect()
    }

    /// Bytes currently held.
    pub fn usage(&self) -> u64 {
        self.entries().iter().map(|(_, size, _)| size).sum()
    }

    /// Delete least-recently-used files until usage fits the limit, never
    /// touching `keep`. Abandoned `.part` files go first. Returns bytes freed.
    pub fn evict(&self, keep: &[&Path]) -> u64 {
        let limit = self.limit_bytes();
        let mut entries = self.entries();
        let mut usage: u64 = entries.iter().map(|(_, size, _)| size).sum();
        // Oldest first; stale partial downloads before everything else.
        entries.sort_by_key(|(path, _, modified)| {
            let partial = path.extension().is_some_and(|e| e == "part");
            (!partial, *modified)
        });
        let mut freed = 0;
        for (path, size, _) in entries {
            if usage <= limit {
                break;
            }
            if keep.iter().any(|k| *k == path) {
                continue;
            }
            if fs::remove_file(&path).is_ok() {
                usage -= size;
                freed += size;
            }
        }
        freed
    }

    /// Remove every cached file. Returns bytes freed.
    pub fn clear(&self) -> u64 {
        let mut freed = 0;
        for (path, size, _) in self.entries() {
            if fs::remove_file(&path).is_ok() {
                freed += size;
            }
        }
        freed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fetch::MockFetcher;
    use std::time::Duration;

    fn set_age(path: &Path, seconds_ago: u64) {
        let file = fs::File::options().append(true).open(path).unwrap();
        file.set_modified(SystemTime::now() - Duration::from_secs(seconds_ago)).unwrap();
    }

    #[test]
    fn download_is_cached_and_reused() {
        let dir = tempfile::tempdir().unwrap();
        let cache = FileCache::new(dir.path().join("files"), 1 << 20).unwrap();
        let mock = MockFetcher::new().with("http://x/a.mod", vec![1u8; 100]);
        let p1 =
            cache.fetch(&mock, "http://x/a.mod", "http://x/a.mod", "a.mod", 1000, &|_, _| {}).unwrap();
        mock.set_offline(true);
        let p2 =
            cache.fetch(&mock, "http://x/a.mod", "http://x/a.mod", "a.mod", 1000, &|_, _| {}).unwrap();
        assert_eq!(p1, p2);
        assert_eq!(mock.requests().len(), 1);
        assert!(p1.file_name().unwrap().to_string_lossy().ends_with("-a.mod"));
        assert_eq!(cache.usage(), 100);
    }

    #[test]
    fn hostile_names_stay_inside_the_cache_dir() {
        let dir = tempfile::tempdir().unwrap();
        let cache = FileCache::new(dir.path().join("files"), 1 << 20).unwrap();
        let path = cache.path_for("k", "../../../etc/passwd");
        assert_eq!(path.parent().unwrap(), cache.dir());
        assert!(path.file_name().unwrap().to_string_lossy().ends_with("-passwd"));
    }

    #[test]
    fn lru_eviction_removes_oldest_first_and_spares_the_newcomer() {
        let dir = tempfile::tempdir().unwrap();
        let cache = FileCache::new(dir.path().join("files"), 250).unwrap();
        let put = |key: &str| {
            cache
                .get_or_insert_with(key, &format!("{key}.mod"), |dest| {
                    fs::write(dest, vec![0u8; 100]).map_err(io_err(dest))
                })
                .unwrap()
        };
        let a = put("a");
        set_age(&a, 300);
        let b = put("b");
        set_age(&b, 200);
        assert_eq!(cache.usage(), 200);

        // Using `a` makes `b` the least recently used.
        assert!(cache.get("a", "a.mod").is_some());
        let c = put("c");
        assert!(a.exists(), "recently used entry must survive");
        assert!(!b.exists(), "least recently used entry must be evicted");
        assert!(c.exists());
        assert_eq!(cache.usage(), 200);

        // An entry larger than the whole limit is still returned to the caller.
        cache.set_limit_bytes(50);
        let d = put("d");
        assert!(d.exists());
        assert!(!a.exists() && !c.exists());
        assert_eq!(cache.usage(), 100);

        assert_eq!(cache.clear(), 100);
        assert_eq!(cache.usage(), 0);
    }

    #[test]
    fn failed_fill_leaves_nothing_behind() {
        let dir = tempfile::tempdir().unwrap();
        let cache = FileCache::new(dir.path().join("files"), 1 << 20).unwrap();
        let mock = MockFetcher::new();
        assert!(cache.fetch(&mock, "k", "http://x/missing.xm", "missing.xm", 10, &|_, _| {}).is_err());
        assert_eq!(cache.usage(), 0);
        assert!(cache.get("k", "missing.xm").is_none());
    }
}
