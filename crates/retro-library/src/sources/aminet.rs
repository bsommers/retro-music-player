//! `archive_package`: Aminet packages (`.lha`, occasionally `.zip`) whose
//! members are the tracks.
//!
//! Real structure (2026): a package lives at `https://aminet.net/<dir>/<name>`
//! (the classic C64 MIDI bundle is `mods/misc/C64_MID.lha`, 81K, nine
//! `.mid` files compressed with `-lh5-`). `search?query=Q` answers with a
//! table of `<tr class="lightrow pkg_row">` rows:
//!
//! `<td class="name_col"><a href="/mods/misc/C64_MID.lha">C64_MID.lha</a></td>`
//! `<td><a href="/mods/misc">mods/misc</a></td> ... <td class="size_col">81K</td>`
//! `<td>2001-10-07</td> ... <a href="/package/mods/misc/C64_MID">C64 inspired MIDI files</a>`

use std::sync::OnceLock;

use regex::Regex;

use crate::config::LibrarySource;
use crate::error::{LibraryError, Result};
use crate::sources::{
    cached_archive, discard_cached_archive, encode_query, join_url, max_download_bytes, member_tracks,
    Source, SourceContext,
};
use crate::text::{clean_html, url_file_name};
use crate::track::{Track, TrackFormat};

pub struct AminetSource {
    config: LibrarySource,
}

impl AminetSource {
    pub fn new(config: &LibrarySource) -> Self {
        AminetSource { config: config.clone() }
    }

    pub fn search_url(&self, query: &str) -> String {
        format!("{}/search?query={}", self.config.base(), encode_query(query))
    }

    /// The archive entry for a configured package path.
    fn package_track(&self, package: &str) -> Option<Track> {
        let path = package.trim().trim_start_matches('/');
        let url = join_url(&format!("{}/", self.config.base()), path)?;
        Some(package_entry(&self.config.id, path, &url, "", None))
    }
}

/// Aminet directories that hold music (`mods/...`), the only ones worth
/// offering in a music player.
fn is_music_path(path: &str) -> bool {
    path.trim_start_matches('/').to_ascii_lowercase().starts_with("mods/")
}

fn package_entry(source_id: &str, path: &str, url: &str, description: &str, size: Option<u64>) -> Track {
    let file_name = url_file_name(url);
    let lower = path.to_ascii_lowercase();
    let stem = file_name.rsplit_once('.').map_or(file_name.as_str(), |(s, _)| s).to_string();
    Track {
        id: path.to_string(),
        source_id: source_id.to_string(),
        title: if description.is_empty() { stem.clone() } else { format!("{stem}: {description}") },
        collection: stem,
        author: String::new(),
        // A hint only; the real formats are known once the package is expanded.
        format: if lower.contains("mid") { TrackFormat::Mid } else { TrackFormat::Mod },
        file_name,
        download_url: url.to_string(),
        size,
        archive_member: None,
        is_archive: true,
        local_path: None,
    }
}

impl Source for AminetSource {
    /// Download each configured package and index its members.
    fn browse(&self, ctx: &SourceContext<'_>) -> Result<Vec<Track>> {
        let packages = &self.config.options.packages;
        if packages.is_empty() {
            return Err(LibraryError::Unsupported(format!(
                "library '{}' lists no packages (options.packages); use search to find some",
                self.config.id
            )));
        }
        let mut tracks = Vec::new();
        let mut first_error = None;
        for package in packages {
            let Some(entry) = self.package_track(package) else {
                first_error.get_or_insert(LibraryError::Unsupported(format!(
                    "'{package}' is not a valid package path"
                )));
                continue;
            };
            let label = format!("Downloading {}", entry.file_name);
            ctx.report(label.clone());
            let result = cached_archive(
                ctx.files,
                ctx.fetcher,
                &entry,
                &entry.download_url,
                max_download_bytes(&self.config),
                &ctx.download_progress(&label),
            )
            .and_then(|path| member_tracks(&entry, &path));
            if matches!(result, Err(LibraryError::Archive { .. })) {
                // Whatever was served is not the package; do not keep it.
                discard_cached_archive(ctx.files, &entry);
            }
            match result {
                Ok(members) => tracks.extend(members),
                Err(e) => {
                    ctx.report(format!("{}: {e}", entry.file_name));
                    first_error.get_or_insert(e);
                }
            }
        }
        match (tracks.is_empty(), first_error) {
            (true, Some(e)) => Err(e),
            (true, None) => Err(LibraryError::Parse {
                source_id: self.config.id.clone(),
                message: "the configured packages contain no playable files".into(),
            }),
            _ => Ok(tracks),
        }
    }

