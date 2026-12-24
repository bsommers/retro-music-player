//! Locating and fetching the General MIDI SoundFont.
//!
//! The player always has a built-in font to fall back on, so everything
//! here is optional: `resolve` returning `None` is a normal state.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::error::{io_err, LibraryError, Result};
use crate::fetch::{Fetcher, Progress};
use crate::text::{sanitize_file_name, url_file_name};

/// No GM SoundFont worth fetching is larger than this.
const MAX_SOUNDFONT_BYTES: u64 = 512 * 1024 * 1024;

pub struct SoundFontManager {
    configured: Option<PathBuf>,
    dir: PathBuf,
}

/// Whether `path` starts with a RIFF `sfbk` header.
pub fn is_soundfont(path: &Path) -> bool {
    let mut head = [0u8; 12];
    match fs::File::open(path).and_then(|mut f| f.read_exact(&mut head)) {
        Ok(()) => &head[..4] == b"RIFF" && &head[8..] == b"sfbk",
        Err(_) => false,
    }
}

impl SoundFontManager {
    /// `configured` is `settings.soundfont_path` (already tilde-expanded);
    /// `dir` is where fetched fonts are kept.
    pub fn new(configured: Option<PathBuf>, dir: impl Into<PathBuf>) -> Self {
        SoundFontManager { configured, dir: dir.into() }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The configured font if it exists, else the most recently fetched
    /// one, else `None` (use the built-in font).
    pub fn resolve(&self) -> Option<PathBuf> {
        if let Some(path) = self.configured.as_ref().filter(|p| p.is_file()) {
            return Some(path.clone());
        }
        self.fetched()
    }

    /// The configured path, if one is set but no file is there (worth a
    /// warning in the UI).
    pub fn missing_configured(&self) -> Option<&Path> {
        self.configured.as_deref().filter(|p| !p.is_file())
    }

    /// The newest `.sf2` in the fetch directory.
    pub fn fetched(&self) -> Option<PathBuf> {
        let entries = fs::read_dir(&self.dir).ok()?;
        entries
            .flatten()
            .filter_map(|entry| {
                let path = entry.path();
                let is_sf2 = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("sf2"));
                let meta = entry.metadata().ok()?;
                (is_sf2 && meta.is_file()).then(|| (meta.modified().ok(), path))
            })
            .max_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)))
            .map(|(_, path)| path)
    }

    /// Download the font at `url` into the fetch directory and verify it is
    /// a SoundFont. An already-fetched copy is reused.
    pub fn fetch(
        &self,
        fetcher: &dyn Fetcher,
        url: &str,
        progress: &dyn Fn(Progress),
    ) -> Result<PathBuf> {
        let url = url.trim();
        if url.is_empty() {
            return Err(LibraryError::Unsupported(
                "no SoundFont download URL is configured (settings.soundfont_url)".into(),
            ));
        }
        let mut name = sanitize_file_name(&url_file_name(url));
        if !name.to_ascii_lowercase().ends_with(".sf2") {
            name.push_str(".sf2");
        }
        fs::create_dir_all(&self.dir).map_err(io_err(&self.dir))?;
        let dest = self.dir.join(&name);
        if is_soundfont(&dest) {
            return Ok(dest);
        }
        let label = format!("Downloading {name}");
        fetcher.download(url, &dest, MAX_SOUNDFONT_BYTES, &|done, total| {
            progress(Progress { message: label.clone(), done, total })
        })?;
        if !is_soundfont(&dest) {
            let _ = fs::remove_file(&dest);
            return Err(LibraryError::Unsupported(format!(
                "{url} did not deliver a SoundFont (.sf2) file"
            )));
        }
        Ok(dest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fetch::MockFetcher;

    fn fake_sf2() -> Vec<u8> {
        let mut bytes = b"RIFF\x10\0\0\0sfbkLIST".to_vec();
        bytes.extend_from_slice(&[0u8; 32]);
        bytes
    }

    #[test]
    fn resolution_order() {
        let dir = tempfile::tempdir().unwrap();
        let fonts = dir.path().join("soundfonts");
        let configured = dir.path().join("mine.sf2");

        let manager = SoundFontManager::new(Some(configured.clone()), &fonts);
        assert_eq!(manager.resolve(), None, "nothing anywhere: built-in font");
        assert_eq!(manager.missing_configured(), Some(configured.as_path()));

        fs::create_dir_all(&fonts).unwrap();
        fs::write(fonts.join("notes.txt"), b"x").unwrap();
        fs::write(fonts.join("fetched.sf2"), fake_sf2()).unwrap();
        assert_eq!(manager.resolve(), Some(fonts.join("fetched.sf2")));

        fs::write(&configured, fake_sf2()).unwrap();
        assert_eq!(manager.resolve(), Some(configured));
        assert_eq!(manager.missing_configured(), None);
    }

    #[test]
    fn fetch_verifies_and_reuses() {
        let dir = tempfile::tempdir().unwrap();
        let manager = SoundFontManager::new(None, dir.path().join("soundfonts"));
        let url = "https://example.org/fonts/General%20User.sf2";
        let mock = MockFetcher::new().with(url, fake_sf2());

        let calls = std::sync::Mutex::new(0);
        let path = manager.fetch(&mock, url, &|_| *calls.lock().unwrap() += 1).unwrap();
        assert_eq!(path, dir.path().join("soundfonts").join("General User.sf2"));
        assert!(*calls.lock().unwrap() > 0);
        assert_eq!(manager.resolve(), Some(path.clone()));

        mock.set_offline(true);
        assert_eq!(manager.fetch(&mock, url, &|_| {}).unwrap(), path);
        assert_eq!(mock.requests().len(), 1);
    }

    #[test]
    fn fetch_rejects_things_that_are_not_soundfonts() {
        let dir = tempfile::tempdir().unwrap();
        let manager = SoundFontManager::new(None, dir.path().join("soundfonts"));
        let mock = MockFetcher::new().with("https://example.org/font", "<html>404</html>");
        let err = manager.fetch(&mock, "https://example.org/font", &|_| {}).unwrap_err();
        assert!(matches!(err, LibraryError::Unsupported(_)), "{err}");
        assert_eq!(manager.resolve(), None);
        assert!(matches!(manager.fetch(&mock, "  ", &|_| {}), Err(LibraryError::Unsupported(_))));
        assert!(matches!(
            manager.fetch(&mock, "https://example.org/missing.sf2", &|_| {}),
            Err(LibraryError::Http { status: 404, .. })
        ));
    }
}
