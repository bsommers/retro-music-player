use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// File format of a track, derived from its file name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrackFormat {
    Mid,
    Mod,
    Xm,
    It,
    S3m,
    Ahx,
    /// Another tracker format the module decoder may still play (MED, MPTM, ...).
    Other,
}

/// Lesser-used module formats that are still worth listing. They are
/// reported as [`TrackFormat::Other`].
const OTHER_TRACKER_EXTENSIONS: &[&str] = &[
    "mptm", "med", "mmd0", "mmd1", "mmd2", "mmd3", "mtm", "669", "stm", "okt", "ult", "far",
    "amf", "dbm", "dmf", "mdl", "ptm", "psm", "umx", "digi", "gdm", "imf", "j2b", "sfx", "wow",
    "dsm", "ams", "mt2", "plm", "stk", "nst", "m15", "symmod",
];

impl TrackFormat {
    pub const ALL: [TrackFormat; 7] =
        [Self::Mid, Self::Mod, Self::Xm, Self::It, Self::S3m, Self::Ahx, Self::Other];

    /// Classify a bare extension (no dot, any case). `None` means the file
    /// is not music this player handles.
    pub fn from_extension(ext: &str) -> Option<Self> {
        let ext = ext.to_ascii_lowercase();
        Some(match ext.as_str() {
            "mid" | "midi" | "rmi" => Self::Mid,
            "mod" => Self::Mod,
            "xm" => Self::Xm,
            "it" => Self::It,
            "s3m" => Self::S3m,
            "ahx" | "hvl" => Self::Ahx,
            other if OTHER_TRACKER_EXTENSIONS.contains(&other) => Self::Other,
            _ => return None,
        })
    }

    /// Classify a file name. Understands Amiga-style prefixes (`mod.title`).
    pub fn from_file_name(name: &str) -> Option<Self> {
        let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
        if let Some((stem, ext)) = base.rsplit_once('.') {
            if !stem.is_empty() {
                if let Some(format) = Self::from_extension(ext) {
                    return Some(format);
                }
            }
        }
        let (prefix, rest) = base.split_once('.')?;
        if rest.is_empty() {
            return None;
        }
        match prefix.to_ascii_lowercase().as_str() {
            "mod" => Some(Self::Mod),
            "xm" => Some(Self::Xm),
            "s3m" => Some(Self::S3m),
            "ahx" | "hvl" => Some(Self::Ahx),
            "med" | "okt" | "stk" => Some(Self::Other),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Mid => "MID",
            Self::Mod => "MOD",
            Self::Xm => "XM",
            Self::It => "IT",
            Self::S3m => "S3M",
            Self::Ahx => "AHX",
            Self::Other => "Other",
        }
    }

    pub fn is_midi(self) -> bool {
        self == Self::Mid
    }

    pub fn is_tracker(self) -> bool {
        !self.is_midi()
    }

    pub(crate) fn as_db(self) -> &'static str {
        match self {
            Self::Mid => "mid",
            Self::Mod => "mod",
            Self::Xm => "xm",
            Self::It => "it",
            Self::S3m => "s3m",
            Self::Ahx => "ahx",
            Self::Other => "other",
        }
    }

    pub(crate) fn from_db(s: &str) -> Self {
        Self::from_extension(s).unwrap_or(Self::Other)
    }
}

/// The format filter offered next to the search bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FormatFilter {
    #[default]
    All,
    /// MIDI files only.
    Mid,
    /// MOD / XM / IT / S3M / AHX and other tracker modules.
    Tracker,
    /// Only tracks already on disk in a local folder.
    Local,
}

impl FormatFilter {
    pub const ALL: [FormatFilter; 4] = [Self::All, Self::Mid, Self::Tracker, Self::Local];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Mid => "MID",
            Self::Tracker => "MOD/Tracker",
            Self::Local => "Local",
        }
    }

    pub fn matches(self, track: &Track) -> bool {
        match self {
            Self::All => true,
            Self::Mid => track.format.is_midi(),
            Self::Tracker => track.format.is_tracker(),
            Self::Local => track.is_local(),
        }
    }
}

/// One playable entry in a catalog, or an archive ("album") that expands
/// into several.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Track {
    /// Unique within its source and stable across refreshes.
    pub id: String,
    pub source_id: String,
    pub title: String,
    /// Game, package or folder the track belongs to.
    pub collection: String,
    pub author: String,
    pub format: TrackFormat,
    /// File name to use when the track is saved (not yet sanitized).
    pub file_name: String,
    /// Where the bytes come from. For archive members this is the archive.
    /// Empty for local files.
    pub download_url: String,
    pub size: Option<u64>,
    /// Path inside the archive at `download_url`, when the track is a member.
    pub archive_member: Option<String>,
    /// `download_url` is an archive whose members are not indexed yet; call
    /// `Library::expand` to list them. `format` is then only a hint.
    pub is_archive: bool,
    /// Set for tracks that already live on disk.
    pub local_path: Option<PathBuf>,
}

impl Track {
    /// A remote single-file track; the format is taken from `file_name`.
    pub fn remote(
        source_id: &str,
        id: impl Into<String>,
        title: impl Into<String>,
        file_name: impl Into<String>,
        download_url: impl Into<String>,
    ) -> Self {
        let file_name = file_name.into();
        Track {
            id: id.into(),
            source_id: source_id.to_string(),
            title: title.into(),
            collection: String::new(),
            author: String::new(),
            format: TrackFormat::from_file_name(&file_name).unwrap_or(TrackFormat::Other),
            file_name,
            download_url: download_url.into(),
            size: None,
            archive_member: None,
            is_archive: false,
            local_path: None,
        }
    }

    /// A file already on disk.
    pub fn local(source_id: &str, path: &Path, root: &Path) -> Option<Self> {
        let file_name = path.file_name()?.to_string_lossy().into_owned();
        let format = TrackFormat::from_file_name(&file_name)?;
        let relative = path.strip_prefix(root).unwrap_or(path);
        let collection = relative
            .parent()
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default();
        let title = match file_name.rsplit_once('.') {
            Some((stem, ext)) if TrackFormat::from_extension(ext).is_some() => stem.to_string(),
            _ => file_name.clone(),
        };
        Some(Track {
            id: relative.to_string_lossy().replace('\\', "/"),
            source_id: source_id.to_string(),
            title,
            collection,
            author: String::new(),
            format,
            file_name,
            download_url: String::new(),
            size: std::fs::metadata(path).ok().map(|m| m.len()),
            archive_member: None,
            is_archive: false,
            local_path: Some(path.to_path_buf()),
        })
    }

    pub fn is_local(&self) -> bool {
        self.local_path.is_some()
    }

    /// Lower-cased haystack used by the cache for substring search.
    pub(crate) fn search_text(&self) -> String {
        format!("{} {} {} {}", self.title, self.collection, self.author, self.file_name)
            .to_lowercase()
    }
}
