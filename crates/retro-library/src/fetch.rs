//! HTTP access behind a trait so every source can be tested offline.

use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::error::{io_err, LibraryError, Result};

/// Generic client name: identifies the app, never the user.
pub const USER_AGENT: &str =
    concat!("Mozilla/5.0 (compatible; RetroMusicPlayer/", env!("CARGO_PKG_VERSION"), ")");

/// Largest HTML page a source will read.
pub const MAX_PAGE_BYTES: u64 = 8 * 1024 * 1024;

/// Progress of a long operation, handed to GUI callbacks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Progress {
    pub message: String,
    /// Bytes (downloads) or items (indexing) finished so far.
    pub done: u64,
    pub total: Option<u64>,
}

impl Progress {
    pub fn message(message: impl Into<String>) -> Self {
        Progress { message: message.into(), done: 0, total: None }
    }

    pub fn fraction(&self) -> Option<f32> {
        match self.total {
            Some(total) if total > 0 => Some((self.done as f32 / total as f32).min(1.0)),
            _ => None,
        }
    }
}

pub trait Fetcher: Send + Sync {
    /// GET a page as text (capped at [`MAX_PAGE_BYTES`]).
    fn get_text(&self, url: &str) -> Result<String>;

    /// GET `url` into `dest`, failing with [`LibraryError::TooLarge`] rather
    /// than writing more than `max_bytes`. `dest` only appears once the
    /// download is complete. Returns the byte count.
    fn download(
        &self,
        url: &str,
        dest: &Path,
        max_bytes: u64,
        progress: &dyn Fn(u64, Option<u64>),
    ) -> Result<u64>;
}

/// Bytes are text if they are UTF-8; otherwise treat them as Latin-1, which
/// is what the older sites serve.
fn decode_text(bytes: Vec<u8>) -> String {
    match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(e) => e.into_bytes().iter().map(|&b| b as char).collect(),
    }
}

fn part_path(dest: &Path) -> PathBuf {
    PathBuf::from(format!("{}.part", dest.display()))
}

/// Copy `reader` to `dest` through a `.part` file, enforcing `max_bytes`.
fn write_capped(
    what: &str,
    reader: &mut dyn Read,
    dest: &Path,
    max_bytes: u64,
    total: Option<u64>,
    progress: &dyn Fn(u64, Option<u64>),
) -> Result<u64> {
    if let Some(parent) = dest.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(io_err(parent))?;
    }
    let part = part_path(dest);
    let result = (|| -> Result<u64> {
        let mut file = fs::File::create(&part).map_err(io_err(&part))?;
        let mut buf = vec![0u8; 64 * 1024];
        let mut done = 0u64;
        loop {
            let n = reader.read(&mut buf).map_err(|e| LibraryError::Network {
                url: what.to_string(),
                message: e.to_string(),
            })?;
            if n == 0 {
                break;
            }
            done += n as u64;
            if done > max_bytes {
                return Err(LibraryError::TooLarge { what: what.to_string(), limit: max_bytes });
            }
            file.write_all(&buf[..n]).map_err(io_err(&part))?;
            progress(done, total);
        }
        file.flush().map_err(io_err(&part))?;
        drop(file);
        fs::rename(&part, dest).map_err(io_err(dest))?;
        Ok(done)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&part);
    }
    result
}

/// The real client: rustls, timeouts, redirects, and a small per-host delay
/// so indexing never hammers a hobbyist server.
pub struct HttpFetcher {
    agent: ureq::Agent,
    min_interval: Duration,
    last_request: Mutex<HashMap<String, Instant>>,
}

impl Default for HttpFetcher {
    fn default() -> Self {
        Self::new()
    }
}

impl HttpFetcher {
    pub fn new() -> Self {
        let config = ureq::Agent::config_builder()
            .user_agent(USER_AGENT)
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_recv_response(Some(Duration::from_secs(30)))
            .max_redirects(8)
            .build();
        HttpFetcher {
            agent: ureq::Agent::new_with_config(config),
            min_interval: Duration::from_millis(350),
            last_request: Mutex::new(HashMap::new()),
        }
    }

    fn check_url(url: &str) -> Result<url::Url> {
        let parsed = url::Url::parse(url).map_err(|e| LibraryError::Network {
            url: url.to_string(),
            message: e.to_string(),
        })?;
        match parsed.scheme() {
            "http" | "https" => {
                // Fragments are for the client only; never send them.
                let mut parsed = parsed;
                parsed.set_fragment(None);
                Ok(parsed)
            }
            other => Err(LibraryError::Unsupported(format!(
                "refusing to fetch {url}: scheme '{other}' is not http or https"
            ))),
        }
    }

    /// Sleep if the same host was contacted less than `min_interval` ago.
    fn throttle(&self, url: &url::Url) {
        let host = url.host_str().unwrap_or("").to_string();
        let wait = {
            let mut last = self.last_request.lock().unwrap_or_else(|e| e.into_inner());
            let now = Instant::now();
            let ready_at = last.get(&host).map_or(now, |t| *t + self.min_interval).max(now);
            last.insert(host, ready_at);
            ready_at - now
        };
        if !wait.is_zero() {
            std::thread::sleep(wait);
        }
    }

    fn map_err(url: &str, e: ureq::Error) -> LibraryError {
        match e {
            ureq::Error::StatusCode(status) => LibraryError::Http { url: url.to_string(), status },
            other => LibraryError::Network { url: url.to_string(), message: other.to_string() },
        }
    }
}