    /// Aminet's own search, narrowed to music packages. Results are
    /// archives; expanding one lists its tracks.
    fn search(&self, ctx: &SourceContext<'_>, query: &str) -> Result<Vec<Track>> {
        let url = self.search_url(query.trim());
        ctx.report(format!("Searching Aminet for \"{}\"", query.trim()));
        let html = ctx.fetcher.get_text(&url)?;
        Ok(parse_aminet_search(&html, &url, &self.config.id))
    }

    fn has_remote_search(&self) -> bool {
        true
    }
}

fn regexes() -> &'static (Regex, Regex, Regex, Regex) {
    static RE: OnceLock<(Regex, Regex, Regex, Regex)> = OnceLock::new();
    RE.get_or_init(|| {
        (
            Regex::new(r"(?i)<tr\b").unwrap(),
            Regex::new(r#"(?i)<a\s[^>]*?href\s*=\s*["']([^"']+\.(?:lha|lzh|zip))["'][^>]*>"#).unwrap(),
            Regex::new(
                r#"(?is)class\s*=\s*["']size_col["'][^>]*>(?:\s*<[^>]+>)*\s*([\d.]+)\s*([KMG]?)"#,
            )
            .unwrap(),
            Regex::new(r#"(?is)<a\s[^>]*?href\s*=\s*["']/package/[^"']*["'][^>]*>(.*?)</a>"#).unwrap(),
        )
    })
}

/// Parse an Aminet search-result (or directory) page into archive entries.
/// Only packages under `mods/` are kept.
pub fn parse_aminet_search(html: &str, page_url: &str, source_id: &str) -> Vec<Track> {
    let (row_split, package_link, size_col, description) = regexes();
    let mut tracks = Vec::new();
    for row in row_split.split(html).skip(1) {
        let Some(link) = package_link.captures(row) else { continue };
        let Some(url) = join_url(page_url, &link[1]) else { continue };
        let Some(path) =
            url::Url::parse(&url).ok().map(|u| u.path().trim_start_matches('/').to_string())
        else {
            continue;
        };
        if !is_music_path(&path) {
            continue;
        }
        let size = size_col.captures(row).and_then(|m| {
            let value: f64 = m[1].parse().ok()?;
            let unit = match &m[2] {
                "K" => 1024.0,
                "M" => 1024.0 * 1024.0,
                "G" => 1024.0 * 1024.0 * 1024.0,
                _ => 1.0,
            };
            Some((value * unit) as u64)
        });
        let desc = description.captures(row).map(|m| clean_html(&m[1])).unwrap_or_default();
        tracks.push(package_entry(source_id, &path, &url, &desc, size));
    }
    tracks
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::testing::{build_lha, build_zip};
    use crate::config::Config;
    use crate::fetch::MockFetcher;
    use crate::sources::testing::{fixture, Harness};

    const SEARCH: &str = "https://aminet.net/search?query=C64_MID";
    const PACKAGE: &str = "https://aminet.net/mods/misc/C64_MID.lha";

    #[test]
    fn parses_real_search_results() {
        let tracks = parse_aminet_search(&fixture("aminet_search.html"), SEARCH, "aminet-c64-midi");
        assert_eq!(tracks.len(), 1);
        let pkg = &tracks[0];
        assert_eq!(pkg.id, "mods/misc/C64_MID.lha");
        assert_eq!(pkg.download_url, PACKAGE);
        assert_eq!(pkg.file_name, "C64_MID.lha");
        assert_eq!(pkg.title, "C64_MID: C64 inspired MIDI files");
        assert_eq!(pkg.collection, "C64_MID");
        assert_eq!(pkg.size, Some(81 * 1024));
        assert_eq!(pkg.format, TrackFormat::Mid);
        assert!(pkg.is_archive);
    }

    #[test]
    fn only_music_packages_are_offered() {
        let html = r#"<table>
          <tr class="pkg_row"><td class="name_col"><a href="/game/misc/C64Game.lha">C64Game.lha</a></td></tr>
          <tr class="pkg_row"><td><a href='/mods/midi/aby_midi_02.lha'>x</a></td><td class="size_col"><font size="2">1.5M</font></td>
              <td><a href="/package/mods/midi/aby_midi_02">Abyss &amp; friends</a></td></tr>
          <tr><td><a href="/mods/misc/readme.txt">readme</a></td></tr></table>"#;
        let tracks = parse_aminet_search(html, SEARCH, "a");
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].id, "mods/midi/aby_midi_02.lha");
        assert_eq!(tracks[0].title, "aby_midi_02: Abyss & friends");
        assert_eq!(tracks[0].size, Some(1024 * 1024 * 3 / 2));
        assert!(parse_aminet_search("<html>Found 0 matching packages</html>", SEARCH, "a").is_empty());
    }

    #[test]
    fn browse_downloads_packages_and_indexes_members() {
        let config = Config::default();
        let source = AminetSource::new(config.source("aminet-c64-midi").unwrap());
        let lha = build_lha(&[
            ("bombjack1.mid", b"MThd one".as_slice()),
            ("C64-Turrican1.mid", b"MThd two!".as_slice()),
            ("C64_MID.readme", b"text".as_slice()),
        ]);
        let mock = MockFetcher::new().with(PACKAGE, lha);
        let harness = Harness::new();
        let tracks = harness.run(&mock, |ctx| source.browse(ctx)).unwrap();

        assert_eq!(tracks.len(), 2);
        let t = &tracks[1];
        assert_eq!(t.id, "mods/misc/C64_MID.lha/C64-Turrican1.mid");
        assert_eq!(t.title, "C64-Turrican1");
        assert_eq!(t.collection, "C64_MID");
        assert_eq!(t.format, TrackFormat::Mid);
        assert_eq!(t.download_url, PACKAGE);
        assert_eq!(t.archive_member.as_deref(), Some("C64-Turrican1.mid"));
        assert_eq!(t.size, Some(9));
        assert!(!t.is_archive);

        // The package is now cached: indexing again needs no network.
        mock.set_offline(true);
        assert_eq!(harness.run(&mock, |ctx| source.browse(ctx)).unwrap().len(), 2);
        assert_eq!(mock.requests(), [PACKAGE]);
    }

    #[test]
    fn zip_packages_and_failures() {
        let mut config = Config::default();
        config.libraries[2].options.packages =
            vec!["mods/misc/Broken.lha".into(), "/mods/misc/Tunes.zip".into()];
        let source = AminetSource::new(config.source("aminet-c64-midi").unwrap());
        let harness = Harness::new();

        // One package is an HTML error page, the other is fine: keep the good one.
        let mock = MockFetcher::new()
            .with("https://aminet.net/mods/misc/Broken.lha", "<html>oops</html>")
            .with(
                "https://aminet.net/mods/misc/Tunes.zip",
                build_zip(&[("a/tune.xm", b"Extended Module:".as_slice())]),
            );
        let tracks = harness.run(&mock, |ctx| source.browse(ctx)).unwrap();
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].format, TrackFormat::Xm);
        assert_eq!(tracks[0].archive_member.as_deref(), Some("a/tune.xm"));

        // Nothing usable at all: the first failure is reported.
        let harness = Harness::new();
        let dead = MockFetcher::new();
        dead.set_offline(true);
        let err = harness.run(&dead, |ctx| source.browse(ctx)).unwrap_err();
        assert!(matches!(err, LibraryError::Network { .. }), "{err}");

        config.libraries[2].options.packages.clear();
        let empty = AminetSource::new(config.source("aminet-c64-midi").unwrap());
        assert!(matches!(
            harness.run(&dead, |ctx| empty.browse(ctx)),
            Err(LibraryError::Unsupported(_))
        ));
    }

    #[test]
    fn search_hits_the_site() {
        let config = Config::default();
        let source = AminetSource::new(config.source("aminet-c64-midi").unwrap());
        assert_eq!(source.search_url("C64_MID"), SEARCH);
        let mock = MockFetcher::new().with(SEARCH, fixture("aminet_search.html"));
        let harness = Harness::new();
        let found = harness.run(&mock, |ctx| source.search(ctx, " C64_MID ")).unwrap();
        assert_eq!(found.len(), 1);
        assert!(source.has_remote_search());
    }
}
