//! `local_folder`: tracks already on this machine.

use std::fs;
use std::path::{Path, PathBuf};

use crate::config::{expand_tilde, LibrarySource};
use crate::error::{io_err, LibraryError, Result};
use crate::sources::{Source, SourceContext};
use crate::track::Track;

const MAX_DEPTH: usize = 16;
const MAX_FILES: usize = 200_000;

pub struct LocalFolderSource {
    source_id: String,
    root: PathBuf,
}

impl LocalFolderSource {
    pub fn new(config: &LibrarySource) -> Result<Self> {
        let path = config.path.as_deref().map(str::trim).filter(|p| !p.is_empty()).ok_or_else(|| {
            LibraryError::Unsupported(format!("library '{}' has no folder path", config.id))
        })?;
        Ok(LocalFolderSource { source_id: config.id.clone(), root: expand_tilde(path) })
    }
}

impl Source for LocalFolderSource {
    fn browse(&self, ctx: &SourceContext<'_>) -> Result<Vec<Track>> {
        fs::create_dir_all(&self.root).map_err(io_err(&self.root))?;
        ctx.report(format!("Scanning {}", self.root.display()));
        Ok(scan_folder(&self.source_id, &self.root))
    }
}

/// Recursively collect playable files under `root`, sorted by path.
/// Unreadable directories, hidden entries and symlinked directories are
/// skipped; a missing root yields an empty list.
pub fn scan_folder(source_id: &str, root: &Path) -> Vec<Track> {
    let mut tracks = Vec::new();
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name();
            if name.to_string_lossy().starts_with('.') {
                continue;
            }
            // `file_type` does not follow symlinks, so linked directories
            // (and the cycles they can form) are never descended into.
            let Ok(file_type) = entry.file_type() else { continue };
            if file_type.is_dir() {
                if depth < MAX_DEPTH {
                    stack.push((path, depth + 1));
                }
            } else if file_type.is_file() || path.is_file() {
                if let Some(track) = Track::local(source_id, &path, root) {
                    tracks.push(track);
                }
            }
            if tracks.len() >= MAX_FILES {
                break;
            }
        }
    }
    tracks.sort_by_cached_key(|t| t.id.to_lowercase());
    tracks
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::SourceKind;
    use crate::fetch::MockFetcher;
    use crate::sources::testing::Harness;
    use crate::track::TrackFormat;

    #[test]
    fn scans_recursively_for_supported_files_only() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("RetroTracks");
        let write = |rel: &str| {
            let p = root.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, b"12345").unwrap();
        };
        write("zak.mid");
        write("Games/Turrican/title.MOD");
        write("Games/Turrican/cover.jpg");
        write("Amiga/mod.hymn");
        write("Chip/tune.ahx");
        write(".hidden/secret.xm");
        write("notes.txt");

        let config = LibrarySource {
            path: Some(root.to_string_lossy().into_owned()),
            ..LibrarySource::new("local", "Local", SourceKind::LocalFolder)
        };
        let source = LocalFolderSource::new(&config).unwrap();
        let harness = Harness::new();
        let tracks = harness.run(&MockFetcher::new(), |ctx| source.browse(ctx)).unwrap();

        let ids: Vec<&str> = tracks.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["Amiga/mod.hymn", "Chip/tune.ahx", "Games/Turrican/title.MOD", "zak.mid"]);
        let title = &tracks[2];
        assert_eq!(title.format, TrackFormat::Mod);
        assert_eq!(title.title, "title");
        assert_eq!(title.collection, "Games/Turrican");
        assert_eq!(title.size, Some(5));
        assert_eq!(title.local_path.as_deref(), Some(root.join("Games/Turrican/title.MOD").as_path()));
        assert!(title.is_local() && title.download_url.is_empty());
        assert_eq!(tracks[0].format, TrackFormat::Mod);
        assert_eq!(tracks[1].format, TrackFormat::Ahx);
    }

    #[test]
    fn missing_folder_is_created_and_empty() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("does").join("not").join("exist");
        let config = LibrarySource {
            path: Some(root.to_string_lossy().into_owned()),
            ..LibrarySource::new("local", "Local", SourceKind::LocalFolder)
        };
        let source = LocalFolderSource::new(&config).unwrap();
        let harness = Harness::new();
        assert!(harness.run(&MockFetcher::new(), |ctx| source.browse(ctx)).unwrap().is_empty());
        assert!(root.is_dir());
        assert!(LocalFolderSource::new(&LibrarySource::new("l", "L", SourceKind::LocalFolder)).is_err());
    }
}