impl Fetcher for HttpFetcher {
    fn get_text(&self, url: &str) -> Result<String> {
        let parsed = Self::check_url(url)?;
        self.throttle(&parsed);
        let response = self
            .agent
            .get(parsed.as_str())
            .config()
            .timeout_global(Some(Duration::from_secs(60)))
            .build()
            .call()
            .map_err(|e| Self::map_err(url, e))?;
        let mut bytes = Vec::new();
        response
            .into_body()
            .into_reader()
            .take(MAX_PAGE_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| LibraryError::Network { url: url.to_string(), message: e.to_string() })?;
        if bytes.len() as u64 > MAX_PAGE_BYTES {
            return Err(LibraryError::TooLarge { what: url.to_string(), limit: MAX_PAGE_BYTES });
        }
        Ok(decode_text(bytes))
    }

    fn download(
        &self,
        url: &str,
        dest: &Path,
        max_bytes: u64,
        progress: &dyn Fn(u64, Option<u64>),
    ) -> Result<u64> {
        let parsed = Self::check_url(url)?;
        self.throttle(&parsed);
        let response = self
            .agent
            .get(parsed.as_str())
            .config()
            .timeout_global(Some(Duration::from_secs(45 * 60)))
            .build()
            .call()
            .map_err(|e| Self::map_err(url, e))?;
        let total = response.body().content_length();
        if matches!(total, Some(len) if len > max_bytes) {
            return Err(LibraryError::TooLarge { what: url.to_string(), limit: max_bytes });
        }
        let mut reader = response.into_body().into_reader();
        write_capped(url, &mut reader, dest, max_bytes, total, progress)
    }
}

/// In-memory fetcher for tests: canned responses per URL, a switch to
/// simulate being offline, and a log of what was requested.
#[derive(Default)]
pub struct MockFetcher {
    responses: Mutex<HashMap<String, Vec<u8>>>,
    offline: Mutex<bool>,
    requests: Mutex<Vec<String>>,
}

impl MockFetcher {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with(self, url: &str, body: impl Into<Vec<u8>>) -> Self {
        self.insert(url, body);
        self
    }

    pub fn insert(&self, url: &str, body: impl Into<Vec<u8>>) {
        self.responses.lock().unwrap().insert(url.to_string(), body.into());
    }

    /// While offline every request fails like a dead network would.
    pub fn set_offline(&self, offline: bool) {
        *self.offline.lock().unwrap() = offline;
    }

    /// URLs requested so far, in order.
    pub fn requests(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }

    fn respond(&self, url: &str) -> Result<Vec<u8>> {
        self.requests.lock().unwrap().push(url.to_string());
        if *self.offline.lock().unwrap() {
            return Err(LibraryError::Network {
                url: url.to_string(),
                message: "network is unreachable (mock offline)".into(),
            });
        }
        self.responses
            .lock()
            .unwrap()
            .get(url)
            .cloned()
            .ok_or_else(|| LibraryError::Http { url: url.to_string(), status: 404 })
    }
}

impl Fetcher for MockFetcher {
    fn get_text(&self, url: &str) -> Result<String> {
        self.respond(url).map(decode_text)
    }

    fn download(
        &self,
        url: &str,
        dest: &Path,
        max_bytes: u64,
        progress: &dyn Fn(u64, Option<u64>),
    ) -> Result<u64> {
        let body = self.respond(url)?;
        let total = Some(body.len() as u64);
        write_capped(url, &mut body.as_slice(), dest, max_bytes, total, progress)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latin1_pages_are_decoded() {
        assert_eq!(decode_text(vec![b'S', 0xF8, b'r', b'e', b'n']), "Søren");
        assert_eq!(decode_text("Søren".as_bytes().to_vec()), "Søren");
    }

    #[test]
    fn mock_download_enforces_cap_and_leaves_no_partial_file() {
        let dir = tempfile::tempdir().unwrap();
        let mock = MockFetcher::new().with("http://x/big", vec![7u8; 1000]);
        let dest = dir.path().join("sub").join("big.bin");

        let err = mock.download("http://x/big", &dest, 999, &|_, _| {}).unwrap_err();
        assert!(matches!(err, LibraryError::TooLarge { limit: 999, .. }));
        assert!(!dest.exists());
        assert!(!part_path(&dest).exists());

        let seen = Mutex::new(Vec::new());
        let n = mock
            .download("http://x/big", &dest, 1000, &|done, total| {
                seen.lock().unwrap().push((done, total))
            })
            .unwrap();
        assert_eq!(n, 1000);
        assert_eq!(fs::read(&dest).unwrap().len(), 1000);
        assert_eq!(seen.lock().unwrap().last(), Some(&(1000, Some(1000))));
    }

    #[test]
    fn mock_offline_and_missing() {
        let mock = MockFetcher::new().with("http://x/a", "hello");
        assert_eq!(mock.get_text("http://x/a").unwrap(), "hello");
        assert!(matches!(mock.get_text("http://x/b"), Err(LibraryError::Http { status: 404, .. })));
        mock.set_offline(true);
        assert!(matches!(mock.get_text("http://x/a"), Err(LibraryError::Network { .. })));
        assert_eq!(mock.requests().len(), 3);
    }

    #[test]
    fn real_fetcher_rejects_non_http_schemes_without_touching_the_network() {
        let fetcher = HttpFetcher::new();
        assert!(matches!(fetcher.get_text("file:///etc/passwd"), Err(LibraryError::Unsupported(_))));
        assert!(matches!(fetcher.get_text("not a url"), Err(LibraryError::Network { .. })));
    }
}
